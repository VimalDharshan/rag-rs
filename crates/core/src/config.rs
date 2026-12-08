use crate::error::CoreError;
use figment::Figment;
use figment::providers::{Env, Format, Serialized, Toml};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogFormat {
    Text,
    Json,
}

/// What `chunk_size` and `chunk_overlap` are measured in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChunkUnit {
    /// Tokens of the embedding model's own tokenizer. Needs an embedder that has one.
    Tokens,
    /// Unicode characters. Works with any embedder.
    Chars,
}

/// How documents are cut into chunks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChunkStrategy {
    /// Split along Markdown headings, paragraphs and code blocks, and record the heading path.
    Structure,
    /// Fixed-size sliding windows over the whole text, ignoring structure; no heading path.
    /// Exists to compare against `structure`.
    Window,
}

/// A string that never appears in `Debug` output or logs.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// The raw value. Call only where it is put on the wire.
    pub fn expose(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_empty() {
            "Secret(unset)"
        } else {
            "Secret(***)"
        })
    }
}

/// Runtime configuration. Layers, lowest to highest priority: built-in defaults,
/// an optional `rag-rs.toml` in the working directory, `RAGRS_*` environment variables.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Qdrant gRPC endpoint (port 6334, not the REST port 6333).
    pub qdrant_url: String,
    pub qdrant_collection: String,
    /// Neo4j Bolt URI, user and password; used only by the optional graph retrieval.
    pub neo4j_uri: String,
    pub neo4j_user: String,
    pub neo4j_password: Secret,
    /// Chunks per extraction call, and extraction calls in flight.
    pub graph_batch_size: usize,
    pub graph_concurrency: usize,
    /// Holds the keyword index, the ingest manifest and the model cache.
    pub data_dir: PathBuf,
    /// fastembed model name, for example `BGESmallENV15`.
    pub embed_model: String,
    /// fastembed reranker model name, or `none` to disable reranking.
    pub rerank_model: String,
    /// `structure` (default) or `window`.
    pub chunk_strategy: ChunkStrategy,
    /// Unit for `chunk_size` and `chunk_overlap`.
    pub chunk_unit: ChunkUnit,
    /// Maximum chunk size, in `chunk_unit`s.
    pub chunk_size: usize,
    /// Amount shared between consecutive chunks, in `chunk_unit`s.
    pub chunk_overlap: usize,
    /// Default `tracing` filter when `RUST_LOG` is unset.
    pub log_level: String,
    pub log_format: LogFormat,
    /// OTLP/HTTP collector to send spans to, for example `http://localhost:4318`. Empty turns
    /// export off. Needs a build with `--features otel`.
    pub otlp_endpoint: String,
    /// Address `rag-rs serve` binds. Keep it on loopback until real authentication exists.
    pub bind_addr: String,
    /// Base URL of the hosted, OpenAI-compatible chat API. The default is Gemini's.
    pub llm_hosted_base_url: String,
    /// API key for the hosted backend. Empty means "read `GEMINI_API_KEY`" for Google hosts.
    pub llm_hosted_api_key: Secret,
    /// Hosted model id. Empty disables the hosted backend; there is no default on purpose,
    /// because model names are retired often.
    pub llm_hosted_model: String,
    /// Ollama base URL.
    pub llm_ollama_url: String,
    /// Ollama model. Empty disables the local backend.
    pub llm_ollama_model: String,
    /// Seconds to wait for the first token of one attempt.
    pub llm_first_event_timeout_secs: u64,
    /// Seconds of silence tolerated between streamed events.
    pub llm_idle_timeout_secs: u64,
    /// Retries per backend, before moving on to the next one.
    pub llm_max_retries: u32,
    /// Hard cap on model/tool round trips per question.
    pub agent_max_steps: usize,
    /// File holding hashed API keys (managed with `rag-rs keys`).
    pub api_keys_file: PathBuf,
    /// Requests per minute allowed per API key, and how many may arrive at once.
    pub rate_limit_per_minute: u32,
    pub rate_limit_burst: u32,
    /// Queries in flight across all callers before the server answers 503.
    pub max_concurrent_queries: usize,
    /// Bearer token for `/metrics`. Empty disables the endpoint.
    pub metrics_token: Secret,
    /// Optional prices in USD per million tokens, to export a cost counter. Zero = unknown.
    pub llm_price_input_per_million: f64,
    pub llm_price_output_per_million: f64,
    /// Log one line per finished span with its duration (per-stage latency).
    pub log_spans: bool,
    /// Hard cap on wall-clock time per question.
    pub agent_max_seconds: u64,
    /// Hard cap on completion tokens requested per model call.
    pub agent_max_output_tokens: u32,
    /// Hard cap on completion tokens summed over one question.
    pub agent_max_total_tokens: u32,
    /// Token budget for retrieved context in the prompt.
    pub context_token_budget: usize,
    /// Ingest skips files larger than this many bytes.
    pub max_file_bytes: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            qdrant_url: "http://localhost:6334".into(),
            qdrant_collection: "rag_rs_chunks".into(),
            neo4j_uri: "bolt://localhost:7687".into(),
            neo4j_user: "neo4j".into(),
            neo4j_password: Secret::new("rag_rs_dev_password"),
            graph_batch_size: 4,
            graph_concurrency: 3,
            data_dir: PathBuf::from("./data"),
            embed_model: "BGESmallENV15".into(),
            rerank_model: "JINARerankerV1TurboEn".into(),
            // Starting point, not a tuned value: measure with the eval harness.
            chunk_strategy: ChunkStrategy::Structure,
            chunk_unit: ChunkUnit::Tokens,
            chunk_size: 256,
            chunk_overlap: 32,
            log_level: "info".into(),
            log_format: LogFormat::Text,
            otlp_endpoint: String::new(),
            bind_addr: "127.0.0.1:8080".into(),
            llm_hosted_base_url: "https://generativelanguage.googleapis.com/v1beta/openai".into(),
            llm_hosted_api_key: Secret::default(),
            llm_hosted_model: String::new(),
            llm_ollama_url: "http://localhost:11434".into(),
            llm_ollama_model: String::new(),
            llm_first_event_timeout_secs: 30,
            llm_idle_timeout_secs: 30,
            llm_max_retries: 2,
            api_keys_file: PathBuf::from("./data/api_keys.json"),
            rate_limit_per_minute: 30,
            rate_limit_burst: 5,
            max_concurrent_queries: 16,
            metrics_token: Secret::default(),
            llm_price_input_per_million: 0.0,
            llm_price_output_per_million: 0.0,
            log_spans: false,
            agent_max_steps: 3,
            agent_max_seconds: 90,
            agent_max_output_tokens: 1024,
            agent_max_total_tokens: 4096,
            context_token_budget: 3000,
            max_file_bytes: 50 * 1024 * 1024,
        }
    }
}

impl Settings {
    /// Loads settings from defaults, `rag-rs.toml` (if present) and the environment.
    pub fn load() -> Result<Self, CoreError> {
        Self::figment().extract().map_err(Into::into)
    }

    fn figment() -> Figment {
        Figment::from(Serialized::defaults(Self::default()))
            .merge(Toml::file("rag-rs.toml"))
            .merge(Env::prefixed("RAGRS_"))
    }
}

#[cfg(test)]
// figment's `Jail` API forces a large error type on the test closures.
#[allow(clippy::result_large_err)]
mod tests {
    use super::*;

    #[test]
    fn env_overrides_defaults() {
        figment::Jail::expect_with(|jail| {
            jail.set_env("RAGRS_QDRANT_URL", "http://qdrant:6334");
            jail.set_env("RAGRS_CHUNK_SIZE", "500");
            let s = Settings::load().unwrap();
            assert_eq!(s.qdrant_url, "http://qdrant:6334");
            assert_eq!(s.chunk_size, 500);
            assert_eq!(s.chunk_overlap, 32);
            Ok(())
        });
    }

    #[test]
    fn secret_is_redacted_in_debug() {
        let s = Settings {
            llm_hosted_api_key: Secret::new("topsecret"),
            ..Settings::default()
        };
        assert!(!format!("{s:?}").contains("topsecret"));
        figment::Jail::expect_with(|jail| {
            jail.set_env("RAGRS_LLM_HOSTED_API_KEY", "fromenv");
            assert_eq!(
                Settings::load().unwrap().llm_hosted_api_key.expose(),
                "fromenv"
            );
            Ok(())
        });
    }

    #[test]
    fn toml_file_is_layered_under_env() {
        figment::Jail::expect_with(|jail| {
            jail.create_file("rag-rs.toml", "chunk_size = 700\nlog_format = \"json\"")?;
            jail.set_env("RAGRS_CHUNK_SIZE", "300");
            let s = Settings::load().unwrap();
            assert_eq!(s.chunk_size, 300);
            assert_eq!(s.log_format, LogFormat::Json);
            Ok(())
        });
    }
}
