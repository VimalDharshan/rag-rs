use crate::{EmbedError, Embedder};

/// Deterministic bag-of-words embedder that hashes tokens into a fixed number of buckets.
///
/// It needs no model download, so tests and offline runs can use it. Texts that share words get
/// similar vectors, but it is not a semantic model: never use it for real retrieval quality.
pub struct HashEmbedder {
    dimensions: usize,
    model_id: String,
}

impl HashEmbedder {
    pub fn new(dimensions: usize) -> Self {
        Self {
            dimensions,
            model_id: format!("hash:{dimensions}"),
        }
    }
}

impl Embedder for HashEmbedder {
    fn model_id(&self) -> &str {
        &self.model_id
    }

    fn dimensions(&self) -> usize {
        self.dimensions
    }

    fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, EmbedError> {
        Ok(texts
            .iter()
            .map(|text| {
                let mut v = vec![0.0_f32; self.dimensions];
                for token in text
                    .split(|c: char| !c.is_alphanumeric())
                    .filter(|t| !t.is_empty())
                {
                    let h = blake3::hash(token.to_lowercase().as_bytes());
                    let b = h.as_bytes();
                    let bucket = u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize;
                    v[bucket % self.dimensions] += 1.0;
                }
                let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
                if norm > 0.0 {
                    v.iter_mut().for_each(|x| *x /= norm);
                }
                v
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dot(a: &[f32], b: &[f32]) -> f32 {
        a.iter().zip(b).map(|(x, y)| x * y).sum()
    }

    #[test]
    fn deterministic_normalised_and_overlap_sensitive() {
        let e = HashEmbedder::new(64);
        let out = e
            .embed(&[
                "rust async runtime".into(),
                "rust async runtime".into(),
                "async runtime tokio".into(),
                "garden tomato soil".into(),
            ])
            .unwrap();
        assert_eq!(out[0], out[1]);
        assert!((dot(&out[0], &out[0]) - 1.0).abs() < 1e-5);
        assert!(dot(&out[0], &out[2]) > dot(&out[0], &out[3]));
        assert_eq!(out[0].len(), 64);
    }
}
