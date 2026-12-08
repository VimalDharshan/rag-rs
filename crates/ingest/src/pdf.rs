//! Text extraction from PDF files.
//!
//! A PDF stores positioned glyphs, not paragraphs, so everything here is reconstruction: glyphs
//! are grouped into lines, lines repeated at the top or bottom of most pages are dropped as
//! running headers and footers, and the document outline (bookmarks), when there is one, supplies
//! the heading path. Text is kept in content-stream order; columns are not reordered. There is no
//! OCR.

use pdf_extract::{
    Dictionary, Document, MediaBox, Object, OutputDev, OutputError, Transform, output_doc_page,
};
use std::collections::{HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};

/// Part of every PDF's ingest fingerprint: bump it when extraction changes, so PDFs re-index.
pub const EXTRACTOR_VERSION: &str = "pdf-v2";

/// Why a PDF produced no document.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PdfSkip {
    #[error("encrypted with a password")]
    Encrypted,
    #[error("no extractable text (scanned or image-only; OCR is not supported)")]
    NoText,
    #[error("broken or unsupported PDF: {0}")]
    Broken(String),
}

/// Extracted text plus where pages and headings start in it (byte offsets, ascending).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PdfText {
    pub title: Option<String>,
    pub body: String,
    /// (offset, 1-based page number) for every page that has text.
    pub pages: Vec<(usize, u32)>,
    /// (offset, heading path) from the outline; empty when the PDF has none.
    pub headings: Vec<(usize, String)>,
    /// Pages that yielded no text (images, or pages the parser failed on).
    pub empty_pages: usize,
}

#[derive(Debug, Clone)]
struct Line {
    text: String,
    /// Distance from the top of the page, in PDF units.
    y: f64,
    size: f64,
}

#[derive(Default)]
struct Collector {
    height: f64,
    /// The visible page: left, bottom, right, top.
    bounds: Option<(f64, f64, f64, f64)>,
    lines: Vec<Line>,
    last_end: f64,
    /// Whether the last line is of rotated text, and in which direction.
    last_angle: i32,
}

impl OutputDev for Collector {
    fn begin_page(
        &mut self,
        _: u32,
        media_box: &MediaBox,
        _: Option<(f64, f64, f64, f64)>,
    ) -> Result<(), OutputError> {
        self.height = media_box.ury - media_box.lly;
        self.bounds = Some((media_box.llx, media_box.lly, media_box.urx, media_box.ury));
        Ok(())
    }
    fn end_page(&mut self) -> Result<(), OutputError> {
        Ok(())
    }
    fn output_character(
        &mut self,
        trm: &Transform,
        width: f64,
        _: f64,
        font_size: f64,
        char: &str,
    ) -> Result<(), OutputError> {
        // Text placed outside the page is not shown by a viewer (printer's slugs, or text
        // hidden on purpose), so it is not indexed.
        if let Some((left, bottom, right, top)) = self.bounds
            && (trm.m31 < left - 1.0
                || trm.m31 > right + 1.0
                || trm.m32 < bottom - 1.0
                || trm.m32 > top + 1.0)
        {
            return Ok(());
        }
        // Measure along and across the writing direction, so that sideways text forms lines
        // too instead of one line per letter.
        let angle = trm.m12.atan2(trm.m11);
        let (sin, cos) = angle.sin_cos();
        let down = self.height - trm.m32;
        let x = trm.m31 * cos + trm.m32 * sin;
        let y = down * cos + trm.m31 * sin;
        let angle = angle.to_degrees().round() as i32;
        // Side of a square with the area of the transformed em box.
        let scale_x = (trm.m11.powi(2) + trm.m12.powi(2)).sqrt();
        let scale_y = (trm.m21.powi(2) + trm.m22.powi(2)).sqrt();
        let size = font_size * (scale_x * scale_y).sqrt();
        let same_line = self
            .lines
            .last()
            .is_some_and(|l| (l.y - y).abs() <= size.max(l.size) * 0.5)
            && angle == self.last_angle;
        self.last_angle = angle;
        if !same_line {
            self.lines.push(Line {
                text: String::new(),
                y,
                size,
            });
        }
        if let Some(line) = self.lines.last_mut() {
            if same_line && x > self.last_end + size * 0.15 && !line.text.ends_with(' ') {
                line.text.push(' ');
            }
            for c in char.chars() {
                match c {
                    'ﬀ' => line.text.push_str("ff"),
                    'ﬁ' => line.text.push_str("fi"),
                    'ﬂ' => line.text.push_str("fl"),
                    'ﬃ' => line.text.push_str("ffi"),
                    'ﬄ' => line.text.push_str("ffl"),
                    c if c.is_control() => {}
                    c => line.text.push(c),
                }
            }
        }
        self.last_end = x + width * size;
        Ok(())
    }
    fn begin_word(&mut self) -> Result<(), OutputError> {
        Ok(())
    }
    fn end_word(&mut self) -> Result<(), OutputError> {
        Ok(())
    }
    fn end_line(&mut self) -> Result<(), OutputError> {
        Ok(())
    }
}

/// Extracts text, page positions and outline headings. Never panics: a parser panic on a
/// malformed file is reported as [`PdfSkip::Broken`].
pub fn extract(bytes: &[u8]) -> Result<PdfText, PdfSkip> {
    catch_unwind(AssertUnwindSafe(|| extract_inner(bytes)))
        .unwrap_or_else(|_| Err(PdfSkip::Broken("the parser panicked".into())))
}

fn extract_inner(bytes: &[u8]) -> Result<PdfText, PdfSkip> {
    let mut doc = Document::load_mem(bytes).map_err(|e| {
        let message = e.to_string();
        let lower = message.to_ascii_lowercase();
        if lower.contains("password") || lower.contains("decrypt") || lower.contains("encrypt") {
            PdfSkip::Encrypted
        } else {
            PdfSkip::Broken(message)
        }
    })?;
    // Many PDFs are encrypted only to restrict printing or copying and open with an empty
    // password; those are read. Anything else is skipped.
    if doc.is_encrypted() && doc.decrypt("").is_err() {
        return Err(PdfSkip::Encrypted);
    }
    let page_ids = doc.get_pages();
    if page_ids.is_empty() {
        return Err(PdfSkip::Broken("no pages".into()));
    }

    let mut numbers = Vec::new();
    let mut pages: Vec<Vec<Line>> = Vec::new();
    let mut heights = Vec::new();
    for &number in page_ids.keys() {
        let mut collector = Collector::default();
        let ok = catch_unwind(AssertUnwindSafe(|| {
            output_doc_page(&doc, &mut collector, number).is_ok()
        }))
        .unwrap_or(false);
        if !ok {
            collector.lines.clear();
        }
        collector.lines.retain(|l| !l.text.trim().is_empty());
        numbers.push(number);
        heights.push(collector.height);
        pages.push(collector.lines);
    }
    strip_repeated(&mut pages, &heights);

    let visible: usize = pages
        .iter()
        .flatten()
        .map(|l| l.text.chars().filter(|c| !c.is_whitespace()).count())
        .sum();
    if visible < 20 {
        return Err(PdfSkip::NoText);
    }

    let mut body = String::new();
    let mut starts = Vec::new();
    // For each page index, the offset of every line in `body`.
    let mut offsets: Vec<Vec<usize>> = Vec::new();
    for (lines, &number) in pages.iter().zip(&numbers) {
        let mut here = Vec::with_capacity(lines.len());
        if let Some(first) = lines.first() {
            // A word hyphenated across the page break is rejoined, like one across lines.
            if ends_with_split_word(&body) && first.text.starts_with(char::is_lowercase) {
                body.pop();
            } else if !body.is_empty() {
                body.push('\n');
            }
            starts.push((body.len(), number));
        }
        let mut previous: Option<&Line> = None;
        for line in lines {
            let text = line.text.trim_end();
            if let Some(p) = previous {
                if line.y - p.y > p.size.max(line.size) * 1.7 {
                    body.push_str("\n\n");
                } else if ends_with_split_word(&body)
                    && text.chars().next().is_some_and(char::is_lowercase)
                {
                    // Rejoin a word hyphenated at the end of a line. A real compound broken at
                    // its hyphen loses the hyphen; PDF does not record which case it was.
                    body.pop();
                } else {
                    body.push('\n');
                }
            }
            here.push(body.len());
            body.push_str(text);
            previous = Some(line);
        }
        offsets.push(here);
    }

    let headings = outline_headings(&doc, &numbers, &pages, &heights, &offsets, &starts);
    let title = doc
        .trailer
        .get(b"Info")
        .ok()
        .and_then(|o| resolve(&doc, o).as_dict().ok())
        .and_then(|d| d.get(b"Title").ok())
        .and_then(|o| text_string(resolve(&doc, o)))
        .map(|t| t.trim().to_owned())
        .filter(|t| !t.is_empty() && t != "untitled");
    Ok(PdfText {
        title,
        body,
        headings,
        empty_pages: pages.iter().filter(|p| p.is_empty()).count(),
        pages: starts,
    })
}

fn ends_with_split_word(body: &str) -> bool {
    let mut tail = body.chars().rev();
    tail.next() == Some('-') && tail.next().is_some_and(char::is_alphabetic)
}

/// A line's identity for header and footer detection: page numbers differ from page to page, so
/// every run of digits counts as the same thing.
fn signature(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars().filter(|c| !c.is_whitespace()) {
        if !c.is_ascii_digit() {
            out.push(c);
        } else if !out.ends_with('#') {
            out.push('#');
        }
    }
    out
}

/// Which lines of a page are candidates for a header or footer, whatever order the file draws
/// them in: of the two highest, those in the top fifth of the sheet, and of the two lowest, those
/// in the bottom fifth. A short page's last body line is therefore never taken for a footer.
fn edges(page: &[Line], height: f64) -> HashSet<usize> {
    let mut order: Vec<usize> = (0..page.len()).collect();
    order.sort_by(|a, b| page[*a].y.total_cmp(&page[*b].y));
    let headers = order.iter().take(2).filter(|i| page[**i].y < height * 0.2);
    let footers = order
        .iter()
        .rev()
        .take(2)
        .filter(|i| page[**i].y > height * 0.8);
    headers.chain(footers).copied().collect()
}

/// Removes header and footer lines that repeat across pages. A candidate goes when it is on at
/// least two fifths of the pages with text (left and right pages often differ), and on three, or
/// on both pages of a two-page document. A single page offers nothing to compare.
fn strip_repeated(pages: &mut [Vec<Line>], heights: &[f64]) {
    let with_text = pages.iter().filter(|p| !p.is_empty()).count();
    if with_text < 2 {
        return;
    }
    let candidates: Vec<HashSet<usize>> = pages
        .iter()
        .zip(heights)
        .map(|(page, height)| edges(page, *height))
        .collect();
    let mut seen: HashMap<String, usize> = HashMap::new();
    for (page, found) in pages.iter().zip(&candidates) {
        let unique: HashSet<String> = found.iter().map(|i| signature(&page[*i].text)).collect();
        for s in unique {
            *seen.entry(s).or_default() += 1;
        }
    }
    let needed = (with_text * 2).div_ceil(5).max(3.min(with_text));
    for (page, found) in pages.iter_mut().zip(&candidates) {
        let mut i = 0;
        page.retain(|l| {
            let drop =
                found.contains(&i) && seen.get(&signature(&l.text)).is_some_and(|n| *n >= needed);
            i += 1;
            !drop
        });
    }
}

fn resolve<'a>(doc: &'a Document, object: &'a Object) -> &'a Object {
    doc.dereference(object).map_or(object, |(_, o)| o)
}

/// Decodes a PDF text string: UTF-16BE with a byte order mark, otherwise treated as Latin-1,
/// which matches PDFDocEncoding for printable ASCII and Western letters.
fn text_string(object: &Object) -> Option<String> {
    let Object::String(bytes, _) = object else {
        return None;
    };
    Some(match bytes.as_slice() {
        [0xfe, 0xff, rest @ ..] => {
            let units: Vec<u16> = rest
                .as_chunks::<2>()
                .0
                .iter()
                .map(|p| u16::from_be_bytes(*p))
                .collect();
            String::from_utf16_lossy(&units)
        }
        [0xef, 0xbb, 0xbf, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        other => other.iter().map(|&b| char::from(b)).collect(),
    })
}

struct Bookmark {
    level: usize,
    title: String,
    page: u32,
    /// Top of the destination in PDF coordinates (origin bottom left), if it names one.
    top: Option<f64>,
}

/// Walks the outline tree. Entries without a resolvable page are skipped. Bounded, because the
/// links in a damaged file can form a cycle.
fn bookmarks(doc: &Document) -> Vec<Bookmark> {
    let mut out = Vec::new();
    let Some(catalog) = doc.catalog().ok() else {
        return out;
    };
    let page_numbers: HashMap<_, _> = doc.get_pages().into_iter().map(|(n, id)| (id, n)).collect();
    let Some(first) = catalog
        .get(b"Outlines")
        .ok()
        .and_then(|o| resolve(doc, o).as_dict().ok())
        .and_then(|d| d.get(b"First").ok())
    else {
        return out;
    };
    let mut visited = HashSet::new();
    let mut stack = vec![(first.clone(), 1usize)];
    while let Some((reference, level)) = stack.pop() {
        if out.len() >= 10_000 || level > 16 {
            break;
        }
        if let Object::Reference(id) = reference
            && !visited.insert(id)
        {
            continue;
        }
        let Ok(node) = resolve(doc, &reference).as_dict() else {
            continue;
        };
        // Pushed in reverse so that children are visited before the next sibling.
        if let Ok(next) = node.get(b"Next") {
            stack.push((next.clone(), level));
        }
        if let Ok(child) = node.get(b"First") {
            stack.push((child.clone(), level + 1));
        }
        let title = node
            .get(b"Title")
            .ok()
            .and_then(|o| text_string(resolve(doc, o)));
        let destination = destination(doc, catalog, node);
        if let (Some(title), Some(array)) = (title, destination)
            && let Some(Object::Reference(page_id)) = array.first()
            && let Some(&page) = page_numbers.get(page_id)
        {
            let kind = array.get(1).and_then(|o| o.as_name().ok());
            let top = match kind {
                Some(b"XYZ") => array.get(3),
                Some(b"FitH" | b"FitBH") => array.get(2),
                _ => None,
            }
            .and_then(|o| match o {
                Object::Integer(i) => Some(*i as f64),
                Object::Real(r) => Some(f64::from(*r)),
                _ => None,
            });
            out.push(Bookmark {
                level,
                title: title.split_whitespace().collect::<Vec<_>>().join(" "),
                page,
                top,
            });
        }
    }
    out
}

/// The destination array of an outline node: given directly, through a go-to action, or by name.
fn destination(doc: &Document, catalog: &Dictionary, node: &Dictionary) -> Option<Vec<Object>> {
    let raw = node.get(b"Dest").ok().or_else(|| {
        node.get(b"A")
            .ok()
            .and_then(|a| resolve(doc, a).as_dict().ok())
            .and_then(|a| a.get(b"D").ok())
    })?;
    let unwrap = |object: &Object| -> Option<Vec<Object>> {
        match resolve(doc, object) {
            Object::Array(a) => Some(a.clone()),
            Object::Dictionary(d) => resolve(doc, d.get(b"D").ok()?).as_array().ok().cloned(),
            _ => None,
        }
    };
    match resolve(doc, raw) {
        Object::Name(name) => {
            let dests = resolve(doc, catalog.get(b"Dests").ok()?).as_dict().ok()?;
            unwrap(dests.get(name).ok()?)
        }
        Object::String(name, _) => {
            let names = resolve(doc, catalog.get(b"Names").ok()?).as_dict().ok()?;
            let tree = resolve(doc, names.get(b"Dests").ok()?).as_dict().ok()?;
            unwrap(&lookup_name(doc, tree, name, 0)?)
        }
        _ => unwrap(raw),
    }
}

fn lookup_name(doc: &Document, node: &Dictionary, name: &[u8], depth: usize) -> Option<Object> {
    if depth > 16 {
        return None;
    }
    if let Ok(names) = node.get(b"Names")
        && let Ok(pairs) = resolve(doc, names).as_array()
    {
        for pair in pairs.as_chunks::<2>().0 {
            if matches!(resolve(doc, &pair[0]), Object::String(k, _) if k == name) {
                return Some(pair[1].clone());
            }
        }
    }
    let kids = resolve(doc, node.get(b"Kids").ok()?).as_array().ok()?;
    kids.iter().find_map(|kid| {
        let child = resolve(doc, kid).as_dict().ok()?;
        lookup_name(doc, child, name, depth + 1)
    })
}

/// Places each bookmark in the text: at the line on its page that reads like its title, else at
/// the destination's height, else at the top of the page.
fn outline_headings(
    doc: &Document,
    numbers: &[u32],
    pages: &[Vec<Line>],
    heights: &[f64],
    offsets: &[Vec<usize>],
    starts: &[(usize, u32)],
) -> Vec<(usize, String)> {
    let squash = |s: &str| -> String {
        s.chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect()
    };
    let mut path: Vec<(usize, String)> = Vec::new();
    let mut out: Vec<(usize, String)> = Vec::new();
    let mut floor = 0;
    for mark in bookmarks(doc) {
        while path.last().is_some_and(|(level, _)| *level >= mark.level) {
            path.pop();
        }
        path.push((mark.level, mark.title.clone()));
        let Some(index) = numbers.iter().position(|n| *n == mark.page) else {
            continue;
        };
        let wanted = squash(&mark.title);
        let by_title = pages[index]
            .iter()
            .zip(&offsets[index])
            .find(|(line, offset)| {
                let got = squash(&line.text);
                // A long heading wraps, so its first line is a prefix of the title.
                **offset >= floor
                    && !wanted.is_empty()
                    && (got == wanted || (got.len() >= 20 && wanted.starts_with(&got)))
            })
            .map(|(_, offset)| *offset);
        let by_height = || {
            let from_top = heights[index] - mark.top?;
            pages[index]
                .iter()
                .zip(&offsets[index])
                .find(|(line, _)| line.y >= from_top)
                .map(|(_, offset)| *offset)
        };
        let page_start = || {
            starts
                .iter()
                .find(|(_, n)| *n >= mark.page)
                .map(|(offset, _)| *offset)
        };
        let Some(offset) = by_title.or_else(by_height).or_else(page_start) else {
            continue;
        };
        let offset = offset.max(floor);
        floor = offset;
        let joined = path
            .iter()
            .map(|(_, t)| t.as_str())
            .collect::<Vec<_>>()
            .join(" > ");
        out.push((offset, joined));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str, y: f64) -> Line {
        Line {
            text: text.into(),
            y,
            size: 10.0,
        }
    }

    #[test]
    fn running_headers_and_page_numbers_are_removed_but_body_lines_stay() {
        // Drawn out of visual order: the footer comes first in the file.
        let page = |n: usize| {
            vec![
                at(&format!("Page {n} of 12"), 780.0),
                at("My Handbook", 20.0),
                at(&format!("body of page {n} alpha"), 100.0),
                at("shared middle line", 400.0),
                at(&format!("more {}", "y".repeat(n)), 500.0),
                at(&format!("closing {}", "z".repeat(n)), 700.0),
            ]
        };
        for count in [2, 12] {
            let mut pages: Vec<Vec<Line>> = (1..=count).map(page).collect();
            strip_repeated(&mut pages, &vec![800.0; count]);
            for page in &pages {
                let text: Vec<&str> = page.iter().map(|l| l.text.as_str()).collect();
                assert!(!text.contains(&"My Handbook"), "{text:?}");
                assert!(!text.iter().any(|t| t.starts_with("Page ")), "{text:?}");
                assert!(text.contains(&"shared middle line"), "not at an edge");
            }
        }
    }

    #[test]
    fn a_two_page_document_keeps_repeated_lines_away_from_the_margins() {
        let page = || vec![at("Same sentence", 300.0), at("Another one", 500.0)];
        let mut pages = vec![page(), page()];
        strip_repeated(&mut pages, &[800.0, 800.0]);
        assert_eq!(pages[0].len(), 2);
    }

    #[test]
    fn garbage_is_broken_not_a_panic() {
        assert!(matches!(extract(b"not a pdf"), Err(PdfSkip::Broken(_))));
        assert!(extract(b"%PDF-1.7\n1 0 obj << /Type /Catalog").is_err());
        assert!(extract(b"").is_err());
    }
}
