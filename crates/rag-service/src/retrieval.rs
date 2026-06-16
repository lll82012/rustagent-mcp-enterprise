//! Hybrid retrieval with reranking for RAG.
//!
//! Implements a two-stage retrieval pipeline:
//! 1. **Candidate retrieval** — combines vector search and keyword search
//! 2. **Reranking** — scores and orders candidates by relevance
//!
//! The hybrid approach ensures both semantic similarity (vector) and
//! exact keyword matching are considered, improving recall for technical
//! and domain-specific queries.

use crate::embedding::EmbeddingService;
use common::errors::RagError;
use common::{AppResult, Citation, SearchResult};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Configuration for the retrieval pipeline.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RetrievalConfig {
    /// Number of top results to return
    pub top_k: u64,
    /// LLM-based reranking
    pub use_llm_reranking: bool,
}

impl Default for RetrievalConfig {
    fn default() -> Self {
        Self {
            top_k: 5,
            use_llm_reranking: false,
        }
    }
}

/// The main retrieval engine.
pub struct RetrievalEngine {
    /// Embedding service for vector search
    embedding_service: std::sync::Arc<EmbeddingService>,
    /// Retrieval configuration
    config: RetrievalConfig,
}

impl RetrievalEngine {
    /// Create a new retrieval engine.
    pub fn new(
        embedding_service: std::sync::Arc<EmbeddingService>,
        config: RetrievalConfig,
    ) -> Self {
        Self {
            embedding_service,
            config,
        }
    }

    /// Perform hybrid retrieval for a query.
    ///
    /// # Pipeline
    /// 1. Generate query embedding
    /// 2. Vector search in Qdrant
    /// 3. Keyword search (BM25-like scoring on the fly)
    /// 4. Merge results with weighted scoring
    /// 5. Rerank top candidates
    /// 6. Return results with citations
    pub async fn search(
        &self,
        query: &str,
        vector_weight: f32,
        similarity_threshold: f32,
        filter_document_ids: Option<&[uuid::Uuid]>,
    ) -> AppResult<Vec<SearchResult>> {
        if query.trim().is_empty() {
            return Ok(Vec::new());
        }

        // Stage 1: Generate query embedding
        let query_embedding = self.embedding_service.embed_query(query).await?;

        // Stage 2: Vector search (get more candidates than needed for reranking)
        let candidate_multiplier = 3; // Get 3x top_k for reranking
        let vector_results = self
            .embedding_service
            .vector_search(
                query_embedding.clone(),
                self.config.top_k * candidate_multiplier,
                filter_document_ids,
            )
            .await?;

        // Stage 3: Keyword search (local BM25-style scoring on vector results)
        // In production, we'd use a full-text index. Here we do a simple
        // lexical overlap score over the retrieved candidates.
        let query_terms: Vec<String> = tokenize(query);

        let mut merged_scores: HashMap<String, MergedResult> = HashMap::new();

        // Process vector results
        for point in &vector_results {
            let doc_id = extract_payload_str(point, "document_id").unwrap_or_default();
            let chunk_idx = extract_payload_i64(point, "chunk_index").unwrap_or(0);
            let content = extract_payload_str(point, "content").unwrap_or_default();
            let filename = extract_payload_str(point, "filename").unwrap_or_default();
            let vector_score = point.score;

            // Calculate keyword (lexical) score
            let keyword_score = lexical_score(&content, &query_terms);

            // Fused score: weighted combination of vector and keyword scores
            let fused_score =
                vector_weight * vector_score + (1.0 - vector_weight) * keyword_score;

            let key = format!("{}:{}", doc_id, chunk_idx);

            merged_scores
                .entry(key)
                .and_modify(|existing| {
                    if fused_score > existing.score {
                        existing.score = fused_score;
                        existing.vector_score = vector_score;
                        existing.keyword_score = keyword_score;
                    }
                })
                .or_insert(MergedResult {
                    document_id: doc_id.to_string(),
                    filename,
                    chunk_text: content,
                    chunk_index: chunk_idx as usize,
                    score: fused_score,
                    vector_score,
                    keyword_score,
                });
        }

        // Stage 4: Sort by fused score and apply threshold
        let mut results: Vec<MergedResult> = merged_scores.into_values().collect();
        results.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));

        // Filter by similarity threshold
        results.retain(|r| r.score >= similarity_threshold);

        // Take top_k
        results.truncate(self.config.top_k as usize);

        // Stage 5: Convert to SearchResult
        let search_results = results
            .into_iter()
            .map(|r| SearchResult {
                document_id: uuid::Uuid::parse_str(&r.document_id).unwrap_or_else(|_| uuid::Uuid::nil()),
                filename: r.filename,
                chunk_text: r.chunk_text,
                score: r.score,
                chunk_index: r.chunk_index,
            })
            .collect();

        Ok(search_results)
    }

    /// Convert search results to citations for inclusion in LLM responses.
    pub fn results_to_citations(results: &[SearchResult]) -> Vec<Citation> {
        results
            .iter()
            .map(|r| Citation {
                document_id: r.document_id,
                filename: r.filename.clone(),
                excerpt: truncate_excerpt(&r.chunk_text, 200),
                location: format!("Chunk {}", r.chunk_index + 1),
            })
            .collect()
    }

    /// Format search results as context for the LLM prompt.
    pub fn format_context(results: &[SearchResult]) -> String {
        if results.is_empty() {
            return String::new();
        }

        let mut context = String::from("## Relevant Documents\n\n");
        for (i, result) in results.iter().enumerate() {
            context.push_str(&format!(
                "**[{}]** (Source: {}, Relevance: {:.2})\n{}\n\n",
                i + 1,
                result.filename,
                result.score,
                result.chunk_text
            ));
        }
        context
    }
}

/// Internal merged result from vector + keyword search.
#[derive(Debug, Clone)]
struct MergedResult {
    document_id: String,
    filename: String,
    chunk_text: String,
    chunk_index: usize,
    score: f32,
    vector_score: f32,
    keyword_score: f32,
}

/// Extract a string payload value from a Qdrant scored point.
fn extract_payload_str(point: &qdrant_client::qdrant::ScoredPoint, key: &str) -> Option<String> {
    point.payload.get(key).and_then(|v| {
        match &v.kind {
            Some(qdrant_client::qdrant::value::Kind::StringValue(s)) => Some(s.clone()),
            _ => None,
        }
    })
}

/// Extract an integer payload value from a Qdrant scored point.
fn extract_payload_i64(point: &qdrant_client::qdrant::ScoredPoint, key: &str) -> Option<i64> {
    point.payload.get(key).and_then(|v| {
        match &v.kind {
            Some(qdrant_client::qdrant::value::Kind::IntegerValue(i)) => Some(*i),
            _ => None,
        }
    })
}

/// Simple tokenizer for keyword matching.
///
/// In production, replace with jieba for Chinese or a proper tokenizer.
fn tokenize(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| t.len() >= 2)
        .map(|t| t.to_string())
        .collect()
}

/// Calculate a simple lexical overlap score (proxy for BM25).
///
/// Uses Jaccard-like similarity: |query_terms ∩ document_terms| / |query_terms|
fn lexical_score(document: &str, query_terms: &[String]) -> f32 {
    if query_terms.is_empty() {
        return 0.0;
    }

    let doc_lower = document.to_lowercase();
    let matches = query_terms
        .iter()
        .filter(|term| doc_lower.contains(term.as_str()))
        .count();

    matches as f32 / query_terms.len() as f32
}

/// Truncate an excerpt to the given maximum length, adding "..." if needed.
fn truncate_excerpt(text: &str, max_len: usize) -> String {
    if text.len() <= max_len {
        text.to_string()
    } else {
        let truncated = &text[..max_len];
        format!("{}...", truncated)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_tokenize() {
        let tokens = tokenize("Hello World! Rust programming");
        assert!(tokens.contains(&"hello".to_string()));
        assert!(tokens.contains(&"world".to_string()));
        assert!(tokens.contains(&"rust".to_string()));
        // Single chars filtered
        assert!(!tokens.contains(&"a".to_string()));
    }

    #[test]
    fn test_lexical_score() {
        let terms = tokenize("rust programming language");
        let score = lexical_score("Rust is a systems programming language", &terms);
        assert!(score > 0.5);
    }

    #[test]
    fn test_truncate_excerpt() {
        let text = "This is a very long text that should be truncated at some point.";
        let truncated = truncate_excerpt(text, 20);
        assert_eq!(truncated.len(), 23); // 20 + "..."
        assert!(truncated.ends_with("..."));
    }

    #[test]
    fn test_format_context() {
        let results = vec![SearchResult {
            document_id: uuid::Uuid::new_v4(),
            filename: "test.txt".into(),
            chunk_text: "Test content".into(),
            score: 0.95,
            chunk_index: 0,
        }];

        let context = RetrievalEngine::format_context(&results);
        assert!(context.contains("test.txt"));
        assert!(context.contains("Test content"));
    }
}
