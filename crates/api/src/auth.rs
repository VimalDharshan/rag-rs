//! API keys mapped to a user id and groups.
//!
//! Only a blake3 hash of each key is stored, so a leaked key file does not leak usable keys.
//! The keys are random 256-bit strings, which is why a fast hash is enough here; passwords
//! chosen by people would need a slow one.

use blake3::Hash;
use rag_core::Principal;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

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
///
/// A store loaded from a file follows that file: it is read again on every lookup, so a key that
/// is removed or loses a group stops working on the next request, with no restart. A file that
/// has become unreadable or invalid grants nothing until it is fixed.
#[derive(Debug, Default)]
pub struct KeyStore {
    path: PathBuf,
    current: Mutex<Snapshot>,
}

#[derive(Debug, Default)]
struct Snapshot {
    /// Digest of the file contents the keys came from.
    seen: Option<Hash>,
    keys: Vec<(Hash, Principal)>,
}

fn digest(key: &str) -> Hash {
    blake3::hash(key.as_bytes())
}

fn parse(bytes: Option<&[u8]>) -> Result<Vec<(Hash, Principal)>, AuthError> {
    let Some(bytes) = bytes else {
        return Ok(Vec::new());
    };
    let file: FileFormat = serde_json::from_slice(bytes)?;
    file.keys
        .into_iter()
        .map(|r| {
            let hash = Hash::from_hex(&r.hash)
                .map_err(|_| AuthError::Invalid(format!("key `{}` has a malformed hash", r.id)))?;
            Ok((
                hash,
                Principal {
                    id: r.id,
                    groups: r.groups,
                },
            ))
        })
        .collect()
}

/// The file's contents, or `None` if there is no file.
fn contents(path: &Path) -> Result<Option<Vec<u8>>, AuthError> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

impl KeyStore {
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn len(&self) -> usize {
        self.snapshot().keys.len()
    }

    /// Loads the key file. A missing file is an empty store.
    pub fn load(path: &Path) -> Result<Self, AuthError> {
        let bytes = contents(path)?;
        let current = Snapshot {
            seen: bytes.as_deref().map(blake3::hash),
            keys: parse(bytes.as_deref())?,
        };
        Ok(Self {
            path: path.to_owned(),
            current: Mutex::new(current),
        })
    }

    fn snapshot(&self) -> std::sync::MutexGuard<'_, Snapshot> {
        self.current.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Brings the keys up to date with the file.
    fn refresh(&self, current: &mut Snapshot) {
        let bytes = match contents(&self.path) {
            Ok(bytes) => bytes,
            Err(e) => {
                tracing::error!(error = %e, "key file unreadable; no key is accepted");
                *current = Snapshot::default();
                return;
            }
        };
        let seen = bytes.as_deref().map(blake3::hash);
        if seen == current.seen {
            return;
        }
        current.seen = seen;
        match parse(bytes.as_deref()) {
            Ok(keys) => {
                tracing::info!(keys = keys.len(), "key file reloaded");
                current.keys = keys;
            }
            Err(e) => {
                tracing::error!(error = %e, "key file invalid; no key is accepted");
                current.keys.clear();
            }
        }
    }

    /// The caller a key belongs to, if the key is valid. Every stored digest is compared so
    /// the time taken does not depend on which key matched.
    pub fn authenticate(&self, key: &str) -> Option<Principal> {
        let probe = digest(key);
        let mut current = self.snapshot();
        self.refresh(&mut current);
        let mut found = None;
        for (hash, principal) in &current.keys {
            if *hash == probe {
                found = Some(principal.clone());
            }
        }
        found
    }
}

fn read(path: &Path) -> Result<FileFormat, AuthError> {
    match contents(path)? {
        Some(bytes) => Ok(serde_json::from_slice(&bytes)?),
        None => Ok(FileFormat::default()),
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

/// Replaces the groups of an existing key; the key itself stays the same. Returns whether a key
/// with this id existed.
pub fn set_groups(path: &Path, id: &str, groups: &[String]) -> Result<bool, AuthError> {
    if groups.is_empty() || groups.iter().any(|g| g.trim().is_empty()) {
        return Err(AuthError::Invalid(
            "at least one non-empty group is required".into(),
        ));
    }
    let mut file = read(path)?;
    let Some(record) = file.keys.iter_mut().find(|r| r.id == id) else {
        return Ok(false);
    };
    record.groups = groups.to_vec();
    write(path, &file)?;
    Ok(true)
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
    fn a_loaded_store_follows_the_file() {
        let path = temp_path("live");
        let key = add_key(&path, "alice", &["public".into(), "eng".into()]).unwrap();
        let store = KeyStore::load(&path).unwrap();
        let groups = || store.authenticate(&key).map(|p| p.groups);
        assert_eq!(groups().unwrap(), vec!["public", "eng"]);

        assert!(set_groups(&path, "alice", &["public".into()]).unwrap());
        assert_eq!(groups().unwrap(), vec!["public"]);

        // A broken file grants nothing, and fixing it restores access.
        let good = std::fs::read(&path).unwrap();
        std::fs::write(&path, b"{ not json").unwrap();
        assert!(groups().is_none());
        std::fs::write(&path, &good).unwrap();
        assert_eq!(groups().unwrap(), vec!["public"]);

        std::fs::remove_file(&path).unwrap();
        assert!(groups().is_none());
        assert!(!set_groups(&path, "alice", &["x".into()]).unwrap());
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
