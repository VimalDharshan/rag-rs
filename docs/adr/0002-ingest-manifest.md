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

## Embedding cache

`data/embeddings.json` maps a hash of (embedding model id, exact chunk text) to its vector, and
records which keys each document uses. A re-indexed document embeds only the texts that are
missing. Vectors no indexed document uses are dropped at the end of a run. The file holds no text
and no access groups. If it is missing, fails its checksum or was written for another model, ingest
embeds everything. `--force` reuses it; `--reset` deletes it.

Measured on 2026-12-08 with `BGESmallENV15` and 256-token chunks on a copy of the sample corpus:
one insertion per run, each starting from the unedited document. Cells are chunks embedded out of
the chunks the edited document has; without the cache it is all of them. "Top" is the first prose
paragraph, "middle" the middle one, "end" the last one.

Default (`structure`) chunker:

| Document (chunks) | One sentence: top / middle / end | About 150 tokens: top / middle / end |
|---|---|---|
| appendix-06-translation (5) | 1/5, 1/5, 1/5 | 2/5, 2/5, 2/5 |
| appendix-03-derivable-traits (12) | 1/12, 3/13, 1/12 | 3/13, 2/13, 3/14 |
| appendix-02-operators (25) | 1/25, 2/26, 1/25 | 1/25, 2/26, 2/26 |
| ch02-00-guessing-game-tutorial (59) | 1/59, 1/59, 1/59 | 4/62, 3/60, 3/61 |

`window` chunker, where the documents of each size differ because it chunks differently:

| Document (chunks) | One sentence: top / middle / end | About 150 tokens: top / middle / end |
|---|---|---|
| ch07-01-packages-and-crates (5) | 5/5, 3/5, 2/5 | 5/5, 3/5, 2/5 |
| ch03-01-variables-and-mutability (12) | 12/12, 7/12, 2/12 | 12/12, 7/12, 2/12 |
| ch13-01-closures (25) | 25/25, 14/25, 1/25 | 26/26, 15/26, 2/26 |
| ch02-00-guessing-game-tutorial (50) | 50/50, 30/50, 3/50 | 51/51, 31/51, 4/51 |

With fixed windows every boundary after an edit moves, so an edit near the top gets nothing from
the cache. The structure-aware chunker restarts at headings, which is why its cost stayed small.
These are insertions in Markdown with frequent headings; long text without headings was not
measured and is likely to sit closer to the window numbers.

Limits: documents indexed before the cache existed have no entries, so their first edit embeds
all of them. The file is JSON rewritten whole (5.6 MB for 1,735 chunks), which would not suit a
large corpus.

## Trade-offs
- One corpus root per data directory; two ingest processes cannot run concurrently.
- Lineage and ACL administration would want a real database in a deployment with several
  writers; this project does not have one.
