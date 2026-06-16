//! Unified error handling for the entire platform.
//!
//! Uses `thiserror` for structured error types and automatic conversions
//! between error domains. Every crate in the workspace uses these base types.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};

/// Top-level application error enum.
///
/// Covers all error domains: LLM, RAG, MCP, Agent, Database, Auth, HTTP, and generic I/O.
/// Each variant carries contextual information for debugging and user-facing messages.
#[derive(Debug, thiserror::Error)]
pub enum AppError {
    /// LLM / AI model interaction errors
    #[error("LLM error: {0}")]
    Llm(#[from] LlmError),

    /// RAG retrieval and document processing errors
    #[error("RAG error: {0}")]
    Rag(#[from] RagError),

    /// MCP protocol and tool execution errors
    #[error("MCP error: {0}")]
    Mcp(#[from] McpError),

    /// Agent orchestration and state errors
    #[error("Agent error: {0}")]
    Agent(#[from] AgentError),

    /// Database connection and query errors
    #[error("Database error: {0}")]
    Database(#[from] sqlx::Error),

    /// Authentication and authorization errors
    #[error("Auth error: {0}")]
    Auth(#[from] AuthError),

    /// HTTP client and server errors
    #[error("HTTP error: {0}")]
    Http(#[from] HttpError),

    /// Generic I/O errors (file operations, etc.)
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// Serialization errors
    #[error("Serialization error: {0}")]
    Serde(#[from] serde_json::Error),

    /// Configuration errors
    #[error("Configuration error: {0}")]
    Config(String),

    /// Validation errors (user input)
    #[error("Validation error: {0}")]
    Validation(String),

    /// External service errors
    #[error("External service error: {0}")]
    External(String),

    /// Not found errors
    #[error("Not found: {0}")]
    NotFound(String),

    /// Rate limit exceeded
    #[error("Rate limit exceeded: {0}")]
    RateLimit(String),

    /// Internal errors (unexpected, should be logged)
    #[error("Internal error: {0}")]
    Internal(#[from] anyhow::Error),
}

/// LLM-specific error types.
#[derive(Debug, thiserror::Error)]
pub enum LlmError {
    #[error("API call failed: {0}")]
    ApiError(String),

    #[error("Rate limit exceeded, retry after {retry_after}s")]
    RateLimit { retry_after: u64 },

    #[error("Token limit exceeded: {0}")]
    TokenLimit(String),

    #[error("Invalid response: {0}")]
    InvalidResponse(String),

    #[error("Streaming error: {0}")]
    StreamingError(String),

    #[error("Model timeout: {0}")]
    Timeout(String),
}

/// RAG-specific error types.
#[derive(Debug, thiserror::Error)]
pub enum RagError {
    #[error("Document parsing failed: {0}")]
    ParseError(String),

    #[error("Embedding generation failed: {0}")]
    EmbeddingError(String),

    #[error("Vector store error: {0}")]
    VectorStoreError(String),

    #[error("Chunking error: {0}")]
    ChunkingError(String),

    #[error("Retrieval error: {0}")]
    RetrievalError(String),
}

/// MCP protocol error types.
#[derive(Debug, thiserror::Error)]
pub enum McpError {
    #[error("Protocol error (code {code}): {message}")]
    ProtocolError { code: i32, message: String },

    #[error("Tool not found: {0}")]
    ToolNotFound(String),

    #[error("Tool execution failed: {0}")]
    ToolExecutionError(String),

    #[error("Connection error: {0}")]
    ConnectionError(String),

    #[error("Serialization error: {0}")]
    SerializationError(String),
}

/// Agent orchestration error types.
#[derive(Debug, thiserror::Error)]
pub enum AgentError {
    #[error("State transition error: from {from} to {to}")]
    StateTransition { from: String, to: String },

    #[error("Planning failed: {0}")]
    PlanningError(String),

    #[error("Execution failed: {0}")]
    ExecutionError(String),

    #[error("Maximum retries exceeded: {0}")]
    MaxRetriesExceeded(u32),

    #[error("Task timeout: {0}")]
    Timeout(String),
}

/// Authentication error types.
#[derive(Debug, thiserror::Error)]
pub enum AuthError {
    #[error("Invalid credentials")]
    InvalidCredentials,

    #[error("Token expired")]
    TokenExpired,

    #[error("Invalid token")]
    InvalidToken,

    #[error("Insufficient permissions: {0}")]
    InsufficientPermissions(String),

    #[error("User not found")]
    UserNotFound,
}

/// HTTP error types.
#[derive(Debug, thiserror::Error)]
pub enum HttpError {
    #[error("Bad request: {0}")]
    BadRequest(String),

    #[error("Request timeout")]
    Timeout,

    #[error("Too many requests")]
    TooManyRequests,
}

/// Convenience type alias for Result with AppError.
pub type AppResult<T> = Result<T, AppError>;

/// Convert AppError into an HTTP response.
///
/// Maps each error variant to the most appropriate HTTP status code
/// and produces a JSON error body with code, message, and optional details.
impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let (status, message) = match &self {
            AppError::Llm(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
            AppError::Rag(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
            AppError::Mcp(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
            AppError::Agent(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
            AppError::Database(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
            AppError::Auth(e) => (StatusCode::UNAUTHORIZED, e.to_string()),
            AppError::Http(e @ HttpError::BadRequest(_)) => (StatusCode::BAD_REQUEST, e.to_string()),
            AppError::Http(e @ HttpError::Timeout) => (StatusCode::GATEWAY_TIMEOUT, e.to_string()),
            AppError::Http(e @ HttpError::TooManyRequests) => {
                (StatusCode::TOO_MANY_REQUESTS, e.to_string())
            }
            AppError::Io(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
            AppError::Serde(e) => (StatusCode::BAD_REQUEST, e.to_string()),
            AppError::Config(msg) => (StatusCode::INTERNAL_SERVER_ERROR, msg.clone()),
            AppError::Validation(msg) => (StatusCode::BAD_REQUEST, msg.clone()),
            AppError::External(msg) => (StatusCode::BAD_GATEWAY, msg.clone()),
            AppError::NotFound(msg) => (StatusCode::NOT_FOUND, msg.clone()),
            AppError::RateLimit(msg) => (StatusCode::TOO_MANY_REQUESTS, msg.clone()),
            AppError::Internal(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
        };

        let body = serde_json::json!({
            "error": {
                "message": message,
                "code": status.as_u16(),
            }
        });

        (status, axum::Json(body)).into_response()
    }
}

impl From<config::ConfigError> for AppError {
    fn from(e: config::ConfigError) -> Self {
        AppError::Config(e.to_string())
    }
}
