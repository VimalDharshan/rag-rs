# 0008: PDF extraction with pdf-extract and lopdf

Status: accepted

## Decision
Use `pdf-extract` 0.12.1 for glyph positions and font data, and the `lopdf` 0.42 it re-exports for
the document structure (outline, encryption, metadata). Lines, paragraphs, headers and footers and
heading paths are reconstructed in `crates/ingest/src/pdf.rs`.

## Options

| Option | Licence | Native dependency | Outline and font sizes | Text and reading order |
|---|---|---|---|---|
| lopdf | MIT | none | outline yes (object access); font sizes only by parsing content streams | basic `extract_text`; content-stream order |
| pdf-extract (on lopdf) | MIT | none | outline through lopdf; per-glyph position and size | content-stream order |
| pdfium-render | MIT or Apache-2.0 (Pdfium: BSD-style) | Pdfium library | yes, both | generally regarded as better on difficult files |
| mupdf | AGPL-3.0 | builds MuPDF (C) | yes, both | generally regarded as better on difficult files |

Only `lopdf` and `pdf-extract` were run here. The statements about Pdfium and MuPDF come from
their documentation and general reputation, not from a test in this repository.

## Why
- The project installs as one Rust binary. Pdfium would have to be downloaded or built and shipped
  beside it (a per-platform library the Docker image and every install would carry).
- MuPDF's AGPL would put its terms on anyone distributing or serving this MIT project with it,
  unless they buy a commercial licence.
- `pdf-extract` reports each glyph's position and size, which `lopdf`'s own extraction does not,
  and header removal, paragraphs and heading placement need them.

## What was measured
On 119 PDFs generated from the sample corpus, the share of source words found in the extracted
text was 0.992 for this extractor, for `lopdf`'s `extract_text` and for `pdf-extract`'s plain
text. These PDFs are clean, so this does not separate the options.

## Consequences
- No OCR. Scanned PDFs are skipped.
- No layout analysis: multi-column pages and tables come out in the order the file draws them.
- `pdf-extract` can panic on malformed input; extraction runs under `catch_unwind`. A stack
  overflow or runaway memory use would not be caught, so treat PDFs from untrusted people with
  care.
- Revisit Pdfium behind an optional feature if real documents show poor reading order.

## Headings
Order of preference: the outline, else `page N`. A font-size heading detector was built and
measured, then removed: see `eval/pdf_comparison.md`.
