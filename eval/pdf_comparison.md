# PDF ingestion compared with the Markdown originals

The sample corpus's 119 Markdown files were rendered to PDF with reportlab
(`eval/tools/make_pdf_corpus.py`), once with headings as bookmarks and once without. Every page has
a running header and a page number. Each variant went into its own Qdrant collection and keyword
index and ran the same 60 golden questions (document names changed from `.md` to `.pdf`).

**These are generated, single-column, clean PDFs. They show what is lost when structure is read
back from a well-behaved PDF. Real PDFs do worse; see [Real PDFs](#real-pdfs).**

## Retrieval

| Mode | Corpus | Hit@1 | Hit@5 | MRR@10 | Leaks |
|---|---|---|---|---|---|
| vector | Markdown | 0.860 | 1.000 | 0.922 | 0 |
| vector | PDF with outline | 0.860 | 1.000 | 0.925 | 0 |
| vector | PDF without outline | 0.860 | 1.000 | 0.925 | 0 |
| vector | PDF, font-size headings (removed) | 0.860 | 1.000 | 0.925 | 0 |
| bm25 | Markdown | 0.772 | 0.860 | 0.818 | 0 |
| bm25 | PDF with outline | 0.737 | 0.895 | 0.810 | 0 |
| bm25 | PDF without outline | 0.737 | 0.947 | 0.816 | 0 |
| bm25 | PDF, font-size headings (removed) | 0.772 | 0.877 | 0.822 | 0 |
| hybrid | Markdown | 0.895 | 0.965 | 0.922 | 0 |
| hybrid | PDF with outline | 0.877 | 0.965 | 0.916 | 0 |
| hybrid | PDF without outline | 0.842 | 0.982 | 0.901 | 0 |
| hybrid | PDF, font-size headings (removed) | 0.842 | 0.982 | 0.897 | 0 |
| hybrid+rerank | Markdown | 0.842 | 0.965 | 0.898 | 0 |
| hybrid+rerank | PDF with outline | 0.825 | 0.982 | 0.898 | 0 |
| hybrid+rerank | PDF without outline | 0.842 | 0.982 | 0.904 | 0 |
| hybrid+rerank | PDF, font-size headings (removed) | 0.842 | 0.982 | 0.905 | 0 |

Chunk counts: Markdown 1735, PDF with outline 1553, PDF without outline 1544.
PDFs are split as plain text, so code blocks and headings no longer force chunk boundaries.

## Heading paths

The Markdown was cut into pieces of about 60 characters, each located in the PDF text and the two
heading paths compared (`cargo run -p rag-ingest --example pdf_headings`). 21,243 pieces were
located; 7,868 (27%) were too short or not found, and are not scored.

| PDF variant | Exact path match |
|---|---|
| with outline | 95.1% |
| without outline | 0.2% (sections are `page N`; the matches are text with no heading) |
| without outline, font-size detector | 95.7% |

## Reading

- With a clean PDF, retrieval is close to Markdown. Vector search is the same. BM25 and hybrid
  lose a little at Hit@1 (hybrid 0.877 with outline and 0.842 without, against 0.895): one to
  three questions of 57. Hit@5 and MRR@10 move in both directions. None of this is a clear gap.
- Having an outline barely changes retrieval on this set. What it changes is the label on a
  chunk: a heading path instead of a page number.
- Leaks were 0 in every mode and variant, with groups supplied by `.acl` files.

## Why the font-size detector was left out

It matched heading paths very well on these PDFs, but did not measurably improve retrieval
(hybrid MRR@10 0.897 against 0.901 without it; BM25 0.822 against 0.816). Its heading match is also
flattering: the generator gives every heading level its own clean font size, which is the easy
case. Without real documents to test it on, it was removed. Anyone who needs section labels from
PDFs without bookmarks should not count on this release.

## Robustness

Checked with small generated fixtures (`crates/ingest/tests/pdf.rs`): a password-protected file
and an image-only file are skipped with a reason, an owner-restricted file with an empty password
is read, truncated and garbage input returns an error without panicking.

Known problems:
- **Headers and footers stay in short documents.** Removal needs at least three pages; all 46
  one- and two-page corpus PDFs kept their running header, and it was removed from the other 73.
- **Hyphenation:** a word split at a line end is rejoined, so a real compound broken at its hyphen
  loses the hyphen.
- **Columns and tables** are not reconstructed; text comes in the order the file draws it.

## Real PDFs

Four US government PDFs, downloaded on 2026-12-08 and read by hand in samples. No questions were
asked of them, so this says nothing about retrieval quality. None crashed or was skipped.

| File | Pages | Outline entries used | What goes wrong |
|---|---|---|---|
| [NIST SP 800-63B](https://nvlpubs.nist.gov/nistpubs/SpecialPublications/NIST.SP.800-63b.pdf) | 80 | 120 | Sideways margin notice comes out a few letters per line |
| [IRS Publication 501](https://www.irs.gov/pub/irs-pdf/p501.pdf) | 31 | 66 | Printer's footer, outside the visible page, stays on all 31 pages |
| [IRS Form W-9](https://www.irs.gov/pub/irs-pdf/fw9.pdf) | 6 | 0 | Sideways labels come out one letter per line |
| [US Constitution, H. Doc. 110-50](https://www.govinfo.gov/content/pkg/CDOC-110hdoc50/pdf/CDOC-110hdoc50.pdf) | 85 | 0 | Printer's stamps and footnotes mixed into the text |

- **Rotated text is the worst problem.** Lines of three bytes or fewer are 62% of all lines in the
  NIST file (about 4% of its characters) and 35% in the Constitution (1%). This noise is indexed.
- **Text that a viewer does not show is indexed.** Publication 501 draws a proofing slug outside
  the page. The same would apply to deliberately hidden text.
- **Header and footer removal is weak.** It looks only at the first and last two lines in drawing
  order. The off-page text pushes the Publication 501 footer out of that range. The Constitution's
  `VerDate` printer stamp is drawn mid-stream and stays on 83 of 85 pages, and its running header
  stays on 10 pages.
- **Footnotes** in the Constitution come out above the body text of their page, which can split a
  sentence that runs across pages.
- **Words hyphenated across a page break** are not rejoined; rejoining works within a page.
- **Outline placement is less exact than on generated PDFs.** The heading's position matched its
  title text for 90 of 120 NIST entries and 62 of 66 in Publication 501. Some NIST sections start
  too early, so their chunks can carry the wrong heading.
- **Tables** lose their columns: in Publication 501's filing table, a row such as "65 or older"
  no longer says which filing status it belongs to.
- **Columns:** the two-column pages sampled in Publication 501 and Form W-9 read in order.
- Files with no outline fall back to `page N` sections.

Only Form W-9 (141 KB) is kept in the repository as a fixture; the others are linked above.

## Limits

60 questions (57 answerable) on one corpus; one question is about 1.8 points of Hit@k. Scoring is
by document, so it does not check page numbers or whether the returned chunk reads well. Page
numbers were checked only on a three-page fixture. No significance test.

## Setup

- Date (UTC): 2026-12-08 04:49
- Machine: windows x86_64, 8 logical cores, AMD64 Family 23 Model 96 Stepping 1, AuthenticAMD
- Chunking `tokens:256:32`; embedding fastembed:BGESmallENV15; reranker fastembed-rerank:JINARerankerV1TurboEn
- Retrieval: 50 candidates per retriever, RRF k = 60, reranker scores the top 20
- Libraries: pdf-extract 0.12.1, lopdf 0.42.0

To reproduce (needs Python with reportlab, and Windows fonts or `FONT_DIR`):

```powershell
python eval/tools/make_pdf_corpus.py eval/corpus data/pdf/outline --outline
$env:RAGRS_DATA_DIR = "data/pdf-run/outline"; $env:RAGRS_QDRANT_COLLECTION = "pdf_cmp_outline"
cargo run --release -p rag-rs -- ingest data/pdf/outline
(Get-Content eval/golden_questions.jsonl) -replace '\.md"', '.pdf"' | Set-Content data/pdf-run/golden_pdf.jsonl
cargo run --release -p rag-rs -- eval --golden data/pdf-run/golden_pdf.jsonl --out data/pdf-run/outline.md
```
