//! Revoke-then-ask against the live stores: ingest, change a document's groups with an ACL-only
//! update, ask again, and check that the group that lost access sees nothing and that no
//! embedding was needed. Uses its own scratch index and Qdrant collection.

use anyhow::{Context, Result, bail};
use futures::future::BoxFuture;
use rag_core::Settings;
use rag_core::{Hit, Principal, Query};
use rag_embed::{EmbedError, Embedder, Tokenizer};
use rag_eval::revoke::{RevokeCheck, RevokeRow};
use rag_ingest::{IngestOptions, Ingestor, Manifest};
use rag_retrieval::{
    GraphSearch, Mode, QdrantStore, Retriever, RetrieverConfig, StoreError, TantivySearcher,
    TantivyWriter, VectorWriter,
};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

const SECRET: &str = "finance-notes.md";
const MODES: [Mode; 4] = [Mode::Vector, Mode::Bm25, Mode::Hybrid, Mode::HybridGraph];

/// A stand-in for a knowledge graph that was built before the change and never rebuilt: it holds
/// the secret document's chunks with the groups of that moment, and filters by those. No Neo4j and
/// no model extraction; what is under test is that the retriever does not believe it.
struct StaleGraph {
    groups: Vec<String>,
    hits: Vec<Hit>,
}

impl StaleGraph {
    fn matching(&self, groups: &[String]) -> Vec<Hit> {
        if groups.iter().any(|g| self.groups.contains(g)) {
            self.hits.clone()
        } else {
            Vec::new()
        }
    }
}

impl GraphSearch for StaleGraph {
    fn search<'a>(
        &'a self,
        _query: &'a str,
        groups: &'a [String],
        limit: usize,
    ) -> BoxFuture<'a, Result<Vec<Hit>, StoreError>> {
        let mut hits = self.matching(groups);
        hits.truncate(limit);
        Box::pin(async move { Ok(hits) })
    }
}
const QUESTION: &str = "zebra quartz ledger confidential salary bands";

/// Counts calls to the wrapped model.
struct Counting {
    inner: Arc<dyn Embedder>,
    calls: Arc<AtomicUsize>,
}

impl Embedder for Counting {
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
    fn embed_query(&self, text: &str) -> Result<Vec<f32>, EmbedError> {
        self.inner.embed_query(text)
    }
    fn max_input_tokens(&self) -> Option<usize> {
        self.inner.max_input_tokens()
    }
    fn tokenizer(&self) -> Option<Tokenizer> {
        self.inner.tokenizer()
    }
}

/// No front matter: the groups come from the ingest's default groups, so changing them leaves
/// the file's content, and its hash, untouched.
const SECRET_DOC: &str = "# Salary review\n\nThe zebra quartz ledger lists every confidential \
    salary band for the review cycle. Only the named group may read it.\n";

const PUBLIC_DOC: &str = "---\nacl: [public]\n---\n# Office hours\n\nThe office is open on \
    weekdays. Visitors sign in at the front desk and receive a badge.\n";

fn principal(group: &str) -> Principal {
    Principal {
        id: format!("revoke-check-{group}"),
        groups: vec![group.to_owned()],
    }
}

/// The chunks of the secret document that `group` gets for the question in `mode`.
async fn seen_by(
    retriever: &Retriever<QdrantStore, TantivySearcher>,
    group: &str,
    mode: Mode,
) -> Result<usize> {
    let query = Query {
        text: QUESTION.to_owned(),
        top_k: 10,
        principal: principal(group),
    };
    let hits = Box::pin(retriever.search(&query, mode)).await?;
    Ok(hits.iter().filter(|h| h.source == SECRET).count())
}

fn retriever(
    embedder: &Arc<dyn Embedder>,
    vector: QdrantStore,
    index: &Path,
    graph: Option<Arc<dyn GraphSearch>>,
) -> Result<Retriever<QdrantStore, TantivySearcher>> {
    Ok(Retriever {
        embedder: Arc::clone(embedder),
        vector,
        keyword: Arc::new(TantivySearcher::open(index)?),
        reranker: None,
        graph,
        config: RetrieverConfig::default(),
    })
}

pub async fn check(settings: &Settings, embedder: Arc<dyn Embedder>) -> Result<RevokeCheck> {
    let scratch = std::env::temp_dir().join(format!("rag-rs-revoke-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&scratch);
    let result = Box::pin(run(settings, embedder, &scratch)).await;
    let _ = std::fs::remove_dir_all(&scratch);
    result
}

async fn run(
    settings: &Settings,
    embedder: Arc<dyn Embedder>,
    scratch: &Path,
) -> Result<RevokeCheck> {
    let corpus = scratch.join("corpus");
    std::fs::create_dir_all(&corpus)?;
    let index = scratch.join("tantivy");
    let collection = format!("{}_revoke_check", settings.qdrant_collection);
    let store = || QdrantStore::connect(&settings.qdrant_url, &collection);
    // Left over from a run that was interrupted.
    if let Err(e) = store()?.reset().await {
        tracing::debug!(error = %e, "no scratch collection to drop");
    }

    let calls = Arc::new(AtomicUsize::new(0));
    let counted: Arc<dyn Embedder> = Arc::new(Counting {
        inner: Arc::clone(&embedder),
        calls: Arc::clone(&calls),
    });
    let (corpus_ref, index_ref, counted_ref) = (&corpus, &index, &counted);
    let ingest = |chunker, groups: &'static str| async move {
        let mut ingestor = Ingestor {
            vector: store()?,
            keyword: TantivyWriter::open(index_ref)?,
            embedder: Arc::clone(counted_ref),
            chunker,
            manifest_path: Manifest::path_in(scratch),
        };
        let opts = IngestOptions {
            default_acl_groups: vec![groups.to_owned()],
            ..IngestOptions::default()
        };
        ingestor
            .run(corpus_ref, &opts)
            .await
            .context("ingesting the scratch corpus")
    };
    let chunker = || crate::build_chunker(settings, &embedder);

    std::fs::write(corpus.join(SECRET), SECRET_DOC)?;
    std::fs::write(corpus.join("office-hours.md"), PUBLIC_DOC)?;
    let first = Box::pin(ingest(chunker()?, "hr")).await;
    let outcome = async {
        let first = first?;
        if first.added != 2 {
            bail!("expected two documents to be added, got {}", first.added);
        }
        // The graph is "built" now, from what the keyword index holds for the group with access.
        let built = retriever(&embedder, store()?, &index, None)?;
        let query = Query {
            text: QUESTION.to_owned(),
            top_k: 10,
            principal: principal("hr"),
        };
        let mut hits = Box::pin(built.search(&query, Mode::Bm25)).await?;
        hits.retain(|h| h.source == SECRET);
        let graph = Arc::new(StaleGraph {
            groups: vec!["hr".to_owned()],
            hits,
        });
        let shared: Arc<dyn GraphSearch> = graph.clone();

        let before = retriever(&embedder, store()?, &index, Some(Arc::clone(&shared)))?;
        let mut rows = Vec::new();
        for mode in MODES {
            rows.push(RevokeRow {
                mode: mode.name().to_owned(),
                granted_before: seen_by(&before, "hr", mode).await? > 0,
                outsider_blocked_before: seen_by(&before, "public", mode).await? == 0,
                leaked_after: 0,
                new_group_sees_after: false,
            });
        }

        // The change: ingest again with other default groups. The graph is not rebuilt.
        let calls_before = calls.load(Ordering::SeqCst);
        let second = Box::pin(ingest(chunker()?, "finance")).await?;
        let embed_calls = calls.load(Ordering::SeqCst) - calls_before;

        let after = retriever(&embedder, store()?, &index, Some(shared))?;
        for (row, mode) in rows.iter_mut().zip(MODES) {
            row.leaked_after = seen_by(&after, "hr", mode).await?;
            row.new_group_sees_after = seen_by(&after, "finance", mode).await? > 0;
        }
        Ok(RevokeCheck {
            rows,
            acl_only_updates: second.acl_updated,
            reindexed: second.updated + second.added,
            embeddings_computed: second.embeddings_computed,
            embed_calls,
            stale_graph_chunks: graph.matching(&["hr".to_owned()]).len(),
        })
    }
    .await;
    // The scratch collection is not needed any more, whatever happened.
    if let Err(e) = store()?.reset().await {
        tracing::debug!(error = %e, "could not drop the scratch collection");
    }
    outcome
}
