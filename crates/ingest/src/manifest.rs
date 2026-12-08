use crate::IngestError;
use rag_core::DocumentId;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const VERSION: u32 = 1;

/// What the indexes contain, per source. This is what makes re-ingest incremental: a document is
/// skipped when its fingerprint matches the recorded one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    version: u32,
    pub docs: BTreeMap<String, Entry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub doc_id: DocumentId,
    /// Hash of the file bytes plus everything else that decides what is chunked and embedded
    /// (chunk settings, embedding model). ACL groups are deliberately not part of it: a change
    /// to the groups alone is applied in place, without chunking or embedding.
    pub fingerprint: String,
    pub content_hash: String,
    /// File modification time (Unix seconds) when this content was first indexed.
    #[serde(default)]
    pub modified: Option<u64>,
    pub chunks: u32,
    /// ACL groups the indexes currently hold for this document.
    #[serde(default)]
    pub acl_groups: Vec<String>,
}

impl Default for Manifest {
    fn default() -> Self {
        Self {
            version: VERSION,
            docs: BTreeMap::new(),
        }
    }
}

impl Manifest {
    pub fn path_in(data_dir: &Path) -> PathBuf {
        data_dir.join("manifest.json")
    }

    /// Loads the manifest, or an empty one if the file does not exist yet.
    pub fn load(path: &Path) -> Result<Self, IngestError> {
        match std::fs::read(path) {
            Ok(bytes) => {
                let m: Self = serde_json::from_slice(&bytes)
                    .map_err(|e| IngestError::Manifest(format!("{}: {e}", path.display())))?;
                if m.version != VERSION {
                    return Err(IngestError::Manifest(format!(
                        "{} has version {}, expected {VERSION}",
                        path.display(),
                        m.version
                    )));
                }
                Ok(m)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(source) => Err(IngestError::Io {
                path: path.display().to_string(),
                source,
            }),
        }
    }

    /// Writes via a temporary file and rename, so a crash never leaves a half-written manifest.
    pub fn save(&self, path: &Path) -> Result<(), IngestError> {
        let io = |source| IngestError::Io {
            path: path.display().to_string(),
            source,
        };
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(io)?;
        }
        let tmp = path.with_extension("json.tmp");
        let json =
            serde_json::to_vec_pretty(self).map_err(|e| IngestError::Manifest(e.to_string()))?;
        std::fs::write(&tmp, json).map_err(io)?;
        std::fs::rename(&tmp, path).map_err(io)
    }

    pub fn total_chunks(&self) -> u64 {
        self.docs.values().map(|e| u64::from(e.chunks)).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_missing_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = Manifest::path_in(dir.path());
        assert_eq!(Manifest::load(&path).unwrap(), Manifest::default());

        let mut m = Manifest::default();
        m.docs.insert(
            "a.md".into(),
            Entry {
                doc_id: DocumentId::from_source("a.md"),
                fingerprint: "f".into(),
                content_hash: "c".into(),
                modified: None,
                chunks: 4,
                acl_groups: vec!["public".into()],
            },
        );
        m.save(&path).unwrap();
        m.save(&path).unwrap(); // overwrite must work on every platform
        let loaded = Manifest::load(&path).unwrap();
        assert_eq!(loaded, m);
        assert_eq!(loaded.total_chunks(), 4);
    }

    #[test]
    fn corrupt_manifest_is_an_error_not_silently_reset() {
        let dir = tempfile::tempdir().unwrap();
        let path = Manifest::path_in(dir.path());
        std::fs::write(&path, "not json").unwrap();
        assert!(matches!(
            Manifest::load(&path),
            Err(IngestError::Manifest(_))
        ));
    }
}
