# Demo: a real streamed, cited answer

Captured on 2026-12-06 from `rag-rs serve` (debug build, one Windows machine) against the sample
corpus, with `gemini-3.5-flash-lite` as the hosted model. The responses are unedited except that
`chunk_id` and `doc_id` fields are dropped from the `sources` events and sources are shortened
to their file and section, to keep this readable. Timings are wall-clock from curl.

## 1. A question the public corpus answers

```powershell
Set-Content q.json '{"question":"What does Rust do about null references?"}' -Encoding ascii
curl.exe -N -H "authorization: Bearer <key for group public>" -H "content-type: application/json" --data-binary "@q.json" http://127.0.0.1:8080/query
```

```text
event: sources
data: {"sources": [{"n": 1, "source": "rust-book/ch10-03-lifetime-syntax.md", "section": "Validating References with Lifetimes > Dangling References"}, {"n": 2, "source": "rust-book/ch04-02-references-and-borrowing.md", "section": "References and Borrowing > Dangling References"}, {"n": 3, "source": "rust-book/ch04-02-references-and-borrowing.md", "section": "References and Borrowing > Dangling References"}, {"n": 4, "source": "rust-book/ch20-01-unsafe-rust.md", "section": "Unsafe Rust > Dereferencing a Raw Pointer"}, {"n": 5, "source": "rust-book/ch04-01-what-is-ownership.md", "section": "What Is Ownership? > Memory and Allocation > Variables and Data Interacting with Move"}, {"n": 6, "source": "rust-book/ch04-02-references-and-borrowing.md", "section": "References and Borrowing"}]}

event: token
data: {"text":"Rust does"}

event: token
data: {"text":" not have null values [1]. If you try to use a variable before giving it a value,"}

event: token
data: {"text":" you will get a compile-time error [1]."}

event: citations
data: {"invalid_markers": 0, "sources": [{"n": 1, "source": "rust-book/ch10-03-lifetime-syntax.md", "section": "Validating References with Lifetimes > Dangling References"}]}

event: done
data: {"completion_tokens":33,"prompt_tokens":1849,"steps":1,"stop":"answered"}
```

Total time 2.28 s. The answer is cited and the citation points at a chunk that was in the
prompt, but notice the cited chunk comes from the lifetimes chapter rather than the chapter on
`Option`. Citation checking proves the source existed and was provided; it does not prove it is
the best source or that it supports the claim. That is a known gap (see the README).

## 2. The same question, two different callers

The incident-response runbook is readable only by group `engineering`.

As a caller with group `public` (1.23 s):

```text
event: sources
data: {"sources": [{"n": 1, "source": "rust-book/ch00-00-introduction.md", "section": "Introduction > Who This Book Is For"}, {"n": 2, "source": "rust-book/ch12-01-accepting-command-line-arguments.md", "section": "Accepting Command Line Arguments > The args Function and Invalid Unicode"}, {"n": 3, "source": "rust-book/ch20-05-macros.md", "section": "Macros > Declarative Macros for General Metaprogramming"}, {"n": 4, "source": "rust-book/ch10-01-syntax.md", "section": "Generic Data Types > In Method Definitions"}, {"n": 5, "source": "rust-book/ch03-03-how-functions-work.md", "section": "Functions > Parameters"}, {"n": 6, "source": "rust-book/ch09-03-to-panic-or-not-to-panic.md", "section": "To panic! or Not to panic! > Examples, Prototype Code, and Tests"}]}

event: token
data: {"text":"I"}

event: token
data: {"text":" could not find the answer to your question in the available documents."}

event: citations
data: {"invalid_markers": 0, "sources": []}

event: done
data: {"completion_tokens":14,"prompt_tokens":1427,"steps":1,"stop":"answered"}
```

As a caller with groups `public` and `engineering` (1.08 s):

```text
event: sources
data: {"sources": [{"n": 1, "source": "northwind/engineering/incident-response.md", "section": "Incident response runbook"}, {"n": 2, "source": "rust-book/ch00-00-introduction.md", "section": "Introduction > Who This Book Is For"}, {"n": 3, "source": "rust-book/ch12-01-accepting-command-line-arguments.md", "section": "Accepting Command Line Arguments > The args Function and Invalid Unicode"}, {"n": 4, "source": "rust-book/ch20-05-macros.md", "section": "Macros > Declarative Macros for General Metaprogramming"}, {"n": 5, "source": "rust-book/ch10-01-syntax.md", "section": "Generic Data Types > In Method Definitions"}, {"n": 6, "source": "rust-book/ch03-03-how-functions-work.md", "section": "Functions > Parameters"}]}

event: token
data: {"text":"The first"}

event: token
data: {"text":" responder becomes incident commander until handed over [1]."}

event: citations
data: {"invalid_markers": 0, "sources": [{"n": 1, "source": "northwind/engineering/incident-response.md", "section": "Incident response runbook"}]}

event: done
data: {"completion_tokens":12,"prompt_tokens":1481,"steps":1,"stop":"answered"}
```

The first caller never receives the restricted chunk: it is filtered inside the index queries,
so it is not retrieved, not put in the prompt, and cannot appear in `sources` or `citations`.

## 3. What the server recorded

Per-stage spans for one request (`RAGRS_LOG_SPANS=true`), busy plus idle time:

| Stage | Time |
|---|---|
| embed the question | about 12 ms |
| vector search (Qdrant) | about 44 ms |
| keyword search (tantivy) | about 5 ms |
| fuse (RRF) | under 1 ms |
| whole retrieval step | about 61 ms |
| model connect (until response headers) | about 750 ms |

Prometheus counters after the three requests: 4,757 prompt tokens, 59 completion tokens, three
`answered` requests, mean time to first token 1.24 s.
