//! Vectors already computed, so that re-chunking a changed document embeds only new chunk texts.
//!
//! The key is a hash of the embedding model id and the exact chunk text. The cache is only an
//! optimisation: if the file is missing, damaged or written by another model, it starts empty and
//! everything is embedded again. It holds hashes and vectors, never text or access groups.

use rag_core::DocumentId;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use tracing::warn;

const VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct File {
    version: u32,
    model: String,
    dimensions: usize,
    /// Which keys each indexed document uses, so that unused vectors can be dropped.
    documents: HashMap<DocumentId, Vec<String>>,
    /// Vector bytes (little-endian `f32`) as hex, by key.
    vectors: BTreeMap<String, String>,
    /// Hash of the entries: a flipped bit must not become a wrong vector.
    checksum: String,
}

pub struct EmbeddingCache {
    path: PathBuf,
    model: String,
    dimensions: usize,
    documents: HashMap<DocumentId, Vec<String>>,
    vectors: HashMap<String, Vec<f32>>,
    dirty: bool,
}

impl EmbeddingCache {
    /// The cache file that belongs to the manifest at `manifest_path`.
    pub fn path_beside(manifest_path: &Path) -> PathBuf {
        manifest_path.with_file_name("embeddings.json")
    }

    pub fn load(path: PathBuf, model: &str, dimensions: usize) -> Self {
        let mut cache = Self {
            path,
            model: model.to_owned(),
            dimensions,
            documents: HashMap::new(),
            vectors: HashMap::new(),
            dirty: false,
        };
        let bytes = match std::fs::read(&cache.path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return cache,
            Err(e) => {
                warn!(error = %e, "embedding cache unreadable; embedding everything");
                return cache;
            }
        };
        match cache.decode(&bytes) {
            Some((documents, vectors)) => {
                cache.documents = documents;
                cache.vectors = vectors;
            }
            None => {
                warn!("embedding cache is damaged or from another model; embedding everything");
                cache.dirty = true;
            }
        }
        cache
    }

    #[allow(clippy::type_complexity)]
    fn decode(
        &self,
        bytes: &[u8],
    ) -> Option<(HashMap<DocumentId, Vec<String>>, HashMap<String, Vec<f32>>)> {
        let file: File = serde_json::from_slice(bytes).ok()?;
        if file.version != VERSION
            || file.model != self.model
            || file.dimensions != self.dimensions
            || file.checksum != checksum(&file.vectors)
        {
            return None;
        }
        let vectors = file
            .vectors
            .into_iter()
            .map(|(key, hex)| Some((key, from_hex(&hex, self.dimensions)?)))
            .collect::<Option<HashMap<_, _>>>()?;
        Some((file.documents, vectors))
    }

    pub fn key(&self, text: &str) -> String {
        let mut h = blake3::Hasher::new();
        h.update(self.model.as_bytes());
        h.update(b"\0");
        h.update(text.as_bytes());
        h.finalize().to_hex().to_string()
    }

    pub fn get(&self, key: &str) -> Option<&Vec<f32>> {
        self.vectors.get(key)
    }

    /// Records the chunks a document now consists of.
    pub fn set_document(&mut self, doc_id: DocumentId, entries: Vec<(String, Vec<f32>)>) {
        let keys = entries.iter().map(|(k, _)| k.clone()).collect();
        self.vectors.extend(
            entries
                .into_iter()
                .filter(|(_, v)| v.len() == self.dimensions),
        );
        self.documents.insert(doc_id, keys);
        self.dirty = true;
    }

    /// Drops documents that are no longer indexed and vectors nothing uses, then writes the file
    /// if anything changed. A failure only costs speed next time, so it is not an error.
    pub fn save(&mut self, indexed: &HashSet<DocumentId>) {
        let before = (self.documents.len(), self.vectors.len());
        self.documents.retain(|id, _| indexed.contains(id));
        let used: HashSet<&String> = self.documents.values().flatten().collect();
        self.vectors.retain(|key, _| used.contains(key));
        if !self.dirty && before == (self.documents.len(), self.vectors.len()) {
            return;
        }
        let vectors: BTreeMap<String, String> = self
            .vectors
            .iter()
            .map(|(k, v)| (k.clone(), to_hex(v)))
            .collect();
        let file = File {
            version: VERSION,
            model: self.model.clone(),
            dimensions: self.dimensions,
            documents: self.documents.clone(),
            checksum: checksum(&vectors),
            vectors,
        };
        let tmp = self.path.with_extension("json.tmp");
        let written = serde_json::to_vec(&file)
            .map_err(std::io::Error::other)
            .and_then(|json| std::fs::write(&tmp, json))
            .and_then(|()| std::fs::rename(&tmp, &self.path));
        match written {
            Ok(()) => self.dirty = false,
            Err(e) => warn!(error = %e, "could not save the embedding cache"),
        }
    }
}

fn checksum(vectors: &BTreeMap<String, String>) -> String {
    let mut h = blake3::Hasher::new();
    for (key, value) in vectors {
        h.update(key.as_bytes());
        h.update(value.as_bytes());
    }
    h.finalize().to_hex().to_string()
}

fn to_hex(vector: &[f32]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(vector.len() * 8);
    for byte in vector.iter().flat_map(|f| f.to_le_bytes()) {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn from_hex(hex: &str, dimensions: usize) -> Option<Vec<f32>> {
    if hex.len() != dimensions * 8 || !hex.is_ascii() {
        return None;
    }
    (0..dimensions)
        .map(|i| {
            let bits = u32::from_str_radix(&hex[i * 8..i * 8 + 8], 16).ok()?;
            Some(f32::from_bits(bits.swap_bytes()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_rejects_damage_and_other_models() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("embeddings.json");
        let doc = DocumentId::from_source("a.md");
        let vector = vec![0.1_f32, -2.5, 1e-7];

        let mut cache = EmbeddingCache::load(path.clone(), "m", 3);
        let key = cache.key("text");
        cache.set_document(doc, vec![(key.clone(), vector.clone())]);
        cache.save(&HashSet::from([doc]));

        assert_eq!(
            EmbeddingCache::load(path.clone(), "m", 3).get(&key),
            Some(&vector)
        );
        assert!(
            EmbeddingCache::load(path.clone(), "other", 3)
                .get(&key)
                .is_none()
        );
        assert!(
            EmbeddingCache::load(path.clone(), "m", 4)
                .get(&key)
                .is_none()
        );
        assert_ne!(
            EmbeddingCache::load(path.clone(), "other", 3).key("text"),
            key
        );

        let good = std::fs::read_to_string(&path).unwrap();
        let damaged = good.replacen(&to_hex(&vector), &to_hex(&[9.0, 9.0, 9.0]), 1);
        assert_ne!(good, damaged);
        std::fs::write(&path, damaged).unwrap();
        assert!(
            EmbeddingCache::load(path.clone(), "m", 3)
                .get(&key)
                .is_none()
        );
        std::fs::write(&path, b"{ nonsense").unwrap();
        assert!(
            EmbeddingCache::load(path.clone(), "m", 3)
                .get(&key)
                .is_none()
        );

        // Nothing indexed any more: nothing is kept.
        std::fs::write(&path, good).unwrap();
        let mut cache = EmbeddingCache::load(path.clone(), "m", 3);
        cache.save(&HashSet::new());
        assert!(EmbeddingCache::load(path, "m", 3).get(&key).is_none());
    }
}
