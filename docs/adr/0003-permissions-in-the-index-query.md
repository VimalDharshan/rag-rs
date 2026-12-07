# 0003: Permissions are enforced inside the index query

Status: accepted

## Decision
The caller's groups are part of every index query: a Qdrant payload filter on `acl_groups` for
vector search, and a required clause on the raw `acl_groups` field for BM25. Nothing is
filtered after retrieval.

## Why
- Filtering after retrieval returns fewer than `k` results unpredictably, and lets restricted
  text reach later stages (fusion, reranking, prompts) where a bug could leak it.
- Both indexes get the same semantics, so hybrid search cannot combine a filtered list with an
  unfiltered one.

## Rules
- A chunk is visible if the caller shares at least one group with it.
- Fail closed: a caller with no groups sees nothing, and a chunk with no groups is visible to no
  one.
- ACL groups are stored in the manifest next to, not inside, the content fingerprint. If a
  document's bytes, chunk settings and embedding model are unchanged but its groups differ, ingest
  updates the groups in place and reports it as an ACL-only update; it does not chunk or embed.
  Group lists are compared as sets.
- In place means: Qdrant `set_payload` on `acl_groups` for every point of the document (selected
  by `doc_id`, vectors kept), and in tantivy a delete plus re-add of the document's chunk
  documents from their stored fields with the new groups (tantivy cannot update a field). If the
  keyword index does not hold the number of chunks the manifest expects, the document is fully
  re-indexed instead.

## Testing
- Unit tests assert the tantivy query respects groups, including empty and unknown groups.
- The retriever test asserts the groups reach both searchers.
- The evaluation has forbidden-source cases and reports the leak count per mode.

## Limits
- Group membership is passed in by the caller. Authenticating a user and mapping them to
  groups is a later phase.
- A group change is applied by running ingest again, not live. Between the Qdrant update and the
  tantivy commit of one run the two indexes can briefly disagree; each is filtered by its own
  groups, so neither shows a chunk to a group it does not list.
- The optional Neo4j graph stores groups too and is built by a separate command; run
  `rag-rs graph build` after an ACL change to refresh it (its per-document hash includes the
  groups, so the document is re-extracted).
- Manifests written before this change are rebuilt once: the fingerprint no longer includes the
  groups, so every document is re-indexed on the first run.
