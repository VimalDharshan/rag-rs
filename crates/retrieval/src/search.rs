use crate::StoreError;
use crate::keyword::{Fields, build_schema, register_tokenizers};
use crate::vector::QdrantStore;
use qdrant_client::qdrant::{Condition, Filter, QueryPointsBuilder, ScoredPoint};
use rag_core::{ChunkId, DocumentId, Hit};
use std::future::Future;
use std::path::Path;
use tantivy::collector::TopDocs;
use tantivy::query::{BooleanQuery, Occur, Query, QueryParser, TermQuery};
use tantivy::schema::{IndexRecordOption, Value};
use tantivy::{Index, IndexReader, ReloadPolicy, TantivyDocument, Term};

/// Nearest-neighbour search. `groups` are the caller's groups: only chunks whose ACL shares at
/// least one group are eligible, and the restriction is part of the index query itself. An empty
/// `groups` matches nothing.
pub trait VectorSearch: Send + Sync {
    fn search(
        &self,
        vector: Vec<f32>,
        groups: &[String],
        limit: usize,
    ) -> impl Future<Output = Result<Vec<Hit>, StoreError>> + Send;
}

/// Retrieval through a knowledge graph: entities found in the query, a few hops of relations,
/// and the chunks linked to the entities reached. Same ACL contract as [`VectorSearch`]: only
/// chunks (and relations) the groups may read take part, and that is part of the graph query.
pub trait GraphSearch: Send + Sync {
    fn search<'a>(
        &'a self,
        query: &'a str,
        groups: &'a [String],
        limit: usize,
    ) -> futures::future::BoxFuture<'a, Result<Vec<Hit>, StoreError>>;
}

/// BM25 keyword search with the same ACL semantics as [`VectorSearch`].
pub trait KeywordSearch: Send + Sync {
    fn search(&self, query: &str, groups: &[String], limit: usize) -> Result<Vec<Hit>, StoreError>;

    /// The indexed chunks among `ids` that the groups may read, in any order. Used to check
    /// results from a store that can fall behind ingestion.
    fn fetch(&self, ids: &[ChunkId], groups: &[String]) -> Result<Vec<Hit>, StoreError>;
}

fn qerr(e: impl std::fmt::Display) -> StoreError {
    StoreError::Qdrant(e.to_string())
}

impl VectorSearch for QdrantStore {
    async fn search(
        &self,
        vector: Vec<f32>,
        groups: &[String],
        limit: usize,
    ) -> Result<Vec<Hit>, StoreError> {
        if groups.is_empty() {
            return Ok(Vec::new());
        }
        let filter = if rag_core::mutation::off("acl_off") {
            Filter::default()
        } else {
            Filter::must([Condition::matches("acl_groups", groups.to_vec())])
        };
        let response = self
            .client()
            .query(
                QueryPointsBuilder::new(self.collection())
                    .query(vector)
                    .filter(filter)
                    .limit(limit as u64)
                    .with_payload(true),
            )
            .await
            .map_err(qerr)?;
        response.result.into_iter().map(hit_from_point).collect()
    }
}

fn hit_from_point(point: ScoredPoint) -> Result<Hit, StoreError> {
    let payload =
        serde_json::to_value(&point.payload).map_err(|e| StoreError::Payload(e.to_string()))?;
    let text = |key: &str| payload.get(key).and_then(|v| v.as_str()).map(str::to_owned);
    let malformed = |key: &str| StoreError::Malformed(format!("point payload lacks `{key}`"));
    Ok(Hit {
        chunk_id: text("chunk_id")
            .and_then(|s| ChunkId::parse(&s))
            .ok_or_else(|| malformed("chunk_id"))?,
        doc_id: text("doc_id")
            .and_then(|s| DocumentId::parse(&s))
            .ok_or_else(|| malformed("doc_id"))?,
        source: text("source").ok_or_else(|| malformed("source"))?,
        title: text("title"),
        section: text("section"),
        page: payload
            .get("page")
            .and_then(serde_json::Value::as_u64)
            .map(|p| p as u32),
        page_end: payload
            .get("page_end")
            .and_then(serde_json::Value::as_u64)
            .map(|p| p as u32),
        version: text("content_hash"),
        modified: None,
        text: text("text").ok_or_else(|| malformed("text"))?,
        score: point.score,
    })
}

/// Read-only BM25 search over the on-disk tantivy index. Does not take the writer lock.
pub struct TantivySearcher {
    index: Index,
    reader: IndexReader,
    fields: Fields,
}

fn terr(e: impl std::fmt::Display) -> StoreError {
    StoreError::Tantivy(e.to_string())
}

impl TantivySearcher {
    pub fn open(dir: &Path) -> Result<Self, StoreError> {
        let index = Index::open_in_dir(dir).map_err(terr)?;
        register_tokenizers(&index);
        let reader = index
            .reader_builder()
            .reload_policy(ReloadPolicy::OnCommitWithDelay)
            .try_into()
            .map_err(terr)?;
        let (_, fields) = build_schema();
        Ok(Self {
            index,
            reader,
            fields,
        })
    }

    fn acl_query(&self, groups: &[String]) -> Box<dyn Query> {
        if rag_core::mutation::off("acl_off") {
            return Box::new(tantivy::query::AllQuery);
        }
        let clauses = groups
            .iter()
            .map(|g| {
                let term = Term::from_field_text(self.fields.acl_groups, g);
                (
                    Occur::Should,
                    Box::new(TermQuery::new(term, IndexRecordOption::Basic)) as Box<dyn Query>,
                )
            })
            .collect();
        Box::new(BooleanQuery::new(clauses))
    }
}

/// Replaces everything except letters, digits and whitespace with spaces, so natural-language
/// questions (question marks, quotes, colons, hyphens) cannot be read as query syntax.
fn sanitize(query: &str) -> String {
    query
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect()
}

impl TantivySearcher {
    fn hit(
        &self,
        searcher: &tantivy::Searcher,
        addr: tantivy::DocAddress,
        score: f32,
    ) -> Result<Hit, StoreError> {
        let f = self.fields;
        let doc: TantivyDocument = searcher.doc(addr).map_err(terr)?;
        let get = |field| {
            doc.get_first(field)
                .and_then(|v| v.as_str())
                .map(str::to_owned)
        };
        let malformed = |name: &str| StoreError::Malformed(format!("doc lacks `{name}`"));
        Ok(Hit {
            chunk_id: get(f.chunk_id)
                .and_then(|s| ChunkId::parse(&s))
                .ok_or_else(|| malformed("chunk_id"))?,
            doc_id: get(f.doc_id)
                .and_then(|s| DocumentId::parse(&s))
                .ok_or_else(|| malformed("doc_id"))?,
            source: get(f.source).ok_or_else(|| malformed("source"))?,
            title: get(f.title),
            section: get(f.section),
            page: doc
                .get_first(f.page)
                .and_then(|v| v.as_u64())
                .map(|p| p as u32),
            page_end: doc
                .get_all(f.page)
                .filter_map(|v| v.as_u64())
                .max()
                .map(|p| p as u32),
            version: get(f.content_hash),
            modified: None,
            text: get(f.text).ok_or_else(|| malformed("text"))?,
            score,
        })
    }
}

impl KeywordSearch for TantivySearcher {
    fn search(&self, query: &str, groups: &[String], limit: usize) -> Result<Vec<Hit>, StoreError> {
        let cleaned = sanitize(query);
        if groups.is_empty() || cleaned.trim().is_empty() {
            return Ok(Vec::new());
        }
        let f = self.fields;
        let parser = QueryParser::for_index(&self.index, vec![f.text, f.title, f.section]);
        let (text_query, _ignored) = parser.parse_query_lenient(&cleaned);
        // Both clauses are required: the text query ranks, the ACL clause filters.
        let combined = BooleanQuery::new(vec![
            (Occur::Must, text_query),
            (Occur::Must, self.acl_query(groups)),
        ]);
        let searcher = self.reader.searcher();
        let top = searcher
            .search(
                &combined,
                &TopDocs::with_limit(limit.max(1)).order_by_score(),
            )
            .map_err(terr)?;
        top.into_iter()
            .map(|(score, addr)| self.hit(&searcher, addr, score))
            .collect()
    }

    fn fetch(&self, ids: &[ChunkId], groups: &[String]) -> Result<Vec<Hit>, StoreError> {
        if groups.is_empty() {
            return Ok(Vec::new());
        }
        let searcher = self.reader.searcher();
        let mut hits = Vec::new();
        for id in ids {
            let term = Term::from_field_text(self.fields.chunk_id, &id.to_string());
            let query = BooleanQuery::new(vec![
                (
                    Occur::Must,
                    Box::new(TermQuery::new(term, IndexRecordOption::Basic)) as Box<dyn Query>,
                ),
                (Occur::Must, self.acl_query(groups)),
            ]);
            let found = searcher
                .search(&query, &TopDocs::with_limit(1).order_by_score())
                .map_err(terr)?;
            for (score, addr) in found {
                hits.push(self.hit(&searcher, addr, score)?);
            }
        }
        Ok(hits)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keyword::{KeywordWriter, TantivyWriter};
    use rag_core::{Chunk, ChunkMeta};

    fn chunk(doc: &str, text: &str, groups: &[&str]) -> Chunk {
        let id = DocumentId::from_source(doc);
        Chunk {
            id: ChunkId::new(id, 0),
            doc_id: id,
            index: 0,
            text: text.into(),
            meta: ChunkMeta {
                source: doc.into(),
                title: None,
                page: None,
                page_end: None,
                section: Some("Sec".into()),
                acl_groups: groups.iter().map(|s| s.to_string()).collect(),
                content_hash: "h".into(),
            },
        }
    }

    fn fixture() -> (tempfile::TempDir, TantivySearcher) {
        let dir = tempfile::tempdir().unwrap();
        {
            let mut w = TantivyWriter::open(dir.path()).unwrap();
            for c in [
                chunk(
                    "pub.md",
                    "Refunds are issued within thirty days.",
                    &["public"],
                ),
                chunk(
                    "eng.md",
                    "Refunds for incidents need the commander.",
                    &["engineering"],
                ),
                chunk(
                    "both.md",
                    "Refund tooling is shared by staff.",
                    &["public", "staff"],
                ),
                chunk("nobody.md", "Refund secrets with no groups.", &[]),
            ] {
                let doc = c.doc_id;
                w.replace_document(doc, &[c]).unwrap();
            }
            w.commit().unwrap();
        }
        let s = TantivySearcher::open(dir.path()).unwrap();
        (dir, s)
    }

    fn sources(hits: &[Hit]) -> Vec<&str> {
        let mut v: Vec<&str> = hits.iter().map(|h| h.source.as_str()).collect();
        v.sort();
        v
    }

    #[test]
    fn acl_is_part_of_the_query() {
        let (_d, s) = fixture();
        let g = |gs: &[&str]| gs.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let public = s.search("refund", &g(&["public"]), 10).unwrap();
        assert_eq!(sources(&public), ["both.md", "pub.md"]);
        let eng = s.search("refund", &g(&["engineering"]), 10).unwrap();
        assert_eq!(sources(&eng), ["eng.md"]);
        let multi = s
            .search("refund", &g(&["public", "engineering"]), 10)
            .unwrap();
        assert_eq!(sources(&multi), ["both.md", "eng.md", "pub.md"]);
    }

    #[test]
    fn no_groups_and_unknown_groups_see_nothing() {
        let (_d, s) = fixture();
        assert!(s.search("refund", &[], 10).unwrap().is_empty());
        assert!(
            s.search("refund", &["other".into()], 10)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn natural_language_punctuation_does_not_break_parsing() {
        let (_d, s) = fixture();
        let hits = s
            .search(
                "How do I get a refund? (within \"30\" days: AND OR -x)",
                &["public".into()],
                10,
            )
            .unwrap();
        assert!(!hits.is_empty());
        assert!(s.search("???", &["public".into()], 10).unwrap().is_empty());
    }

    #[test]
    fn stop_words_in_questions_do_not_match_titles() {
        let dir = tempfile::tempdir().unwrap();
        {
            let mut w = TantivyWriter::open(dir.path()).unwrap();
            // A chunk titled like a question opener, with nothing relevant in its body...
            let mut off_topic = chunk(
                "what-is.md",
                "Memory is allocated on the heap.",
                &["public"],
            );
            off_topic.meta.title = Some("What Is Ownership".into());
            off_topic.meta.section = Some("What Is Ownership".into());
            // ...and the chunk that actually answers.
            let on_topic = chunk(
                "answer.md",
                "A future is awaited with the await keyword.",
                &["public"],
            );
            for c in [off_topic, on_topic] {
                let doc = c.doc_id;
                w.replace_document(doc, &[c]).unwrap();
            }
            w.commit().unwrap();
        }
        let s = TantivySearcher::open(dir.path()).unwrap();
        let hits = s
            .search(
                "What does the await keyword do and what is a future?",
                &["public".into()],
                5,
            )
            .unwrap();
        assert_eq!(hits[0].source, "answer.md");
    }

    #[test]
    fn hit_carries_metadata() {
        let (_d, s) = fixture();
        let h = &s.search("thirty", &["public".into()], 5).unwrap()[0];
        assert_eq!(h.source, "pub.md");
        assert_eq!(h.section.as_deref(), Some("Sec"));
        assert!(h.score > 0.0);
    }
}
