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
use std::time::{Duration, SystemTime, UNIX_EPOCH};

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
    /// Unix seconds from which the key is refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    expires: Option<u64>,
    /// The key this one replaced, still accepted for a while after a rotation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    previous: Option<Previous>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct Previous {
    hash: String,
    expires: u64,
}

/// What `list_keys` reports about a key; never the key or its hash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyInfo {
    pub id: String,
    pub groups: Vec<String>,
    /// Unix seconds.
    pub expires: Option<u64>,
    /// Until when the key replaced by the last rotation still works (unix seconds).
    pub previous_until: Option<u64>,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(u64::MAX, |d| d.as_secs())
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
    keys: Vec<Entry>,
}

#[derive(Debug)]
struct Entry {
    hash: Hash,
    principal: Principal,
    expires: Option<u64>,
}

fn digest(key: &str) -> Hash {
    blake3::hash(key.as_bytes())
}

fn parse(bytes: Option<&[u8]>) -> Result<Vec<Entry>, AuthError> {
    let Some(bytes) = bytes else {
        return Ok(Vec::new());
    };
    let file: FileFormat = serde_json::from_slice(bytes)?;
    let mut entries = Vec::new();
    for r in file.keys {
        let hash = |hex: &str| {
            Hash::from_hex(hex)
                .map_err(|_| AuthError::Invalid(format!("key `{}` has a malformed hash", r.id)))
        };
        let principal = Principal {
            id: r.id.clone(),
            groups: r.groups.clone(),
        };
        if let Some(previous) = &r.previous {
            entries.push(Entry {
                hash: hash(&previous.hash)?,
                principal: principal.clone(),
                // The old key never outlives the record it belongs to.
                expires: Some(previous.expires.min(r.expires.unwrap_or(u64::MAX))),
            });
        }
        entries.push(Entry {
            hash: hash(&r.hash)?,
            principal,
            expires: r.expires,
        });
    }
    Ok(entries)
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
        let now = now();
        for entry in &current.keys {
            if entry.hash == probe && entry.expires.is_none_or(|at| now < at) {
                found = Some(entry.principal.clone());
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

fn new_key() -> String {
    // Two v4 UUIDs are 244 random bits from the operating system's generator.
    format!(
        "{KEY_PREFIX}{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}

fn after(duration: Duration) -> u64 {
    now().saturating_add(duration.as_secs())
}

/// Creates a key for `id` with `groups`, stores its hash, and returns the key. The key is
/// shown once; it cannot be recovered from the file. `ttl` of `None` means it never expires.
pub fn add_key(
    path: &Path,
    id: &str,
    groups: &[String],
    ttl: Option<Duration>,
) -> Result<String, AuthError> {
    if id.trim().is_empty() || groups.iter().any(|g| g.trim().is_empty()) || groups.is_empty() {
        return Err(AuthError::Invalid(
            "an id and at least one non-empty group are required".into(),
        ));
    }
    let mut file = read(path)?;
    if file.keys.iter().any(|r| r.id == id) {
        return Err(AuthError::Duplicate(id.to_owned()));
    }
    let key = new_key();
    file.keys.push(Record {
        id: id.to_owned(),
        hash: digest(&key).to_hex().to_string(),
        groups: groups.to_vec(),
        expires: ttl.map(after),
        previous: None,
    });
    write(path, &file)?;
    Ok(key)
}

/// Gives `id` a new key and keeps the old one working for `grace` (zero: it stops at once).
/// Returns `None` if there is no such id. A key that has an expiry needs a new `ttl`, so that
/// rotating never silently turns it into one that lasts for ever.
pub fn rotate_key(
    path: &Path,
    id: &str,
    grace: Duration,
    ttl: Option<Duration>,
) -> Result<Option<String>, AuthError> {
    let mut file = read(path)?;
    let Some(record) = file.keys.iter_mut().find(|r| r.id == id) else {
        return Ok(None);
    };
    if record.expires.is_some() && ttl.is_none() {
        return Err(AuthError::Invalid(format!(
            "key `{id}` has an expiry; give the new key one too"
        )));
    }
    let key = new_key();
    record.previous = (!grace.is_zero()).then(|| Previous {
        hash: record.hash.clone(),
        expires: after(grace).min(record.expires.unwrap_or(u64::MAX)),
    });
    record.hash = digest(&key).to_hex().to_string();
    record.expires = ttl.map(after);
    write(path, &file)?;
    Ok(Some(key))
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

/// The stored keys, without the keys themselves.
pub fn list_keys(path: &Path) -> Result<Vec<KeyInfo>, AuthError> {
    Ok(read(path)?
        .keys
        .into_iter()
        .map(|r| KeyInfo {
            id: r.id,
            groups: r.groups,
            expires: r.expires,
            previous_until: r.previous.map(|p| p.expires).filter(|at| now() < *at),
        })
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
        let key = add_key(&path, "alice", &["public".into(), "eng".into()], None).unwrap();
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
            add_key(&path, "alice", &["x".into()], None),
            Err(AuthError::Duplicate(_))
        ));
        assert!(remove_key(&path, "alice").unwrap());
        assert!(!remove_key(&path, "alice").unwrap());
        assert!(KeyStore::load(&path).unwrap().authenticate(&key).is_none());
    }

    #[test]
    fn a_loaded_store_follows_the_file() {
        let path = temp_path("live");
        let key = add_key(&path, "alice", &["public".into(), "eng".into()], None).unwrap();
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
    fn expired_keys_are_refused() {
        let path = temp_path("exp");
        let hour = Duration::from_secs(3600);
        let live = add_key(&path, "a", &["g".into()], Some(hour)).unwrap();
        let dead = add_key(&path, "b", &["g".into()], Some(Duration::ZERO)).unwrap();
        let store = KeyStore::load(&path).unwrap();
        assert!(store.authenticate(&live).is_some());
        assert!(store.authenticate(&dead).is_none());
    }

    #[test]
    fn rotation_keeps_the_old_key_for_the_grace_period_only() {
        let path = temp_path("rot");
        let hour = Duration::from_secs(3600);
        let first = add_key(&path, "a", &["g".into()], None).unwrap();
        let store = KeyStore::load(&path).unwrap();

        let second = rotate_key(&path, "a", hour, None).unwrap().unwrap();
        assert!(store.authenticate(&first).is_some());
        assert!(store.authenticate(&second).is_some());
        assert!(list_keys(&path).unwrap()[0].previous_until.is_some());

        // Only one old key is kept, and no grace ends it at once.
        let third = rotate_key(&path, "a", Duration::ZERO, Some(hour))
            .unwrap()
            .unwrap();
        assert!(store.authenticate(&first).is_none());
        assert!(store.authenticate(&second).is_none());
        assert!(store.authenticate(&third).is_some());

        assert!(rotate_key(&path, "a", hour, None).is_err());
        assert!(rotate_key(&path, "nobody", hour, None).unwrap().is_none());

        // Removing the id revokes the old key too.
        let fourth = rotate_key(&path, "a", hour, Some(hour)).unwrap().unwrap();
        assert!(remove_key(&path, "a").unwrap());
        assert!(store.authenticate(&third).is_none());
        assert!(store.authenticate(&fourth).is_none());
    }

    #[test]
    fn rejects_empty_ids_and_groups() {
        let path = temp_path("b");
        assert!(add_key(&path, " ", &["g".into()], None).is_err());
        assert!(add_key(&path, "u", &[], None).is_err());
        assert!(add_key(&path, "u", &["".into()], None).is_err());
    }

    #[test]
    fn keys_are_unique() {
        let path = temp_path("c");
        let a = add_key(&path, "a", &["g".into()], None).unwrap();
        let b = add_key(&path, "b", &["g".into()], None).unwrap();
        assert_ne!(a, b);
    }
}
