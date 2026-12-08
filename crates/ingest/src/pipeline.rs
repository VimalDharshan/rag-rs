use crate::IngestError;
use crate::acl;
use crate::cache::EmbeddingCache;
use crate::chunker::Chunker;
use crate::loader::{self, SourceKind};
use crate::manifest::{Entry, Manifest};
use crate::pdf;
use rag_core::DocumentId;
use rag_embed::Embedder;
use rag_retrieval::{KeywordWriter, VectorWriter};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tracing::{debug, info, warn};
use walkdir::WalkDir;

#[derive(Debug, Clone, Default)]
pub struct IngestOptions {
    /// ACL groups for documents that do not declare their own in front matter.
    pub default_acl_groups: Vec<String>,
    /// Groups for PDFs that no `.acl` file covers. Empty means such a PDF is visible to nobody.
    pub pdf_acl_groups: Vec<String>,
    /// Files larger than this are skipped without being read.
    pub max_file_bytes: Option<u64>,
    /// Re-index every document even if unchanged.
    pub force: bool,
    /// Remove indexed documents whose source file no longer exists under the ingest root.
    pub prune: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IngestReport {
    pub added: usize,
    pub updated: usize,
    pub unchanged: usize,
    /// Documents whose content was unchanged and only the ACL groups were rewritten in place.
    /// `updated` counts full re-indexes.
    pub acl_updated: usize,
    pub removed: usize,
    /// Files that are too large, or PDFs that could not be turned into text, with the reason.
    /// They are not in the index.
    pub skipped: Vec<(String, String)>,
    /// PDFs indexed with no groups, so nobody can see them.
    pub without_groups: usize,
    /// Files with an extension no loader handles.
    pub unsupported: usize,
    /// Files that could not be read or decoded; the run continues past them.
    pub failed: Vec<String>,
    pub chunks_written: usize,
    /// Of the chunks written, how many vectors the model computed and how many came from the
    /// embedding cache.
    pub embeddings_computed: usize,
    pub embeddings_reused: usize,
}

impl IngestReport {
    /// True when the run changed neither index.
    pub fn is_noop(&self) -> bool {
        self.added == 0 && self.updated == 0 && self.acl_updated == 0 && self.removed == 0
    }
}

/// Runs ingestion against a vector store and a keyword index.
pub struct Ingestor<V, K> {
    pub vector: V,
    pub keyword: K,
    pub embedder: Arc<dyn Embedder>,
    pub chunker: Chunker,
    pub manifest_path: PathBuf,
}

impl<V: VectorWriter, K: KeywordWriter + Send> Ingestor<V, K> {
    /// Indexes every supported file under `root` (a directory, or a single file).
    pub async fn run(
        &mut self,
        root: &Path,
        opts: &IngestOptions,
    ) -> Result<IngestReport, IngestError> {
        self.vector.ensure_ready(self.embedder.dimensions()).await?;
        let mut manifest = Manifest::load(&self.manifest_path)?;
        let mut force = opts.force;

        // The manifest is only trustworthy while the stores still hold what it describes. If
        // someone dropped the Qdrant collection or deleted the tantivy directory, a "no change"
        // verdict would be wrong, so fall back to a full re-index.
        let expected = manifest.total_chunks();
        let in_qdrant = self.vector.point_count().await?;
        if !force && in_qdrant != expected {
            warn!(
                expected,
                in_qdrant, "vector index does not match the manifest; re-indexing everything"
            );
            force = true;
        }

        let mut report = IngestReport::default();
        let mut cache = EmbeddingCache::load(
            EmbeddingCache::path_beside(&self.manifest_path),
            self.embedder.model_id(),
            self.embedder.dimensions(),
        );
        let mut seen: BTreeSet<String> = BTreeSet::new();

        let base = if root.is_file() {
            root.parent().unwrap_or(root)
        } else {
            root
        };
        for (path, source) in scan(root)? {
            if acl::is_rule_file(&path) {
                continue;
            }
            let Some(kind) = SourceKind::from_path(&path) else {
                debug!(%source, "skipping unsupported file type");
                report.unsupported += 1;
                continue;
            };
            seen.insert(source.clone());
            match self
                .ingest_one(
                    base,
                    &path,
                    &source,
                    kind,
                    opts,
                    force,
                    &mut manifest,
                    &mut cache,
                    &mut report,
                )
                .await
            {
                Ok(Outcome::Unchanged) => report.unchanged += 1,
                Ok(Outcome::AclUpdated) => report.acl_updated += 1,
                Ok(Outcome::Added(n)) => {
                    report.added += 1;
                    report.chunks_written += n;
                }
                Ok(Outcome::Updated(n)) => {
                    report.updated += 1;
                    report.chunks_written += n;
                }
                Err(e @ (IngestError::Pdf { .. } | IngestError::TooLarge { .. })) => {
                    let reason = match e {
                        IngestError::Pdf { reason, .. } => reason.to_string(),
                        other => other.to_string(),
                    };
                    warn!(%source, %reason, "skipping file");
                    // The file changed into something unreadable: do not keep serving the old
                    // text.
                    if let Some(entry) = manifest.docs.remove(&source) {
                        self.vector.remove_document(entry.doc_id).await?;
                        self.keyword.remove_document(entry.doc_id);
                        report.removed += 1;
                    }
                    report.skipped.push((source, reason));
                }
                Err(e @ (IngestError::Io { .. } | IngestError::NotUtf8 { .. })) => {
                    warn!(%source, error = %e, "skipping file");
                    report.failed.push(source);
                }
                Err(e) => {
                    // Store or embedder failure: stop, but keep what already succeeded.
                    self.finish(&manifest, &mut cache)?;
                    return Err(e);
                }
            }
        }

        if opts.prune {
            let gone: Vec<String> = manifest
                .docs
                .keys()
                .filter(|s| !seen.contains(*s))
                .cloned()
                .collect();
            for source in gone {
                if let Some(entry) = manifest.docs.remove(&source) {
                    self.vector.remove_document(entry.doc_id).await?;
                    self.keyword.remove_document(entry.doc_id);
                    info!(%source, "removed from index");
                    report.removed += 1;
                }
            }
        }

        report.without_groups = manifest
            .docs
            .iter()
            .filter(|(source, e)| seen.contains(*source) && e.acl_groups.is_empty())
            .count();
        self.finish(&manifest, &mut cache)?;
        Ok(report)
    }

    /// Commits the keyword index, then records the manifest. The order matters: the manifest is
    /// the claim "this is indexed", so it is written last.
    fn finish(
        &mut self,
        manifest: &Manifest,
        cache: &mut EmbeddingCache,
    ) -> Result<(), IngestError> {
        self.keyword.commit()?;
        let indexed: HashSet<DocumentId> = manifest.docs.values().map(|e| e.doc_id).collect();
        cache.save(&indexed);
        manifest.save(&self.manifest_path)
    }

    #[allow(clippy::too_many_arguments)] // one file and the run it belongs to
    async fn ingest_one(
        &mut self,
        base: &Path,
        path: &Path,
        source: &str,
        kind: SourceKind,
        opts: &IngestOptions,
        force: bool,
        manifest: &mut Manifest,
        cache: &mut EmbeddingCache,
        report: &mut IngestReport,
    ) -> Result<Outcome, IngestError> {
        let io = |e| IngestError::Io {
            path: path.display().to_string(),
            source: e,
        };
        let size = tokio::fs::metadata(path).await.map_err(io)?.len();
        if let Some(limit) = opts.max_file_bytes
            && size > limit
        {
            return Err(IngestError::TooLarge { bytes: size, limit });
        }
        let bytes = tokio::fs::read(path).await.map_err(io)?;
        let content_hash = blake3::hash(&bytes).to_hex().to_string();
        // Not part of the fingerprint: touching a file without changing it re-indexes nothing.
        let modified = tokio::fs::metadata(path)
            .await
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs());
        // PDF groups come from files beside the PDF, so an unchanged PDF is not parsed again.
        let (parsed, acl_groups) = if kind == SourceKind::Pdf {
            (None, acl::pdf_groups(base, path, &opts.pdf_acl_groups))
        } else {
            let doc = loader::load(path, kind, &bytes)?;
            let groups = doc
                .acl_groups
                .clone()
                .unwrap_or_else(|| opts.default_acl_groups.clone());
            (Some(doc), groups)
        };
        let fingerprint = self.fingerprint(&content_hash, kind);
        let doc_id = DocumentId::from_source(source);

        // Manifests written before modification times were recorded get them filled in.
        if let Some(entry) = manifest.docs.get_mut(source)
            && entry.modified.is_none()
            && entry.content_hash == content_hash
        {
            entry.modified = modified;
        }
        let existing = manifest.docs.get(source);
        if !force && let Some(e) = existing.filter(|e| e.fingerprint == fingerprint) {
            if normalized(&e.acl_groups) == normalized(&acl_groups) {
                debug!(%source, "unchanged");
                return Ok(Outcome::Unchanged);
            }
            // Same content, different groups: rewrite the groups where they are stored. No
            // chunking and no embedding.
            let expected = e.chunks as usize;
            self.vector.update_acl(doc_id, &acl_groups).await?;
            let rewritten = self.keyword.update_acl(doc_id, &acl_groups)?;
            if rewritten == expected {
                info!(%source, chunks = expected, "acl groups updated in place");
                if let Some(entry) = manifest.docs.get_mut(source) {
                    entry.acl_groups = acl_groups;
                }
                return Ok(Outcome::AclUpdated);
            }
            // The keyword index does not hold what the manifest says; rebuild the document.
            warn!(%source, rewritten, expected, "keyword index out of step; re-indexing document");
        }
        let was_indexed = existing.is_some();
        // A re-index of the same content (new settings or model) keeps the recorded time.
        let modified = existing
            .filter(|e| e.content_hash == content_hash)
            .and_then(|e| e.modified)
            .or(modified);

        let doc = match parsed {
            Some(doc) => doc,
            None => {
                let owned = path.to_path_buf();
                tokio::task::spawn_blocking(move || loader::load(&owned, kind, &bytes))
                    .await
                    .map_err(|e| IngestError::Join(e.to_string()))??
            }
        };
        let chunks = self
            .chunker
            .chunk(doc_id, &doc, source, &acl_groups, &content_hash);
        // Only texts without a cached vector go to the model, each of them once.
        let keys: Vec<String> = chunks.iter().map(|c| cache.key(&c.text)).collect();
        let mut missing: Vec<String> = Vec::new();
        let mut wanted: HashMap<&str, usize> = HashMap::new();
        for (key, chunk) in keys.iter().zip(&chunks) {
            if cache.get(key).is_none() && !wanted.contains_key(key.as_str()) {
                wanted.insert(key, missing.len());
                missing.push(chunk.text.clone());
            }
        }
        let computed = missing.len();
        let fresh = if missing.is_empty() {
            Vec::new()
        } else {
            let embedder = Arc::clone(&self.embedder);
            tokio::task::spawn_blocking(move || embedder.embed(&missing))
                .await
                .map_err(|e| IngestError::Join(e.to_string()))??
        };
        let vectors = keys
            .iter()
            .map(|key| {
                cache
                    .get(key)
                    .or_else(|| wanted.get(key.as_str()).and_then(|&i| fresh.get(i)))
                    .cloned()
                    .ok_or_else(|| {
                        rag_embed::EmbedError::Inference("fewer vectors than texts".into())
                    })
            })
            .collect::<Result<Vec<_>, _>>()?;
        cache.set_document(
            doc_id,
            keys.iter().cloned().zip(vectors.iter().cloned()).collect(),
        );
        report.embeddings_computed += computed;
        report.embeddings_reused += chunks.len() - computed;

        self.vector
            .replace_document(doc_id, &chunks, vectors)
            .await?;
        self.keyword.replace_document(doc_id, &chunks)?;

        info!(%source, chunks = chunks.len(), "indexed");
        manifest.docs.insert(
            source.to_owned(),
            Entry {
                doc_id,
                fingerprint,
                content_hash,
                modified,
                chunks: chunks.len() as u32,
                acl_groups,
            },
        );
        Ok(if was_indexed {
            Outcome::Updated(chunks.len())
        } else {
            Outcome::Added(chunks.len())
        })
    }

    fn fingerprint(&self, content_hash: &str, kind: SourceKind) -> String {
        let mut h = blake3::Hasher::new();
        h.update(content_hash.as_bytes());
        h.update(b"\0");
        h.update(self.embedder.model_id().as_bytes());
        // Chunk settings are part of the fingerprint so changing them re-indexes everything.
        h.update(b"\0");
        h.update(self.chunker.description().as_bytes());
        if kind == SourceKind::Pdf {
            h.update(b"\0");
            h.update(pdf::EXTRACTOR_VERSION.as_bytes());
        }
        h.finalize().to_hex().to_string()
    }
}

/// Group lists compare as sets: order and duplicates do not change who can see a document.
fn normalized(groups: &[String]) -> BTreeSet<&str> {
    groups.iter().map(String::as_str).collect()
}

enum Outcome {
    Unchanged,
    AclUpdated,
    Added(usize),
    Updated(usize),
}

/// Reads and chunks one file the way ingestion does, without touching any index. Returns the
/// chunks, the content hash and the ACL groups that applied.
pub async fn load_chunks(
    root: &Path,
    path: &Path,
    source: &str,
    kind: SourceKind,
    default_acl_groups: &[String],
    pdf_acl_groups: &[String],
    chunker: &Chunker,
) -> Result<(Vec<rag_core::Chunk>, String, Vec<String>), IngestError> {
    let bytes = tokio::fs::read(path).await.map_err(|e| IngestError::Io {
        path: path.display().to_string(),
        source: e,
    })?;
    let content_hash = blake3::hash(&bytes).to_hex().to_string();
    let doc = loader::load(path, kind, &bytes)?;
    let acl_groups = if kind == SourceKind::Pdf {
        acl::pdf_groups(root, path, pdf_acl_groups)
    } else {
        doc.acl_groups
            .clone()
            .unwrap_or_else(|| default_acl_groups.to_vec())
    };
    let chunks = chunker.chunk(
        DocumentId::from_source(source),
        &doc,
        source,
        &acl_groups,
        &content_hash,
    );
    Ok((chunks, content_hash, acl_groups))
}

/// Lists files under `root` as (absolute path, source id). The source id is the path relative to
/// the root with forward slashes, so ids are stable across operating systems.
pub fn scan(root: &Path) -> Result<Vec<(PathBuf, String)>, IngestError> {
    let io = |source| IngestError::Io {
        path: root.display().to_string(),
        source,
    };
    let meta = std::fs::metadata(root).map_err(io)?;
    if meta.is_file() {
        let name = root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        return Ok(vec![(root.to_path_buf(), name)]);
    }
    let mut files = Vec::new();
    for entry in WalkDir::new(root).sort_by_file_name() {
        let entry = entry.map_err(|e| io(e.into()))?;
        if !entry.file_type().is_file() {
            continue;
        }
        let rel = entry.path().strip_prefix(root).unwrap_or(entry.path());
        let source = rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/");
        files.push((entry.path().to_path_buf(), source));
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rag_core::{Hit, Principal, Query};
    use rag_embed::{EmbedError, HashEmbedder};
    use rag_retrieval::{
        Mode, Retriever, RetrieverConfig, StoreError, TantivySearcher, TantivyWriter, VectorSearch,
    };
    use std::collections::{BTreeMap, HashMap};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct FakeDoc {
        chunks: Vec<rag_core::Chunk>,
        /// The groups the "payload" currently holds. `update_acl` changes only this, never the
        /// chunks, the same way a Qdrant payload update leaves vectors and other fields alone.
        acl: Vec<String>,
        vectors: Vec<Vec<f32>>,
    }

    /// In-memory stand-in for Qdrant. It also searches, honouring the stored groups, so tests can
    /// check who sees what after an ACL change.
    #[derive(Clone, Default)]
    struct FakeVector(Arc<Mutex<HashMap<DocumentId, FakeDoc>>>);

    impl VectorWriter for FakeVector {
        async fn ensure_ready(&self, _: usize) -> Result<(), StoreError> {
            Ok(())
        }
        async fn reset(&self) -> Result<(), StoreError> {
            self.0.lock().unwrap().clear();
            Ok(())
        }
        async fn replace_document(
            &self,
            doc_id: DocumentId,
            chunks: &[rag_core::Chunk],
            vectors: Vec<Vec<f32>>,
        ) -> Result<(), StoreError> {
            assert_eq!(chunks.len(), vectors.len());
            let acl = chunks
                .first()
                .map(|c| c.meta.acl_groups.clone())
                .unwrap_or_default();
            self.0.lock().unwrap().insert(
                doc_id,
                FakeDoc {
                    chunks: chunks.to_vec(),
                    acl,
                    vectors,
                },
            );
            Ok(())
        }
        async fn remove_document(&self, doc_id: DocumentId) -> Result<(), StoreError> {
            self.0.lock().unwrap().remove(&doc_id);
            Ok(())
        }
        async fn update_acl(
            &self,
            doc_id: DocumentId,
            groups: &[String],
        ) -> Result<(), StoreError> {
            if let Some(doc) = self.0.lock().unwrap().get_mut(&doc_id) {
                doc.acl = groups.to_vec();
            }
            Ok(())
        }
        async fn point_count(&self) -> Result<u64, StoreError> {
            Ok(self
                .0
                .lock()
                .unwrap()
                .values()
                .map(|d| d.chunks.len())
                .sum::<usize>() as u64)
        }
    }

    impl VectorSearch for FakeVector {
        async fn search(
            &self,
            query: Vec<f32>,
            groups: &[String],
            limit: usize,
        ) -> Result<Vec<Hit>, StoreError> {
            let docs = self.0.lock().unwrap();
            let mut ranked: Vec<(f32, &rag_core::Chunk)> = docs
                .values()
                .filter(|d| d.acl.iter().any(|g| groups.contains(g)))
                .flat_map(|d| d.chunks.iter().zip(&d.vectors))
                .map(|(c, v)| (v.iter().zip(&query).map(|(a, b)| a * b).sum(), c))
                .collect();
            ranked.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.text.cmp(&b.1.text)));
            Ok(ranked
                .into_iter()
                .take(limit)
                .map(|(score, c)| Hit {
                    chunk_id: c.id,
                    doc_id: c.doc_id,
                    source: c.meta.source.clone(),
                    title: None,
                    section: None,
                    page: None,
                    page_end: None,
                    version: None,
                    modified: None,
                    text: c.text.clone(),
                    score,
                })
                .collect())
        }
    }

    struct CountingEmbedder {
        inner: HashEmbedder,
        calls: Arc<AtomicUsize>,
        texts: Arc<AtomicUsize>,
        model: &'static str,
    }

    impl Embedder for CountingEmbedder {
        fn model_id(&self) -> &str {
            self.model
        }
        fn dimensions(&self) -> usize {
            self.inner.dimensions()
        }
        fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, EmbedError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.texts.fetch_add(texts.len(), Ordering::SeqCst);
            self.inner.embed(texts)
        }
    }

    struct Fixture {
        corpus: tempfile::TempDir,
        data: tempfile::TempDir,
        vector: FakeVector,
        calls: Arc<AtomicUsize>,
        texts: Arc<AtomicUsize>,
    }

    impl Fixture {
        fn new() -> Self {
            Self {
                corpus: tempfile::tempdir().unwrap(),
                data: tempfile::tempdir().unwrap(),
                vector: FakeVector::default(),
                calls: Arc::new(AtomicUsize::new(0)),
                texts: Arc::new(AtomicUsize::new(0)),
            }
        }

        fn write(&self, rel: &str, content: &str) {
            let p = self.corpus.path().join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, content).unwrap();
        }

        async fn run(&self, opts: &IngestOptions) -> IngestReport {
            self.run_with(opts, "test-model").await
        }

        async fn run_with(&self, opts: &IngestOptions, model: &'static str) -> IngestReport {
            let mut ingestor = Ingestor {
                vector: self.vector.clone(),
                keyword: TantivyWriter::open(&self.data.path().join("tantivy")).unwrap(),
                embedder: Arc::new(CountingEmbedder {
                    inner: HashEmbedder::new(32),
                    calls: Arc::clone(&self.calls),
                    texts: Arc::clone(&self.texts),
                    model,
                }),
                chunker: Chunker::by_chars(200, 20).unwrap(),
                manifest_path: Manifest::path_in(self.data.path()),
            };
            ingestor.run(self.corpus.path(), opts).await.unwrap()
        }
    }

    fn opts() -> IngestOptions {
        IngestOptions {
            default_acl_groups: vec!["public".into()],
            ..Default::default()
        }
    }

    const LONG: &str = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron pi rho sigma tau upsilon phi chi psi omega. ";

    #[tokio::test]
    async fn second_run_does_nothing_for_unchanged_files() {
        let f = Fixture::new();
        f.write("a.md", &format!("# A\n\n{}", LONG.repeat(4)));
        f.write("sub/b.txt", &LONG.repeat(3));
        f.write("skip.docx", "ignored");

        let first = f.run(&opts()).await;
        assert_eq!((first.added, first.updated, first.unchanged), (2, 0, 0));
        assert_eq!(first.unsupported, 1);
        assert!(first.chunks_written >= 2);
        let calls_after_first = f.calls.load(Ordering::SeqCst);
        assert_eq!(calls_after_first, 2);

        let second = f.run(&opts()).await;
        assert!(second.is_noop());
        assert_eq!(second.unchanged, 2);
        assert_eq!(second.chunks_written, 0);
        assert_eq!(
            f.calls.load(Ordering::SeqCst),
            calls_after_first,
            "embedder must not run"
        );
    }

    #[tokio::test]
    async fn only_the_changed_file_is_reindexed_and_stale_chunks_go() {
        let f = Fixture::new();
        f.write("a.md", &LONG.repeat(6));
        f.write("b.md", &LONG.repeat(2));
        f.run(&opts()).await;
        let before = f.vector.point_count().await.unwrap();

        f.write("a.md", "short now");
        let r = f.run(&opts()).await;
        assert_eq!((r.added, r.updated, r.unchanged), (0, 1, 1));
        let after = f.vector.point_count().await.unwrap();
        assert!(
            after < before,
            "stale chunks of a.md must be removed ({before} -> {after})"
        );

        let r = f.run(&opts()).await;
        assert!(r.is_noop());
    }

    #[tokio::test]
    async fn acl_only_change_updates_groups_without_chunking_or_embedding() {
        let f = Fixture::new();
        f.write("a.md", &LONG.repeat(2));
        f.write("b.md", &LONG.repeat(3));
        f.run(&opts()).await;
        let calls = f.calls.load(Ordering::SeqCst);
        let points = f.vector.point_count().await.unwrap();

        let mut o = opts();
        o.default_acl_groups = vec!["staff".into()];
        let r = f.run(&o).await;
        assert_eq!(
            (r.added, r.updated, r.acl_updated, r.unchanged),
            (0, 0, 2, 0)
        );
        assert_eq!(r.chunks_written, 0, "nothing is chunked or written again");
        assert!(!r.is_noop());
        assert_eq!(
            f.calls.load(Ordering::SeqCst),
            calls,
            "no embedding calls for an ACL-only change"
        );
        assert_eq!(f.vector.point_count().await.unwrap(), points);

        let m = Manifest::load(&Manifest::path_in(f.data.path())).unwrap();
        assert!(m.docs.values().all(|e| e.acl_groups == vec!["staff"]));
        assert!(
            f.run(&o).await.is_noop(),
            "the second run has nothing to do"
        );
    }

    #[tokio::test]
    async fn reordering_or_repeating_groups_is_not_a_change() {
        let f = Fixture::new();
        f.write("a.md", &LONG.repeat(2));
        let mut o = opts();
        o.default_acl_groups = vec!["public".into(), "staff".into()];
        f.run(&o).await;
        o.default_acl_groups = vec!["staff".into(), "public".into(), "staff".into()];
        assert!(f.run(&o).await.is_noop());
    }

    #[tokio::test]
    async fn content_and_acl_change_together_is_a_full_reindex() {
        let f = Fixture::new();
        f.write("a.md", &LONG.repeat(2));
        f.run(&opts()).await;
        f.write("a.md", &LONG.repeat(3));
        let mut o = opts();
        o.default_acl_groups = vec!["staff".into()];
        let r = f.run(&o).await;
        assert_eq!((r.updated, r.acl_updated), (1, 0));
        assert!(r.chunks_written > 0);
    }

    #[tokio::test]
    async fn chunk_settings_change_still_reindexes() {
        let f = Fixture::new();
        f.write("a.md", &LONG.repeat(4));
        f.run(&opts()).await;
        let mut ingestor = Ingestor {
            vector: f.vector.clone(),
            keyword: TantivyWriter::open(&f.data.path().join("tantivy")).unwrap(),
            embedder: Arc::new(HashEmbedder::new(32)),
            chunker: Chunker::by_chars(120, 10).unwrap(),
            manifest_path: Manifest::path_in(f.data.path()),
        };
        let r = ingestor.run(f.corpus.path(), &opts()).await.unwrap();
        assert_eq!((r.updated, r.acl_updated), (1, 0));
    }

    fn query(groups: &[&str]) -> Query {
        Query {
            text: "alpha beta".into(),
            top_k: 5,
            principal: Principal {
                id: "u".into(),
                groups: groups.iter().map(|s| (*s).to_owned()).collect(),
            },
        }
    }

    async fn visible(f: &Fixture, groups: &[&str], mode: Mode) -> Vec<Hit> {
        let retriever = Retriever {
            embedder: Arc::new(HashEmbedder::new(32)),
            vector: f.vector.clone(),
            keyword: Arc::new(TantivySearcher::open(&f.data.path().join("tantivy")).unwrap()),
            reranker: None,
            graph: None,
            config: RetrieverConfig::default(),
        };
        retriever.search(&query(groups), mode).await.unwrap()
    }

    #[tokio::test]
    async fn acl_only_change_moves_visibility_in_every_search_mode() {
        let f = Fixture::new();
        f.write("a.md", &LONG.repeat(2));
        let mut before = opts();
        before.default_acl_groups = vec!["sales".into()];
        f.run(&before).await;
        let modes = [Mode::Vector, Mode::Bm25, Mode::Hybrid];
        for mode in modes {
            assert!(!visible(&f, &["sales"], mode).await.is_empty(), "{mode:?}");
            assert!(visible(&f, &["hr"], mode).await.is_empty(), "{mode:?}");
        }
        let calls = f.calls.load(Ordering::SeqCst);

        let mut after = opts();
        after.default_acl_groups = vec!["hr".into()];
        let r = f.run(&after).await;
        assert_eq!((r.updated, r.acl_updated), (0, 1));
        assert_eq!(f.calls.load(Ordering::SeqCst), calls);

        for mode in modes {
            let lost = visible(&f, &["sales"], mode).await;
            assert!(lost.is_empty(), "{mode:?} still shows {lost:?}");
            let gained = visible(&f, &["hr"], mode).await;
            assert!(!gained.is_empty(), "{mode:?} does not show the new group");
        }
    }

    #[tokio::test]
    async fn results_are_stamped_only_with_the_time_of_the_version_they_came_from() {
        let f = Fixture::new();
        f.write(
            "a.md",
            "# A

alpha beta gamma",
        );
        f.run(&opts()).await;
        let manifest_path = Manifest::path_in(f.data.path());
        let entry = Manifest::load(&manifest_path).unwrap().docs["a.md"].clone();
        assert!(entry.modified.is_some());

        let hit = visible(&f, &["public"], Mode::Bm25).await.remove(0);
        assert_eq!(hit.version.as_deref(), Some(entry.content_hash.as_str()));
        let freshness = crate::Freshness::new(manifest_path.clone());
        let mut hits = vec![hit.clone()];
        freshness.stamp(&mut hits);
        assert_eq!(
            hits[0].modified,
            entry.modified.map(rag_core::time::rfc3339)
        );
        assert_eq!(hits[0].citation().modified, hits[0].modified);

        // A hit from another version of the document gets no time.
        let mut stale = vec![Hit {
            version: Some("0".repeat(64)),
            ..hit
        }];
        freshness.stamp(&mut stale);
        assert_eq!(stale[0].modified, None);

        // A manifest from before times were recorded is filled in without re-indexing.
        let mut old = Manifest::load(&manifest_path).unwrap();
        old.docs.get_mut("a.md").unwrap().modified = None;
        old.save(&manifest_path).unwrap();
        assert!(f.run(&opts()).await.is_noop());
        let filled = Manifest::load(&manifest_path).unwrap();
        assert_eq!(filled.docs["a.md"].modified, entry.modified);
    }

    #[tokio::test]
    async fn an_oversized_file_is_skipped_and_its_old_chunks_removed() {
        let f = Fixture::new();
        f.write("a.md", "alpha beta small");
        let limited = IngestOptions {
            max_file_bytes: Some(100),
            ..opts()
        };
        assert_eq!(f.run(&limited).await.added, 1);

        f.write("a.md", &LONG.repeat(3));
        let report = f.run(&limited).await;
        assert_eq!((report.skipped.len(), report.removed), (1, 1));
        assert!(visible(&f, &["public"], Mode::Bm25).await.is_empty());
    }

    #[tokio::test]
    async fn prune_removes_deleted_files_only_when_asked() {
        let f = Fixture::new();
        f.write("a.md", &LONG.repeat(2));
        f.write("b.md", &LONG.repeat(2));
        f.run(&opts()).await;
        std::fs::remove_file(f.corpus.path().join("b.md")).unwrap();

        let r = f.run(&opts()).await;
        assert_eq!(r.removed, 0);
        let mut o = opts();
        o.prune = true;
        let r = f.run(&o).await;
        assert_eq!(r.removed, 1);
        let m = Manifest::load(&Manifest::path_in(f.data.path())).unwrap();
        assert_eq!(m.docs.keys().collect::<Vec<_>>(), vec!["a.md"]);
        assert_eq!(f.vector.point_count().await.unwrap(), m.total_chunks());
    }

    fn copy_fixture(f: &Fixture, name: &str, to: &str) {
        let from = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/pdf")
            .join(name);
        let to = f.corpus.path().join(to);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::copy(from, to).unwrap();
    }

    #[tokio::test]
    async fn pdfs_are_visible_only_to_the_groups_their_acl_files_grant() {
        let f = Fixture::new();
        copy_fixture(&f, "outline.pdf", "hr/handbook.pdf");
        copy_fixture(&f, "scanned.pdf", "scan.pdf");
        copy_fixture(&f, "encrypted.pdf", "locked.pdf");
        // The text default is `public`, but a PDF with no rule and no flag is for nobody.
        let r = f.run(&opts()).await;
        assert_eq!((r.added, r.without_groups), (1, 1));
        assert_eq!(r.skipped.len(), 2, "{:?}", r.skipped);
        assert!(r.failed.is_empty());
        for mode in [Mode::Vector, Mode::Bm25, Mode::Hybrid] {
            assert!(visible(&f, &["public", "hr"], mode).await.is_empty());
        }
        let calls = f.calls.load(Ordering::SeqCst);

        f.write(
            "hr/.acl", "hr
",
        );
        let r = f.run(&opts()).await;
        assert_eq!((r.acl_updated, r.without_groups), (1, 0));
        assert_eq!(f.calls.load(Ordering::SeqCst), calls, "no re-embedding");
        assert_eq!(r.unsupported, 0, "rule files are not documents");
        for mode in [Mode::Vector, Mode::Hybrid] {
            assert!(!visible(&f, &["hr"], mode).await.is_empty(), "{mode:?}");
            assert!(visible(&f, &["public"], mode).await.is_empty(), "{mode:?}");
        }

        // A PDF that turns unreadable must not keep serving its old text.
        copy_fixture(&f, "scanned.pdf", "hr/handbook.pdf");
        let r = f.run(&opts()).await;
        assert_eq!(r.removed, 1);
        assert!(visible(&f, &["hr"], Mode::Vector).await.is_empty());
    }

    /// Five sections of distinct text, each long enough to be several chunks.
    fn sections(edited: Option<usize>) -> String {
        (0..5)
            .map(|s| {
                let mut body: Vec<String> = (0..40).map(|w| format!("s{s}w{w} alpha")).collect();
                if edited == Some(s) {
                    body[3] = "rewritten beta".into();
                }
                format!("## Section {s}\n\n{}\n\n", body.join(" "))
            })
            .collect()
    }

    fn chunk_texts(f: &Fixture) -> BTreeSet<String> {
        let docs = f.vector.0.lock().unwrap();
        docs.values()
            .flat_map(|d| d.chunks.iter().map(|c| c.text.clone()))
            .collect()
    }

    #[tokio::test]
    async fn editing_one_section_embeds_only_new_chunks_and_searches_like_a_full_reembed() {
        let f = Fixture::new();
        f.write("a.md", &sections(None));
        let first = f.run(&opts()).await;
        assert_eq!(first.embeddings_computed, first.chunks_written);
        let old = chunk_texts(&f);
        let texts = f.texts.load(Ordering::SeqCst);

        f.write("a.md", &sections(Some(2)));
        let r = f.run(&opts()).await;
        let new = chunk_texts(&f);
        let changed = new.difference(&old).count();
        assert!(
            changed > 0 && changed < new.len(),
            "{changed} of {}",
            new.len()
        );
        assert_eq!(r.embeddings_computed, changed);
        assert_eq!(r.embeddings_reused, r.chunks_written - changed);
        assert_eq!(f.texts.load(Ordering::SeqCst) - texts, changed);

        let full = Fixture::new();
        full.write("a.md", &sections(Some(2)));
        full.run(&opts()).await;
        // Every chunk is stored with exactly the vector a full re-embed gives it, and vector
        // search ranks them the same. (BM25 scores are not compared: they depend on how the
        // keyword index was built up, with or without a cache.)
        let stored = |f: &Fixture| -> BTreeMap<String, Vec<u32>> {
            let docs = f.vector.0.lock().unwrap();
            docs.values()
                .flat_map(|d| d.chunks.iter().zip(&d.vectors))
                .map(|(c, v)| (c.text.clone(), v.iter().map(|x| x.to_bits()).collect()))
                .collect()
        };
        assert_eq!(stored(&f), stored(&full));
        let key = |hits: Vec<Hit>| -> Vec<(rag_core::ChunkId, String, f32)> {
            hits.into_iter()
                .map(|h| (h.chunk_id, h.text, h.score))
                .collect()
        };
        assert_eq!(
            key(visible(&f, &["public"], Mode::Vector).await),
            key(visible(&full, &["public"], Mode::Vector).await)
        );
    }

    #[tokio::test]
    async fn a_changed_model_invalidates_the_cache_and_a_missing_one_is_fine() {
        let f = Fixture::new();
        f.write("a.md", &sections(None));
        let first = f.run(&opts()).await;

        let r = f.run_with(&opts(), "another-model").await;
        assert_eq!(r.embeddings_reused, 0);
        assert_eq!(r.embeddings_computed, first.chunks_written);

        // Forcing a re-index with the same model reuses everything.
        let force = IngestOptions {
            force: true,
            ..opts()
        };
        let r = f.run_with(&force, "another-model").await;
        assert_eq!(r.embeddings_computed, 0);

        let path = EmbeddingCache::path_beside(&Manifest::path_in(f.data.path()));
        std::fs::remove_file(&path).unwrap();
        let r = f.run_with(&force, "another-model").await;
        assert_eq!(r.embeddings_computed, first.chunks_written);
        assert!(path.exists());
    }

    #[tokio::test]
    async fn bad_file_is_reported_and_does_not_stop_the_run() {
        let f = Fixture::new();
        f.write("good.md", LONG);
        std::fs::write(f.corpus.path().join("bad.txt"), [0xff, 0xfe, 0xfd]).unwrap();
        let r = f.run(&opts()).await;
        assert_eq!(r.added, 1);
        assert_eq!(r.failed, vec!["bad.txt".to_string()]);
    }

    #[tokio::test]
    async fn wiped_vector_index_triggers_full_reindex() {
        let f = Fixture::new();
        f.write("a.md", &LONG.repeat(2));
        f.run(&opts()).await;
        f.vector.reset().await.unwrap();
        let r = f.run(&opts()).await;
        assert_eq!(r.updated, 1);
        assert!(f.vector.point_count().await.unwrap() > 0);
    }
}
