//! How often the heading path extracted from a PDF equals the path of the same text in the
//! Markdown it was rendered from.
//!
//!   cargo run -p rag-ingest --example pdf_headings -- eval/corpus data/pdf/outline
//!
//! The Markdown is cut into pieces of about 60 characters, each with its heading path. Each piece
//! is found in the PDF text by its letters and digits, and the PDF's heading path at that point
//! is compared. This measures heading reconstruction, independent of how the PDF is chunked.
//! Pieces that are too short or cannot be found are counted separately.

use rag_core::DocumentId;
use rag_ingest::loader::{SourceKind, load};
use rag_ingest::{Chunker, scan};
use std::error::Error;
use std::path::PathBuf;

fn squash(text: &str) -> String {
    text.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args().skip(1).map(PathBuf::from);
    let (Some(markdown), Some(pdfs)) = (args.next(), args.next()) else {
        return Err("usage: pdf_headings <markdown corpus> <pdf corpus>".into());
    };
    let (mut same, mut leaf, mut different, mut unlocated) = (0, 0, 0, 0);
    for (path, source) in scan(&markdown)? {
        if SourceKind::from_path(&path) != Some(SourceKind::Markdown) {
            continue;
        }
        let md = load(&path, SourceKind::Markdown, &std::fs::read(&path)?)?;
        let pdf_path = pdfs.join(&source).with_extension("pdf");
        let pdf = load(&pdf_path, SourceKind::Pdf, &std::fs::read(&pdf_path)?)?;
        let headings = pdf.pdf.map(|l| l.headings).unwrap_or_default();
        // The PDF text reduced to letters and digits, with each one's offset in the body.
        let (mut text, mut offsets) = (String::new(), Vec::new());
        for (offset, c) in pdf.body.char_indices() {
            if c.is_ascii_alphanumeric() {
                text.push(c.to_ascii_lowercase());
                offsets.push(offset);
            }
        }
        let pieces = Chunker::by_chars(60, 0)?.chunk(
            DocumentId::from_source(&source),
            &md,
            &source,
            &[],
            "",
        );
        // Search forward only, so repeated phrases are matched in order.
        let mut cursor = 0;
        for piece in pieces {
            let probe = squash(&piece.text);
            let found = (probe.len() >= 20)
                .then(|| text[cursor..].find(&probe))
                .flatten();
            let Some(at) = found.map(|i| i + cursor) else {
                unlocated += 1;
                continue;
            };
            cursor = at + probe.len();
            let point = offsets[at + probe.len() / 2];
            let got = headings
                .iter()
                .take_while(|(offset, _)| *offset <= point)
                .last()
                .map(|(_, path)| path.clone());
            let truth = piece.meta.section;
            let last = |s: &Option<String>| {
                s.as_deref()
                    .and_then(|s| s.rsplit(" > ").next())
                    .map(str::to_owned)
            };
            if got == truth {
                same += 1;
            } else if got.is_some() && last(&got) == last(&truth) {
                leaf += 1;
            } else {
                different += 1;
            }
        }
    }
    let located = same + leaf + different;
    println!(
        "located {located}, not located {unlocated}; exact path {same} ({:.1}%), \
         same last heading only {leaf}, different {different}",
        100.0 * f64::from(same) / f64::from(located.max(1))
    );
    Ok(())
}
