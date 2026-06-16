//! Intelligent text chunking for RAG document processing.
//!
//! Implements multiple chunking strategies:
//! - **Fixed-size** — splits text into equal-sized chunks with overlap
//! - **Semantic** — splits at natural boundaries (paragraphs, sentences)
//! - **Recursive** — recursively splits using a hierarchy of separators
//!
//! All chunkers preserve context through overlapping windows and
//! attach metadata for citation tracking.

use serde::{Deserialize, Serialize};
use unicode_segmentation::UnicodeSegmentation;

/// Configuration for text chunking.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChunkConfig {
    /// Target chunk size in characters
    pub chunk_size: usize,
    /// Overlap between adjacent chunks in characters
    pub chunk_overlap: usize,
    /// Whether to use semantic boundaries
    pub semantic: bool,
    /// Minimum chunk size (chunks below this are merged)
    pub min_chunk_size: usize,
}

impl Default for ChunkConfig {
    fn default() -> Self {
        Self {
            chunk_size: 512,
            chunk_overlap: 64,
            semantic: true,
            min_chunk_size: 100,
        }
    }
}

/// A single text chunk with metadata.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TextChunk {
    /// The chunk text content
    pub content: String,
    /// Index within the document (0-based)
    pub chunk_index: usize,
    /// Start character offset in the original document
    pub start_char: usize,
    /// End character offset in the original document
    pub end_char: usize,
    /// Document ID this chunk belongs to
    pub document_id: uuid::Uuid,
    /// Whether this is a header/intro chunk
    pub is_header: bool,
}

/// A document chunker that splits text into overlapping segments.
pub struct DocumentChunker {
    config: ChunkConfig,
}

impl DocumentChunker {
    /// Create a new chunker with the given configuration.
    pub fn new(config: ChunkConfig) -> Self {
        Self { config }
    }

    /// Split a document into chunks.
    ///
    /// # Arguments
    /// * `content` - The full document text
    /// * `document_id` - The document's UUID for metadata
    ///
    /// # Strategy
    /// 1. Normalize whitespace
    /// 2. If semantic mode, split at paragraph/sentence boundaries first
    /// 3. Split into overlapping chunks of target size
    /// 4. Merge undersized trailing chunks
    pub fn chunk(&self, content: &str, document_id: uuid::Uuid) -> Vec<TextChunk> {
        let normalized = self.normalize_text(content);

        let segments = if self.config.semantic {
            self.split_semantic(&normalized)
        } else {
            vec![normalized]
        };

        let mut chunks = Vec::new();
        let mut global_offset = 0usize;

        for segment in segments {
            let segment_chunks = self.split_fixed(&segment, document_id, global_offset);
            global_offset += segment.len();
            chunks.extend(segment_chunks);
        }

        // Renumber chunk indices
        for (i, chunk) in chunks.iter_mut().enumerate() {
            chunk.chunk_index = i;
        }

        // Merge undersized trailing chunks
        self.merge_small_chunks(&mut chunks);

        chunks
    }

    /// Normalize text by collapsing whitespace and trimming.
    fn normalize_text(&self, text: &str) -> String {
        text.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Split text at semantic boundaries (paragraphs, then sentences).
    fn split_semantic(&self, text: &str) -> Vec<String> {
        // First try paragraph splits
        let paragraphs: Vec<&str> = text.split("\n\n").collect();

        if paragraphs.len() > 1 {
            return paragraphs
                .iter()
                .filter(|p| !p.trim().is_empty())
                .map(|p| p.trim().to_string())
                .collect();
        }

        // Then try sentence splits
        let sentences: Vec<&str> = text
            .unicode_sentences()
            .collect();

        if sentences.len() > 1 {
            return sentences.iter().map(|s| s.to_string()).collect();
        }

        // Fall back to the whole text
        vec![text.to_string()]
    }

    /// Split text into fixed-size overlapping chunks.
    fn split_fixed(
        &self,
        text: &str,
        document_id: uuid::Uuid,
        base_offset: usize,
    ) -> Vec<TextChunk> {
        let mut chunks = Vec::new();
        let text_len = text.len();

        if text.is_empty() {
            return chunks;
        }

        let mut start = 0usize;
        let mut chunk_idx = 0usize;

        while start < text_len {
            let end = std::cmp::min(start + self.config.chunk_size, text_len);

            // Try to break at a word boundary
            let end = self.find_word_boundary(text, end);

            let chunk_text = text[start..end].trim().to_string();

            if !chunk_text.is_empty() {
                chunks.push(TextChunk {
                    content: chunk_text,
                    chunk_index: chunk_idx,
                    start_char: base_offset + start,
                    end_char: base_offset + end,
                    document_id,
                    is_header: chunk_idx == 0,
                });
                chunk_idx += 1;
            }

            // Calculate next start with overlap
            let next_start = if end >= text_len {
                text_len // done
            } else {
                end.saturating_sub(self.config.chunk_overlap)
            };

            // Prevent infinite loops
            if next_start <= start {
                break;
            }
            start = next_start;
        }

        chunks
    }

    /// Find the nearest word boundary for clean truncation.
    fn find_word_boundary(&self, text: &str, pos: usize) -> usize {
        if pos >= text.len() {
            return text.len();
        }

        // Look for a space within 20 chars before the target position
        let search_start = pos.saturating_sub(20);
        let prefix = &text[search_start..std::cmp::min(pos + 1, text.len())];

        if let Some(last_space) = prefix.rfind(' ') {
            let boundary = search_start + last_space;
            if boundary > search_start {
                return boundary;
            }
        }

        pos
    }

    /// Merge chunks that are smaller than the minimum size into the previous chunk.
    fn merge_small_chunks(&self, chunks: &mut Vec<TextChunk>) {
        let min_size = self.config.min_chunk_size;

        // Merge from the end to avoid index issues
        let mut i = chunks.len();
        while i > 1 {
            i -= 1;
            if chunks[i].content.len() < min_size {
                let tail = chunks.remove(i);
                if i > 0 {
                    chunks[i - 1].content.push(' ');
                    chunks[i - 1].content.push_str(&tail.content);
                    chunks[i - 1].end_char = tail.end_char;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_id() -> uuid::Uuid {
        uuid::Uuid::new_v4()
    }

    #[test]
    fn test_fixed_chunking() {
        let config = ChunkConfig {
            chunk_size: 100,
            chunk_overlap: 20,
            semantic: false,
            min_chunk_size: 30,
        };

        let chunker = DocumentChunker::new(config);
        let text = "A ".repeat(200); // 400 chars
        let doc_id = make_id();

        let chunks = chunker.chunk(&text, doc_id);

        assert!(chunks.len() > 1);
        for chunk in &chunks {
            assert!(chunk.content.len() <= 120); // chunk_size + some tolerance
        }
    }

    #[test]
    fn test_empty_text() {
        let chunker = DocumentChunker::new(ChunkConfig::default());
        let chunks = chunker.chunk("", make_id());
        assert!(chunks.is_empty());
    }

    #[test]
    fn test_semantic_split() {
        let config = ChunkConfig {
            semantic: true,
            ..ChunkConfig::default()
        };
        let chunker = DocumentChunker::new(config);

        let text = "First paragraph.\n\nSecond paragraph.\n\nThird paragraph.";
        let segments = chunker.split_semantic(text);

        assert_eq!(segments.len(), 3);
    }
}
