use crate::{ChatRequest, EventStream, LlmError, Provider};
use futures::future::BoxFuture;
use std::sync::Arc;
use tracing::warn;

/// Tries providers in order and uses the first that starts streaming. Combine with
/// [`Reliable`](crate::Reliable) so each provider retries transient errors before the chain
/// moves on.
pub struct Fallback {
    providers: Vec<Arc<dyn Provider>>,
}

impl Fallback {
    pub fn new(providers: Vec<Arc<dyn Provider>>) -> Self {
        Self { providers }
    }
}

impl Provider for Fallback {
    fn name(&self) -> &str {
        self.providers.first().map_or("none", |p| p.name())
    }

    fn stream(&self, request: ChatRequest) -> BoxFuture<'_, Result<EventStream, LlmError>> {
        Box::pin(async move {
            if self.providers.is_empty() {
                return Err(LlmError::NotConfigured(
                    "no LLM provider is configured".into(),
                ));
            }
            let mut failures = Vec::new();
            for provider in &self.providers {
                match provider.stream(request.clone()).await {
                    Ok(stream) => return Ok(stream),
                    Err(e) => {
                        warn!(provider = provider.name(), error = %e, "provider failed, trying next");
                        failures.push(e.to_string());
                    }
                }
            }
            Err(LlmError::AllFailed(failures.join("; ")))
        })
    }
}
