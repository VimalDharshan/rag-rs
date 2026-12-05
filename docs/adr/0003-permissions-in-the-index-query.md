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
- ACL groups are part of each document's ingest fingerprint, so changing a document's groups
  re-indexes it.

## Testing
- Unit tests assert the tantivy query respects groups, including empty and unknown groups.
- The retriever test asserts the groups reach both searchers.
- The evaluation has forbidden-source cases and reports the leak count per mode.

## Limits
- Group membership is passed in by the caller. Authenticating a user and mapping them to
  groups is a later phase.
- Updating a document's groups requires re-ingesting it; there is no live ACL update.
