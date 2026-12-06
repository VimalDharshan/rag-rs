//! Optional knowledge-graph retrieval (Neo4j).
//!
//! A model extracts entities and relations from chunks into typed structs, validation throws
//! away anything the chunk's text does not support, and the survivors are stored with links back
//! to the chunks. At query time, entities named in the question seed a short traversal and the
//! chunks linked to what it reaches become one more ranked list for fusion.
//!
//! Permissions apply to the graph too: chunks and relations carry the groups of the chunk they
//! came from, and the traversal only follows relations the caller may read.

pub mod extract;
pub mod model;
pub mod store;

pub use extract::{ExtractStats, Extractor};
pub use model::{ChunkGraph, Entity, EntityKind, Rejections, Relation, RelationKind};
pub use store::{Neo4jStore, candidate_keys};
