//! API keys mapped to a user id and groups.
//!
//! Only a blake3 hash of each key is stored, so a leaked key file does not leak usable keys.
//! The keys are random 256-bit strings, which is why a fast hash is enough here; passwords
//! chosen by people would need a slow one.

use blake3::Hash;
use rag_core::Principal;
use serde::{Deserialize, Serialize};
use std::path::Path;

const KEY_PREFIX: &str = "rrk_";

#[derive(Debug, thiserror::Error)]
pub enum AuthError {
    #[error("reading or writing the key file: {0}")]
    Io(#[from] std::io::Error),
    #[error("key file is not valid JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("a key with id `{0}` already exists")]
    Duplicate(String),
    #[error("{0}")]
    Invalid(String),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct Record {
    id: String,
    /// Hex blake3 digest of the key.
    hash: String,
    groups: Vec<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct FileFormat {
    keys: Vec<Record>,
}

/// The set of valid keys. Lookup compares digests in constant time.
#[derive(Debug, Default)]
pub struct KeyStore {
    keys: Vec<(Hash, Principal)>,
}

fn digest(key: &str) -> Hash {
    blake3::hash(key.as_bytes())
}

impl KeyStore {
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    pub fn len(&self) -> usize {
        self.keys.len()
    }

    /// Loads the key file. A missing file is an empty store.
    pub fn load(path: &Path) -> Result<Self, AuthError> {
        let file = read(path)?;
        let mut keys = Vec::new();
        for r in file.keys {
            let hash = Hash::from_hex(&r.hash)
                .map_err(|_| AuthError::Invalid(format!("key `{}` has a malformed hash", r.id)))?;
            keys.push((
                hash,
                Principal {
                    id: r.id,
                    groups: r.groups,
                },
            ));
        }
        Ok(Self { keys })
    }

    /// The caller a key belongs to, if the key is valid. Every stored digest is compared so
    /// the time taken does not depend on which key matched.
    pub fn authenticate(&self, key: &str) -> Option<Principal> {
        let probe = digest(key);
        let mut found = None;
        for (hash, principal) in &self.keys {
            if *hash == probe {
                found = Some(principal.clone());
            }
        }
        found
    }
}

fn read(path: &Path) -> Result<FileFormat, AuthError> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(FileFormat::default()),
        Err(e) => Err(e.into()),
    }
}

/// Creates a key for `id` with `groups`, stores its hash, and returns the key. The key is
/// shown once; it cannot be recovered from the file.
pub fn add_key(path: &Path, id: &str, groups: &[String]) -> Result<String, AuthError> {
    if id.trim().is_empty() || groups.iter().any(|g| g.trim().is_empty()) || groups.is_empty() {
        return Err(AuthError::Invalid(
            "an id and at least one non-empty group are required".into(),
        ));
    }
    let mut file = read(path)?;
    if file.keys.iter().any(|r| r.id == id) {
        return Err(AuthError::Duplicate(id.to_owned()));
    }
    // Two v4 UUIDs are 244 random bits from the operating system's generator.
    let key = format!(
        "{KEY_PREFIX}{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    file.keys.push(Record {
        id: id.to_owned(),
        hash: digest(&key).to_hex().to_string(),
        groups: groups.to_vec(),
    });
    write(path, &file)?;
    Ok(key)
}

/// Removes the key with this id. Returns whether one existed.
pub fn remove_key(path: &Path, id: &str) -> Result<bool, AuthError> {
    let mut file = read(path)?;
    let before = file.keys.len();
    file.keys.retain(|r| r.id != id);
    let removed = file.keys.len() != before;
    if removed {
        write(path, &file)?;
    }
    Ok(removed)
}

/// Ids and groups of the stored keys (never the keys themselves).
pub fn list_keys(path: &Path) -> Result<Vec<(String, Vec<String>)>, AuthError> {
    Ok(read(path)?
        .keys
        .into_iter()
        .map(|r| (r.id, r.groups))
        .collect())
}

fn write(path: &Path, file: &FileFormat) -> Result<(), AuthError> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(file)?)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("rag-rs-auth-{}-{name}", uuid::Uuid::new_v4()));
        dir.join("keys.json")
    }

    #[test]
    fn add_authenticate_remove() {
        let path = temp_path("a");
        assert!(KeyStore::load(&path).unwrap().is_empty());
        let key = add_key(&path, "alice", &["public".into(), "eng".into()]).unwrap();
        assert!(key.starts_with("rrk_") && key.len() > 60);

        let store = KeyStore::load(&path).unwrap();
        let who = store.authenticate(&key).unwrap();
        assert_eq!(who.id, "alice");
        assert_eq!(who.groups, vec!["public", "eng"]);
        assert!(store.authenticate("rrk_wrong").is_none());
        assert!(store.authenticate("").is_none());

        // The file never contains the key itself.
        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(!raw.contains(&key));

        assert!(matches!(
            add_key(&path, "alice", &["x".into()]),
            Err(AuthError::Duplicate(_))
        ));
        assert!(remove_key(&path, "alice").unwrap());
        assert!(!remove_key(&path, "alice").unwrap());
        assert!(KeyStore::load(&path).unwrap().authenticate(&key).is_none());
    }

    #[test]
    fn rejects_empty_ids_and_groups() {
        let path = temp_path("b");
        assert!(add_key(&path, " ", &["g".into()]).is_err());
        assert!(add_key(&path, "u", &[]).is_err());
        assert!(add_key(&path, "u", &["".into()]).is_err());
    }

    #[test]
    fn keys_are_unique() {
        let path = temp_path("c");
        let a = add_key(&path, "a", &["g".into()]).unwrap();
        let b = add_key(&path, "b", &["g".into()]).unwrap();
        assert_ne!(a, b);
    }
}
