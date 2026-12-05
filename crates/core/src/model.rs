use crate::ids::{ChunkId, DocumentId};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Metadata about an indexed source document (the text itself lives in its chunks).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Document {
    pub id: DocumentId,
    /// Normalized source identifier, for example a path relative to the ingest root.
    pub source: String,
    pub title: Option<String>,
    /// Hex blake3 digest of the raw file bytes; used to skip unchanged documents.
    pub content_hash: String,
    /// Groups allowed to read this document.
    pub acl_groups: Vec<String>,
}

/// Metadata stored with every chunk, in both the vector and the keyword index.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ChunkMeta {
    pub source: String,
    pub title: Option<String>,
    /// 1-based page number for paginated formats; `None` for Markdown and text.
    pub page: Option<u32>,
    /// Heading path such as `Install > Windows`.
    pub section: Option<String>,
    pub acl_groups: Vec<String>,
    pub content_hash: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Chunk {
    pub id: ChunkId,
    pub doc_id: DocumentId,
    /// Position of the chunk within its document.
    pub index: u32,
    pub text: String,
    pub meta: ChunkMeta,
}

/// The identity a query runs as. Retrieval must filter on `groups` inside the index query.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Principal {
    pub id: String,
    pub groups: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Query {
    pub text: String,
    pub top_k: usize,
    pub principal: Principal,
}

/// One retrieved chunk with its score. Scores from different stages (cosine, BM25, RRF,
/// reranker) are not comparable with each other; only the order within one result list matters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Hit {
    pub chunk_id: ChunkId,
    pub doc_id: DocumentId,
    pub source: String,
    pub title: Option<String>,
    pub section: Option<String>,
    pub page: Option<u32>,
    pub text: String,
    pub score: f32,
}

impl Hit {
    pub fn citation(&self) -> Citation {
        Citation {
            chunk_id: self.chunk_id,
            doc_id: self.doc_id,
            source: self.source.clone(),
            section: self.section.clone(),
            page: self.page,
        }
    }
}

/// A reference from an answer back to the chunk that supports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Citation {
    pub chunk_id: ChunkId,
    pub doc_id: DocumentId,
    pub source: String,
    pub section: Option<String>,
    pub page: Option<u32>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn citation_round_trips_through_json() {
        let doc_id = DocumentId::from_source("a.md");
        let c = Citation {
            chunk_id: ChunkId::new(doc_id, 0),
            doc_id,
            source: "a.md".into(),
            section: Some("Intro".into()),
            page: None,
        };
        let json = serde_json::to_string(&c).unwrap();
        assert_eq!(serde_json::from_str::<Citation>(&json).unwrap(), c);
    }

    #[test]
    fn json_schema_is_generated_for_boundary_types() {
        let schema = schemars::schema_for!(Query);
        assert!(serde_json::to_string(&schema).unwrap().contains("top_k"));
    }
}
