//! LLM Client — OpenAI-compatible API wrapper with streaming, embeddings, and retries.
//!
//! This crate provides a unified interface for interacting with large language models.
//! It supports any OpenAI-compatible API (OpenAI, Azure OpenAI, local Ollama, etc.)
//!
//! # Features
//! - Chat completion (streaming and non-streaming)
//! - Embedding generation for RAG
//! - Automatic retry with exponential backoff
//! - Tool/function calling support
//! - Token usage tracking

pub mod client;

pub use client::{ChatCompletionResult, LlmClient, StreamChunk};
