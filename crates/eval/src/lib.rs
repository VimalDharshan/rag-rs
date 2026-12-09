//! Retrieval evaluation: golden questions, rank metrics and a reproducible report.

pub mod golden;
pub mod metrics;
pub mod report;
pub mod revoke;
pub mod runner;
pub mod significance;

pub use golden::GoldenQuestion;
pub use metrics::{ModeMetrics, MultiHopMetrics, QuestionOutcome};
pub use report::{Environment, Report};
pub use runner::run_mode;

#[derive(Debug, thiserror::Error)]
pub enum EvalError {
    #[error("cannot read {path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("{path} line {line}: {message}")]
    Golden {
        path: String,
        line: usize,
        message: String,
    },
    #[error(transparent)]
    Retrieval(#[from] rag_retrieval::retriever::RetrievalError),
}
