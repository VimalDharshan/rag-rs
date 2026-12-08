//! Neo4j storage and graph search.
//!
//! Schema:
//! - `(:Chunk {id, doc_id, source, title, section, page, text, acl_groups})`
//! - `(:Entity {key, name, kind})`, merged across chunks and documents by normalized key
//! - `(:Chunk)-[:MENTIONS]->(:Entity)`
//! - `(:Entity)-[:REL {type, chunk, source, acl_groups}]->(:Entity)`, one per evidence chunk,
//!   carrying that chunk's groups so traversal can skip relations the caller may not read
//! - `(:Doc {source, hash})`, so unchanged documents are not extracted again

use crate::model::{ChunkGraph, normalize};
use futures::future::BoxFuture;
use neo4rs::{Graph, query};
use rag_core::{Chunk, ChunkId, DocumentId, Hit};
use rag_retrieval::{GraphSearch, StoreError};
use std::collections::{BTreeSet, HashMap};

/// Relations followed from a seed entity.
const MAX_HOPS: usize = 2;
/// Longest entity name, in words, looked for in a question.
const MAX_NGRAM: usize = 4;

fn err(e: impl std::fmt::Display) -> StoreError {
    StoreError::Graph(e.to_string())
}

pub struct Neo4jStore {
    graph: Graph,
}

impl Neo4jStore {
    pub async fn connect(uri: &str, user: &str, password: &str) -> Result<Self, StoreError> {
        let graph = Graph::new(uri, user, password).await.map_err(err)?;
        let store = Self { graph };
        store.ensure_schema().await?;
        Ok(store)
    }

    async fn ensure_schema(&self) -> Result<(), StoreError> {
        for q in [
            "CREATE CONSTRAINT chunk_id IF NOT EXISTS FOR (c:Chunk) REQUIRE c.id IS UNIQUE",
            "CREATE CONSTRAINT entity_key IF NOT EXISTS FOR (e:Entity) REQUIRE e.key IS UNIQUE",
            "CREATE CONSTRAINT doc_source IF NOT EXISTS FOR (d:Doc) REQUIRE d.source IS UNIQUE",
            "CREATE INDEX chunk_source IF NOT EXISTS FOR (c:Chunk) ON (c.source)",
        ] {
            self.graph.run(query(q)).await.map_err(err)?;
        }
        Ok(())
    }

    /// The content hash recorded when `source` was last written, if any.
    pub async fn doc_hash(&self, source: &str) -> Result<Option<String>, StoreError> {
        let mut rows = self
            .graph
            .execute(query("MATCH (d:Doc {source: $s}) RETURN d.hash AS hash").param("s", source))
            .await
            .map_err(err)?;
        match rows.next().await.map_err(err)? {
            Some(row) => Ok(row.get::<String>("hash").ok()),
            None => Ok(None),
        }
    }

    /// Replaces everything stored for `source` with these chunks and their graphs.
    pub async fn replace_document(
        &self,
        source: &str,
        hash: &str,
        chunks: &[(Chunk, ChunkGraph)],
    ) -> Result<(), StoreError> {
        let mut txn = self.graph.start_txn().await.map_err(err)?;
        txn.run_queries(delete_queries(source)).await.map_err(err)?;

        for (chunk, graph) in chunks {
            let id = chunk.id.to_string();
            let page = chunk.meta.page.map_or(-1, i64::from);
            let page_end = chunk.meta.page_end.map_or(-1, i64::from);
            txn.run(
                query(
                    "MERGE (c:Chunk {id: $id}) SET c.doc_id = $doc, c.source = $source, \
                     c.title = $title, c.section = $section, c.page = $page, c.text = $text, \
                     c.page_end = $page_end, c.acl_groups = $groups",
                )
                .param("id", id.as_str())
                .param("doc", chunk.doc_id.to_string())
                .param("source", chunk.meta.source.as_str())
                .param("title", chunk.meta.title.clone().unwrap_or_default())
                .param("section", chunk.meta.section.clone().unwrap_or_default())
                .param("page", page)
                .param("page_end", page_end)
                .param("text", chunk.text.as_str())
                .param("groups", chunk.meta.acl_groups.clone()),
            )
            .await
            .map_err(err)?;

            if graph.entities.is_empty() {
                continue;
            }
            let keys: Vec<String> = graph.entities.iter().map(|e| e.key.clone()).collect();
            let names: Vec<String> = graph.entities.iter().map(|e| e.name.clone()).collect();
            let kinds: Vec<String> = graph
                .entities
                .iter()
                .map(|e| e.kind.as_str().to_owned())
                .collect();
            txn.run(
                query(
                    "MATCH (c:Chunk {id: $id}) \
                     UNWIND range(0, size($keys) - 1) AS i \
                     MERGE (e:Entity {key: $keys[i]}) \
                     ON CREATE SET e.name = $names[i], e.kind = $kinds[i] \
                     MERGE (c)-[:MENTIONS]->(e)",
                )
                .param("id", id.as_str())
                .param("keys", keys)
                .param("names", names)
                .param("kinds", kinds),
            )
            .await
            .map_err(err)?;

            if graph.relations.is_empty() {
                continue;
            }
            let src: Vec<String> = graph.relations.iter().map(|r| r.source.clone()).collect();
            let tgt: Vec<String> = graph.relations.iter().map(|r| r.target.clone()).collect();
            let kinds: Vec<String> = graph
                .relations
                .iter()
                .map(|r| r.kind.as_str().to_owned())
                .collect();
            txn.run(
                query(
                    "UNWIND range(0, size($src) - 1) AS i \
                     MATCH (a:Entity {key: $src[i]}), (b:Entity {key: $tgt[i]}) \
                     CREATE (a)-[:REL {type: $kinds[i], chunk: $id, source: $source, \
                     acl_groups: $groups}]->(b)",
                )
                .param("id", id.as_str())
                .param("src", src)
                .param("tgt", tgt)
                .param("kinds", kinds)
                .param("source", source)
                .param("groups", chunk.meta.acl_groups.clone()),
            )
            .await
            .map_err(err)?;
        }

        txn.run(
            query("MERGE (d:Doc {source: $s}) SET d.hash = $h")
                .param("s", source)
                .param("h", hash),
        )
        .await
        .map_err(err)?;
        txn.commit().await.map_err(err)
    }

    /// Removes a document and anything only it supported.
    pub async fn remove_document(&self, source: &str) -> Result<(), StoreError> {
        let mut txn = self.graph.start_txn().await.map_err(err)?;
        txn.run_queries(delete_queries(source)).await.map_err(err)?;
        txn.commit().await.map_err(err)
    }

    /// Sources of every stored document.
    pub async fn sources(&self) -> Result<Vec<String>, StoreError> {
        let mut rows = self
            .graph
            .execute(query("MATCH (d:Doc) RETURN d.source AS s"))
            .await
            .map_err(err)?;
        let mut out = Vec::new();
        while let Some(row) = rows.next().await.map_err(err)? {
            if let Ok(s) = row.get::<String>("s") {
                out.push(s);
            }
        }
        Ok(out)
    }

    /// (chunks, entities, relations) currently stored.
    pub async fn counts(&self) -> Result<(i64, i64, i64), StoreError> {
        let mut rows = self
            .graph
            .execute(query(
                "CALL { MATCH (c:Chunk) RETURN count(c) AS chunks } \
                 CALL { MATCH (e:Entity) RETURN count(e) AS entities } \
                 CALL { MATCH ()-[r:REL]->() RETURN count(r) AS rels } \
                 RETURN chunks, entities, rels",
            ))
            .await
            .map_err(err)?;
        let row = rows
            .next()
            .await
            .map_err(err)?
            .ok_or_else(|| err("no count row"))?;
        Ok((
            row.get("chunks").map_err(err)?,
            row.get("entities").map_err(err)?,
            row.get("rels").map_err(err)?,
        ))
    }

    /// Deletes all graph data.
    pub async fn reset(&self) -> Result<(), StoreError> {
        self.graph
            .run(query("MATCH (n) DETACH DELETE n"))
            .await
            .map_err(err)
    }

    async fn search_graph(
        &self,
        text: &str,
        groups: &[String],
        limit: usize,
    ) -> Result<Vec<Hit>, StoreError> {
        if groups.is_empty() {
            return Ok(Vec::new());
        }
        let candidates = candidate_keys(text);
        if candidates.is_empty() {
            return Ok(Vec::new());
        }

        // Which candidate names exist as entities, and how widely each is mentioned.
        let mut rows = self
            .graph
            .execute(
                query(
                    "MATCH (e:Entity) WHERE e.key IN $keys \
                     RETURN e.key AS key, COUNT { (e)<-[:MENTIONS]-() } AS mentions",
                )
                .param("keys", candidates),
            )
            .await
            .map_err(err)?;
        let mut seeds: Vec<(String, f64)> = Vec::new();
        while let Some(row) = rows.next().await.map_err(err)? {
            let key: String = row.get("key").map_err(err)?;
            let mentions: i64 = row.get("mentions").map_err(err)?;
            // Entities mentioned everywhere say little about the question.
            seeds.push((key, 1.0 / (2.0 + mentions as f64).ln()));
        }
        if seeds.is_empty() {
            return Ok(Vec::new());
        }
        let weights: HashMap<String, f64> = seeds.iter().cloned().collect();

        // Walk up to MAX_HOPS relations from each seed, following only relations the caller may
        // read, then take the visible chunks that mention what was reached.
        let cypher = format!(
            "UNWIND $seeds AS sk \
             MATCH (s:Entity {{key: sk}}) \
             OPTIONAL MATCH p = (s)-[rels:REL*0..{MAX_HOPS}]-(e:Entity) \
             WHERE ALL(x IN rels WHERE ANY(g IN x.acl_groups WHERE g IN $groups)) \
             WITH sk, e, min(length(p)) AS hops \
             MATCH (c:Chunk)-[:MENTIONS]->(e) \
             WHERE ANY(g IN c.acl_groups WHERE g IN $groups) \
             RETURN sk, hops, c.id AS id, c.doc_id AS doc_id, c.source AS source, \
                    c.title AS title, c.section AS section, c.page AS page, c.page_end AS page_end, c.text AS text \
             LIMIT 3000"
        );
        let mut rows = self
            .graph
            .execute(
                query(&cypher)
                    .param("seeds", weights.keys().cloned().collect::<Vec<_>>())
                    .param("groups", groups.to_vec()),
            )
            .await
            .map_err(err)?;

        let mut scored: HashMap<String, (f64, Hit)> = HashMap::new();
        while let Some(row) = rows.next().await.map_err(err)? {
            let seed: String = row.get("sk").map_err(err)?;
            let hops: i64 = row.get("hops").map_err(err)?;
            let id: String = row.get("id").map_err(err)?;
            let Some(chunk_id) = ChunkId::parse(&id) else {
                continue;
            };
            let w = weights.get(&seed).copied().unwrap_or(0.0) / (1.0 + hops as f64);
            let entry = scored.entry(id.clone());
            let (score, _) = entry.or_insert_with(|| (0.0, hit_from_row(&row, chunk_id)));
            *score += w;
        }

        let mut out: Vec<Hit> = scored
            .into_values()
            .filter(|(_, h)| !h.text.is_empty())
            .map(|(s, mut h)| {
                h.score = s as f32;
                h
            })
            .collect();
        out.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.source.cmp(&b.source)));
        out.truncate(limit);
        Ok(out)
    }
}

fn hit_from_row(row: &neo4rs::Row, chunk_id: ChunkId) -> Hit {
    let opt = |k: &str| row.get::<String>(k).ok().filter(|s| !s.is_empty());
    let page = row
        .get::<i64>("page")
        .ok()
        .filter(|p| *p >= 0)
        .map(|p| p as u32);
    let page_end = row
        .get::<i64>("page_end")
        .ok()
        .filter(|p| *p >= 0)
        .map(|p| p as u32);
    let doc_id = opt("doc_id")
        .and_then(|d| DocumentId::parse(&d))
        .unwrap_or_else(|| DocumentId::from_source(&opt("source").unwrap_or_default()));
    Hit {
        chunk_id,
        doc_id,
        source: opt("source").unwrap_or_default(),
        title: opt("title"),
        section: opt("section"),
        page,
        page_end,
        // The graph does not store document versions.
        version: None,
        modified: None,
        text: opt("text").unwrap_or_default(),
        score: 0.0,
    }
}

impl GraphSearch for Neo4jStore {
    fn search<'a>(
        &'a self,
        text: &'a str,
        groups: &'a [String],
        limit: usize,
    ) -> BoxFuture<'a, Result<Vec<Hit>, StoreError>> {
        Box::pin(self.search_graph(text, groups, limit))
    }
}

fn delete_queries(source: &str) -> Vec<neo4rs::Query> {
    vec![
        query("MATCH ()-[r:REL {source: $s}]->() DELETE r").param("s", source),
        query("MATCH (c:Chunk {source: $s}) DETACH DELETE c").param("s", source),
        query("MATCH (d:Doc {source: $s}) DELETE d").param("s", source),
        // Entities nothing mentions any more.
        query("MATCH (e:Entity) WHERE NOT (e)<-[:MENTIONS]-() DETACH DELETE e"),
    ]
}

/// Normalized word n-grams of a question: the names an entity could have in it.
pub fn candidate_keys(text: &str) -> Vec<String> {
    let words: Vec<String> = text
        .split_whitespace()
        // A trailing `?` ends the sentence; inside names (`?` operator) it is kept by `normalize`.
        .map(|w| normalize(w.trim_end_matches('?')))
        .filter(|w| !w.is_empty())
        .collect();
    let mut keys = BTreeSet::new();
    for n in 1..=MAX_NGRAM {
        for window in words.windows(n) {
            let key = window.join(" ");
            if key.chars().count() >= 2 {
                // A question may use the plural of a name the text uses in the singular.
                if let Some(singular) = key.strip_suffix('s').filter(|s| s.chars().count() >= 3) {
                    keys.insert(singular.to_owned());
                }
                keys.insert(key);
            }
        }
    }
    keys.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn candidates_are_ngrams_with_singular_forms() {
        let k = candidate_keys("How does the Drop trait free Box<T> values?");
        assert!(k.contains(&"drop trait".to_string()));
        assert!(k.contains(&"box<t>".to_string()));
        assert!(
            k.contains(&"value".to_string()),
            "singular of `values?`: {k:?}"
        );
        assert!(k.len() < 80);
    }

    #[test]
    fn empty_question_has_no_candidates() {
        assert!(candidate_keys("   ").is_empty());
    }
}
