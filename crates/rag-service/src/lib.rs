//! RAG Service — Retrieval-Augmented Generation for enterprise knowledge bases.
//!
//! # Architecture
//! - `chunking` — Intelligent text splitting (semantic, fixed, recursive)
//! - `embedding` — Vector embedding generation and Qdrant storage
//! - `retrieval` — Hybrid search (vector + keyword) with reranking
//!
//! # Pipeline
//! 1. Document uploaded → text extracted & parsed
//! 2. Text chunked into overlapping segments
//! 3. Chunks embedded via LLM and stored in Qdrant
//! 4. Query → embedded → hybrid search → rerank → context for LLM

pub mod chunking;
pub mod embedding;
pub mod retrieval;

use chunking::{ChunkConfig, DocumentChunker};
use common::errors::RagError;
use common::{AppResult, Citation, Document, SearchRequest, SearchResult};
use embedding::EmbeddingService;
use retrieval::{RetrievalConfig, RetrievalEngine};
use std::sync::Arc;

/// Main RAG service orchestrating document processing and retrieval.
///
/// This is the top-level API used by the web server and agent core.
/// It coordinates chunking, embedding, storage, and search.
pub struct RagService {
    /// Document chunker
    chunker: DocumentChunker,
    /// Embedding and vector storage service
    embedding_service: Arc<EmbeddingService>,
    /// Hybrid retrieval engine
    retrieval_engine: RetrievalEngine,
    /// Chunk configuration
    chunk_config: ChunkConfig,
}

impl RagService {
    /// Create a new RAG service.
    pub fn new(
        embedding_service: Arc<EmbeddingService>,
        chunk_config: ChunkConfig,
        retrieval_config: RetrievalConfig,
    ) -> Self {
        let chunker = DocumentChunker::new(chunk_config.clone());
        let retrieval_engine = RetrievalEngine::new(embedding_service.clone(), retrieval_config);

        Self {
            chunker,
            embedding_service,
            retrieval_engine,
            chunk_config,
        }
    }

    /// Process and index a document.
    ///
    /// # Steps
    /// 1. Chunk the document text
    /// 2. Generate embeddings for each chunk
    /// 3. Store embeddings and metadata in Qdrant
    ///
    /// Returns the number of chunks created.
    pub async fn index_document(
        &self,
        document_id: uuid::Uuid,
        filename: &str,
        content: &str,
    ) -> AppResult<usize> {
        // Step 1: Chunk the document
        let chunks = self.chunker.chunk(content, document_id);

        if chunks.is_empty() {
            return Err(RagError::ChunkingError("Document produced no chunks".into()).into());
        }

        tracing::info!(
            "Document {} split into {} chunks (chunk_size={}, overlap={})",
            document_id,
            chunks.len(),
            self.chunk_config.chunk_size,
            self.chunk_config.chunk_overlap
        );

        // Step 2: Generate embeddings
        let chunk_texts: Vec<String> = chunks.iter().map(|c| c.content.clone()).collect();
        let embeddings = self.embedding_service.embed_chunks(&chunk_texts).await?;

        // Step 3: Store in Qdrant
        self.embedding_service
            .upsert_chunks(document_id, filename, &chunks, embeddings)
            .await?;

        Ok(chunks.len())
    }

    /// Search the knowledge base.
    ///
    /// Performs hybrid retrieval (vector + keyword) and returns
    /// ranked results with citations.
    pub async fn search(
        &self,
        request: &SearchRequest,
        vector_weight: f32,
    ) -> AppResult<Vec<SearchResult>> {
        let filter_ids = if request.knowledge_base_ids.is_empty() {
            None
        } else {
            Some(request.knowledge_base_ids.as_slice())
        };

        self.retrieval_engine
            .search(&request.query, vector_weight, request.threshold, filter_ids)
            .await
    }

    /// Delete a document and its embeddings from the vector store.
    pub async fn delete_document(&self, document_id: uuid::Uuid) -> AppResult<()> {
        self.embedding_service
            .delete_document_chunks(document_id)
            .await
    }

    /// Ensure the vector store collection exists.
    pub async fn initialize(&self) -> AppResult<()> {
        self.embedding_service.ensure_collection().await
    }

    /// Get formatted context for LLM prompts from search results.
    pub fn format_context(results: &[SearchResult]) -> String {
        RetrievalEngine::format_context(results)
    }

    /// Get citations from search results.
    pub fn get_citations(results: &[SearchResult]) -> Vec<Citation> {
        RetrievalEngine::results_to_citations(results)
    }

    /// Parse text content from various document formats.
    ///
    /// Currently supports:
    /// - Plain text (.txt)
    /// - Markdown (.md)
    /// - PDF (.pdf)
    pub fn parse_document(filename: &str, data: &[u8]) -> AppResult<String> {
        let extension = std::path::Path::new(filename)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_lowercase();

        match extension.as_str() {
            "txt" | "md" | "markdown" | "rs" | "py" | "js" | "ts" | "html" | "css" | "json"
            | "yaml" | "yml" | "toml" => {
                String::from_utf8(data.to_vec())
                    .map_err(|e| RagError::ParseError(format!("UTF-8 decode failed: {}", e)).into())
            }

            "pdf" => {
                Self::parse_pdf(data)
            }

            _ => Err(RagError::ParseError(format!(
                "Unsupported file type: .{}",
                extension
            ))
            .into()),
        }
    }

    /// Parse PDF content using lopdf.
    fn parse_pdf(data: &[u8]) -> AppResult<String> {
        let doc = lopdf::Document::load_mem(data)
            .map_err(|e| RagError::ParseError(format!("PDF parse error: {}", e)))?;

        let mut text = String::new();

        for page_num in 1..=doc.get_pages().len() {
            match doc.extract_text(&[page_num as u32]) {
                Ok(page_text) => {
                    text.push_str(&page_text);
                    text.push('\n');
                }
                Err(_) => {
                    // Some pages may not have extractable text
                    continue;
                }
            }
        }

        if text.trim().is_empty() {
            return Err(RagError::ParseError(
                "PDF appears to contain no extractable text (scanned image?)".into(),
            )
            .into());
        }

        Ok(text)
    }

    /// Get the chunk configuration.
    pub fn chunk_config(&self) -> &ChunkConfig {
        &self.chunk_config
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_text_document() {
        let content = "Hello, this is a test document.";
        let result = RagService::parse_document("test.txt", content.as_bytes());
        assert!(result.is_ok());
        assert_eq!(result.unwrap(), content);
    }

    #[test]
    fn test_parse_unsupported_format() {
        let result = RagService::parse_document("test.xyz", b"data");
        assert!(result.is_err());
    }
}
