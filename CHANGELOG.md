# Changelog

## 0.1.0 (2026-12-06)

- Ingestion: Markdown and text loaders, token-based chunking, local embeddings, Qdrant and
  tantivy indexes, incremental re-indexing by content hash.
- Retrieval: vector, BM25, hybrid (RRF) and reranked modes, permissions enforced inside the
  index queries, evaluation harness with golden questions.
- Answers: provider trait with OpenAI-compatible and Ollama backends, retries, timeouts and
  fallback; context budget, validated citations, one typed tool, bounded loop; streaming
  `/query` over SSE with cancellation on disconnect.
- Governance: API keys mapped to groups, per-key rate limits, request limits, Prometheus
  metrics, per-stage tracing spans, prompt-injection and permission safety cases.
- Optional knowledge graph (Neo4j) with validated extraction. It did not improve retrieval on the
  sample corpus; see the README.
