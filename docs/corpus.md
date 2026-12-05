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
