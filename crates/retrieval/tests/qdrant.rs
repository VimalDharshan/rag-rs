//! Integration test against a live Qdrant. Run with:
//!   docker compose -f docker/docker-compose.yml up -d
//!   cargo test -p rag-retrieval -- --ignored

use rag_core::{Chunk, ChunkId, ChunkMeta, DocumentId};
use rag_retrieval::{QdrantStore, StoreError, VectorWriter};

fn chunk(doc: DocumentId, index: u32) -> Chunk {
    Chunk {
        id: ChunkId::new(doc, index),
        doc_id: doc,
        index,
        text: format!("chunk {index}"),
        meta: ChunkMeta {
            source: "t.md".into(),
            title: None,
            page: None,
            section: None,
            acl_groups: vec!["public".into()],
            content_hash: "h".into(),
        },
    }
}

#[tokio::test]
#[ignore = "needs Qdrant on localhost:6334"]
async fn replace_remove_and_dimension_check() {
    let url = std::env::var("RAGRS_QDRANT_URL").unwrap_or_else(|_| "http://localhost:6334".into());
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let store = QdrantStore::connect(&url, &format!("rf_test_{nanos}")).unwrap();
    store.ensure_ready(4).await.unwrap();
    store.ensure_ready(4).await.unwrap(); // idempotent

    let a = DocumentId::from_source("a.md");
    let b = DocumentId::from_source("b.md");
    let v = |n: usize| vec![vec![0.1, 0.2, 0.3, 0.4]; n];
    store
        .replace_document(a, &[chunk(a, 0), chunk(a, 1)], v(2))
        .await
        .unwrap();
    store
        .replace_document(b, &[chunk(b, 0)], v(1))
        .await
        .unwrap();
    assert_eq!(store.point_count().await.unwrap(), 3);

    store
        .replace_document(a, &[chunk(a, 0)], v(1))
        .await
        .unwrap();
    assert_eq!(store.point_count().await.unwrap(), 2);

    store.remove_document(b).await.unwrap();
    assert_eq!(store.point_count().await.unwrap(), 1);

    assert!(matches!(
        store.ensure_ready(8).await,
        Err(StoreError::DimensionMismatch {
            found: 4,
            expected: 8,
            ..
        })
    ));
    store.reset().await.unwrap();
}
