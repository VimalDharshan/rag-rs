# Security policy

rag-rs is a reference implementation, not a hardened product. Read the README "Limitations"
section before exposing it to anyone you do not trust.

## Reporting a vulnerability

Please do not open a public issue for a security problem. Use GitHub's private vulnerability
reporting on this repository ("Security" tab, "Report a vulnerability"). Include what you did,
what you expected and what happened. Reports are handled on a best-effort basis.

## What is in scope

- A caller reading chunks, sources or citations outside the groups of their API key.
- Authentication or rate-limit bypass in `rag-api`.
- Secrets reaching logs, metrics or error responses.

## Known gaps (not vulnerabilities to report)

- PDF parsing runs in the ingest process. Parser panics are caught, but a hostile file could still
  exhaust memory or the stack; ingest only PDFs from sources you trust.
- No TLS: run behind a [TLS terminator](docs/usage.md#tls) for anything beyond loopback.
- API keys only; expiry and rotation are manual, and failed logins are not throttled.
- Prompt injection is mitigated (escaped sources, data-only instructions, validated citations)
  but not eliminated; the safety cases in `eval/` are a small sample.
- The compose file uses fixed development password for Neo4j. Change it and do not publish
  that port.
