//! MCP Server implementation.
//!
//! Provides a JSON-RPC 2.0 server that handles MCP protocol requests.
//! Tools are registered with the server and can be discovered and invoked
//! by MCP clients. This is the core of the tool integration layer.

use crate::protocol::{
    error_codes, methods, JsonRpcError, JsonRpcRequest, JsonRpcResponse, McpTool, ServerCapabilities,
    ToolCallParams, ToolCallResult, ToolContent, JSONRPC_VERSION,
};
use common::errors::McpError;
use common::{AppError, AppResult};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::RwLock;

/// Type alias for a tool handler function.
///
/// Takes the tool arguments as JSON and returns a ToolCallResult.
/// Handlers are async and fallible.
pub type ToolHandler = Arc<
    dyn Fn(Value) -> std::pin::Pin<Box<dyn std::future::Future<Output = AppResult<ToolCallResult>> + Send>>
        + Send
        + Sync,
>;

/// Internal wrapper for a registered tool.
struct RegisteredTool {
    /// Tool metadata for discovery
    definition: McpTool,
    /// Handler function
    handler: ToolHandler,
}

/// The MCP Server — manages tool registration and request dispatching.
///
/// Thread-safe: all methods take `&self` and use internal locking.
/// Tools can be registered dynamically at runtime.
pub struct McpServer {
    /// Server metadata
    name: String,
    version: String,
    /// Registered tools indexed by name
    tools: RwLock<HashMap<String, RegisteredTool>>,
}

impl McpServer {
    /// Create a new MCP server.
    pub fn new(name: impl Into<String>, version: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            version: version.into(),
            tools: RwLock::new(HashMap::new()),
        }
    }

    /// Register a tool with the server.
    ///
    /// # Arguments
    /// * `tool` - Tool metadata (name, description, input schema)
    /// * `handler` - Async function to execute the tool
    pub async fn register_tool(
        &self,
        tool: McpTool,
        handler: impl Fn(Value) -> std::pin::Pin<Box<dyn std::future::Future<Output = AppResult<ToolCallResult>> + Send>>
            + Send
            + Sync
            + 'static,
    ) {
        let tool_name = tool.name.clone();
        let mut tools = self.tools.write().await;
        tools.insert(
            tool_name.clone(),
            RegisteredTool {
                definition: tool,
                handler: Arc::new(handler),
            },
        );
        tracing::info!("Registered MCP tool: {}", tool_name);
    }

    /// Unregister a tool by name.
    pub async fn unregister_tool(&self, name: &str) -> bool {
        let mut tools = self.tools.write().await;
        let removed = tools.remove(name).is_some();
        if removed {
            tracing::info!("Unregistered MCP tool: {}", name);
        }
        removed
    }

    /// Get all registered tool definitions.
    pub async fn list_tools(&self) -> Vec<McpTool> {
        let tools = self.tools.read().await;
        tools.values().map(|t| t.definition.clone()).collect()
    }

    /// Get server capabilities.
    pub async fn capabilities(&self) -> ServerCapabilities {
        let tools = self.tools.read().await;
        ServerCapabilities {
            protocol_version: JSONRPC_VERSION.into(),
            tools: tools.values().map(|t| t.definition.clone()).collect(),
            resources: false,
            prompts: false,
        }
    }

    /// Process an incoming JSON-RPC request and return the appropriate response.
    ///
    /// This is the main entry point for handling MCP protocol messages.
    /// Supports both standard requests (with ID) and notifications (null ID).
    pub async fn handle_request(&self, request: JsonRpcRequest) -> Option<String> {
        let is_notification = request.id.is_null();

        match request.method.as_str() {
            methods::INITIALIZE => {
                let caps = self.capabilities().await;
                let result = serde_json::to_value(caps).unwrap_or_default();
                if is_notification {
                    None
                } else {
                    Some(self.make_response(request.id, result))
                }
            }

            methods::TOOLS_LIST => {
                let tools = self.list_tools().await;
                let result = serde_json::json!({ "tools": tools });
                if is_notification {
                    None
                } else {
                    Some(self.make_response(request.id, result))
                }
            }

            methods::TOOLS_CALL => {
                let response = self.handle_tool_call(request.params).await;
                if is_notification {
                    None
                } else {
                    Some(self.make_response_or_error(request.id, response))
                }
            }

            // Unknown method
            _ => {
                if is_notification {
                    None
                } else {
                    let error = JsonRpcError::new(
                        request.id,
                        error_codes::METHOD_NOT_FOUND,
                        format!("Method not found: {}", request.method),
                    );
                    Some(serde_json::to_string(&error).unwrap_or_default())
                }
            }
        }
    }

    /// Handle a raw JSON-RPC string and return the response string (if any).
    pub async fn handle_message(&self, message: &str) -> Option<String> {
        match serde_json::from_str::<JsonRpcRequest>(message) {
            Ok(request) => self.handle_request(request).await,
            Err(e) => {
                // Return a parse error if we can extract an ID
                let error = JsonRpcError::new(
                    Value::Null,
                    error_codes::PARSE_ERROR,
                    format!("Parse error: {}", e),
                );
                Some(serde_json::to_string(&error).unwrap_or_default())
            }
        }
    }

    /// Execute a tool call based on the request parameters.
    async fn handle_tool_call(&self, params: Option<Value>) -> AppResult<ToolCallResult> {
        let params_value = params.ok_or_else(|| McpError::ProtocolError {
            code: error_codes::INVALID_PARAMS,
            message: "Missing tool call parameters".into(),
        })?;

        // Deserialize from Value to ToolCallParams
        let call_params: ToolCallParams = serde_json::from_value(params_value)
            .map_err(|e| McpError::ProtocolError {
                code: error_codes::INVALID_PARAMS,
                message: format!("Invalid parameters: {}", e),
            })?;

        let tools = self.tools.read().await;
        let tool = tools.get(&call_params.name).ok_or_else(|| {
            McpError::ToolNotFound(format!("Tool not found: {}", call_params.name))
        })?;

        // Execute the handler
        (tool.handler)(call_params.arguments).await
    }
}

impl McpServer {
    /// Helper: create a success JSON-RPC response string.
    fn make_response(&self, id: Value, result: Value) -> String {
        let response = JsonRpcResponse::new(id, result);
        serde_json::to_string(&response).unwrap_or_default()
    }

    /// Helper: create either a success or error JSON-RPC response.
    fn make_response_or_error(&self, id: Value, result: AppResult<ToolCallResult>) -> String {
        match result {
            Ok(tool_result) => {
                let response = JsonRpcResponse::new(id, serde_json::to_value(tool_result).unwrap());
                serde_json::to_string(&response).unwrap_or_default()
            }
            Err(e) => {
                let (code, message) = match e {
                    AppError::Mcp(ref mcp_err) => match mcp_err {
                        McpError::ToolNotFound(_) => (error_codes::TOOL_NOT_FOUND, e.to_string()),
                        McpError::ToolExecutionError(_) => {
                            (error_codes::TOOL_EXECUTION_ERROR, e.to_string())
                        }
                        _ => (error_codes::INTERNAL_ERROR, e.to_string()),
                    },
                    _ => (error_codes::INTERNAL_ERROR, e.to_string()),
                };
                let error = JsonRpcError::new(id, code, message);
                serde_json::to_string(&error).unwrap_or_default()
            }
        }
    }
}

// ─── Built-in Tool Implementations ────────────────────────────────────────────

/// Register all built-in system tools with an MCP server.
///
/// These tools provide core capabilities:
/// - `echo` — returns the input (for testing)
/// - `get_current_time` — returns the current UTC time
/// - `http_get` — performs an HTTP GET request
/// - `calculator` — evaluates simple arithmetic expressions
pub async fn register_builtin_tools(server: &McpServer) {
    // Echo tool — for testing connectivity
    server
        .register_tool(
            McpTool {
                name: "echo".into(),
                description: "Echoes back the input message. Useful for testing tool connectivity."
                    .into(),
                input_schema: serde_json::json!({
                    "type": "object",
                    "properties": {
                        "message": {"type": "string", "description": "The message to echo back"}
                    },
                    "required": ["message"]
                }),
            },
            |args| {
                Box::pin(async move {
                    let msg = args["message"].as_str().unwrap_or("").to_string();
                    Ok(ToolCallResult {
                        content: vec![ToolContent {
                            content_type: "text".into(),
                            text: format!("Echo: {}", msg),
                        }],
                        is_error: false,
                    })
                })
            },
        )
        .await;

    // Current time tool
    server
        .register_tool(
            McpTool {
                name: "get_current_time".into(),
                description: "Returns the current UTC date and time in ISO 8601 format.".into(),
                input_schema: serde_json::json!({
                    "type": "object",
                    "properties": {
                        "timezone": {
                            "type": "string",
                            "description": "Timezone offset (e.g., '+08:00'), defaults to UTC"
                        }
                    }
                }),
            },
            |_args| {
                Box::pin(async move {
                    let now = chrono::Utc::now();
                    Ok(ToolCallResult {
                        content: vec![ToolContent {
                            content_type: "text".into(),
                            text: format!("Current UTC time: {}", now.to_rfc3339()),
                        }],
                        is_error: false,
                    })
                })
            },
        )
        .await;

    // HTTP GET tool
    server
        .register_tool(
            McpTool {
                name: "http_get".into(),
                description: "Performs an HTTP GET request to the specified URL and returns the response body as text."
                    .into(),
                input_schema: serde_json::json!({
                    "type": "object",
                    "properties": {
                        "url": {"type": "string", "description": "The URL to fetch"},
                        "headers": {
                            "type": "object",
                            "description": "Optional HTTP headers"
                        }
                    },
                    "required": ["url"]
                }),
            },
            |args| {
                Box::pin(async move {
                    let url = match args["url"].as_str() {
                        Some(u) => u.to_string(),
                        None => {
                            return Ok(ToolCallResult {
                                content: vec![ToolContent {
                                    content_type: "text".into(),
                                    text: "Error: 'url' parameter is required".into(),
                                }],
                                is_error: true,
                            });
                        }
                    };

                    let client = reqwest::Client::new();
                    let mut req = client.get(&url).timeout(std::time::Duration::from_secs(30));

                    // Add custom headers if provided
                    if let Some(headers) = args["headers"].as_object() {
                        for (key, value) in headers {
                            if let Some(v) = value.as_str() {
                                req = req.header(key.as_str(), v);
                            }
                        }
                    }

                    match req.send().await {
                        Ok(resp) => {
                            let status = resp.status();
                            let body = resp.text().await.unwrap_or_default();
                            let truncated = if body.len() > 10000 {
                                format!("{}... (truncated)", &body[..10000])
                            } else {
                                body
                            };
                            Ok(ToolCallResult {
                                content: vec![ToolContent {
                                    content_type: "text".into(),
                                    text: format!("HTTP {} {}\n{}", status.as_u16(),
                                        status.canonical_reason().unwrap_or(""), truncated),
                                }],
                                is_error: !status.is_success(),
                            })
                        }
                        Err(e) => Ok(ToolCallResult {
                            content: vec![ToolContent {
                                content_type: "text".into(),
                                text: format!("HTTP request failed: {}", e),
                            }],
                            is_error: true,
                        }),
                    }
                })
            },
        )
        .await;

    tracing::info!("Registered {} built-in MCP tools", 3);
}

// ─── Helper: parse ToolCallParams from raw JSON ───────────────────────────────

impl From<Value> for ToolCallParams {
    fn from(value: Value) -> Self {
        // If the value has a "name" field, deserialize directly
        if let Ok(params) = serde_json::from_value(value.clone()) {
            return params;
        }
        // Otherwise, treat the value itself as the arguments with an empty name
        ToolCallParams {
            name: String::new(),
            arguments: value,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_echo_tool() {
        let server = McpServer::new("test-server", "1.0");
        register_builtin_tools(&server).await;

        let req = JsonRpcRequest::new(
            methods::TOOLS_CALL,
            Some(serde_json::json!({
                "name": "echo",
                "arguments": {"message": "hello world"}
            })),
        );

        let response = server.handle_request(req).await;
        assert!(response.is_some());
        let resp_str = response.unwrap();
        assert!(resp_str.contains("Echo: hello world"));
    }

    #[tokio::test]
    async fn test_tools_list() {
        let server = McpServer::new("test-server", "1.0");
        register_builtin_tools(&server).await;

        let req = JsonRpcRequest::new(methods::TOOLS_LIST, None);
        let response = server.handle_request(req).await;
        assert!(response.is_some());
        let resp_str = response.unwrap();
        assert!(resp_str.contains("echo"));
        assert!(resp_str.contains("get_current_time"));
    }

    #[tokio::test]
    async fn test_unknown_method() {
        let server = McpServer::new("test-server", "1.0");

        let req = JsonRpcRequest::new("nonexistent_method", None);
        let response = server.handle_request(req).await;
        assert!(response.is_some());
        let resp_str = response.unwrap();
        assert!(resp_str.contains("Method not found"));
    }
}
