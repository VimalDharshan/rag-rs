use crate::EmbedError;
use fastembed::{RerankInitOptions, RerankerModel, TextRerank};
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::Mutex;

/// Scores how well each document answers a query. Slower and more accurate than comparing
/// embeddings, so it is applied to a short candidate list.
pub trait Reranker: Send + Sync {
    fn model_id(&self) -> &str;
    /// Returns one relevance score per document, in the order of `documents`. Higher is better.
    fn rerank(&self, query: &str, documents: &[String]) -> Result<Vec<f32>, EmbedError>;
}

/// Local cross-encoder run in-process through fastembed.
pub struct FastReranker {
    model: Mutex<TextRerank>,
    model_id: String,
}

impl FastReranker {
    /// `model_name` is a fastembed `RerankerModel` variant name such as `JINARerankerV1TurboEn`, or
    /// a Hugging Face model code.
    pub fn new(model_name: &str, cache_dir: PathBuf) -> Result<Self, EmbedError> {
        // fastembed parses Hugging Face codes ("jinaai/jina-reranker-v1-turbo-en"), not variant
        // names, so accept both.
        let model = match model_name {
            "BGERerankerBase" => RerankerModel::BGERerankerBase,
            "BGERerankerV2M3" => RerankerModel::BGERerankerV2M3,
            "JINARerankerV1TurboEn" => RerankerModel::JINARerankerV1TurboEn,
            "JINARerankerV2BaseMultilingual" => RerankerModel::JINARerankerV2BaseMultilingual,
            other => RerankerModel::from_str(other)
                .map_err(|_| EmbedError::UnknownModel(model_name.to_owned()))?,
        };
        let options = RerankInitOptions::new(model)
            .with_cache_dir(cache_dir)
            .with_show_download_progress(true);
        let rerank = TextRerank::try_new(options).map_err(|e| EmbedError::Init(e.to_string()))?;
        Ok(Self {
            model: Mutex::new(rerank),
            model_id: format!("fastembed-rerank:{model_name}"),
        })
    }
}

impl Reranker for FastReranker {
    fn model_id(&self) -> &str {
        &self.model_id
    }

    fn rerank(&self, query: &str, documents: &[String]) -> Result<Vec<f32>, EmbedError> {
        if documents.is_empty() {
            return Ok(Vec::new());
        }
        let mut model = self.model.lock().map_err(|_| EmbedError::Poisoned)?;
        // fastembed uses one string type for the query and the documents.
        let docs: Vec<&str> = documents.iter().map(String::as_str).collect();
        let results = model
            .rerank(query, docs, false, None)
            .map_err(|e| EmbedError::Inference(e.to_string()))?;
        // fastembed returns results sorted by score; map them back to input order.
        let mut scores = vec![f32::NEG_INFINITY; documents.len()];
        for r in results {
            scores[r.index] = r.score;
        }
        Ok(scores)
    }
}
