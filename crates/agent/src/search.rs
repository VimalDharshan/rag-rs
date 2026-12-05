use futures::future::BoxFuture;
use rag_core::{Hit, Query};
use rag_retrieval::{KeywordSearch, Mode, Retriever, VectorSearch};

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct SearchError(pub String);

/// What the agent needs from retrieval. The implementation must apply `query.principal`
/// inside the index query; the agent trusts it and never filters afterwards.
pub trait Search: Send + Sync {
    fn search<'a>(&'a self, query: &'a Query) -> BoxFuture<'a, Result<Vec<Hit>, SearchError>>;
}

/// Adapts a [`Retriever`] with a fixed retrieval mode.
pub struct RetrieverSearch<V, K> {
    pub retriever: Retriever<V, K>,
    pub mode: Mode,
}

impl<V, K> Search for RetrieverSearch<V, K>
where
    V: VectorSearch + Send + Sync,
    K: KeywordSearch + Send + Sync + 'static,
{
    fn search<'a>(&'a self, query: &'a Query) -> BoxFuture<'a, Result<Vec<Hit>, SearchError>> {
        Box::pin(async move {
            self.retriever
                .search(query, self.mode)
                .await
                .map_err(|e| SearchError(e.to_string()))
        })
    }
}
