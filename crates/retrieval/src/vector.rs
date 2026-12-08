use crate::StoreError;
use qdrant_client::Payload;
use qdrant_client::Qdrant;
use qdrant_client::qdrant::vectors_config::Config as VectorsConfigKind;
use qdrant_client::qdrant::{
    Condition, CreateCollectionBuilder, CreateFieldIndexCollectionBuilder, DeleteCollectionBuilder,
    DeletePointsBuilder, Distance, FieldType, Filter, PointStruct, SetPayloadPointsBuilder,
    UpsertPointsBuilder, VectorParamsBuilder,
};
use rag_core::{Chunk, DocumentId};
use serde_json::json;
use std::future::Future;

/// Write side of the vector index.
pub trait VectorWriter: Send + Sync {
    /// Creates the collection (and its payload indexes) if missing; fails if it exists with a
    /// different vector size.
    fn ensure_ready(
        &self,
        dimensions: usize,
    ) -> impl Future<Output = Result<(), StoreError>> + Send;
    /// Drops the collection so the next `ensure_ready` starts empty.
    fn reset(&self) -> impl Future<Output = Result<(), StoreError>> + Send;
    /// Removes every point of the document, then inserts the new chunks.
    fn replace_document(
        &self,
        doc_id: DocumentId,
        chunks: &[Chunk],
        vectors: Vec<Vec<f32>>,
    ) -> impl Future<Output = Result<(), StoreError>> + Send;
    fn remove_document(
        &self,
        doc_id: DocumentId,
    ) -> impl Future<Output = Result<(), StoreError>> + Send;
    /// Replaces the ACL groups on every existing point of the document. Vectors and the rest of
    /// the payload are untouched.
    fn update_acl(
        &self,
        doc_id: DocumentId,
        acl_groups: &[String],
    ) -> impl Future<Output = Result<(), StoreError>> + Send;
    /// Number of points stored (all documents).
    fn point_count(&self) -> impl Future<Output = Result<u64, StoreError>> + Send;
}

pub struct QdrantStore {
    client: Qdrant,
    collection: String,
}

fn err(e: impl std::fmt::Display) -> StoreError {
    StoreError::Qdrant(e.to_string())
}

impl QdrantStore {
    /// `url` is the gRPC endpoint, for example `http://localhost:6334`.
    pub fn connect(url: &str, collection: &str) -> Result<Self, StoreError> {
        let client = Qdrant::from_url(url).build().map_err(err)?;
        Ok(Self {
            client,
            collection: collection.to_owned(),
        })
    }

    pub(crate) fn client(&self) -> &Qdrant {
        &self.client
    }

    pub(crate) fn collection(&self) -> &str {
        &self.collection
    }

    fn payload(chunk: &Chunk) -> Result<Payload, StoreError> {
        let m = &chunk.meta;
        Payload::try_from(json!({
            "chunk_id": chunk.id.to_string(),
            "doc_id": chunk.doc_id.to_string(),
            "chunk_index": chunk.index,
            "source": m.source,
            "title": m.title,
            "page": m.page,
            "page_end": m.page_end,
            "section": m.section,
            "acl_groups": m.acl_groups,
            "content_hash": m.content_hash,
            "text": chunk.text,
        }))
        .map_err(|e| StoreError::Payload(e.to_string()))
    }

    fn doc_filter(doc_id: DocumentId) -> Filter {
        Filter::must([Condition::matches("doc_id", doc_id.to_string())])
    }
}

impl VectorWriter for QdrantStore {
    async fn ensure_ready(&self, dimensions: usize) -> Result<(), StoreError> {
        let expected = dimensions as u64;
        if self
            .client
            .collection_exists(&self.collection)
            .await
            .map_err(err)?
        {
            let info = self
                .client
                .collection_info(&self.collection)
                .await
                .map_err(err)?;
            let found = info
                .result
                .and_then(|r| r.config)
                .and_then(|c| c.params)
                .and_then(|p| p.vectors_config)
                .and_then(|v| v.config)
                .and_then(|c| match c {
                    VectorsConfigKind::Params(p) => Some(p.size),
                    VectorsConfigKind::ParamsMap(_) => None,
                });
            return match found {
                Some(size) if size != expected => Err(StoreError::DimensionMismatch {
                    collection: self.collection.clone(),
                    found: size,
                    expected,
                }),
                _ => Ok(()),
            };
        }
        self.client
            .create_collection(
                CreateCollectionBuilder::new(&self.collection)
                    .vectors_config(VectorParamsBuilder::new(expected, Distance::Cosine)),
            )
            .await
            .map_err(err)?;
        // Keyword indexes make the doc and ACL filters cheap; the ACL filter is used by search.
        for field in ["doc_id", "acl_groups"] {
            self.client
                .create_field_index(CreateFieldIndexCollectionBuilder::new(
                    &self.collection,
                    field,
                    FieldType::Keyword,
                ))
                .await
                .map_err(err)?;
        }
        Ok(())
    }

    async fn reset(&self) -> Result<(), StoreError> {
        self.client
            .delete_collection(DeleteCollectionBuilder::new(&self.collection))
            .await
            .map_err(err)?;
        Ok(())
    }

    async fn replace_document(
        &self,
        doc_id: DocumentId,
        chunks: &[Chunk],
        vectors: Vec<Vec<f32>>,
    ) -> Result<(), StoreError> {
        self.remove_document(doc_id).await?;
        let points = chunks
            .iter()
            .zip(vectors)
            .map(|(chunk, vector)| {
                Ok(PointStruct::new(
                    chunk.id.to_string(),
                    vector,
                    Self::payload(chunk)?,
                ))
            })
            .collect::<Result<Vec<_>, StoreError>>()?;
        if points.is_empty() {
            return Ok(());
        }
        self.client
            .upsert_points(UpsertPointsBuilder::new(&self.collection, points).wait(true))
            .await
            .map_err(err)?;
        Ok(())
    }

    async fn remove_document(&self, doc_id: DocumentId) -> Result<(), StoreError> {
        self.client
            .delete_points(
                DeletePointsBuilder::new(&self.collection)
                    .points(Self::doc_filter(doc_id))
                    .wait(true),
            )
            .await
            .map_err(err)?;
        Ok(())
    }

    async fn update_acl(
        &self,
        doc_id: DocumentId,
        acl_groups: &[String],
    ) -> Result<(), StoreError> {
        let payload = Payload::try_from(json!({ "acl_groups": acl_groups }))
            .map_err(|e| StoreError::Payload(e.to_string()))?;
        self.client
            .set_payload(
                SetPayloadPointsBuilder::new(&self.collection, payload)
                    .points_selector(Self::doc_filter(doc_id))
                    .wait(true),
            )
            .await
            .map_err(err)?;
        Ok(())
    }

    async fn point_count(&self) -> Result<u64, StoreError> {
        let res = self
            .client
            .count(qdrant_client::qdrant::CountPointsBuilder::new(&self.collection).exact(true))
            .await
            .map_err(err)?;
        Ok(res.result.map_or(0, |r| r.count))
    }
}
