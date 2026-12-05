use std::time::Duration;

#[derive(Debug, thiserror::Error)]
pub enum LlmError {
    #[error("{provider}: HTTP {status}: {body}")]
    Http {
        provider: String,
        status: u16,
        /// Truncated response body.
        body: String,
        retry_after: Option<Duration>,
    },
    #[error("{provider}: network error: {message}")]
    Network { provider: String, message: String },
    #[error("{provider}: timed out waiting for {what}")]
    Timeout {
        provider: String,
        what: &'static str,
    },
    #[error("{provider}: unexpected response: {message}")]
    Protocol { provider: String, message: String },
    #[error("provider not configured: {0}")]
    NotConfigured(String),
    #[error("all providers failed: {0}")]
    AllFailed(String),
}

impl LlmError {
    /// Whether trying the same provider again could succeed. Quota and billing errors are not
    /// retryable even though they share status 429 with plain rate limiting.
    pub fn is_retryable(&self) -> bool {
        match self {
            LlmError::Network { .. } | LlmError::Timeout { .. } => true,
            LlmError::Http { status, body, .. } => {
                let exhausted = ["insufficient_quota", "spend_limit", "credit_balance"]
                    .iter()
                    .any(|k| body.contains(k));
                matches!(status, 408 | 429 | 500..=599) && !exhausted
            }
            LlmError::Protocol { .. } | LlmError::NotConfigured(_) | LlmError::AllFailed(_) => {
                false
            }
        }
    }

    pub fn retry_after(&self) -> Option<Duration> {
        match self {
            LlmError::Http { retry_after, .. } => *retry_after,
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn http(status: u16, body: &str) -> LlmError {
        LlmError::Http {
            provider: "p".into(),
            status,
            body: body.into(),
            retry_after: None,
        }
    }

    #[test]
    fn retryable_classification() {
        assert!(http(429, "slow down").is_retryable());
        assert!(http(503, "overloaded").is_retryable());
        assert!(http(500, "").is_retryable());
        assert!(!http(429, r#"{"code":"insufficient_quota"}"#).is_retryable());
        assert!(!http(401, "bad key").is_retryable());
        assert!(!http(400, "bad request").is_retryable());
        assert!(
            LlmError::Timeout {
                provider: "p".into(),
                what: "first event"
            }
            .is_retryable()
        );
        assert!(
            !LlmError::Protocol {
                provider: "p".into(),
                message: "x".into()
            }
            .is_retryable()
        );
    }
}
