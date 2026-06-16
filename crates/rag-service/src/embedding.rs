//! Embedding generation and vector storage management.
//!
//! Handles:
//! - Converting text chunks into vector embeddings via the LLM client
//! - Managing the Qdrant collection lifecycle
//! - Batch uploading embeddings to the vector store
//! - Query vectorization for similarity search

use common::errors::RagError;
use common::AppResult;
use llm_client::LlmClient;
use qdrant_client::qdrant::{
    Condition, CreateCollectionBuilder, Distance, Filter, PointStruct,
    ScoredPoint, SearchPointsBuilder, UpsertPointsBuilder, VectorParamsBuilder,
};
use qdrant_client::Qdrant;
use std::collections::HashMap;
use std::sync::Arc;

/// Manages embedding generation and vector database operations.
pub struct EmbeddingService {
    /// Qdrant client
    qdrant: Qdrant,
    /// LLM client (embedding model)
    llm: Arc<LlmClient>,
    /// Collection name
    collection_name: String,
    /// Vector dimension
    vector_dim: u64,
}

impl EmbeddingService {
    /// Create a new embedding service.
    pub fn new(
        qdrant_url: &str,
        collection_name: &str,
        vector_dim: u64,
        llm: Arc<LlmClient>,
    ) -> AppResult<Self> {
        let qdrant = Qdrant::from_url(qdrant_url)
            .build()
            .map_err(|e| RagError::VectorStoreError(format!("Qdrant connection failed: {}", e)))?;

        Ok(Self {
            qdrant,
            llm,
            collection_name: collection_name.to_string(),
            vector_dim,
        })
    }

    /// Initialize the Qdrant collection if it doesn't exist.
    pub async fn ensure_collection(&self) -> AppResult<()> {
        let collections = self
            .qdrant
            .list_collections()
            .await
            .map_err(|e| RagError::VectorStoreError(format!("Failed to list collections: {}", e)))?;

        let exists = collections
            .collections
            .iter()
            .any(|c| c.name == self.collection_name);

        if !exists {
            self.create_collection().await?;
        }

        Ok(())
    }

    /// Create the Qdrant collection with the configured vector parameters.
    async fn create_collection(&self) -> AppResult<()> {
        let collection = CreateCollectionBuilder::new(&self.collection_name)
            .vectors_config(
                VectorParamsBuilder::new(self.vector_dim, Distance::Cosine).build(),
            )
            .build();

        self.qdrant
            .create_collection(collection)
            .await
            .map_err(|e| RagError::VectorStoreError(format!("Failed to create collection: {}", e)))?;

        tracing::info!(
            "Created Qdrant collection '{}' with dimension {}",
            self.collection_name,
            self.vector_dim
        );

        Ok(())
    }

    /// Generate embeddings for a batch of text chunks.
    pub async fn embed_chunks(&self, chunks: &[String]) -> AppResult<Vec<Vec<f32>>> {
        if chunks.is_empty() {
            return Ok(Vec::new());
        }

        const BATCH_SIZE: usize = 100;
        let mut all_embeddings = Vec::with_capacity(chunks.len());

        for batch in chunks.chunks(BATCH_SIZE) {
            let batch_texts: Vec<String> = batch.to_vec();
            let embeddings = self.llm.embed(&batch_texts).await?;
            let normalized: Vec<Vec<f32>> = embeddings
                .into_iter()
                .map(|emb| Self::normalize(&emb))
                .collect();
            all_embeddings.extend(normalized);
        }

        Ok(all_embeddings)
    }

    /// Generate a single embedding for a search query.
    pub async fn embed_query(&self, query: &str) -> AppResult<Vec<f32>> {
        let embeddings = self.llm.embed(&[query.to_string()]).await?;
        embeddings
            .into_iter()
            .next()
            .map(|e| Self::normalize(&e))
            .ok_or_else(|| RagError::EmbeddingError("No embedding returned for query".into()).into())
    }

    /// Store chunk embeddings in Qdrant with metadata.
    pub async fn upsert_chunks(
        &self,
        document_id: uuid::Uuid,
        filename: &str,
        chunks: &[crate::chunking::TextChunk],
        embeddings: Vec<Vec<f32>>,
    ) -> AppResult<()> {
        if chunks.len() != embeddings.len() {
            return Err(RagError::VectorStoreError(format!(
                "Chunk count ({}) doesn't match embedding count ({})",
                chunks.len(),
                embeddings.len()
            ))
            .into());
        }

        let points: Vec<PointStruct> = chunks
            .iter()
            .zip(embeddings.iter())
            .map(|(chunk, embedding)| {
                let point_id = format!("{}:{}", document_id, chunk.chunk_index);
                PointStruct::new(
                    point_id.clone(),
                    embedding.clone(),
                    HashMap::from([
                        ("document_id".to_string(), qdrant_client::qdrant::Value::from(document_id.to_string())),
                        ("filename".to_string(), qdrant_client::qdrant::Value::from(filename.to_string())),
                        ("chunk_index".to_string(), qdrant_client::qdrant::Value::from(chunk.chunk_index as i64)),
                        ("content".to_string(), qdrant_client::qdrant::Value::from(chunk.content.clone())),
                        ("start_char".to_string(), qdrant_client::qdrant::Value::from(chunk.start_char as i64)),
                    ]),
                )
            })
            .collect();

        // Upsert in batches of 100
        for batch in points.chunks(100) {
            let upsert_request = UpsertPointsBuilder::new(
                &self.collection_name,
                batch.to_vec(),
            )
            .build();

            self.qdrant
                .upsert_points(upsert_request)
                .await
                .map_err(|e| {
                    RagError::VectorStoreError(format!("Failed to upsert points: {}", e))
                })?;
        }

        tracing::info!(
            "Upserted {} chunks for document {}",
            chunks.len(),
            document_id
        );

        Ok(())
    }

    /// Search for similar chunks using vector similarity.
    pub async fn vector_search(
        &self,
        query_embedding: Vec<f32>,
        top_k: u64,
        filter_document_ids: Option<&[uuid::Uuid]>,
    ) -> AppResult<Vec<ScoredPoint>> {
        let mut search_builder = SearchPointsBuilder::new(
            &self.collection_name,
            query_embedding,
            top_k,
        );

        // Apply filter by document IDs if specified
        if let Some(doc_ids) = filter_document_ids {
            if !doc_ids.is_empty() {
                let ids: Vec<String> = doc_ids.iter().map(|id| id.to_string()).collect();
                let filter = Filter::must(vec![Condition::matches(
                    "document_id",
                    ids.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(","),
                )]);
                search_builder = search_builder.filter(filter);
            }
        }

        let search_request = search_builder.build();

        let response = self
            .qdrant
            .search_points(search_request)
            .await
            .map_err(|e| RagError::RetrievalError(format!("Vector search failed: {}", e)))?;

        Ok(response.result)
    }

    /// Delete all embeddings for a given document.
    pub async fn delete_document_chunks(&self, document_id: uuid::Uuid) -> AppResult<()> {
        use qdrant_client::qdrant::points_selector::PointsSelectorOneOf;
        use qdrant_client::qdrant::PointsSelector;

        let filter = Filter::must(vec![Condition::matches(
            "document_id",
            document_id.to_string(),
        )]);

        let selector = PointsSelector {
            points_selector_one_of: Some(PointsSelectorOneOf::Filter(filter)),
        };

        let delete_request = qdrant_client::qdrant::DeletePoints {
            collection_name: self.collection_name.clone(),
            points: Some(selector),
            ..Default::default()
        };

        self.qdrant
            .delete_points(delete_request)
            .await
            .map_err(|e| {
                RagError::VectorStoreError(format!("Failed to delete document chunks: {}", e))
            })?;

        Ok(())
    }

    /// Normalize a vector to unit length for cosine similarity.
    fn normalize(vec: &[f32]) -> Vec<f32> {
        let magnitude: f32 = vec.iter().map(|x| x * x).sum::<f32>().sqrt();
        if magnitude > 0.0 {
            vec.iter().map(|x| x / magnitude).collect()
        } else {
            vec.to_vec()
        }
    }
}
