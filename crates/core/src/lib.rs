//! Domain types, configuration and telemetry shared by every crate.

pub mod config;
pub mod error;
pub mod ids;
pub mod model;
pub mod mutation;
pub mod telemetry;
pub mod time;

pub use config::{ChunkStrategy, ChunkUnit, LogFormat, Secret, Settings};
pub use error::CoreError;
pub use ids::{ChunkId, DocumentId};
pub use model::{Chunk, ChunkMeta, Citation, Document, Hit, Principal, Query};
