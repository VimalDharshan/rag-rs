//! Ingestion: load files, split them into overlapping chunks, embed, and write to the vector
//! and keyword indexes, skipping documents whose content has not changed.

pub mod acl;
pub mod cache;
pub mod chunker;
pub mod freshness;
pub mod loader;
pub mod lock;
pub mod manifest;
pub mod pdf;
pub mod pipeline;

pub use chunker::Chunker;
pub use freshness::Freshness;
pub use loader::{LoadedDocument, SourceKind};
pub use lock::IngestLock;
pub use manifest::Manifest;
pub use pipeline::{IngestOptions, IngestReport, Ingestor, load_chunks, scan};

#[derive(Debug, thiserror::Error)]
pub enum IngestError {
    #[error("io error on {path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("{path}: {reason}")]
    Pdf { path: String, reason: pdf::PdfSkip },
    #[error("{bytes} bytes is over the {limit} byte limit")]
    TooLarge { bytes: u64, limit: u64 },
    #[error("another ingest is running against {0}")]
    Locked(String),
    #[error("{path} is not valid UTF-8")]
    NotUtf8 { path: String },
    #[error("invalid chunk configuration: {0}")]
    ChunkConfig(String),
    #[error("manifest error: {0}")]
    Manifest(String),
    #[error(transparent)]
    Embed(#[from] rag_embed::EmbedError),
    #[error(transparent)]
    Store(#[from] rag_retrieval::StoreError),
    #[error("embedding task failed: {0}")]
    Join(String),
}
