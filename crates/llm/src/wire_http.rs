use crate::LlmError;
use std::time::Duration;

const BODY_LIMIT: usize = 400;

/// Sends the request and turns transport failures and non-2xx statuses into `LlmError`.
pub(crate) async fn send_checked(
    request: reqwest::RequestBuilder,
    provider: &str,
) -> Result<reqwest::Response, LlmError> {
    let response = request.send().await.map_err(|e| LlmError::Network {
        provider: provider.to_owned(),
        // `without_url` keeps query strings (which can carry credentials) out of messages.
        message: e.without_url().to_string(),
    })?;
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let retry_after = response
        .headers()
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<u64>().ok())
        .map(Duration::from_secs);
    let mut body = response.text().await.unwrap_or_default();
    body.truncate(body.floor_char_boundary(BODY_LIMIT));
    Err(LlmError::Http {
        provider: provider.to_owned(),
        status: status.as_u16(),
        body,
        retry_after,
    })
}
