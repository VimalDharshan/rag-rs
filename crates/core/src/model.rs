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
    /// 1-based first page for paginated formats; `None` for Markdown and text.
    pub page: Option<u32>,
    /// Last page the chunk touches; equal to `page` when it fits on one.
    #[serde(default)]
    pub page_end: Option<u32>,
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
    #[serde(default)]
    pub page_end: Option<u32>,
    /// `content_hash` of the document version this text was indexed from.
    #[serde(default)]
    pub version: Option<String>,
    /// When that version of the file was last modified (RFC 3339, UTC), if known.
    #[serde(default)]
    pub modified: Option<String>,
    pub text: String,
    pub score: f32,
}

impl Hit {
    /// "12" or "12-13" for paginated sources.
    pub fn page_label(&self) -> Option<String> {
        let first = self.page?;
        Some(match self.page_end {
            Some(last) if last > first => format!("{first}-{last}"),
            _ => first.to_string(),
        })
    }

    pub fn citation(&self) -> Citation {
        Citation {
            chunk_id: self.chunk_id,
            doc_id: self.doc_id,
            source: self.source.clone(),
            section: self.section.clone(),
            page: self.page,
            page_end: self.page_end,
            version: self.version.clone(),
            modified: self.modified.clone(),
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
    #[serde(default)]
    pub page_end: Option<u32>,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub modified: Option<String>,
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
            page_end: None,
            version: None,
            modified: None,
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
