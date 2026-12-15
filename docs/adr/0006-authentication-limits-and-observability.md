# 0006: Server-side API keys, per-key limits, and metrics behind their own token

Status: accepted

## Decision
- A caller proves who they are with an API key. The key maps to a user id and a set of groups
  stored on the server, and those groups become the principal that retrieval filters on. A
  request has no way to name its own groups.
- Keys are random 256-bit strings. Only a blake3 hash is stored, and lookup compares digests in
  constant time.
- Every key has a token-bucket rate limit. Queries in flight are capped globally. Bodies and
  questions have size limits.
- `/metrics` is off unless a separate token is configured, and an API key does not open it.
- Stages (embed, vector search, keyword search, fuse, rerank, model connect) run inside tracing
  spans and feed a latency histogram.

## Why
- The permission model from ADR 0003 is only as strong as the identity feeding it. A header the
  caller writes themselves moves the trust problem to the client.
- A fast hash is acceptable for high-entropy random keys; it would not be for passwords.
- Metrics name internal stages and volumes, so they should not be readable by every user.

## Rules
- Missing, malformed, wrong-scheme and unknown keys all return the same 401.
- Upstream error details stay in the server log and never reach the client.
- Authentication is checked before the rate limit, which is checked before the body is parsed.

## Testing
Integration tests over real HTTP cover: 401 cases including a spoofed groups header, a restricted
chunk never appearing in sources or citations even when the model cites its number, 429 with
`Retry-After`, 503 and slot release after a disconnect, and the metrics token. Answer-level cases
(`rag-rs safety`) run against a live model.

## Limits
- No JWT and no built-in TLS. Key expiry, key rotation and optional OpenTelemetry export were added
  in 0.2.0.
- Failed logins are not rate limited, so key guessing is only bounded by their length.
- Cost is tokens times prices you configure; the server does not know current provider prices.
- The rate limiter and the concurrency cap are in memory and per process, so two servers would allow
  twice as much.
