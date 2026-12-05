# 0001: Local embeddings behind a trait

Status: accepted

## Decision
Embeddings are produced through an `Embedder` trait. The default implementation runs an ONNX
model in-process with fastembed (`BGESmallENV15`, 384 dimensions). A hosted-API implementation
can be added without touching ingest or retrieval.

## Why
- No API key, per-token cost or network dependency for ingestion.
- Document text never leaves the machine, which matters for permissions-aware search.
- The trait keeps the choice reversible. The model id is part of each document fingerprint, so
  changing the model re-indexes everything.

## Trade-offs
- First run downloads model files from Hugging Face.
- CPU inference is slower than a hosted batch API for large corpora. This has not been measured
  here.
- Hosted models may give better retrieval quality; that is untested in this repository.
