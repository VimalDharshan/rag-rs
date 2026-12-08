//! PDF extraction against small fixtures (generated with reportlab; their text is made up).

use rag_core::DocumentId;
use rag_ingest::loader::{SourceKind, load};
use rag_ingest::pdf::{PdfSkip, extract};
use rag_ingest::{Chunker, IngestError};
use std::path::Path;

fn fixture(name: &str) -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/pdf")
        .join(name);
    std::fs::read(path).unwrap()
}

#[test]
fn outline_gives_heading_paths_and_every_chunk_has_its_pages() {
    let doc = load(
        Path::new("outline.pdf"),
        SourceKind::Pdf,
        &fixture("outline.pdf"),
    )
    .unwrap();
    assert!(
        !doc.body.contains("Acme internal"),
        "running header removed"
    );
    assert!(!doc.body.contains("Page 2"), "page number removed");
    assert!(doc.body.contains("hyphenated ending"), "{}", doc.body);

    let chunks = Chunker::by_chars(90, 0).unwrap().chunk(
        DocumentId::from_source("outline.pdf"),
        &doc,
        "outline.pdf",
        &["public".into()],
        "h",
    );
    for c in &chunks {
        assert!(
            c.meta.page.is_some() && c.meta.page_end >= c.meta.page,
            "{c:?}"
        );
    }
    let travel = chunks.iter().find(|c| c.text.contains("zebra2")).unwrap();
    assert_eq!(travel.meta.section.as_deref(), Some("Expenses > Travel"));
    assert_eq!(travel.meta.page, Some(2));
}

#[test]
fn without_an_outline_the_section_is_the_page() {
    let doc = load(
        Path::new("restricted.pdf"),
        SourceKind::Pdf,
        &fixture("restricted.pdf"),
    )
    .unwrap();
    let chunks = Chunker::by_chars(200, 0).unwrap().chunk(
        DocumentId::from_source("r.pdf"),
        &doc,
        "r.pdf",
        &[],
        "h",
    );
    assert_eq!(chunks[0].meta.section.as_deref(), Some("page 1"));
}

#[test]
fn scanned_encrypted_and_truncated_files_are_skipped_not_panics() {
    assert_eq!(extract(&fixture("scanned.pdf")), Err(PdfSkip::NoText));
    assert_eq!(extract(&fixture("encrypted.pdf")), Err(PdfSkip::Encrypted));
    let whole = fixture("outline.pdf");
    // Every truncation must return, whatever it returns.
    for end in (0..whole.len()).step_by(97) {
        let _ = extract(&whole[..end]);
    }
    let r = load(Path::new("x.pdf"), SourceKind::Pdf, b"%PDF-1.4 garbage");
    assert!(matches!(r, Err(IngestError::Pdf { .. })));
}

/// A real US government form (public domain), as published by the IRS.
#[test]
fn a_real_form_without_an_outline_is_read_with_page_numbers() {
    let text = extract(&fixture("irs-fw9.pdf")).unwrap();
    assert_eq!(text.pages.len(), 6);
    assert!(text.headings.is_empty());
    assert!(text.body.contains("Request for Taxpayer"));
    assert!(text.body.contains("backup withholding"));
}
