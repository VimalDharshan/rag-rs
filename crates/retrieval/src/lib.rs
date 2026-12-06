//! Index stores: the Qdrant vector store and the tantivy keyword index.
//!
//! This crate owns both index schemas so that the code that writes them (ingest) and the code
//! that searches them (added in the retrieval phase) cannot drift apart.

pub mod fusion;
pub mod keyword;
pub mod retriever;
pub mod search;
pub mod vector;

pub use keyword::{KeywordWriter, TantivyWriter};
pub use retriever::{Mode, Retriever, RetrieverConfig};
pub use search::{GraphSearch, KeywordSearch, TantivySearcher, VectorSearch};
pub use vector::{QdrantStore, VectorWriter};

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("qdrant: {0}")]
    Qdrant(String),
    #[error("tantivy: {0}")]
    Tantivy(String),
    #[error(
        "collection `{collection}` has vector size {found}, but the embedder produces {expected}; use a new collection or re-ingest with --reset"
    )]
    DimensionMismatch {
        collection: String,
        found: u64,
        expected: u64,
    },
    #[error("graph: {0}")]
    Graph(String),
    #[error("invalid payload: {0}")]
    Payload(String),
    #[error("index data is malformed: {0}")]
    Malformed(String),
}
