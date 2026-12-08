use crate::StoreError;
use rag_core::{Chunk, DocumentId};
use std::path::Path;
use tantivy::collector::DocSetCollector;
use tantivy::directory::MmapDirectory;
use tantivy::query::TermQuery;
use tantivy::schema::{
    Field, INDEXED, IndexRecordOption, STORED, STRING, Schema, TextFieldIndexing, TextOptions,
};
use tantivy::tokenizer::{
    Language, LowerCaser, SimpleTokenizer, Stemmer, StopWordFilter, TextAnalyzer,
};
use tantivy::{Index, IndexWriter, ReloadPolicy, TantivyDocument, Term};

/// Name of the analyzer used for searchable text: lowercase, split on non-alphanumerics, drop
/// English stop words, English stemming ("refunds" and "refund" share a term).
///
/// Stop words matter for questions: without removing them, "what" and "is" match the short
/// title and section fields (where they are rare) and outrank the chunks that answer the
/// question.
pub(crate) const TEXT_ANALYZER: &str = "en_stem";

/// Tokenizers are not stored in the index, so every opener must register them.
pub(crate) fn register_tokenizers(index: &Index) {
    let builder = TextAnalyzer::builder(SimpleTokenizer::default())
        .filter(LowerCaser)
        .dynamic();
    let builder = match StopWordFilter::new(Language::English) {
        Some(stop) => builder.filter_dynamic(stop),
        None => builder,
    };
    let analyzer = builder
        .filter_dynamic(Stemmer::new(Language::English))
        .build();
    index.tokenizers().register(TEXT_ANALYZER, analyzer);
}

fn searchable_text() -> TextOptions {
    TextOptions::default()
        .set_indexing_options(
            TextFieldIndexing::default()
                .set_tokenizer(TEXT_ANALYZER)
                .set_index_option(IndexRecordOption::WithFreqsAndPositions),
        )
        .set_stored()
}

/// Write side of the keyword (BM25) index.
pub trait KeywordWriter {
    /// Queues removal of the document's chunks and addition of the new ones. Not visible to
    /// readers until `commit`.
    fn replace_document(&mut self, doc_id: DocumentId, chunks: &[Chunk]) -> Result<(), StoreError>;
    fn remove_document(&mut self, doc_id: DocumentId);
    /// Queues a rewrite of the document's committed chunks with new ACL groups, reusing the
    /// stored text. Returns how many chunks were rewritten (zero if the document is not in the
    /// committed index).
    fn update_acl(
        &mut self,
        doc_id: DocumentId,
        acl_groups: &[String],
    ) -> Result<usize, StoreError>;
    fn commit(&mut self) -> Result<(), StoreError>;
    /// Number of committed (searchable) chunks.
    fn committed_chunks(&self) -> Result<u64, StoreError>;
}

/// Field handles for the keyword index schema.
#[derive(Clone, Copy)]
pub struct Fields {
    pub chunk_id: Field,
    pub doc_id: Field,
    pub chunk_index: Field,
    pub source: Field,
    pub title: Field,
    pub section: Field,
    pub page: Field,
    pub acl_groups: Field,
    pub content_hash: Field,
    pub text: Field,
}

pub fn build_schema() -> (Schema, Fields) {
    let mut b = Schema::builder();
    let fields = Fields {
        chunk_id: b.add_text_field("chunk_id", STRING | STORED),
        doc_id: b.add_text_field("doc_id", STRING | STORED),
        chunk_index: b.add_u64_field("chunk_index", INDEXED | STORED),
        source: b.add_text_field("source", STRING | STORED),
        title: b.add_text_field("title", searchable_text()),
        section: b.add_text_field("section", searchable_text()),
        page: b.add_u64_field("page", INDEXED | STORED),
        // Raw (untokenized) so a group name matches exactly; multi-valued.
        acl_groups: b.add_text_field("acl_groups", STRING | STORED),
        content_hash: b.add_text_field("content_hash", STRING | STORED),
        text: b.add_text_field("text", searchable_text()),
    };
    (b.build(), fields)
}

fn err(e: impl std::fmt::Display) -> StoreError {
    StoreError::Tantivy(e.to_string())
}

/// Single-process writer over an on-disk tantivy index. Holds tantivy's writer lock for its
/// lifetime, so only one ingest can run against a data directory at a time.
pub struct TantivyWriter {
    index: Index,
    writer: IndexWriter,
    fields: Fields,
}

impl TantivyWriter {
    pub fn open(dir: &Path) -> Result<Self, StoreError> {
        std::fs::create_dir_all(dir).map_err(err)?;
        let (schema, fields) = build_schema();
        let index =
            Index::open_or_create(MmapDirectory::open(dir).map_err(err)?, schema).map_err(err)?;
        register_tokenizers(&index);
        let writer = index.writer(50_000_000).map_err(err)?;
        Ok(Self {
            index,
            writer,
            fields,
        })
    }

    /// Drops every document (committed on the next `commit`).
    pub fn clear(&mut self) -> Result<(), StoreError> {
        self.writer.delete_all_documents().map_err(err)?;
        Ok(())
    }
}

impl KeywordWriter for TantivyWriter {
    fn replace_document(&mut self, doc_id: DocumentId, chunks: &[Chunk]) -> Result<(), StoreError> {
        self.remove_document(doc_id);
        let f = self.fields;
        for chunk in chunks {
            let mut doc = TantivyDocument::default();
            doc.add_text(f.chunk_id, chunk.id.to_string());
            doc.add_text(f.doc_id, chunk.doc_id.to_string());
            doc.add_u64(f.chunk_index, u64::from(chunk.index));
            doc.add_text(f.source, &chunk.meta.source);
            if let Some(title) = &chunk.meta.title {
                doc.add_text(f.title, title);
            }
            if let Some(section) = &chunk.meta.section {
                doc.add_text(f.section, section);
            }
            // The page field holds the first and, if different, the last page.
            if let Some(page) = chunk.meta.page {
                doc.add_u64(f.page, u64::from(page));
                if let Some(end) = chunk.meta.page_end.filter(|end| *end != page) {
                    doc.add_u64(f.page, u64::from(end));
                }
            }
            for group in &chunk.meta.acl_groups {
                doc.add_text(f.acl_groups, group);
            }
            doc.add_text(f.content_hash, &chunk.meta.content_hash);
            doc.add_text(f.text, &chunk.text);
            self.writer.add_document(doc).map_err(err)?;
        }
        Ok(())
    }

    fn remove_document(&mut self, doc_id: DocumentId) {
        self.writer.delete_term(Term::from_field_text(
            self.fields.doc_id,
            &doc_id.to_string(),
        ));
    }

    fn update_acl(
        &mut self,
        doc_id: DocumentId,
        acl_groups: &[String],
    ) -> Result<usize, StoreError> {
        let f = self.fields;
        let reader = self
            .index
            .reader_builder()
            .reload_policy(ReloadPolicy::Manual)
            .try_into()
            .map_err(err)?;
        let searcher = reader.searcher();
        let query = TermQuery::new(
            Term::from_field_text(f.doc_id, &doc_id.to_string()),
            IndexRecordOption::Basic,
        );
        let addresses = searcher.search(&query, &DocSetCollector).map_err(err)?;
        let mut rewritten = Vec::with_capacity(addresses.len());
        for address in addresses {
            let old: TantivyDocument = searcher.doc(address).map_err(err)?;
            let mut doc = TantivyDocument::default();
            for (field, value) in old.field_values() {
                if field != f.acl_groups {
                    doc.add_field_value(field, value);
                }
            }
            for group in acl_groups {
                doc.add_text(f.acl_groups, group);
            }
            rewritten.push(doc);
        }
        if rewritten.is_empty() {
            return Ok(0);
        }
        self.remove_document(doc_id);
        let n = rewritten.len();
        for doc in rewritten {
            self.writer.add_document(doc).map_err(err)?;
        }
        Ok(n)
    }

    fn commit(&mut self) -> Result<(), StoreError> {
        self.writer.commit().map_err(err)?;
        Ok(())
    }

    fn committed_chunks(&self) -> Result<u64, StoreError> {
        let reader = self
            .index
            .reader_builder()
            .reload_policy(ReloadPolicy::Manual)
            .try_into()
            .map_err(err)?;
        Ok(reader.searcher().num_docs())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rag_core::{ChunkId, ChunkMeta};

    fn chunk(doc: DocumentId, index: u32, text: &str) -> Chunk {
        Chunk {
            id: ChunkId::new(doc, index),
            doc_id: doc,
            index,
            text: text.into(),
            meta: ChunkMeta {
                source: "a.md".into(),
                title: Some("A".into()),
                page: None,
                page_end: None,
                section: Some("Intro".into()),
                acl_groups: vec!["public".into(), "staff".into()],
                content_hash: "h".into(),
            },
        }
    }

    #[test]
    fn replace_removes_old_chunks_and_remove_clears_document() {
        let dir = tempfile::tempdir().unwrap();
        let mut w = TantivyWriter::open(dir.path()).unwrap();
        let a = DocumentId::from_source("a.md");
        let b = DocumentId::from_source("b.md");

        w.replace_document(a, &[chunk(a, 0, "one"), chunk(a, 1, "two")])
            .unwrap();
        w.replace_document(b, &[chunk(b, 0, "three")]).unwrap();
        w.commit().unwrap();
        assert_eq!(w.committed_chunks().unwrap(), 3);

        // Replacing with fewer chunks must not leave the stale second chunk behind.
        w.replace_document(a, &[chunk(a, 0, "uno")]).unwrap();
        w.commit().unwrap();
        assert_eq!(w.committed_chunks().unwrap(), 2);

        w.remove_document(b);
        w.commit().unwrap();
        assert_eq!(w.committed_chunks().unwrap(), 1);
    }

    #[test]
    fn update_acl_rewrites_groups_and_keeps_text_and_other_fields() {
        let dir = tempfile::tempdir().unwrap();
        let mut w = TantivyWriter::open(dir.path()).unwrap();
        let a = DocumentId::from_source("a.md");
        let b = DocumentId::from_source("b.md");
        w.replace_document(a, &[chunk(a, 0, "one"), chunk(a, 1, "two")])
            .unwrap();
        w.replace_document(b, &[chunk(b, 0, "three")]).unwrap();
        w.commit().unwrap();

        // Unknown document: nothing to rewrite.
        let c = DocumentId::from_source("c.md");
        assert_eq!(w.update_acl(c, &["x".into()]).unwrap(), 0);

        assert_eq!(w.update_acl(a, &["hr".into()]).unwrap(), 2);
        w.commit().unwrap();
        assert_eq!(w.committed_chunks().unwrap(), 3, "no duplicates, none lost");

        let s = crate::TantivySearcher::open(dir.path()).unwrap();
        use crate::KeywordSearch;
        let hr = s.search("one two", &["hr".into()], 10).unwrap();
        assert_eq!(hr.len(), 2);
        assert!(hr.iter().all(|h| h.title.as_deref() == Some("A")));
        assert!(hr.iter().all(|h| h.section.as_deref() == Some("Intro")));
        assert!(
            s.search("one two", &["public".into()], 10)
                .unwrap()
                .is_empty(),
            "the old groups no longer match"
        );
        let ids = [ChunkId::new(a, 0), ChunkId::new(b, 0), ChunkId::new(c, 0)];
        let sources = |groups: &str| s.fetch(&ids, &[groups.into()]).unwrap();
        assert_eq!(sources("hr")[0].chunk_id, ids[0]);
        assert_eq!(
            sources("public")[0].chunk_id,
            ids[1],
            "fetch applies the ACL"
        );
        assert!(s.fetch(&ids, &[]).unwrap().is_empty());
        // The other document keeps its groups.
        assert_eq!(s.search("three", &["public".into()], 10).unwrap().len(), 1);
    }

    #[test]
    fn index_persists_across_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let a = DocumentId::from_source("a.md");
        {
            let mut w = TantivyWriter::open(dir.path()).unwrap();
            w.replace_document(a, &[chunk(a, 0, "hello")]).unwrap();
            w.commit().unwrap();
        }
        let w = TantivyWriter::open(dir.path()).unwrap();
        assert_eq!(w.committed_chunks().unwrap(), 1);
    }
}
