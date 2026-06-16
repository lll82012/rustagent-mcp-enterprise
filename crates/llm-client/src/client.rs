//! LLM client implementation wrapping async-openai.
//!
//! Provides:
//! - Chat completion with streaming (SSE-compatible) and non-streaming modes
//! - Embedding generation for RAG vectorization
//! - Automatic retry with exponential backoff
//! - Token usage tracking
//! - Support for any OpenAI-compatible API (Azure, local LLMs, etc.)

use async_openai::{
    config::OpenAIConfig,
    types::{
        ChatCompletionRequestAssistantMessageArgs,
        ChatCompletionRequestMessage,
        ChatCompletionRequestSystemMessageArgs,
        ChatCompletionRequestUserMessageArgs,
        CreateChatCompletionRequest, CreateChatCompletionRequestArgs,
        CreateEmbeddingRequestArgs,
    },
    Client,
};
use common::errors::LlmError;
use common::AppResult;
use futures::StreamExt;
use std::pin::Pin;
use tokio_stream::Stream;

/// Core LLM client wrapping async-openai.
///
/// Supports any OpenAI-compatible API endpoint — just configure the base URL.
/// Handles retries, streaming, embeddings, and tool calling.
#[derive(Clone)]
pub struct LlmClient {
    /// Underlying async-openai client
    client: Client<OpenAIConfig>,
    /// Model name for chat completions
    chat_model: String,
    /// Model name for embeddings
    embedding_model: String,
    /// Default max tokens
    max_tokens: u32,
    /// Temperature
    temperature: f32,
    /// Maximum retries on failure
    max_retries: u32,
}

impl LlmClient {
    /// Create a new LLM client.
    ///
    /// # Arguments
    /// * `api_key` - API key for the LLM service
    /// * `base_url` - Base URL for the API (e.g., "https://api.openai.com/v1")
    /// * `chat_model` - Model name for chat (e.g., "gpt-4o")
    /// * `embedding_model` - Model name for embeddings
    /// * `max_tokens` - Default max tokens per completion
    /// * `temperature` - Sampling temperature (0.0 - 2.0)
    /// * `max_retries` - Maximum retry attempts on transient failures
    pub fn new(
        api_key: String,
        base_url: String,
        chat_model: String,
        embedding_model: String,
        max_tokens: u32,
        temperature: f32,
        max_retries: u32,
    ) -> Self {
        let config = OpenAIConfig::default()
            .with_api_base(base_url)
            .with_api_key(api_key);

        let client = Client::with_config(config);

        Self {
            client,
            chat_model,
            embedding_model,
            max_tokens,
            temperature,
            max_retries,
        }
    }

    /// Send a non-streaming chat completion request with retry logic.
    ///
    /// # Arguments
    /// * `messages` - Conversation history
    /// * `tools` - Optional tool definitions for function calling
    ///
    /// Returns the assistant's response text, tool calls, and token usage.
    pub async fn chat(
        &self,
        messages: &[(String, String)], // (role, content)
        tools: Option<&[serde_json::Value]>,
    ) -> AppResult<ChatCompletionResult> {
        let mut last_error = None;

        for attempt in 0..=self.max_retries {
            if attempt > 0 {
                // Exponential backoff: 2^attempt seconds
                let delay = std::time::Duration::from_secs(2u64.pow(attempt));
                tracing::warn!(
                    "LLM call failed, retrying in {:?} (attempt {}/{})",
                    delay,
                    attempt,
                    self.max_retries
                );
                tokio::time::sleep(delay).await;
            }

            match self.try_chat(messages, tools).await {
                Ok(result) => return Ok(result),
                Err(e) => {
                    tracing::error!("LLM attempt {} failed: {}", attempt, e);
                    last_error = Some(e);
                }
            }
        }

        Err(last_error.unwrap_or_else(|| {
            LlmError::ApiError("All retries exhausted".into()).into()
        }))
    }

    /// Single chat completion attempt (no retry).
    async fn try_chat(
        &self,
        messages: &[(String, String)],
        tools: Option<&[serde_json::Value]>,
    ) -> AppResult<ChatCompletionResult> {
        // Convert (role, content) tuples to API message types
        let api_messages: Vec<ChatCompletionRequestMessage> = messages
            .iter()
            .map(|(role, content)| match role.as_str() {
                "system" => ChatCompletionRequestSystemMessageArgs::default()
                    .content(content.clone())
                    .build()
                    .unwrap()
                    .into(),
                "assistant" => ChatCompletionRequestAssistantMessageArgs::default()
                    .content(content.clone())
                    .build()
                    .unwrap()
                    .into(),
                _ => ChatCompletionRequestUserMessageArgs::default()
                    .content(content.clone())
                    .build()
                    .unwrap()
                    .into(),
            })
            .collect();

        let mut request_builder = CreateChatCompletionRequestArgs::default();
        request_builder
            .model(&self.chat_model)
            .messages(api_messages)
            .max_tokens(self.max_tokens as u16)
            .temperature(self.temperature);

        // Attach tool definitions if provided
        if let Some(tools) = tools {
            // Convert serde_json::Value to async_openai tool types
            let api_tools: Vec<async_openai::types::ChatCompletionTool> = tools
                .iter()
                .filter_map(|t| {
                    let func: async_openai::types::FunctionObject =
                        serde_json::from_value(t.clone()).ok()?;
                    Some(async_openai::types::ChatCompletionTool {
                        function: func,
                        ..Default::default()
                    })
                })
                .collect();

            if !api_tools.is_empty() {
                request_builder.tools(api_tools);
            }
        }

        let request: CreateChatCompletionRequest = request_builder.build().map_err(|e| {
            LlmError::InvalidResponse(format!("Failed to build request: {}", e))
        })?;

        let response = self
            .client
            .chat()
            .create(request)
            .await
            .map_err(|e| LlmError::ApiError(format!("API call failed: {}", e)))?;

        let choice = response.choices.first().ok_or_else(|| {
            LlmError::InvalidResponse("No choices in response".into())
        })?;

        let content = choice
            .message
            .content
            .clone()
            .unwrap_or_default();

        let usage = response.usage.map(|u| common::TokenUsage {
            prompt_tokens: u.prompt_tokens,
            completion_tokens: u.completion_tokens,
            total_tokens: u.total_tokens,
        });

        // Extract tool calls if present
        let tool_calls: Option<Vec<common::ToolCall>> =
            choice.message.tool_calls.as_ref().map(|tc| {
                tc.iter()
                    .map(|call| common::ToolCall {
                        id: call.id.clone(),
                        name: call.function.name.clone(),
                        arguments: serde_json::from_str(&call.function.arguments)
                            .unwrap_or(serde_json::Value::Null),
                    })
                    .collect()
            });

        Ok(ChatCompletionResult {
            content,
            tool_calls,
            usage,
        })
    }

    /// Send a streaming chat completion request.
    ///
    /// Returns a stream of response chunks suitable for SSE delivery.
    /// Use this for real-time response display in the frontend.
    pub async fn chat_stream(
        &self,
        messages: &[(String, String)],
        tools: Option<&[serde_json::Value]>,
    ) -> AppResult<Pin<Box<dyn Stream<Item = AppResult<StreamChunk>> + Send>>> {
        let api_messages: Vec<ChatCompletionRequestMessage> = messages
            .iter()
            .map(|(role, content)| match role.as_str() {
                "system" => ChatCompletionRequestSystemMessageArgs::default()
                    .content(content.clone())
                    .build()
                    .unwrap()
                    .into(),
                "assistant" => ChatCompletionRequestAssistantMessageArgs::default()
                    .content(content.clone())
                    .build()
                    .unwrap()
                    .into(),
                _ => ChatCompletionRequestUserMessageArgs::default()
                    .content(content.clone())
                    .build()
                    .unwrap()
                    .into(),
            })
            .collect();

        let mut request_builder = CreateChatCompletionRequestArgs::default();
        request_builder
            .model(&self.chat_model)
            .messages(api_messages)
            .max_tokens(self.max_tokens as u16)
            .temperature(self.temperature)
            .stream(true);

        if let Some(tools) = tools {
            let api_tools: Vec<async_openai::types::ChatCompletionTool> = tools
                .iter()
                .filter_map(|t| {
                    let func: async_openai::types::FunctionObject =
                        serde_json::from_value(t.clone()).ok()?;
                    Some(async_openai::types::ChatCompletionTool {
                        function: func,
                        ..Default::default()
                    })
                })
                .collect();
            if !api_tools.is_empty() {
                request_builder.tools(api_tools);
            }
        }

        let request = request_builder.build().map_err(|e| {
            LlmError::InvalidResponse(format!("Failed to build stream request: {}", e))
        })?;

        let mut stream = self
            .client
            .chat()
            .create_stream(request)
            .await
            .map_err(|e| LlmError::StreamingError(format!("Stream creation failed: {}", e)))?;

        let output_stream = async_stream::stream! {
            while let Some(result) = stream.next().await {
                match result {
                    Ok(response) => {
                        if let Some(choice) = response.choices.first() {
                            if let Some(ref delta) = choice.delta.content {
                                yield Ok(StreamChunk {
                                    content: delta.clone(),
                                    done: choice.finish_reason.is_some(),
                                });
                            }
                        }
                    }
                    Err(e) => {
                        yield Err(LlmError::StreamingError(format!("Stream error: {}", e)).into());
                    }
                }
            }
        };

        Ok(Box::pin(output_stream))
    }

    /// Generate embeddings for a batch of texts.
    ///
    /// Used by the RAG service to vectorize document chunks and search queries.
    ///
    /// # Arguments
    /// * `texts` - Array of text strings to embed
    ///
    /// Returns a vector of embedding arrays (one per input text).
    pub async fn embed(&self, texts: &[String]) -> AppResult<Vec<Vec<f32>>> {
        let request = CreateEmbeddingRequestArgs::default()
            .model(&self.embedding_model)
            .input(texts.to_vec())
            .build()
            .map_err(|e| LlmError::InvalidResponse(format!("Build embedding request: {}", e)))?;

        let response = self
            .client
            .embeddings()
            .create(request)
            .await
            .map_err(|e| LlmError::ApiError(format!("Embedding API error: {}", e)))?;

        let embeddings: Vec<Vec<f32>> = response
            .data
            .into_iter()
            .map(|emb| emb.embedding.into_iter().map(|v| v as f32).collect())
            .collect();

        Ok(embeddings)
    }
}

/// Result of a chat completion call.
#[derive(Debug, Clone)]
pub struct ChatCompletionResult {
    /// Assistant's text response
    pub content: String,
    /// Tool calls requested by the model (if any)
    pub tool_calls: Option<Vec<common::ToolCall>>,
    /// Token usage stats
    pub usage: Option<common::TokenUsage>,
}

/// A single chunk from a streaming response.
#[derive(Debug, Clone, serde::Serialize)]
pub struct StreamChunk {
    /// Delta text content
    pub content: String,
    /// Whether the stream is complete
    pub done: bool,
}
