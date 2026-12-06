# 0007: Graph retrieval is optional, validated, and measured against hybrid

Status: accepted, with a negative result on the sample corpus

## Decision
- A model extracts entities and relations from each chunk into typed structs, and validation
  throws away anything the chunk's text does not support. The result is stored in Neo4j with
  links back to chunks.
- Retrieval finds entity names in the question, walks up to two relations, and returns the
  chunks that mention what it reached as one more ranked list for RRF fusion (`hybrid+graph`).
- It lives behind the cargo feature `graph` and is off by default.

## Why
- The plan calls for graph retrieval only if it earns its cost, and says to report it if it does
  not. So it is a separate list in fusion that can be compared to hybrid on the same questions.
- Model output is untrusted. Closed vocabularies for kinds and relations, a requirement that an
  entity name occurs in its chunk, and per-item rejection (with counts) keep one bad item from
  discarding its neighbours and keep hallucinated entities out of the store.

## Permissions
Entities are shared between documents, so the graph could leak the existence of restricted
facts through traversal. Every relation carries the groups of the chunk it came from, the walk
only follows relations the caller may read, and chunk results are filtered on groups in the same
query. A live test covers a restricted chunk that sits on a path between two public ones.

## Result
On 20 AI-written multi-hop questions, hybrid+graph found all required documents in the top 5 for
0.55 of questions, against 0.60 for hybrid and 0.80 for hybrid+rerank. On the 60 ordinary
questions it lowered MRR@10 from 0.922 to 0.850. The graph did not earn its cost here. See the
README for caveats; the sets are small and the extraction is noisy.

## Limits
- Entities are matched by exact normalized name, so paraphrased questions find no seed.
- Extraction cost (about 1.7 million tokens for 1,735 chunks, four passes) and noise are real, and
  one chunk could not be extracted.
- No entity resolution beyond normalization: "Rc<T>" and "reference counting" stay separate.
