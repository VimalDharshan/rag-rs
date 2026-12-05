use crate::{ChatRequest, EventStream, LlmError, Provider};
use futures::StreamExt;
use futures::future::BoxFuture;
use std::sync::Arc;
use std::time::Duration;
use tracing::warn;

#[derive(Debug, Clone, Copy)]
pub struct Policy {
    /// Longest wait for the connection plus the first stream event.
    pub first_event_timeout: Duration,
    /// Longest silence allowed between events once streaming has started.
    pub idle_timeout: Duration,
    /// Retries after the first attempt (so `2` means up to three attempts).
    pub max_retries: u32,
    pub backoff_base: Duration,
    pub backoff_max: Duration,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            first_event_timeout: Duration::from_secs(30),
            idle_timeout: Duration::from_secs(30),
            max_retries: 2,
            backoff_base: Duration::from_millis(500),
            backoff_max: Duration::from_secs(8),
        }
    }
}

impl Policy {
    fn delay(&self, attempt: u32, err: &LlmError) -> Duration {
        let exp = self
            .backoff_base
            .saturating_mul(1u32 << attempt.min(16))
            .min(self.backoff_max);
        // Up to +25% jitter so concurrent clients do not retry in lockstep.
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos());
        let jittered = exp + exp.mul_f64(f64::from(nanos % 1000) / 4000.0);
        // A server-provided Retry-After wins, within reason.
        err.retry_after()
            .map_or(jittered, |ra| ra.min(Duration::from_secs(30)).max(jittered))
    }
}

/// Adds timeouts and retries to a provider. A request is retried only until the first event
/// arrives; after that the caller has already seen output, so a mid-stream failure is reported
/// instead of silently starting over.
pub struct Reliable {
    inner: Arc<dyn Provider>,
    policy: Policy,
}

impl Reliable {
    pub fn new(inner: Arc<dyn Provider>, policy: Policy) -> Self {
        Self { inner, policy }
    }

    async fn attempt(&self, request: ChatRequest) -> Result<EventStream, LlmError> {
        let name = self.inner.name().to_owned();
        let timeout = |what| LlmError::Timeout {
            provider: name.clone(),
            what,
        };
        let opened = tokio::time::timeout(self.policy.first_event_timeout, async {
            let mut stream = self.inner.stream(request).await?;
            match stream.next().await {
                Some(Ok(first)) => Ok((first, stream)),
                Some(Err(e)) => Err(e),
                None => Err(LlmError::Protocol {
                    provider: name.clone(),
                    message: "empty response".into(),
                }),
            }
        })
        .await
        .map_err(|_| timeout("the first event"))??;

        let (first, mut rest) = opened;
        let idle = self.policy.idle_timeout;
        let idle_err = timeout("the next event");
        let stream = async_stream::stream! {
            yield Ok(first);
            loop {
                match tokio::time::timeout(idle, rest.next()).await {
                    Err(_) => {
                        yield Err(idle_err);
                        return;
                    }
                    Ok(None) => return,
                    Ok(Some(item)) => {
                        let failed = item.is_err();
                        yield item;
                        if failed {
                            return;
                        }
                    }
                }
            }
        };
        Ok(Box::pin(stream) as EventStream)
    }
}

impl Provider for Reliable {
    fn name(&self) -> &str {
        self.inner.name()
    }

    fn stream(&self, request: ChatRequest) -> BoxFuture<'_, Result<EventStream, LlmError>> {
        Box::pin(async move {
            let mut attempt = 0;
            loop {
                match self.attempt(request.clone()).await {
                    Ok(stream) => return Ok(stream),
                    Err(e) if e.is_retryable() && attempt < self.policy.max_retries => {
                        let delay = self.policy.delay(attempt, &e);
                        warn!(provider = self.name(), attempt, ?delay, error = %e, "retrying");
                        tokio::time::sleep(delay).await;
                        attempt += 1;
                    }
                    Err(e) => return Err(e),
                }
            }
        })
    }
}
