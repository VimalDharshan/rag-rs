use crate::StoreError;
use crate::fusion::reciprocal_rank_fusion;
use crate::search::{GraphSearch, KeywordSearch, VectorSearch};
use rag_core::telemetry::timed;
use rag_core::{Hit, Query};
use rag_embed::{EmbedError, Embedder, Reranker};
use std::collections::HashMap;
use std::sync::Arc;
use tracing::{debug, instrument};

/// Which retrieval stages run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Mode {
    /// Dense vectors only.
    Vector,
    /// BM25 keyword search only.
    Bm25,
    /// Vector and BM25 lists merged with reciprocal rank fusion.
    Hybrid,
    /// Hybrid, then a cross-encoder reorders the best candidates.
    HybridRerank,
    /// Hybrid, reranked only when vector and BM25 search disagree on the top document, which is
    /// taken as a sign that the fused order is uncertain.
    HybridAuto,
    /// Vector, BM25 and knowledge-graph lists merged with reciprocal rank fusion.
    HybridGraph,
}

impl Mode {
    pub const ALL: [Mode; 6] = [
        Mode::Vector,
        Mode::Bm25,
        Mode::Hybrid,
        Mode::HybridRerank,
        Mode::HybridAuto,
        Mode::HybridGraph,
    ];

    /// Whether this mode may call the reranker.
    pub fn needs_reranker(self) -> bool {
        matches!(self, Mode::HybridRerank | Mode::HybridAuto)
    }

    pub fn name(self) -> &'static str {
        match self {
            Mode::Vector => "vector",
            Mode::Bm25 => "bm25",
            Mode::Hybrid => "hybrid",
            Mode::HybridRerank => "hybrid+rerank",
            Mode::HybridAuto => "hybrid+auto",
            Mode::HybridGraph => "hybrid+graph",
        }
    }
}

impl std::str::FromStr for Mode {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        Mode::ALL
            .into_iter()
            .find(|m| m.name() == s)
            .ok_or_else(|| {
                format!("unknown mode `{s}`; expected vector, bm25, hybrid, hybrid+rerank, hybrid+auto or hybrid+graph")
            })
    }
}

#[derive(Debug, Clone, Copy)]
pub struct RetrieverConfig {
    /// How many candidates each first-stage retriever returns.
    pub candidates: usize,
    /// How many fused candidates the reranker scores.
    pub rerank_top: usize,
    /// RRF constant.
    pub rrf_k: f32,
}

impl Default for RetrieverConfig {
    fn default() -> Self {
        Self {
            candidates: 50,
            rerank_top: 20,
            rrf_k: 60.0,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum RetrievalError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Embed(#[from] EmbedError),
    #[error("mode hybrid+graph needs a graph, but none is configured")]
    NoGraph,
    #[error("this mode needs a reranker, but none is configured")]
    NoReranker,
    #[error("blocking task failed: {0}")]
    Join(String),
}

pub struct Retriever<V, K> {
    pub embedder: Arc<dyn Embedder>,
    pub vector: V,
    pub keyword: Arc<K>,
    pub reranker: Option<Arc<dyn Reranker>>,
    pub graph: Option<Arc<dyn GraphSearch>>,
    pub config: RetrieverConfig,
}

impl<V: VectorSearch, K: KeywordSearch + 'static> Retriever<V, K> {
    /// Returns up to `query.top_k` hits visible to `query.principal`. The principal's groups are
    /// applied inside each index query, so a chunk the caller may not read is never fetched,
    /// never reranked and never returned.
    #[instrument(skip_all, fields(mode = mode.name(), top_k = query.top_k))]
    pub async fn search(&self, query: &Query, mode: Mode) -> Result<Vec<Hit>, RetrievalError> {
        let groups = &query.principal.groups;
        let n = self.config.candidates.max(query.top_k);

        // Checked up front so the automatic mode does not fail on some queries only.
        if mode.needs_reranker() && self.reranker.is_none() {
            return Err(RetrievalError::NoReranker);
        }

        let dense = if mode != Mode::Bm25 {
            let embedder = Arc::clone(&self.embedder);
            let text = query.text.clone();
            let vector = timed("embed", async {
                tokio::task::spawn_blocking(move || embedder.embed_query(&text))
                    .await
                    .map_err(|e| RetrievalError::Join(e.to_string()))
            })
            .await??;
            timed("vector_search", self.vector.search(vector, groups, n)).await?
        } else {
            Vec::new()
        };
        let sparse = if mode != Mode::Vector {
            let keyword = Arc::clone(&self.keyword);
            let (text, groups) = (query.text.clone(), groups.clone());
            timed("keyword_search", async {
                tokio::task::spawn_blocking(move || keyword.search(&text, &groups, n))
                    .await
                    .map_err(|e| RetrievalError::Join(e.to_string()))
            })
            .await??
        } else {
            Vec::new()
        };
        let graph = if mode == Mode::HybridGraph {
            let g = self.graph.as_ref().ok_or(RetrievalError::NoGraph)?;
            let found = timed("graph_search", g.search(&query.text, groups, n)).await?;
            self.current(found, groups).await?
        } else {
            Vec::new()
        };
        debug!(
            dense = dense.len(),
            sparse = sparse.len(),
            "first stage done"
        );

        let rerank = match mode {
            Mode::HybridRerank => true,
            Mode::HybridAuto => dense.first().map(|h| h.doc_id) != sparse.first().map(|h| h.doc_id),
            _ => false,
        };

        let mut hits = match mode {
            Mode::Vector => dense,
            Mode::Bm25 => sparse,
            Mode::HybridGraph => reciprocal_rank_fusion(&[dense, sparse, graph], self.config.rrf_k),
            Mode::Hybrid | Mode::HybridRerank | Mode::HybridAuto => {
                timed("fuse", async {
                    reciprocal_rank_fusion(&[dense, sparse], self.config.rrf_k)
                })
                .await
            }
        };

        debug!(mode = mode.name(), rerank, "route");
        if rerank {
            hits = timed("rerank", self.rerank(&query.text, hits)).await?;
        }
        hits.truncate(query.top_k);
        Ok(hits)
    }

    /// Replaces graph results with what the index holds now, dropping those that no longer
    /// exist or that the groups may no longer read. The graph is built separately from
    /// ingestion, so its own copy of a chunk's text and groups can be out of date.
    async fn current(
        &self,
        found: Vec<Hit>,
        groups: &[String],
    ) -> Result<Vec<Hit>, RetrievalError> {
        let keyword = Arc::clone(&self.keyword);
        let ids: Vec<_> = found.iter().map(|h| h.chunk_id).collect();
        let groups = groups.to_vec();
        let indexed = tokio::task::spawn_blocking(move || keyword.fetch(&ids, &groups))
            .await
            .map_err(|e| RetrievalError::Join(e.to_string()))??;
        let mut by_id: HashMap<_, _> = indexed.into_iter().map(|h| (h.chunk_id, h)).collect();
        Ok(found
            .into_iter()
            .filter_map(|old| {
                by_id.remove(&old.chunk_id).map(|new| Hit {
                    score: old.score,
                    ..new
                })
            })
            .collect())
    }

    async fn rerank(&self, query: &str, mut fused: Vec<Hit>) -> Result<Vec<Hit>, RetrievalError> {
        let reranker = self.reranker.clone().ok_or(RetrievalError::NoReranker)?;
        let rest = fused.split_off(self.config.rerank_top.min(fused.len()));
        let docs: Vec<String> = fused.iter().map(|h| h.text.clone()).collect();
        let query = query.to_owned();
        let scores = tokio::task::spawn_blocking(move || reranker.rerank(&query, &docs))
            .await
            .map_err(|e| RetrievalError::Join(e.to_string()))??;
        for (hit, score) in fused.iter_mut().zip(scores) {
            hit.score = score;
        }
        fused.sort_by(|a, b| b.score.total_cmp(&a.score));
        // Candidates beyond the rerank window keep their fused order behind the reranked ones.
        fused.extend(rest);
        Ok(fused)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rag_core::{ChunkId, DocumentId, Principal};
    use rag_embed::HashEmbedder;
    use std::sync::Mutex;

    fn hit(source: &str, text: &str) -> Hit {
        let doc = DocumentId::from_source(source);
        Hit {
            chunk_id: ChunkId::new(doc, 0),
            doc_id: doc,
            source: source.into(),
            title: None,
            section: None,
            page: None,
            page_end: None,
            version: None,
            modified: None,
            text: text.into(),
            score: 0.0,
        }
    }

    type Calls = Arc<Mutex<Vec<Vec<String>>>>;

    /// Records the groups it was called with and returns a fixed list.
    struct FakeVector(Vec<Hit>, Calls);
    impl VectorSearch for FakeVector {
        async fn search(
            &self,
            _: Vec<f32>,
            groups: &[String],
            _: usize,
        ) -> Result<Vec<Hit>, StoreError> {
            self.1.lock().unwrap().push(groups.to_vec());
            Ok(self.0.clone())
        }
    }

    /// The second list is what `fetch` considers currently indexed and readable.
    struct FakeKeyword(Vec<Hit>, Calls, Arc<Mutex<Vec<Hit>>>);
    impl KeywordSearch for FakeKeyword {
        fn search(&self, _: &str, groups: &[String], _: usize) -> Result<Vec<Hit>, StoreError> {
            self.1.lock().unwrap().push(groups.to_vec());
            Ok(self.0.clone())
        }
        fn fetch(&self, ids: &[ChunkId], _: &[String]) -> Result<Vec<Hit>, StoreError> {
            let indexed = self.2.lock().unwrap();
            Ok(indexed
                .iter()
                .filter(|h| ids.contains(&h.chunk_id))
                .cloned()
                .collect())
        }
    }

    /// Scores a document by whether it contains the word "winner".
    struct KeywordReranker;
    impl Reranker for KeywordReranker {
        fn model_id(&self) -> &str {
            "fake"
        }
        fn rerank(&self, _: &str, docs: &[String]) -> Result<Vec<f32>, EmbedError> {
            Ok(docs
                .iter()
                .map(|d| if d.contains("winner") { 1.0 } else { 0.0 })
                .collect())
        }
    }

    fn query(top_k: usize, groups: &[&str]) -> Query {
        Query {
            text: "q".into(),
            top_k,
            principal: Principal {
                id: "u".into(),
                groups: groups.iter().map(|s| s.to_string()).collect(),
            },
        }
    }

    fn retriever(
        dense: Vec<Hit>,
        sparse: Vec<Hit>,
        reranker: bool,
    ) -> (Retriever<FakeVector, FakeKeyword>, Calls) {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let r = Retriever {
            embedder: Arc::new(HashEmbedder::new(8)),
            vector: FakeVector(dense, calls.clone()),
            keyword: Arc::new(FakeKeyword(sparse, calls.clone(), Arc::default())),
            reranker: reranker.then(|| Arc::new(KeywordReranker) as Arc<dyn Reranker>),
            graph: None,
            config: RetrieverConfig::default(),
        };
        (r, calls)
    }

    #[tokio::test]
    async fn modes_run_only_their_stages_and_pass_groups_down() {
        let d = vec![hit("a", "a")];
        let s = vec![hit("b", "b")];
        let (r, calls) = retriever(d, s, false);

        let v = r
            .search(&query(5, &["g1", "g2"]), Mode::Vector)
            .await
            .unwrap();
        assert_eq!(v[0].source, "a");
        assert_eq!(calls.lock().unwrap().len(), 1);

        calls.lock().unwrap().clear();
        let b = r
            .search(&query(5, &["g1", "g2"]), Mode::Bm25)
            .await
            .unwrap();
        assert_eq!(b[0].source, "b");

        calls.lock().unwrap().clear();
        let h = r
            .search(&query(5, &["g1", "g2"]), Mode::Hybrid)
            .await
            .unwrap();
        assert_eq!(h.len(), 2);
        let calls = calls.lock().unwrap();
        assert_eq!(calls.len(), 2);
        assert!(
            calls
                .iter()
                .all(|g| g == &["g1".to_string(), "g2".to_string()])
        );
    }

    #[tokio::test]
    async fn rerank_reorders_and_top_k_truncates() {
        let d = vec![hit("a", "plain"), hit("b", "the winner")];
        let (r, _) = retriever(d, vec![], true);
        let out = r
            .search(&query(1, &["g"]), Mode::HybridRerank)
            .await
            .unwrap();
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].source, "b");
    }

    #[tokio::test]
    async fn auto_reranks_only_when_the_two_searches_disagree_on_the_top_document() {
        let plain = || hit("a", "plain");
        let winner = || hit("b", "the winner");
        // Same top document: the fused order stands.
        let (r, _) = retriever(vec![plain(), winner()], vec![plain()], true);
        let out = r.search(&query(1, &["g"]), Mode::HybridAuto).await.unwrap();
        assert_eq!(out[0].source, "a");
        // Different top documents: the reranker decides.
        let (r, _) = retriever(vec![plain()], vec![winner()], true);
        let out = r.search(&query(1, &["g"]), Mode::HybridAuto).await.unwrap();
        assert_eq!(out[0].source, "b");
    }

    struct FakeGraph(Vec<Hit>, Calls);
    impl GraphSearch for FakeGraph {
        fn search<'a>(
            &'a self,
            _: &'a str,
            groups: &'a [String],
            _: usize,
        ) -> futures::future::BoxFuture<'a, Result<Vec<Hit>, crate::StoreError>> {
            self.1.lock().unwrap().push(groups.to_vec());
            let hits = self.0.clone();
            Box::pin(async move { Ok(hits) })
        }
    }

    #[tokio::test]
    async fn graph_mode_fuses_a_third_list_and_passes_groups() {
        let shared = hit("shared", "x");
        let (mut r, calls) = retriever(vec![hit("a", "a")], vec![hit("b", "b")], false);
        *r.keyword.2.lock().unwrap() = vec![shared.clone(), hit("a", "a")];
        r.graph = Some(Arc::new(FakeGraph(
            vec![shared.clone(), hit("a", "a")],
            calls.clone(),
        )));
        let out = r
            .search(&query(5, &["g1"]), Mode::HybridGraph)
            .await
            .unwrap();
        let sources: Vec<_> = out.iter().map(|h| h.source.as_str()).collect();
        // `a` is in two lists, so it outranks the graph-only and keyword-only hits.
        assert_eq!(sources[0], "a");
        assert!(sources.contains(&"shared") && sources.contains(&"b"));
        assert!(
            calls
                .lock()
                .unwrap()
                .iter()
                .all(|g| g == &["g1".to_string()])
        );

        let (r2, _) = retriever(vec![], vec![], false);
        assert!(matches!(
            r2.search(&query(1, &["g"]), Mode::HybridGraph).await,
            Err(RetrievalError::NoGraph)
        ));
    }

    #[tokio::test]
    async fn stale_graph_results_are_dropped_or_replaced_by_the_indexed_text() {
        let (mut r, calls) = retriever(vec![], vec![], false);
        // The graph still has a chunk the caller lost access to, and old text of another.
        r.graph = Some(Arc::new(FakeGraph(
            vec![hit("revoked", "secret"), hit("edited", "old text")],
            calls,
        )));
        *r.keyword.2.lock().unwrap() = vec![hit("edited", "new text")];
        let out = r
            .search(&query(5, &["g"]), Mode::HybridGraph)
            .await
            .unwrap();
        let got: Vec<_> = out
            .iter()
            .map(|h| (h.source.as_str(), h.text.as_str()))
            .collect();
        assert_eq!(got, vec![("edited", "new text")]);
    }

    #[tokio::test]
    async fn rerank_mode_without_reranker_is_an_error() {
        let (r, _) = retriever(vec![hit("a", "x")], vec![], false);
        let err = r
            .search(&query(1, &["g"]), Mode::HybridRerank)
            .await
            .unwrap_err();
        assert!(matches!(err, RetrievalError::NoReranker));
    }

    #[test]
    fn mode_names_round_trip() {
        for m in Mode::ALL {
            assert_eq!(m.name().parse::<Mode>().unwrap(), m);
        }
        assert!("nope".parse::<Mode>().is_err());
    }
}
