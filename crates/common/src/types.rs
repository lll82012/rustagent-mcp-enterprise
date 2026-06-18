//! Shared domain types used across all crates in the platform.
//!
//! These types represent the core data model for chat messages, documents,
//! tool definitions, agent state, and API responses.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

// ─── Chat & Messaging ─────────────────────────────────────────────────────────

/// Role of a message participant in a conversation.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum MessageRole {
    System,
    User,
    Assistant,
    Tool,
}

impl std::fmt::Display for MessageRole {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MessageRole::System => write!(f, "system"),
            MessageRole::User => write!(f, "user"),
            MessageRole::Assistant => write!(f, "assistant"),
            MessageRole::Tool => write!(f, "tool"),
        }
    }
}

/// A single chat message.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    /// Unique message identifier
    pub id: Uuid,
    /// Conversation this message belongs to
    pub conversation_id: Uuid,
    /// Role of the sender
    pub role: MessageRole,
    /// Message content
    pub content: String,
    /// Optional name of the tool that generated this message
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_name: Option<String>,
    /// Optional tool call ID for correlation
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    /// Creation timestamp
    pub created_at: DateTime<Utc>,
}

/// A request to the chat API.
#[derive(Debug, Clone, Deserialize)]
pub struct ChatRequest {
    /// Conversation ID (creates new if absent)
    #[serde(default)]
    pub conversation_id: Option<Uuid>,
    /// The user's message
    pub message: String,
    /// Enable RAG search in this conversation
    #[serde(default)]
    pub enable_rag: bool,
    /// Enable tool calling
    #[serde(default = "default_true")]
    pub enable_tools: bool,
    /// Stream the response
    #[serde(default)]
    pub stream: bool,
    /// Custom system prompt override
    #[serde(default)]
    pub system_prompt: Option<String>,
    /// Knowledge base IDs to search
    #[serde(default)]
    pub knowledge_base_ids: Vec<Uuid>,
}

/// A streaming chunk of a chat response.
#[derive(Debug, Clone, Serialize)]
pub struct ChatStreamChunk {
    /// The delta content
    pub content: String,
    /// Whether this is the final chunk
    pub done: bool,
    /// Citations from RAG (only on final chunk)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub citations: Option<Vec<Citation>>,
    /// Tool calls made during generation
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<ToolCall>>,
}

/// A complete (non-streaming) chat response.
#[derive(Debug, Clone, Serialize)]
pub struct ChatResponse {
    /// Conversation ID
    pub conversation_id: Uuid,
    /// The assistant's response
    pub content: String,
    /// Citations from RAG
    #[serde(skip_serializing_if = "Option::is_none")]
    pub citations: Option<Vec<Citation>>,
    /// Tool calls made
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_calls: Option<Vec<ToolCall>>,
    /// Token usage statistics
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage: Option<TokenUsage>,
}

// ─── RAG & Documents ──────────────────────────────────────────────────────────

/// A document stored in the knowledge base.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Document {
    /// Unique document ID
    pub id: Uuid,
    /// Owner user ID
    pub user_id: Uuid,
    /// Original filename
    pub filename: String,
    /// MIME type
    pub mime_type: String,
    /// Full extracted text content
    pub content: String,
    /// Number of text chunks
    pub chunk_count: i32,
    /// Total size in bytes
    pub size_bytes: i64,
    /// Upload timestamp
    pub created_at: DateTime<Utc>,
}

/// A document upload request (metadata only, content via multipart).
#[derive(Debug, Clone, Deserialize)]
pub struct DocumentUploadRequest {
    /// Optional knowledge base ID
    #[serde(default)]
    pub knowledge_base_id: Option<Uuid>,
    /// Optional tags
    #[serde(default)]
    pub tags: Vec<String>,
}

/// A search request against the knowledge base.
#[derive(Debug, Clone, Deserialize)]
pub struct SearchRequest {
    /// Search query
    pub query: String,
    /// Number of results to return
    #[serde(default = "default_top_k")]
    pub top_k: u64,
    /// Minimum similarity threshold
    #[serde(default = "default_threshold")]
    pub threshold: f32,
    /// Filter by knowledge base IDs
    #[serde(default)]
    pub knowledge_base_ids: Vec<Uuid>,
}

/// A single search result with citation information.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchResult {
    /// Document ID
    pub document_id: Uuid,
    /// Document filename
    pub filename: String,
    /// Matching text chunk
    pub chunk_text: String,
    /// Similarity score
    pub score: f32,
    /// Chunk index within the document
    pub chunk_index: usize,
}

/// A citation linking to a source document.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Citation {
    /// Document ID
    pub document_id: Uuid,
    /// Document filename
    pub filename: String,
    /// The relevant text excerpt
    pub excerpt: String,
    /// Page or chunk number
    pub location: String,
}

// ─── Tools ────────────────────────────────────────────────────────────────────

/// Definition of a tool that can be called by the agent.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolDefinition {
    /// Unique tool name
    pub name: String,
    /// Human-readable description
    pub description: String,
    /// JSON Schema for the tool's input parameters
    pub input_schema: serde_json::Value,
}

/// A request from the LLM to call a tool.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCall {
    /// Unique call ID for correlation
    pub id: String,
    /// Tool name
    pub name: String,
    /// Arguments for the tool call
    pub arguments: serde_json::Value,
}

/// Result of a tool call execution.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolResult {
    /// Correlated call ID
    pub call_id: String,
    /// Tool name
    pub name: String,
    /// Result content (serialized as string for LLM consumption)
    pub content: String,
    /// Whether the call succeeded
    pub success: bool,
    /// Error message if failed
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

// ─── Agent ────────────────────────────────────────────────────────────────────

/// State of an agent during task execution.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub enum AgentState {
    /// Waiting for a task
    Idle,
    /// Planning the task decomposition
    Planning,
    /// Retrieving relevant information (RAG)
    Retrieving,
    /// Executing tool calls
    Executing,
    /// Summarizing and generating the final response
    Summarizing,
    /// Task completed successfully
    Complete,
    /// An error occurred
    Error,
}

impl std::fmt::Display for AgentState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AgentState::Idle => write!(f, "idle"),
            AgentState::Planning => write!(f, "planning"),
            AgentState::Retrieving => write!(f, "retrieving"),
            AgentState::Executing => write!(f, "executing"),
            AgentState::Summarizing => write!(f, "summarizing"),
            AgentState::Complete => write!(f, "complete"),
            AgentState::Error => write!(f, "error"),
        }
    }
}

/// A step in a task execution plan.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlanStep {
    /// Step number
    pub step_number: usize,
    /// Description of what to do
    pub description: String,
    /// Whether this step requires RAG
    pub requires_retrieval: bool,
    /// Tool name to call (if any)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_name: Option<String>,
    /// Expected output type
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_type: Option<String>,
}

/// The complete execution plan for a task.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecutionPlan {
    /// Plan identifier
    pub id: Uuid,
    /// Original user query
    pub query: String,
    /// Decomposed steps
    pub steps: Vec<PlanStep>,
    /// Estimated complexity (1-10)
    pub complexity: u8,
    /// Whether the plan is still being refined
    pub is_partial: bool,
}

// ─── Token Usage ──────────────────────────────────────────────────────────────

/// Token usage statistics for an LLM call.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TokenUsage {
    /// Prompt tokens used
    pub prompt_tokens: u32,
    /// Completion tokens used
    pub completion_tokens: u32,
    /// Total tokens used
    pub total_tokens: u32,
}

// ─── API Response Helpers ─────────────────────────────────────────────────────

/// Standard paginated API response.
#[derive(Debug, Clone, Serialize)]
pub struct PaginatedResponse<T: Serialize> {
    /// Items in this page
    pub items: Vec<T>,
    /// Total number of items
    pub total: i64,
    /// Current page number (0-based)
    pub page: u32,
    /// Items per page
    pub page_size: u32,
}

/// Standard API response wrapper.
#[derive(Debug, Clone, Serialize)]
pub struct ApiResponse<T: Serialize> {
    /// Whether the request succeeded
    pub success: bool,
    /// Response data
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<T>,
    /// Error message (on failure)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl<T: Serialize> ApiResponse<T> {
    /// Create a successful response.
    pub fn ok(data: T) -> Self {
        Self {
            success: true,
            data: Some(data),
            error: None,
        }
    }

    /// Create an error response.
    pub fn err(message: impl Into<String>) -> Self {
        Self {
            success: false,
            data: None,
            error: Some(message.into()),
        }
    }
}

// ─── Auth & User Management ──────────────────────────────────────────────────────

/// User registration request.
#[derive(Debug, Clone, Deserialize)]
pub struct RegisterRequest {
    /// Desired username
    pub username: String,
    /// Email address
    pub email: String,
    /// Password (min 8 characters, stored hashed)
    pub password: String,
}

/// User role for RBAC.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum UserRole {
    Admin,
    User,
}

impl std::fmt::Display for UserRole {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            UserRole::Admin => write!(f, "admin"),
            UserRole::User => write!(f, "user"),
        }
    }
}

/// Public user profile (safe to expose in API responses).
#[derive(Debug, Clone, Serialize)]
pub struct UserProfile {
    pub id: Uuid,
    pub username: String,
    pub email: String,
    pub role: UserRole,
    pub is_active: bool,
    pub created_at: DateTime<Utc>,
}

/// Login response with JWT token.
#[derive(Debug, Clone, Serialize)]
pub struct LoginResponse {
    pub token: String,
    pub token_type: String,
    pub expires_in: i64,
    pub user: UserProfile,
}

/// Knowledge base management types.
#[derive(Debug, Clone, Deserialize)]
pub struct CreateKnowledgeBaseRequest {
    pub name: String,
    #[serde(default)]
    pub description: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AddDocumentToKbRequest {
    pub document_id: Uuid,
}

/// Conversation update request.
#[derive(Debug, Clone, Deserialize)]
pub struct UpdateConversationRequest {
    pub title: String,
}

/// API key creation request.
#[derive(Debug, Clone, Deserialize)]
pub struct CreateApiKeyRequest {
    pub name: String,
    #[serde(default)]
    pub expires_in_days: Option<i32>,
}

// ─── Default Helpers ──────────────────────────────────────────────────────────

fn default_true() -> bool {
    true
}

fn default_top_k() -> u64 {
    5
}

fn default_threshold() -> f32 {
    0.7
}
