use crate::config::{LogFormat, Settings};
use crate::error::CoreError;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{EnvFilter, Layer, fmt::format::FmtSpan};

/// Keeps span export alive. Dropping it sends the spans still queued.
#[must_use = "dropping this stops span export"]
#[derive(Default)]
pub struct TracingGuard {
    #[cfg(feature = "otel")]
    provider: Option<opentelemetry_sdk::trace::SdkTracerProvider>,
}

#[cfg(feature = "otel")]
impl Drop for TracingGuard {
    fn drop(&mut self) {
        if let Some(provider) = &self.provider
            && let Err(e) = provider.shutdown()
        {
            eprintln!("could not send the last spans: {e}");
        }
    }
}

/// The OTLP/HTTP exporter for `endpoint`, batched on its own thread.
#[cfg(feature = "otel")]
fn provider(endpoint: &str) -> Result<opentelemetry_sdk::trace::SdkTracerProvider, CoreError> {
    use opentelemetry_otlp::WithExportConfig;
    let exporter = opentelemetry_otlp::SpanExporter::builder()
        .with_http()
        .with_endpoint(format!("{}/v1/traces", endpoint.trim_end_matches('/')))
        .build()
        .map_err(|e| CoreError::Telemetry(e.to_string()))?;
    Ok(opentelemetry_sdk::trace::SdkTracerProvider::builder()
        .with_batch_exporter(exporter)
        .with_resource(
            opentelemetry_sdk::Resource::builder()
                .with_service_name("rag-rs")
                .build(),
        )
        .build())
}

/// Installs the global `tracing` subscriber. `RUST_LOG` wins over `Settings::log_level`.
/// Logs go to stderr so stdout stays usable for command output.
pub fn init_tracing(settings: &Settings) -> Result<TracingGuard, CoreError> {
    let filter = EnvFilter::try_from_default_env()
        .or_else(|_| EnvFilter::try_new(&settings.log_level))
        .map_err(|e| CoreError::Telemetry(e.to_string()))?;
    // A closed span logs its own busy and idle time: that is the per-stage latency.
    let spans = if settings.log_spans {
        FmtSpan::CLOSE
    } else {
        FmtSpan::NONE
    };
    let logs = tracing_subscriber::fmt::layer()
        .with_writer(std::io::stderr)
        .with_span_events(spans);
    let logs = match settings.log_format {
        LogFormat::Text => logs.boxed(),
        LogFormat::Json => logs.json().boxed(),
    };

    #[allow(unused_mut)]
    let mut guard = TracingGuard::default();
    #[cfg(feature = "otel")]
    let export = if settings.otlp_endpoint.is_empty() {
        None
    } else {
        use opentelemetry::trace::TracerProvider;
        let provider = provider(&settings.otlp_endpoint)?;
        let tracer = provider.tracer("rag-rs");
        guard.provider = Some(provider);
        // Spans only: log events, which can carry error text, stay local.
        Some(
            tracing_opentelemetry::layer()
                .with_tracer(tracer)
                .with_filter(tracing_subscriber::filter::filter_fn(|meta| meta.is_span())),
        )
    };
    let registry = tracing_subscriber::registry().with(logs);
    #[cfg(feature = "otel")]
    let registry = registry.with(export);
    registry
        .with(filter)
        .try_init()
        .map_err(|e| CoreError::Telemetry(e.to_string()))?;

    #[cfg(not(feature = "otel"))]
    if !settings.otlp_endpoint.is_empty() {
        tracing::warn!("otlp_endpoint is set but this build has no `otel` feature");
    }
    Ok(guard)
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
