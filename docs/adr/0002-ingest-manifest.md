# 0002: A file manifest tracks what is indexed

Status: accepted for phase 1; revisit if ingest needs several writers or lineage queries

## Decision
`data/manifest.json` maps each source to a fingerprint (file hash, chunk settings, embedding
model) and the ACL groups last applied. Ingest skips a document when its fingerprint and groups
match; if only the groups differ it updates them in place (see ADR 0003). The manifest is written
last, after both indexes are updated.

## Why
- Incremental re-indexing needs no database in phase 1.
- Because the manifest is written last and writes to the indexes are idempotent (delete by
  document id, then insert), a crash mid-run is repaired by running ingest again.
- Before skipping anything, ingest compares the manifest's chunk count with Qdrant and tantivy,
  and re-indexes everything on a mismatch, so a wiped index is not mistaken for "up to date".

## Trade-offs
- One corpus root per data directory; two ingest processes cannot run concurrently.
- Lineage and ACL administration would want a real database in a deployment with several
  writers; this project does not have one.
