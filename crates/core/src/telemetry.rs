use crate::config::{LogFormat, Settings};
use crate::error::CoreError;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::fmt::format::FmtSpan;

/// Installs the global `tracing` subscriber. `RUST_LOG` wins over `Settings::log_level`.
/// Logs go to stderr so stdout stays usable for command output.
pub fn init_tracing(settings: &Settings) -> Result<(), CoreError> {
    let filter = EnvFilter::try_from_default_env()
        .or_else(|_| EnvFilter::try_new(&settings.log_level))
        .map_err(|e| CoreError::Telemetry(e.to_string()))?;
    let builder = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        // A closed span logs its own busy and idle time: that is the per-stage latency.
        .with_span_events(if settings.log_spans {
            FmtSpan::CLOSE
        } else {
            FmtSpan::NONE
        });
    let result = match settings.log_format {
        LogFormat::Text => builder.try_init(),
        LogFormat::Json => builder.json().try_init(),
    };
    result.map_err(|e| CoreError::Telemetry(e.to_string()))
}

/// Runs `fut` inside a span named `stage` and records its duration in the
/// `rag_stage_seconds{stage=...}` histogram. With `log_spans` on, the closed span also logs
/// its own timing.
pub async fn timed<T>(stage: &'static str, fut: impl std::future::Future<Output = T>) -> T {
    use tracing::Instrument;
    let start = std::time::Instant::now();
    let out = fut.instrument(tracing::info_span!("stage", stage)).await;
    metrics::histogram!("rag_stage_seconds", "stage" => stage)
        .record(start.elapsed().as_secs_f64());
    out
}
