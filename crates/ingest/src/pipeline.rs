use crate::IngestError;
use crate::chunker::Chunker;
use crate::loader::{self, SourceKind};
use crate::manifest::{Entry, Manifest};
use rag_core::DocumentId;
use rag_embed::Embedder;
use rag_retrieval::{KeywordWriter, VectorWriter};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tracing::{debug, info, warn};
use walkdir::WalkDir;

#[derive(Debug, Clone, Default)]
pub struct IngestOptions {
    /// ACL groups for documents that do not declare their own in front matter.
    pub default_acl_groups: Vec<String>,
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
    pub removed: usize,
    /// Files with an extension no loader handles.
    pub unsupported: usize,
    /// Files that could not be read or decoded; the run continues past them.
    pub failed: Vec<String>,
    pub chunks_written: usize,
}

impl IngestReport {
    /// True when the run changed neither index.
    pub fn is_noop(&self) -> bool {
        self.added == 0 && self.updated == 0 && self.removed == 0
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
        let mut seen: BTreeSet<String> = BTreeSet::new();

        for (path, source) in scan(root)? {
            let Some(kind) = SourceKind::from_path(&path) else {
                debug!(%source, "skipping unsupported file type");
                report.unsupported += 1;
                continue;
            };
            seen.insert(source.clone());
            match self
                .ingest_one(&path, &source, kind, opts, force, &mut manifest)
                .await
            {
                Ok(Outcome::Unchanged) => report.unchanged += 1,
                Ok(Outcome::Added(n)) => {
                    report.added += 1;
                    report.chunks_written += n;
                }
                Ok(Outcome::Updated(n)) => {
                    report.updated += 1;
                    report.chunks_written += n;
                }
                Err(e @ (IngestError::Io { .. } | IngestError::NotUtf8 { .. })) => {
                    warn!(%source, error = %e, "skipping file");
                    report.failed.push(source);
                }
                Err(e) => {
                    // Store or embedder failure: stop, but keep what already succeeded.
                    self.finish(&manifest)?;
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

        self.finish(&manifest)?;
        Ok(report)
    }

    /// Commits the keyword index, then records the manifest. The order matters: the manifest is
    /// the claim "this is indexed", so it is written last.
    fn finish(&mut self, manifest: &Manifest) -> Result<(), IngestError> {
        self.keyword.commit()?;
        manifest.save(&self.manifest_path)
    }

    async fn ingest_one(
        &mut self,
        path: &Path,
        source: &str,
        kind: SourceKind,
        opts: &IngestOptions,
        force: bool,
        manifest: &mut Manifest,
    ) -> Result<Outcome, IngestError> {
        let bytes = tokio::fs::read(path).await.map_err(|e| IngestError::Io {
            path: path.display().to_string(),
            source: e,
        })?;
        let content_hash = blake3::hash(&bytes).to_hex().to_string();
        let doc = loader::load(path, kind, &bytes)?;
        let acl_groups = doc
            .acl_groups
            .clone()
            .unwrap_or_else(|| opts.default_acl_groups.clone());
        let fingerprint = self.fingerprint(&content_hash, &acl_groups);

        let existing = manifest.docs.get(source);
        if !force && existing.is_some_and(|e| e.fingerprint == fingerprint) {
            debug!(%source, "unchanged");
            return Ok(Outcome::Unchanged);
        }
        let was_indexed = existing.is_some();

        let doc_id = DocumentId::from_source(source);
        let chunks = self
            .chunker
            .chunk(doc_id, &doc, source, &acl_groups, &content_hash);
        let texts: Vec<String> = chunks.iter().map(|c| c.text.clone()).collect();
        let vectors = if texts.is_empty() {
            Vec::new()
        } else {
            let embedder = Arc::clone(&self.embedder);
            tokio::task::spawn_blocking(move || embedder.embed(&texts))
                .await
                .map_err(|e| IngestError::Join(e.to_string()))??
        };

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
                chunks: chunks.len() as u32,
            },
        );
        Ok(if was_indexed {
            Outcome::Updated(chunks.len())
        } else {
            Outcome::Added(chunks.len())
        })
    }

    fn fingerprint(&self, content_hash: &str, acl_groups: &[String]) -> String {
        let mut h = blake3::Hasher::new();
        h.update(content_hash.as_bytes());
        h.update(b"\0");
        h.update(self.embedder.model_id().as_bytes());
        // Chunk settings are part of the fingerprint so changing them re-indexes everything.
        h.update(b"\0");
        h.update(self.chunker.description().as_bytes());
        h.update(b"\0");
        for g in acl_groups {
            h.update(g.as_bytes());
            h.update(b"\0");
        }
        h.finalize().to_hex().to_string()
    }
}

enum Outcome {
    Unchanged,
    Added(usize),
    Updated(usize),
}

/// Reads and chunks one file the way ingestion does, without touching any index. Returns the
/// chunks, the content hash and the ACL groups that applied.
pub async fn load_chunks(
    path: &Path,
    source: &str,
    kind: SourceKind,
    default_acl_groups: &[String],
    chunker: &Chunker,
) -> Result<(Vec<rag_core::Chunk>, String, Vec<String>), IngestError> {
    let bytes = tokio::fs::read(path).await.map_err(|e| IngestError::Io {
        path: path.display().to_string(),
        source: e,
    })?;
    let content_hash = blake3::hash(&bytes).to_hex().to_string();
    let doc = loader::load(path, kind, &bytes)?;
    let acl_groups = doc
        .acl_groups
        .clone()
        .unwrap_or_else(|| default_acl_groups.to_vec());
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
    use rag_embed::{EmbedError, HashEmbedder};
    use rag_retrieval::{StoreError, TantivyWriter};
    use std::collections::HashMap;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// In-memory stand-in for Qdrant: remembers how many points each document has.
    #[derive(Clone, Default)]
    struct FakeVector(Arc<Mutex<HashMap<DocumentId, usize>>>);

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
            self.0.lock().unwrap().insert(doc_id, chunks.len());
            Ok(())
        }
        async fn remove_document(&self, doc_id: DocumentId) -> Result<(), StoreError> {
            self.0.lock().unwrap().remove(&doc_id);
            Ok(())
        }
        async fn point_count(&self) -> Result<u64, StoreError> {
            Ok(self.0.lock().unwrap().values().sum::<usize>() as u64)
        }
    }

    struct CountingEmbedder {
        inner: HashEmbedder,
        calls: Arc<AtomicUsize>,
    }

    impl Embedder for CountingEmbedder {
        fn model_id(&self) -> &str {
            self.inner.model_id()
        }
        fn dimensions(&self) -> usize {
            self.inner.dimensions()
        }
        fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, EmbedError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.inner.embed(texts)
        }
    }

    struct Fixture {
        corpus: tempfile::TempDir,
        data: tempfile::TempDir,
        vector: FakeVector,
        calls: Arc<AtomicUsize>,
    }

    impl Fixture {
        fn new() -> Self {
            Self {
                corpus: tempfile::tempdir().unwrap(),
                data: tempfile::tempdir().unwrap(),
                vector: FakeVector::default(),
                calls: Arc::new(AtomicUsize::new(0)),
            }
        }

        fn write(&self, rel: &str, content: &str) {
            let p = self.corpus.path().join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, content).unwrap();
        }

        async fn run(&self, opts: &IngestOptions) -> IngestReport {
            let mut ingestor = Ingestor {
                vector: self.vector.clone(),
                keyword: TantivyWriter::open(&self.data.path().join("tantivy")).unwrap(),
                embedder: Arc::new(CountingEmbedder {
                    inner: HashEmbedder::new(32),
                    calls: Arc::clone(&self.calls),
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
        f.write("skip.pdf", "ignored");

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
    async fn acl_change_triggers_reindex_even_with_same_content() {
        let f = Fixture::new();
        f.write("a.md", &LONG.repeat(2));
        f.run(&opts()).await;
        let mut o = opts();
        o.default_acl_groups = vec!["staff".into()];
        let r = f.run(&o).await;
        assert_eq!(r.updated, 1);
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
