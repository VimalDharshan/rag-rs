# 0004: A small provider trait, with reliability as a wrapper

Status: accepted

## Decision
`rag-llm` defines one trait, `Provider::stream(ChatRequest) -> Stream<Event>`, where an event is
text, a complete tool call, or a final `Done` with the finish reason and token usage. Two
backends implement it: an OpenAI-compatible client (chat completions with SSE) and Ollama's
native `/api/chat` (newline-delimited JSON). Timeouts and retries live in a `Reliable` wrapper
and ordering lives in a `Fallback` chain, so a backend only knows how to talk to one API.

## Why
- Most hosted providers, Gemini included, expose an OpenAI-compatible endpoint, so one client
  covers many of them by changing the base URL. Ollama's native API is used separately because
  its tool-call and streaming formats differ (arguments arrive as objects, not string
  fragments).
- Cancellation is dropping the stream. Nothing else is needed to stop an in-flight request,
  which is what makes client-disconnect cancellation work end to end.
- Retrying is only safe before the first event has been delivered. After that, the caller has
  already received part of an answer, so errors are passed on instead of silently restarting.

## Rules
- Retry on connection errors, timeouts, 408, 429 and 5xx, with exponential backoff, jitter and
  the server's `Retry-After` when present. Do not retry other 4xx errors, and do not retry quota
  exhaustion reported in a 429 body.
- Bounds: a first-event timeout, an idle timeout between events, and a retry count.
- A stream that ends without its terminator (`[DONE]`, or `done: true`) is an error, not a
  complete answer.
- Error bodies are truncated and never include the request URL, so keys in URLs or headers do
  not reach logs. API keys have a redacting `Debug`.

## Testing
Mock servers that emit the documented wire formats cover text, fragmented tool calls, usage,
truncation, retry, no-retry on 401, fallback and stalls. The hosted path was also run against
the live Gemini endpoint. The Ollama path has not run against a real Ollama.

## Limits
- No response caching, no cost accounting and no per-provider rate limiting yet.
- Fallback changes the model mid-session of a deployment, so answers can differ in style and
  quality when it triggers. Which backend answered is not yet reported to the client.
