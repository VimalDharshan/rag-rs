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

/// Runtime configuration. Layers, lowest to highest priority: built-in defaults,
/// an optional `rag-rs.toml` in the working directory, `RAGRS_*` environment variables.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Qdrant gRPC endpoint (port 6334, not the REST port 6333).
    pub qdrant_url: String,
    pub qdrant_collection: String,
    /// Postgres connection string. Not used until the governance phase.
    pub database_url: String,
    /// Holds the keyword index, the ingest manifest and the model cache.
    pub data_dir: PathBuf,
    /// fastembed model name, for example `BGESmallENV15`.
    pub embed_model: String,
    /// fastembed reranker model name, or `none` to disable reranking.
    pub rerank_model: String,
    /// Unit for `chunk_size` and `chunk_overlap`.
    pub chunk_unit: ChunkUnit,
    /// Maximum chunk size, in `chunk_unit`s.
    pub chunk_size: usize,
    /// Amount shared between consecutive chunks, in `chunk_unit`s.
    pub chunk_overlap: usize,
    /// Default `tracing` filter when `RUST_LOG` is unset.
    pub log_level: String,
    pub log_format: LogFormat,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            qdrant_url: "http://localhost:6334".into(),
            qdrant_collection: "rag_rs_chunks".into(),
            database_url: "postgres://rag_rs:rag_rs@localhost:5432/rag_rs".into(),
            data_dir: PathBuf::from("./data"),
            embed_model: "BGESmallENV15".into(),
            rerank_model: "JINARerankerV1TurboEn".into(),
            // Starting point, not a tuned value: measure with the eval harness.
            chunk_unit: ChunkUnit::Tokens,
            chunk_size: 256,
            chunk_overlap: 32,
            log_level: "info".into(),
            log_format: LogFormat::Text,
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
