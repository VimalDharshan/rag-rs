//! Text embedding behind a trait, so the model backend (local fastembed, hosted API, test
//! double) can change without touching ingest or retrieval.

mod fastembed_impl;
mod hashing;
mod rerank;

pub use fastembed_impl::FastEmbedder;
pub use hashing::HashEmbedder;
pub use rerank::{FastReranker, Reranker};
pub use tokenizers::Tokenizer;

#[derive(Debug, thiserror::Error)]
pub enum EmbedError {
    #[error("unknown embedding model `{0}`")]
    UnknownModel(String),
    #[error("model initialisation failed: {0}")]
    Init(String),
    #[error("embedding failed: {0}")]
    Inference(String),
    #[error("embedder lock poisoned")]
    Poisoned,
}

/// Turns text into fixed-size vectors. Implementations are CPU or network bound and
/// synchronous; async callers should run them on a blocking thread.
pub trait Embedder: Send + Sync {
    /// Identifier recorded in the index manifest. A change forces a full re-embed.
    fn model_id(&self) -> &str;
    fn dimensions(&self) -> usize;
    /// Embeds `texts`, returning one vector per input in the same order.
    fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, EmbedError>;
    /// Embeds a search query. Some models are trained with a task prefix on queries (but not on
    /// documents); implementations add it here. The default embeds the text unchanged.
    fn embed_query(&self, text: &str) -> Result<Vec<f32>, EmbedError> {
        self.embed(&[text.to_owned()])?
            .into_iter()
            .next()
            .ok_or_else(|| EmbedError::Inference("no vector returned".into()))
    }
    /// Longest input in tokens the model accepts (including special tokens), if known.
    fn max_input_tokens(&self) -> Option<usize> {
        None
    }
    /// A tokenizer matching the model, with truncation and padding disabled so it can be used
    /// to measure chunk sizes. `None` for embedders without a tokenizer.
    fn tokenizer(&self) -> Option<Tokenizer> {
        None
    }
}
