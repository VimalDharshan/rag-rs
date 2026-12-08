use crate::IngestError;
use crate::loader::{LoadedDocument, SourceKind};
use pulldown_cmark::{Event, Parser, Tag, TagEnd};
use rag_core::{Chunk, ChunkId, ChunkMeta, ChunkStrategy, ChunkUnit, DocumentId};
use rag_embed::Tokenizer;
use text_splitter::{Characters, ChunkConfig, MarkdownSplitter, TextSplitter};

/// Splits documents into chunks of at most `size` units that overlap by up to `overlap` units,
/// where a unit is a character or a token of the embedding model's tokenizer. Markdown is split
/// along its structure (headings, paragraphs, code blocks) before falling back to sentences and
/// words; plain text uses the same fallback levels.
pub struct Chunker {
    splitters: Splitters,
    description: String,
}

enum Splitters {
    Chars {
        markdown: MarkdownSplitter<Characters>,
        text: TextSplitter<Characters>,
    },
    Tokens {
        markdown: Box<MarkdownSplitter<Tokenizer>>,
        text: Box<TextSplitter<Tokenizer>>,
    },
    /// Fixed windows of `size` units advancing by `size - overlap`. Units are tokens when there
    /// is a tokenizer, characters otherwise.
    Window {
        tokenizer: Option<Box<Tokenizer>>,
        size: usize,
        overlap: usize,
    },
}

struct Heading {
    offset: usize,
    path: String,
}

impl Chunker {
    /// Splits by characters. Works with any embedder.
    pub fn by_chars(size: usize, overlap: usize) -> Result<Self, IngestError> {
        let config = || config(size, overlap);
        Ok(Self {
            splitters: Splitters::Chars {
                markdown: MarkdownSplitter::new(config()?),
                text: TextSplitter::new(config()?),
            },
            description: format!("chars:{size}:{overlap}"),
        })
    }

    /// Splits by tokens counted with `tokenizer` (use the embedding model's own, with truncation
    /// disabled). `max_tokens` is the model's input limit; `size` must leave room for the two
    /// special tokens the model adds around every input.
    pub fn by_tokens(
        size: usize,
        overlap: usize,
        tokenizer: Tokenizer,
        max_tokens: Option<usize>,
    ) -> Result<Self, IngestError> {
        if let Some(max) = max_tokens
            && size + 2 > max
        {
            return Err(IngestError::ChunkConfig(format!(
                "chunk size {size} tokens does not fit the model limit of {max}                  (2 tokens are reserved for special tokens)"
            )));
        }
        let config = || config(size, overlap);
        Ok(Self {
            splitters: Splitters::Tokens {
                markdown: Box::new(MarkdownSplitter::new(
                    config()?.with_sizer(tokenizer.clone()),
                )),
                text: Box::new(TextSplitter::new(config()?.with_sizer(tokenizer))),
            },
            description: format!("tokens:{size}:{overlap}"),
        })
    }

    /// Fixed windows over the whole text, blind to headings, paragraphs and words. Counts tokens
    /// of `tokenizer` if given, else characters.
    pub fn window(
        size: usize,
        overlap: usize,
        tokenizer: Option<Tokenizer>,
    ) -> Result<Self, IngestError> {
        if size == 0 || overlap >= size {
            return Err(IngestError::ChunkConfig(format!(
                "overlap {overlap} must be smaller than chunk size {size}"
            )));
        }
        let unit = if tokenizer.is_some() {
            "tokens"
        } else {
            "chars"
        };
        Ok(Self {
            splitters: Splitters::Window {
                tokenizer: tokenizer.map(Box::new),
                size,
                overlap,
            },
            description: format!("window-{unit}:{size}:{overlap}"),
        })
    }

    /// Builds a chunker for `strategy` and `unit`. `tokenizer` and `max_tokens` come from the embedder and are
    /// required for [`ChunkUnit::Tokens`].
    pub fn from_settings(
        strategy: ChunkStrategy,
        unit: ChunkUnit,
        size: usize,
        overlap: usize,
        tokenizer: Option<Tokenizer>,
        max_tokens: Option<usize>,
    ) -> Result<Self, IngestError> {
        let tokenizer = match unit {
            ChunkUnit::Chars => None,
            ChunkUnit::Tokens => Some(tokenizer.ok_or_else(|| {
                IngestError::ChunkConfig(
                    "this embedder has no tokenizer; set chunk_unit = \"chars\"".into(),
                )
            })?),
        };
        match (strategy, tokenizer) {
            (ChunkStrategy::Structure, None) => Self::by_chars(size, overlap),
            (ChunkStrategy::Structure, Some(t)) => Self::by_tokens(size, overlap, t, max_tokens),
            (ChunkStrategy::Window, t) => {
                if t.is_some() && max_tokens.is_some_and(|max| size + 2 > max) {
                    return Err(IngestError::ChunkConfig(format!(
                        "chunk size {size} tokens does not fit the model limit"
                    )));
                }
                Self::window(size, overlap, t)
            }
        }
    }

    /// Short description such as `tokens:256:32`; part of every document fingerprint, so
    /// changing it re-indexes.
    pub fn description(&self) -> &str {
        &self.description
    }

    /// Builds the chunks of one document, stamping each with the source, ACL groups and content
    /// hash, and with the heading path in force where the chunk's content starts.
    pub fn chunk(
        &self,
        doc_id: DocumentId,
        doc: &LoadedDocument,
        source: &str,
        acl_groups: &[String],
        content_hash: &str,
    ) -> Vec<Chunk> {
        let markdown = doc.kind == SourceKind::Markdown;
        let structured = !matches!(self.splitters, Splitters::Window { .. });
        let headings = match &doc.pdf {
            _ if !structured => Vec::new(),
            Some(layout) => layout
                .headings
                .iter()
                .map(|(offset, path)| Heading {
                    offset: *offset,
                    path: path.clone(),
                })
                .collect(),
            None if markdown => headings(&doc.body),
            None => Vec::new(),
        };
        let body = doc.body.as_str();
        let pieces: Vec<(usize, &str)> = match (&self.splitters, markdown) {
            (Splitters::Chars { markdown: s, .. }, true) => s.chunk_indices(body).collect(),
            (Splitters::Chars { text: s, .. }, false) => s.chunk_indices(body).collect(),
            (Splitters::Tokens { markdown: s, .. }, true) => s.chunk_indices(body).collect(),
            (Splitters::Tokens { text: s, .. }, false) => s.chunk_indices(body).collect(),
            (
                Splitters::Window {
                    tokenizer,
                    size,
                    overlap,
                },
                _,
            ) => windows(body, tokenizer.as_deref(), *size, *overlap),
        };

        let mut chunks = Vec::with_capacity(pieces.len());
        // Byte offset where the previous chunk ended: where this chunk's own content begins once
        // its overlap with the previous chunk is discounted.
        let mut prev_end = 0;
        for (offset, text) in pieces {
            if text.trim().is_empty() {
                continue;
            }
            let index = chunks.len() as u32;
            // Label by where the chunk's own content starts, not its overlap with the previous
            // chunk, so a chunk that begins in the tail of section A but is mostly section B is
            // filed under B.
            let end = offset + text.len();
            let probe = if index == 0 {
                offset
            } else {
                prev_end.clamp(offset, end.saturating_sub(1))
            };
            prev_end = end;
            let section = headings
                .iter()
                .take_while(|h| h.offset <= probe)
                .last()
                .map(|h| h.path.clone());
            let page_of = |at: usize| {
                let layout = doc.pdf.as_ref()?;
                let after = layout.pages.partition_point(|(start, _)| *start <= at);
                layout.pages.get(after.checked_sub(1)?).map(|(_, n)| *n)
            };
            let page = page_of(offset);
            let page_end = page_of(end.saturating_sub(1));
            // A PDF without a usable outline is still labelled by where the text is.
            let section =
                section.or_else(|| page.filter(|_| structured).map(|n| format!("page {n}")));
            chunks.push(Chunk {
                id: ChunkId::new(doc_id, index),
                doc_id,
                index,
                text: text.to_owned(),
                meta: ChunkMeta {
                    source: source.to_owned(),
                    title: doc.title.clone(),
                    page,
                    page_end,
                    section,
                    acl_groups: acl_groups.to_vec(),
                    content_hash: content_hash.to_owned(),
                },
            });
        }
        chunks
    }
}

fn config(size: usize, overlap: usize) -> Result<ChunkConfig<Characters>, IngestError> {
    ChunkConfig::new(size)
        .with_overlap(overlap)
        .map_err(|e| IngestError::ChunkConfig(e.to_string()))
}

/// Cuts `body` into windows of `size` units, each starting `size - overlap` units after the
/// previous one. A unit is a token's byte span (or a character without a tokenizer), so a window
/// may start or end in the middle of a sentence or a word.
fn windows<'a>(
    body: &'a str,
    tokenizer: Option<&Tokenizer>,
    size: usize,
    overlap: usize,
) -> Vec<(usize, &'a str)> {
    let spans: Vec<(usize, usize)> = match tokenizer {
        // Encoding a `&str` cannot fail for the word-piece models used here; if it ever does,
        // the document yields no chunks and the warning says why.
        Some(t) => match t.encode(body, false) {
            Ok(encoding) => encoding
                .get_offsets()
                .iter()
                .copied()
                .filter(|(start, end)| end > start)
                .collect(),
            Err(error) => {
                tracing::warn!(%error, "tokenizing failed; document not chunked");
                Vec::new()
            }
        },
        None => body
            .char_indices()
            .map(|(i, c)| (i, i + c.len_utf8()))
            .collect(),
    };
    let mut out = Vec::new();
    let mut first = 0;
    while first < spans.len() {
        let last = (first + size).min(spans.len()) - 1;
        if let Some(text) = body.get(spans[first].0..spans[last].1) {
            out.push((spans[first].0, text));
        }
        if last + 1 == spans.len() {
            break;
        }
        first += size - overlap;
    }
    out
}

/// Heading start offsets with their full path ("Install > Windows").
fn headings(body: &str) -> Vec<Heading> {
    let mut out = Vec::new();
    let mut stack: Vec<(u8, String)> = Vec::new();
    let mut current: Option<(usize, u8, String)> = None;
    for (event, range) in Parser::new(body).into_offset_iter() {
        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                current = Some((range.start, level as u8, String::new()));
            }
            Event::Text(t) | Event::Code(t) => {
                if let Some((_, _, text)) = current.as_mut() {
                    text.push_str(&t);
                }
            }
            Event::End(TagEnd::Heading(_)) => {
                if let Some((offset, level, text)) = current.take() {
                    while stack.last().is_some_and(|(l, _)| *l >= level) {
                        stack.pop();
                    }
                    stack.push((level, text.trim().to_owned()));
                    let path = stack
                        .iter()
                        .map(|(_, t)| t.as_str())
                        .collect::<Vec<_>>()
                        .join(" > ");
                    out.push(Heading { offset, path });
                }
            }
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loader::load;
    use std::path::Path;

    fn doc(kind: SourceKind, text: &str) -> LoadedDocument {
        load(Path::new("t.md"), kind, text.as_bytes()).unwrap()
    }

    fn run(chunker: &Chunker, d: &LoadedDocument) -> Vec<Chunk> {
        chunker.chunk(
            DocumentId::from_source("t.md"),
            d,
            "t.md",
            &["public".into()],
            "hash",
        )
    }

    #[test]
    fn rejects_overlap_not_smaller_than_size() {
        assert!(Chunker::by_chars(100, 100).is_err());
        assert!(Chunker::by_chars(100, 99).is_ok());
    }

    #[test]
    fn consecutive_chunks_overlap_and_respect_size() {
        let words: Vec<String> = (0..400).map(|i| format!("word{i}")).collect();
        let d = doc(SourceKind::PlainText, &words.join(" "));
        let chunks = run(&Chunker::by_chars(200, 50).unwrap(), &d);
        assert!(chunks.len() > 3);
        for c in &chunks {
            assert!(c.text.chars().count() <= 200, "chunk too long");
        }
        for pair in chunks.windows(2) {
            // The last word of the earlier chunk's tail must reappear at the start of the next.
            let tail: Vec<&str> = pair[0].text.split(' ').rev().take(2).collect();
            assert!(
                pair[1].text.contains(tail[0]) || pair[1].text.contains(tail[1]),
                "no overlap between {:?} and {:?}",
                pair[0].text,
                pair[1].text
            );
        }
        let ids: Vec<u32> = chunks.iter().map(|c| c.index).collect();
        assert_eq!(ids, (0..chunks.len() as u32).collect::<Vec<_>>());
    }

    #[test]
    fn markdown_chunks_carry_heading_path() {
        let text = format!(
            "# Guide\n\nintro text\n\n## Install\n\n{}\n\n### Windows\n\n{}\n",
            "install words ".repeat(20),
            "windows words ".repeat(20)
        );
        let chunks = run(
            &Chunker::by_chars(150, 0).unwrap(),
            &doc(SourceKind::Markdown, &text),
        );
        let sections: Vec<_> = chunks.iter().map(|c| c.meta.section.clone()).collect();
        assert!(
            sections.contains(&Some("Guide > Install".into())),
            "{sections:?}"
        );
        assert!(
            sections.contains(&Some("Guide > Install > Windows".into())),
            "{sections:?}"
        );
    }

    #[test]
    fn empty_input_yields_no_chunks_and_metadata_is_copied() {
        let c = Chunker::by_chars(100, 10).unwrap();
        assert!(run(&c, &doc(SourceKind::PlainText, "  \n ")).is_empty());
        let chunks = run(&c, &doc(SourceKind::PlainText, "hello world"));
        assert_eq!(chunks[0].meta.acl_groups, vec!["public".to_string()]);
        assert_eq!(chunks[0].meta.content_hash, "hash");
        assert_eq!(chunks[0].meta.source, "t.md");
    }

    /// One token per whitespace-separated word, so token counts are easy to reason about.
    fn word_tokenizer() -> Tokenizer {
        use tokenizers::models::wordlevel::WordLevel;
        use tokenizers::pre_tokenizers::whitespace::WhitespaceSplit;
        let model = WordLevel::builder()
            .vocab([("[UNK]".to_string(), 0)].into_iter().collect())
            .unk_token("[UNK]".into())
            .build()
            .unwrap();
        let mut t = Tokenizer::new(model);
        t.with_pre_tokenizer(Some(WhitespaceSplit));
        t
    }

    #[test]
    fn token_chunks_respect_token_budget_and_overlap() {
        let words: Vec<String> = (0..300).map(|i| format!("w{i}")).collect();
        let d = doc(SourceKind::PlainText, &words.join(" "));
        let chunker = Chunker::by_tokens(40, 8, word_tokenizer(), Some(512)).unwrap();
        assert_eq!(chunker.description(), "tokens:40:8");
        let chunks = run(&chunker, &d);
        assert!(chunks.len() >= 7, "got {} chunks", chunks.len());
        for c in &chunks {
            let n = c.text.split_whitespace().count();
            assert!(n <= 40, "chunk has {n} tokens");
        }
        for pair in chunks.windows(2) {
            let last = pair[0].text.split_whitespace().last().unwrap();
            assert!(
                pair[1].text.split_whitespace().take(10).any(|w| w == last),
                "no token overlap"
            );
        }
    }

    #[test]
    fn token_size_must_fit_model_limit_and_tokenizer_is_required() {
        assert!(Chunker::by_tokens(511, 0, word_tokenizer(), Some(512)).is_err());
        assert!(Chunker::by_tokens(510, 0, word_tokenizer(), Some(512)).is_ok());
        let s = ChunkStrategy::Structure;
        let r = Chunker::from_settings(s, ChunkUnit::Tokens, 100, 10, None, None);
        assert!(matches!(r, Err(IngestError::ChunkConfig(_))));
        assert!(Chunker::from_settings(s, ChunkUnit::Chars, 100, 10, None, None).is_ok());
    }

    #[test]
    fn window_chunks_are_exact_overlapping_windows_without_sections() {
        let words: Vec<String> = (0..100).map(|i| format!("w{i}")).collect();
        let text = format!(
            "# Title\n\n{}\n\n## Part\n\n{}\n",
            words[..50].join(" "),
            words[50..].join(" ")
        );
        let d = doc(SourceKind::Markdown, &text);
        let chunker = Chunker::window(30, 5, Some(word_tokenizer())).unwrap();
        assert_eq!(chunker.description(), "window-tokens:30:5");
        let chunks = run(&chunker, &d);

        let all: Vec<&str> = d.body.split_whitespace().collect();
        for (i, c) in chunks.iter().enumerate() {
            let got: Vec<&str> = c.text.split_whitespace().collect();
            let from = i * 25;
            let to = (from + 30).min(all.len());
            assert_eq!(got, all[from..to], "window {i}");
            assert_eq!(c.meta.section, None, "windows carry no heading path");
        }
        assert_eq!(chunks.len(), (all.len() - 30).div_ceil(25) + 1);
        // The heading is just text inside a window; it does not force a boundary.
        assert!(chunks.iter().any(|c| c.text.contains("w49\n\n## Part")));
    }

    #[test]
    fn window_chunks_by_chars_handle_multibyte_text_and_bad_settings() {
        let d = doc(SourceKind::PlainText, &"é".repeat(25));
        let chunks = run(&Chunker::window(10, 2, None).unwrap(), &d);
        let lengths: Vec<usize> = chunks.iter().map(|c| c.text.chars().count()).collect();
        assert_eq!(lengths, vec![10, 10, 9]);
        assert!(Chunker::window(10, 10, None).is_err());
        assert!(Chunker::window(0, 0, None).is_err());
    }
}
