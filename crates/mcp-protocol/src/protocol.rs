//! JSON-RPC 2.0 protocol types for MCP (Model Context Protocol).
//!
//! MCP extends JSON-RPC 2.0 with additional semantics for AI tool discovery,
//! invocation, and resource access. This module defines the core message types
//! used by both MCP clients and servers.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

/// JSON-RPC 2.0 protocol version string.
pub const JSONRPC_VERSION: &str = "2.0";

/// Standard JSON-RPC error codes.
pub mod error_codes {
    pub const PARSE_ERROR: i32 = -32700;
    pub const INVALID_REQUEST: i32 = -32600;
    pub const METHOD_NOT_FOUND: i32 = -32601;
    pub const INVALID_PARAMS: i32 = -32602;
    pub const INTERNAL_ERROR: i32 = -32603;
    /// MCP-specific: tool not found
    pub const TOOL_NOT_FOUND: i32 = -32001;
    /// MCP-specific: tool execution failed
    pub const TOOL_EXECUTION_ERROR: i32 = -32002;
    /// MCP-specific: resource not found
    pub const RESOURCE_NOT_FOUND: i32 = -32003;
}
/// A JSON-RPC 2.0 request.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonRpcRequest {
    /// Must be "2.0"
    pub jsonrpc: String,
    /// Method name to invoke (e.g., "tools/call", "tools/list")
    pub method: String,
    /// Request parameters (can be positional array or named object)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
    /// Request ID for correlation (null for notifications)
    pub id: Value,
}

/// A JSON-RPC 2.0 response (success).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonRpcResponse {
    /// Must be "2.0"
    pub jsonrpc: String,
    /// The result of the method call
    pub result: Value,
    /// Correlated request ID
    pub id: Value,
}

/// A JSON-RPC 2.0 error response.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JsonRpcError {
    /// Must be "2.0"
    pub jsonrpc: String,
    /// Error details
    pub error: RpcErrorDetail,
    /// Correlated request ID (null if unparseable)
    pub id: Value,
}

/// Error detail structure in a JSON-RPC error response.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RpcErrorDetail {
    /// Numeric error code (see error_codes module)
    pub code: i32,
    /// Human-readable error message
    pub message: String,
    /// Optional additional error data
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl JsonRpcRequest {
    /// Create a new JSON-RPC request.
    pub fn new(method: impl Into<String>, params: Option<Value>) -> Self {
        Self {
            jsonrpc: JSONRPC_VERSION.into(),
            method: method.into(),
            params,
            id: Value::String(Uuid::new_v4().to_string()),
        }
    }

    /// Create a notification (no response expected).
    pub fn new_notification(method: impl Into<String>, params: Option<Value>) -> Self {
        Self {
            jsonrpc: JSONRPC_VERSION.into(),
            method: method.into(),
            params,
            id: Value::Null,
        }
    }
}

impl JsonRpcResponse {
    /// Create a success response.
    pub fn new(id: Value, result: Value) -> Self {
        Self {
            jsonrpc: JSONRPC_VERSION.into(),
            result,
            id,
        }
    }
}

impl JsonRpcError {
    /// Create an error response.
    pub fn new(id: Value, code: i32, message: impl Into<String>) -> Self {
        Self {
            jsonrpc: JSONRPC_VERSION.into(),
            error: RpcErrorDetail {
                code,
                message: message.into(),
                data: None,
            },
            id,
        }
    }

    /// Create an error response with additional data.
    pub fn with_data(id: Value, code: i32, message: impl Into<String>, data: Value) -> Self {
        Self {
            jsonrpc: JSONRPC_VERSION.into(),
            error: RpcErrorDetail {
                code,
                message: message.into(),
                data: Some(data),
            },
            id,
        }
    }
}

// ─── MCP-Specific Protocol Types ──────────────────────────────────────────────

/// MCP tool description (returned by tools/list).
///
/// Follows the MCP specification for tool definitions, which extends
/// the OpenAI function-calling schema format.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpTool {
    /// Unique tool name (e.g., "database_query", "web_search")
    pub name: String,

    /// Human-readable description for the LLM to understand when to use this tool
    pub description: String,

    /// JSON Schema describing the tool's input parameters
    pub input_schema: Value,
}

/// Parameters for the tools/call method.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCallParams {
    /// Name of the tool to invoke
    pub name: String,
    /// Arguments to pass to the tool (must conform to input_schema)
    pub arguments: Value,
}

/// Result of a tool execution.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolCallResult {
    /// The tool's output as a string (or structured content)
    pub content: Vec<ToolContent>,
    /// Whether the call was successful
    pub is_error: bool,
}

/// Content block within a tool result.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolContent {
    /// Content type: "text" or "resource"
    #[serde(rename = "type")]
    pub content_type: String,
    /// The actual content text
    pub text: String,
}

/// MCP server capabilities descriptor.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerCapabilities {
    /// Supported protocol version
    pub protocol_version: String,
    /// Available tools
    pub tools: Vec<McpTool>,
    /// Whether the server supports resources
    pub resources: bool,
    /// Whether the server supports prompts
    pub prompts: bool,
}

// ─── MCP Method Constants ─────────────────────────────────────────────────────

/// MCP protocol method names.
pub mod methods {
    /// Initialize the connection
    pub const INITIALIZE: &str = "initialize";
    /// List available tools
    pub const TOOLS_LIST: &str = "tools/list";
    /// Call a specific tool
    pub const TOOLS_CALL: &str = "tools/call";
    /// List available resources
    pub const RESOURCES_LIST: &str = "resources/list";
    /// Read a specific resource
    pub const RESOURCES_READ: &str = "resources/read";
    /// List available prompts
    pub const PROMPTS_LIST: &str = "prompts/list";
    /// Get a specific prompt
    pub const PROMPTS_GET: &str = "prompts/get";
    /// Server notification of tool list changes
    pub const NOTIFICATIONS_TOOLS_LIST_CHANGED: &str = "notifications/tools/list_changed";
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_request_serialization() {
        let req = JsonRpcRequest::new(
            "tools/list",
            Some(serde_json::json!({"filter": "all"})),
        );

        let json = serde_json::to_string(&req).unwrap();
        assert!(json.contains("\"jsonrpc\":\"2.0\""));
        assert!(json.contains("\"tools/list\""));
    }

    #[test]
    fn test_error_response() {
        let err = JsonRpcError::new(
            Value::String("req-1".into()),
            error_codes::METHOD_NOT_FOUND,
            "Method not implemented",
        );

        assert_eq!(err.error.code, -32601);
    }

    #[test]
    fn test_notification_has_null_id() {
        let notif = JsonRpcRequest::new_notification(
            methods::NOTIFICATIONS_TOOLS_LIST_CHANGED,
            None,
        );
        assert_eq!(notif.id, Value::Null);
    }
}
