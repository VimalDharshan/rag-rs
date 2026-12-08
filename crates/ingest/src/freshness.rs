//! Adds "last modified" to search results from the ingest manifest.

use crate::Manifest;
use rag_core::Hit;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::SystemTime;

/// Follows a manifest file, reading it again when it changes.
pub struct Freshness {
    path: PathBuf,
    cached: Mutex<Option<(SystemTime, u64, Arc<Manifest>)>>,
}

impl Freshness {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            cached: Mutex::new(None),
        }
    }

    fn manifest(&self) -> Option<Arc<Manifest>> {
        let meta = std::fs::metadata(&self.path).ok()?;
        let stamp = (meta.modified().ok()?, meta.len());
        let mut cached = self.cached.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((time, len, manifest)) = cached.as_ref()
            && (*time, *len) == stamp
        {
            return Some(Arc::clone(manifest));
        }
        let manifest = Arc::new(Manifest::load(&self.path).ok()?);
        *cached = Some((stamp.0, stamp.1, Arc::clone(&manifest)));
        Some(manifest)
    }

    /// Fills `modified` only where the manifest describes the same version as the hit's text,
    /// so a time is never attached to content it does not belong to.
    pub fn stamp(&self, hits: &mut [Hit]) {
        let Some(manifest) = self.manifest() else {
            return;
        };
        for hit in hits {
            hit.modified = manifest
                .docs
                .get(&hit.source)
                .filter(|e| hit.version.as_deref() == Some(e.content_hash.as_str()))
                .and_then(|e| e.modified)
                .map(rag_core::time::rfc3339);
        }
    }
}
