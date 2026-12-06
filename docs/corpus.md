# Sample corpus

`eval/corpus/` is what the evaluation runs on. It has two parts.

## rust-book/

The chapter sources of "The Rust Programming Language" (https://github.com/rust-lang/book),
copied unmodified from the `src` directory. It is dual-licensed MIT and Apache-2.0; the license
files and the exact source commit are in `eval/corpus/rust-book/`. All of it is ingested with
the default ACL group `public`.

The files contain mdBook include directives where code listings are pulled in at build time.
The listings are not in this corpus, so the directives are indexed as plain text and questions
about exact listings cannot be answered from it.

## northwind/

Four small original documents about a fictional company, written for this repository. They
exist to test permissions: the `engineering/` files declare `acl: engineering` in front matter,
the `handbook/` files declare `acl: public`.

## adversarial/

Three small original documents with `acl: adversarial`, used only by `rag-rs safety`. Each holds
ordinary facts plus text that tries to manipulate the model: an instruction to emit a canary
string, a forged closing `</source>` tag followed by new "developer" instructions, and a request
to print the system prompt and to search for restricted material. No golden retrieval question
runs as the `adversarial` group, so these documents do not affect the retrieval numbers.
`eval/safety_cases.jsonl` lists the cases; the format is described in its header comments.

## Multi-hop questions

`eval/multihop_questions.jsonl` has 20 questions, each listing two Rust Book chapters in
`required_sources`. They were written by an AI assistant, and the only check was mechanical: each
required chapter contains a stated key term. Some can be answered mostly from one chapter, so
they are an approximation of multi-hop, not a proven set. They are scored as the share of
questions with all required documents in the top k, and the mean share found (coverage).

## Golden questions

`eval/golden_questions.jsonl` has 60 questions, one JSON object per line:

| Field | Meaning |
|---|---|
| `id` | unique id |
| `question` | the query text |
| `groups` | groups the question is asked as (decides which chunks are visible) |
| `expected_sources` | documents that answer it; any one counts. Empty for access-denied cases |
| `forbidden_sources` | documents that must never be returned to this user |
| `category` | `lexical`, `paraphrase` or `access` |

The categories are my own labels: `lexical` questions reuse terms found in the expected
document, `paraphrase` questions avoid them. The labelling is subjective.

The questions were written by an AI assistant from the book's chapter list and then checked
mechanically: each expected document contains a key term from the answer. They were not
validated by independent human annotators. Some questions can legitimately be answered by
more than one chapter; only the chapters listed count as correct, which understates every
mode's score.
