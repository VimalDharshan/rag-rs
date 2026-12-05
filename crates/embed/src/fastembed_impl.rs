use crate::{EmbedError, Embedder, Tokenizer};
use fastembed::{EmbeddingModel, TextEmbedding, TextInitOptions};
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::Mutex;

/// Local ONNX embedding model run in-process through fastembed.
///
/// The model files are downloaded from Hugging Face into `cache_dir` on first use.
pub struct FastEmbedder {
    // `TextEmbedding::embed` takes `&mut self`, so access is serialised.
    model: Mutex<TextEmbedding>,
    model_id: String,
    dimensions: usize,
    max_input_tokens: usize,
    tokenizer: Tokenizer,
    query_prefix: Option<&'static str>,
}

impl FastEmbedder {
    /// `model_name` is a fastembed `EmbeddingModel` variant name such as `BGESmallENV15`.
    pub fn new(model_name: &str, cache_dir: PathBuf) -> Result<Self, EmbedError> {
        let model = EmbeddingModel::from_str(model_name)
            .map_err(|_| EmbedError::UnknownModel(model_name.to_owned()))?;
        let dimensions = TextEmbedding::get_model_info(&model)
            .map_err(|e| EmbedError::Init(e.to_string()))?
            .dim;
        let options = TextInitOptions::new(model.clone())
            .with_cache_dir(cache_dir)
            .with_show_download_progress(true);
        let max_input_tokens = options.max_length;
        let text = TextEmbedding::try_new(options).map_err(|e| EmbedError::Init(e.to_string()))?;
        // Keep a measuring copy: truncation or padding would distort token counts.
        let mut tokenizer = text.tokenizer.clone();
        tokenizer
            .with_truncation(None)
            .map_err(|e| EmbedError::Init(e.to_string()))?
            .with_padding(None);
        // The BGE English v1.5 models are trained with this instruction on queries only.
        let query_prefix = (model_name.starts_with("BGE") && model_name.contains("ENV15"))
            .then_some("Represent this sentence for searching relevant passages: ");
        Ok(Self {
            query_prefix,
            max_input_tokens,
            tokenizer,
            model: Mutex::new(text),
            model_id: format!("fastembed:{model}"),
            dimensions,
        })
    }
}

impl Embedder for FastEmbedder {
    fn model_id(&self) -> &str {
        &self.model_id
    }

    fn dimensions(&self) -> usize {
        self.dimensions
    }

    fn embed_query(&self, text: &str) -> Result<Vec<f32>, EmbedError> {
        let input = match self.query_prefix {
            Some(prefix) => format!("{prefix}{text}"),
            None => text.to_owned(),
        };
        self.embed(&[input])?
            .into_iter()
            .next()
            .ok_or_else(|| EmbedError::Inference("no vector returned".into()))
    }

    fn max_input_tokens(&self) -> Option<usize> {
        Some(self.max_input_tokens)
    }

    fn tokenizer(&self) -> Option<Tokenizer> {
        Some(self.tokenizer.clone())
    }

    fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, EmbedError> {
        let mut model = self.model.lock().map_err(|_| EmbedError::Poisoned)?;
        model
            .embed(texts, None)
            .map_err(|e| EmbedError::Inference(e.to_string()))
    }
}
