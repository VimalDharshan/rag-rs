//! Incremental decoders for the two streaming framings the providers use.

use crate::LlmError;
use bytes::Bytes;
use futures::{Stream, StreamExt};

fn network(provider: &str, e: impl std::fmt::Display) -> LlmError {
    LlmError::Network {
        provider: provider.to_owned(),
        message: e.to_string(),
    }
}

fn take_line(buf: &mut Vec<u8>) -> Option<String> {
    let pos = buf.iter().position(|b| *b == b'\n')?;
    let mut line: Vec<u8> = buf.drain(..=pos).collect();
    line.pop(); // '\n'
    if line.last() == Some(&b'\r') {
        line.pop();
    }
    Some(String::from_utf8_lossy(&line).into_owned())
}

/// Server-sent events: yields the `data` payload of each event. Comment lines (starting with
/// `:`) and fields other than `data` are ignored; multi-line data is joined with `\n`.
/// Bytes are buffered, so multi-byte characters split across network chunks are handled.
pub fn sse_data<S>(provider: String, bytes: S) -> impl Stream<Item = Result<String, LlmError>>
where
    S: Stream<Item = Result<Bytes, reqwest::Error>> + Send,
{
    async_stream::try_stream! {
        let mut bytes = Box::pin(bytes);
        let mut buf: Vec<u8> = Vec::new();
        let mut data: Vec<String> = Vec::new();
        while let Some(chunk) = bytes.next().await {
            buf.extend_from_slice(&chunk.map_err(|e| network(&provider, e))?);
            while let Some(line) = take_line(&mut buf) {
                if line.is_empty() {
                    if !data.is_empty() {
                        yield data.join("\n");
                        data.clear();
                    }
                } else if let Some(rest) = line.strip_prefix("data:") {
                    data.push(rest.strip_prefix(' ').unwrap_or(rest).to_owned());
                }
            }
        }
        // A final event without a trailing blank line is still delivered.
        if !data.is_empty() {
            yield data.join("\n");
        }
    }
}

/// Newline-delimited JSON: yields each non-empty line.
pub fn ndjson_lines<S>(provider: String, bytes: S) -> impl Stream<Item = Result<String, LlmError>>
where
    S: Stream<Item = Result<Bytes, reqwest::Error>> + Send,
{
    async_stream::try_stream! {
        let mut bytes = Box::pin(bytes);
        let mut buf: Vec<u8> = Vec::new();
        while let Some(chunk) = bytes.next().await {
            buf.extend_from_slice(&chunk.map_err(|e| network(&provider, e))?);
            while let Some(line) = take_line(&mut buf) {
                if !line.trim().is_empty() {
                    yield line;
                }
            }
        }
        let rest = String::from_utf8_lossy(&buf).into_owned();
        if !rest.trim().is_empty() {
            yield rest;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::stream;

    fn chunks(parts: &[&[u8]]) -> impl Stream<Item = Result<Bytes, reqwest::Error>> + Send {
        stream::iter(
            parts
                .iter()
                .map(|p| Ok(Bytes::copy_from_slice(p)))
                .collect::<Vec<_>>(),
        )
    }

    async fn collect<S: Stream<Item = Result<String, LlmError>>>(s: S) -> Vec<String> {
        Box::pin(s).map(|r| r.unwrap()).collect().await
    }

    #[tokio::test]
    async fn sse_events_split_across_chunks_with_comments_and_crlf() {
        let out = collect(sse_data(
            "p".into(),
            chunks(&[
                b": keep-alive\n\ndata: {\"a\"",
                b":1}\r\n\r\nevent: x\ndata: line1\ndata: line2\n\n",
                b"data: [DONE]\n\n",
            ]),
        ))
        .await;
        assert_eq!(out, ["{\"a\":1}", "line1\nline2", "[DONE]"]);
    }

    #[tokio::test]
    async fn sse_handles_multibyte_character_split_between_chunks() {
        let text = "data: h\u{e9}llo\n\n".as_bytes();
        let (a, b) = text.split_at(8); // splits inside the two-byte character
        let out = collect(sse_data("p".into(), chunks(&[a, b]))).await;
        assert_eq!(out, ["h\u{e9}llo"]);
    }

    #[tokio::test]
    async fn sse_delivers_last_event_without_trailing_blank_line() {
        let out = collect(sse_data("p".into(), chunks(&[b"data: tail\n"]))).await;
        assert_eq!(out, ["tail"]);
    }

    #[tokio::test]
    async fn ndjson_splits_lines_and_skips_blanks() {
        let out = collect(ndjson_lines(
            "p".into(),
            chunks(&[b"{\"a\":1}\n\n{\"b\"", b":2}\n{\"c\":3}"]),
        ))
        .await;
        assert_eq!(out, ["{\"a\":1}", "{\"b\":2}", "{\"c\":3}"]);
    }
}
