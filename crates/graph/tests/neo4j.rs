//! Needs Neo4j (compose service `neo4j`). Uses unique names and removes what it wrote; it never
//! calls `reset`, so it is safe next to a real graph.

use rag_core::{Chunk, ChunkId, ChunkMeta, DocumentId};
use rag_graph::{ChunkGraph, Entity, EntityKind, Neo4jStore, Relation, RelationKind};
use rag_retrieval::GraphSearch;

fn uri() -> String {
    std::env::var("RAGRS_NEO4J_URI").unwrap_or_else(|_| "bolt://localhost:7687".into())
}

fn ent(key: &str) -> Entity {
    Entity {
        key: key.into(),
        name: key.into(),
        kind: EntityKind::Concept,
    }
}

fn rel(a: &str, k: RelationKind, b: &str) -> Relation {
    Relation {
        source: a.into(),
        kind: k,
        target: b.into(),
    }
}

fn chunk(source: &str, text: &str, groups: &[&str]) -> Chunk {
    let doc_id = DocumentId::from_source(source);
    Chunk {
        id: ChunkId::new(doc_id, 0),
        doc_id,
        index: 0,
        text: text.into(),
        meta: ChunkMeta {
            source: source.into(),
            title: None,
            page: None,
            page_end: None,
            section: Some("S".into()),
            acl_groups: groups.iter().map(|g| g.to_string()).collect(),
            content_hash: "h".into(),
        },
    }
}

fn groups(g: &[&str]) -> Vec<String> {
    g.iter().map(|s| s.to_string()).collect()
}

#[tokio::test]
#[ignore = "needs Neo4j on localhost:7687"]
async fn traversal_finds_multi_hop_chunks_and_respects_permissions() {
    let password =
        std::env::var("RAGRS_NEO4J_PASSWORD").unwrap_or_else(|_| "rag_rs_dev_password".into());
    let store = Neo4jStore::connect(&uri(), "neo4j", &password)
        .await
        .unwrap();
    let n = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let (a, b, c, d) = (
        format!("zorka{n}"),
        format!("zorkb{n}"),
        format!("zorkc{n}"),
        format!("zorkd{n}"),
    );
    let (sa, sb, ss) = (
        format!("test-{n}/a.md"),
        format!("test-{n}/b.md"),
        format!("test-{n}/secret.md"),
    );

    store
        .replace_document(
            &sa,
            "h1",
            &[(
                chunk(&sa, &format!("{a} uses {b}"), &["public"]),
                ChunkGraph {
                    entities: vec![ent(&a), ent(&b)],
                    relations: vec![rel(&a, RelationKind::Uses, &b)],
                },
            )],
        )
        .await
        .unwrap();
    store
        .replace_document(
            &sb,
            "h2",
            &[(
                chunk(&sb, &format!("{b} requires {c}"), &["public"]),
                ChunkGraph {
                    entities: vec![ent(&b), ent(&c)],
                    relations: vec![rel(&b, RelationKind::Requires, &c)],
                },
            )],
        )
        .await
        .unwrap();
    store
        .replace_document(
            &ss,
            "h3",
            &[(
                chunk(&ss, &format!("{c} relates to {d} (secret)"), &["sec"]),
                ChunkGraph {
                    entities: vec![ent(&c), ent(&d)],
                    relations: vec![rel(&c, RelationKind::RelatedTo, &d)],
                },
            )],
        )
        .await
        .unwrap();

    assert_eq!(store.doc_hash(&sa).await.unwrap().as_deref(), Some("h1"));

    // Seeded only by `a`: the chunk with `a`, and (one hop) the chunk that mentions `b`.
    let public = groups(&["public"]);
    let hits = store
        .search(&format!("what is {a}?"), &public, 10)
        .await
        .unwrap();
    let sources: Vec<&str> = hits.iter().map(|h| h.source.as_str()).collect();
    assert!(
        sources.contains(&sa.as_str()) && sources.contains(&sb.as_str()),
        "{sources:?}"
    );
    assert!(
        !sources.contains(&ss.as_str()),
        "restricted chunk leaked: {sources:?}"
    );
    // The direct match ranks above the chunk reached by a hop.
    assert_eq!(hits[0].source, sa);
    assert!(hits[0].text.contains(&a) && hits[0].section.as_deref() == Some("S"));

    // An entity that exists only through a restricted chunk gives a public caller nothing.
    let none = store
        .search(&format!("tell me about {d}"), &public, 10)
        .await
        .unwrap();
    assert!(none.is_empty(), "{none:?}");
    // No groups sees nothing at all.
    assert!(store.search(&a, &[], 10).await.unwrap().is_empty());

    // The group that may read the secret chunk reaches it by walking a -> b -> c.
    let both = groups(&["public", "sec"]);
    let hits = store
        .search(&format!("what is {a}?"), &both, 10)
        .await
        .unwrap();
    assert!(hits.iter().any(|h| h.source == ss), "{hits:?}");

    // Replacing a document removes what it no longer says.
    store.replace_document(&sb, "h2b", &[]).await.unwrap();
    let hits = store
        .search(&format!("what is {a}?"), &both, 10)
        .await
        .unwrap();
    assert!(!hits.iter().any(|h| h.source == sb));

    for s in [&sa, &sb, &ss] {
        store.remove_document(s).await.unwrap();
    }
    assert!(store.doc_hash(&sa).await.unwrap().is_none());
}
