use crate::IngestError;
use crate::pdf;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceKind {
    Markdown,
    PlainText,
    Pdf,
}

impl SourceKind {
    /// Maps a file extension to a loader, or `None` if the format is unsupported.
    pub fn from_path(path: &Path) -> Option<Self> {
        match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "md" | "markdown" => Some(Self::Markdown),
            "txt" => Some(Self::PlainText),
            "pdf" => Some(Self::Pdf),
            _ => None,
        }
    }
}

/// A document decoded to text, with front matter separated from the body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedDocument {
    pub kind: SourceKind,
    pub title: Option<String>,
    /// ACL groups declared in front matter, if any.
    pub acl_groups: Option<Vec<String>>,
    /// Text to chunk, with `\n` line endings and front matter removed.
    pub body: String,
    /// Page and outline positions in `body`; only for PDFs.
    pub pdf: Option<PdfLayout>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfLayout {
    /// (offset in `body`, page number)
    pub pages: Vec<(usize, u32)>,
    /// (offset in `body`, heading path)
    pub headings: Vec<(usize, String)>,
}

/// Decodes raw bytes. `path` is only used in error messages and as a title fallback.
pub fn load(path: &Path, kind: SourceKind, bytes: &[u8]) -> Result<LoadedDocument, IngestError> {
    if kind == SourceKind::Pdf {
        return load_pdf(path, bytes);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| IngestError::NotUtf8 {
        path: path.display().to_string(),
    })?;
    let text = text
        .strip_prefix('\u{feff}')
        .unwrap_or(text)
        .replace("\r\n", "\n");

    // Both formats may start with a front matter block, so access control can be declared on
    // plain text files too.
    let (front, body) = split_front_matter(&text);
    let title = front.title.or_else(|| match kind {
        SourceKind::Markdown => first_h1(body),
        SourceKind::PlainText | SourceKind::Pdf => None,
    });
    let title = title.or_else(|| path.file_stem().map(|s| s.to_string_lossy().into_owned()));
    Ok(LoadedDocument {
        kind,
        title,
        acl_groups: front.acl_groups,
        body: body.to_owned(),
        pdf: None,
    })
}

/// PDFs declare no groups of their own; see [`crate::acl`].
fn load_pdf(path: &Path, bytes: &[u8]) -> Result<LoadedDocument, IngestError> {
    let text = pdf::extract(bytes).map_err(|reason| IngestError::Pdf {
        path: path.display().to_string(),
        reason,
    })?;
    if text.empty_pages > 0 {
        tracing::warn!(
            path = %path.display(),
            pages = text.empty_pages,
            "some PDF pages have no extractable text"
        );
    }
    Ok(LoadedDocument {
        kind: SourceKind::Pdf,
        title: text
            .title
            .or_else(|| path.file_stem().map(|s| s.to_string_lossy().into_owned())),
        acl_groups: None,
        body: text.body,
        pdf: Some(PdfLayout {
            pages: text.pages,
            headings: text.headings,
        }),
    })
}

#[derive(Default)]
struct FrontMatter {
    title: Option<String>,
    acl_groups: Option<Vec<String>>,
}

/// Parses a deliberately small subset of front matter: a leading `---` block of `key: value`
/// lines. Only `title` and `acl` (comma-separated, optionally in brackets) are read. This is not
/// a YAML parser; anything else in the block is ignored.
fn split_front_matter(text: &str) -> (FrontMatter, &str) {
    let Some(rest) = text.strip_prefix("---\n") else {
        return (FrontMatter::default(), text);
    };
    let Some(end) = rest
        .find("\n---\n")
        .map(|i| (i, i + 5))
        .or_else(|| rest.strip_suffix("\n---").map(|r| (r.len(), rest.len())))
    else {
        return (FrontMatter::default(), text);
    };
    let (block, body) = (&rest[..end.0], &rest[end.1..]);
    let mut front = FrontMatter::default();
    for line in block.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        match key.trim() {
            "title" => {
                let v = value.trim_matches(|c| c == '"' || c == '\'');
                if !v.is_empty() {
                    front.title = Some(v.to_owned());
                }
            }
            "acl" | "acl_groups" => {
                let groups: Vec<String> = value
                    .trim_matches(|c| c == '[' || c == ']')
                    .split(',')
                    .map(|g| g.trim().trim_matches(|c| c == '"' || c == '\'').to_owned())
                    .filter(|g| !g.is_empty())
                    .collect();
                if !groups.is_empty() {
                    front.acl_groups = Some(groups);
                }
            }
            _ => {}
        }
    }
    (front, body)
}

fn first_h1(body: &str) -> Option<String> {
    let mut in_fence = false;
    for line in body.lines() {
        if line.trim_start().starts_with("```") {
            in_fence = !in_fence;
        } else if !in_fence
            && let Some(h) = line.strip_prefix("# ")
            && !h.trim().is_empty()
        {
            return Some(h.trim().to_owned());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn md(text: &str) -> LoadedDocument {
        load(
            &PathBuf::from("x/notes.md"),
            SourceKind::Markdown,
            text.as_bytes(),
        )
        .unwrap()
    }

    #[test]
    fn front_matter_is_parsed_and_stripped() {
        let d = md("---\ntitle: \"Guide\"\nacl: [staff, ops]\nother: 1\n---\n# Heading\nbody\n");
        assert_eq!(d.title.as_deref(), Some("Guide"));
        assert_eq!(d.acl_groups, Some(vec!["staff".into(), "ops".into()]));
        assert_eq!(d.body, "# Heading\nbody\n");
    }

    #[test]
    fn title_falls_back_to_h1_then_file_stem() {
        assert_eq!(
            md("# Real Title\ntext").title.as_deref(),
            Some("Real Title")
        );
        assert_eq!(md("no heading").title.as_deref(), Some("notes"));
        assert_eq!(
            md("```\n# not a title\n```\n").title.as_deref(),
            Some("notes")
        );
    }

    #[test]
    fn unterminated_front_matter_is_left_in_body() {
        let d = md("---\ntitle: x\nno end");
        assert!(d.body.starts_with("---"));
        assert_eq!(d.acl_groups, None);
    }

    #[test]
    fn crlf_and_bom_are_normalised() {
        let d = load(
            &PathBuf::from("a.txt"),
            SourceKind::PlainText,
            b"\xef\xbb\xbfone\r\ntwo",
        )
        .unwrap();
        assert_eq!(d.body, "one\ntwo");
    }

    #[test]
    fn plain_text_front_matter_is_honoured() {
        let d = load(
            &PathBuf::from("a.txt"),
            SourceKind::PlainText,
            b"---
acl: engineering
---
secret notes",
        )
        .unwrap();
        assert_eq!(d.acl_groups, Some(vec!["engineering".into()]));
        assert_eq!(d.body, "secret notes");
    }

    #[test]
    fn invalid_utf8_is_an_error() {
        let r = load(
            &PathBuf::from("a.txt"),
            SourceKind::PlainText,
            &[0xff, 0xfe, 0x00],
        );
        assert!(matches!(r, Err(IngestError::NotUtf8 { .. })));
    }

    #[test]
    fn extension_mapping() {
        assert_eq!(
            SourceKind::from_path(Path::new("a.MD")),
            Some(SourceKind::Markdown)
        );
        assert_eq!(
            SourceKind::from_path(Path::new("a.txt")),
            Some(SourceKind::PlainText)
        );
        assert_eq!(
            SourceKind::from_path(Path::new("a.PDF")),
            Some(SourceKind::Pdf)
        );
        assert_eq!(SourceKind::from_path(Path::new("a.docx")), None);
    }
}
