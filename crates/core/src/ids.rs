use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::fmt;
use uuid::Uuid;

/// Fixed namespace so ids derived from the same input are stable across runs and machines.
const NAMESPACE: Uuid = Uuid::from_bytes([
    0x72, 0x61, 0x67, 0x2d, 0x66, 0x6f, 0x72, 0x67, 0x65, 0x2d, 0x6e, 0x73, 0x2d, 0x76, 0x31, 0x00,
]);

/// Stable identifier of a source document, derived from its source path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct DocumentId(pub Uuid);

impl DocumentId {
    /// Derives the id from a normalized source identifier (for example a relative path with
    /// forward slashes). The same source always maps to the same id.
    pub fn from_source(source: &str) -> Self {
        Self(Uuid::new_v5(&NAMESPACE, source.as_bytes()))
    }
}

impl DocumentId {
    /// Parses the hyphenated form produced by `Display`.
    pub fn parse(s: &str) -> Option<Self> {
        Uuid::parse_str(s).ok().map(Self)
    }
}

impl fmt::Display for DocumentId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// Stable identifier of a chunk: derived from its document and position, so re-indexing a
/// document overwrites its own points instead of accumulating duplicates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct ChunkId(pub Uuid);

impl ChunkId {
    pub fn new(doc: DocumentId, index: u32) -> Self {
        let mut name = doc.0.as_bytes().to_vec();
        name.extend_from_slice(&index.to_be_bytes());
        Self(Uuid::new_v5(&NAMESPACE, &name))
    }
}

impl ChunkId {
    /// Parses the hyphenated form produced by `Display`.
    pub fn parse(s: &str) -> Option<Self> {
        Uuid::parse_str(s).ok().map(Self)
    }
}

impl fmt::Display for ChunkId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_stable_and_distinct() {
        let a = DocumentId::from_source("docs/a.md");
        assert_eq!(a, DocumentId::from_source("docs/a.md"));
        assert_ne!(a, DocumentId::from_source("docs/b.md"));
        assert_eq!(ChunkId::new(a, 3), ChunkId::new(a, 3));
        assert_ne!(ChunkId::new(a, 3), ChunkId::new(a, 4));
    }
}
