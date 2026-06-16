//! MCP Client implementation.
//!
//! Provides a client for communicating with MCP servers over JSON-RPC 2.0.
//! Supports tool discovery, invocation, and connection lifecycle management.

use crate::protocol::{
    error_codes, methods, JsonRpcRequest, JsonRpcResponse, McpTool, ServerCapabilities,
    ToolCallResult,
};
use common::errors::McpError;
use common::{AppError, AppResult};
use reqwest::Client as HttpClient;
use serde_json::Value;
use std::sync::Arc;
use tokio::sync::RwLock;

/// A client connection to an MCP server.
///
/// Manages the HTTP connection and provides methods for:
/// - Server initialization and capability discovery
/// - Listing available tools
/// - Calling tools with arguments
///
/// Thread-safe: uses internal locking for connection state.
pub struct McpClient {
    /// Server endpoint URL
    endpoint: String,
    /// HTTP client for requests
    http_client: HttpClient,
    /// Server capabilities (populated after initialize())
    capabilities: RwLock<Option<ServerCapabilities>>,
}

impl McpClient {
    /// Create a new MCP client pointing to a server endpoint.
    ///
    /// # Arguments
    /// * `endpoint` - Full URL to the MCP server's JSON-RPC endpoint
    pub fn new(endpoint: impl Into<String>) -> Self {
        Self {
            endpoint: endpoint.into(),
            http_client: HttpClient::new(),
            capabilities: RwLock::new(None),
        }
    }

    /// Create an MCP client with a custom HTTP client (for proxy, TLS config, etc.).
    pub fn with_http_client(endpoint: impl Into<String>, http_client: HttpClient) -> Self {
        Self {
            endpoint: endpoint.into(),
            http_client,
            capabilities: RwLock::new(None),
        }
    }

    /// Initialize the connection to the MCP server.
    ///
    /// Sends the `initialize` request and caches the server's capabilities.
    /// Must be called before using `list_tools()` or `call_tool()`.
    pub async fn initialize(&self) -> AppResult<ServerCapabilities> {
        let request = JsonRpcRequest::new(methods::INITIALIZE, None);

        let response = self.send_request(&request).await?;

        let caps: ServerCapabilities = serde_json::from_value(response.result)
            .map_err(|e| McpError::ConnectionError(format!("Invalid capabilities response: {}", e)))?;

        let mut stored = self.capabilities.write().await;
        *stored = Some(caps.clone());

        tracing::info!(
            "Connected to MCP server at {}, {} tools available",
            self.endpoint,
            caps.tools.len()
        );

        Ok(caps)
    }

    /// List all tools available on the server.
    ///
    /// Requires `initialize()` to have been called first.
    pub async fn list_tools(&self) -> AppResult<Vec<McpTool>> {
        let caps = self.capabilities.read().await;
        if caps.is_none() {
            return Err(McpError::ConnectionError(
                "Client not initialized. Call initialize() first.".into(),
            )
            .into());
        }

        let request = JsonRpcRequest::new(methods::TOOLS_LIST, None);
        let response = self.send_request(&request).await?;

        #[derive(serde::Deserialize)]
        struct ToolsListResult {
            tools: Vec<McpTool>,
        }

        let result: ToolsListResult = serde_json::from_value(response.result)
            .map_err(|e| McpError::ConnectionError(format!("Invalid tools list: {}", e)))?;

        Ok(result.tools)
    }

    /// Call a tool on the MCP server.
    ///
    /// # Arguments
    /// * `name` - The tool name to invoke
    /// * `arguments` - Tool arguments as a JSON value
    ///
    /// Returns the tool's execution result.
    pub async fn call_tool(
        &self,
        name: impl Into<String>,
        arguments: Value,
    ) -> AppResult<ToolCallResult> {
        let name = name.into();
        let params = serde_json::json!({
            "name": name,
            "arguments": arguments,
        });

        let request = JsonRpcRequest::new(methods::TOOLS_CALL, Some(params));
        let response = self.send_request(&request).await?;

        let tool_result: ToolCallResult = serde_json::from_value(response.result).map_err(|e| {
            McpError::ToolExecutionError(format!("Failed to parse tool result: {}", e))
        })?;

        Ok(tool_result)
    }

    /// Send a JSON-RPC request to the server and parse the response.
    async fn send_request(&self, request: &JsonRpcRequest) -> AppResult<JsonRpcResponse> {
        let request_body = serde_json::to_string(request)
            .map_err(|e| McpError::SerializationError(e.to_string()))?;

        let http_response = self
            .http_client
            .post(&self.endpoint)
            .header("Content-Type", "application/json")
            .body(request_body)
            .send()
            .await
            .map_err(|e| McpError::ConnectionError(format!("HTTP request failed: {}", e)))?;

        let status = http_response.status();
        let response_body = http_response
            .text()
            .await
            .map_err(|e| McpError::ConnectionError(format!("Failed to read response: {}", e)))?;

        if !status.is_success() {
            return Err(McpError::ConnectionError(format!(
                "Server returned HTTP {}: {}",
                status.as_u16(),
                response_body
            ))
            .into());
        }

        // Try to parse as error first
        if let Ok(error_response) =
            serde_json::from_str::<crate::protocol::JsonRpcError>(&response_body)
        {
            return Err(McpError::ProtocolError {
                code: error_response.error.code,
                message: error_response.error.message,
            }
            .into());
        }

        // Parse as success response
        let response: JsonRpcResponse = serde_json::from_str(&response_body).map_err(|e| {
            McpError::ConnectionError(format!("Invalid JSON-RPC response: {} — body: {}", e, &response_body[..response_body.len().min(500)]))
        })?;

        Ok(response)
    }
}

/// High-level MCP tool executor that wraps an McpClient.
///
/// This is the primary interface used by the agent core to execute tools
/// without worrying about the underlying protocol.
pub struct McpToolExecutor {
    /// List of connected MCP clients (each represents a remote MCP server)
    clients: Vec<Arc<McpClient>>,
    /// Local tool cache (for quick lookup)
    tool_cache: RwLock<Vec<McpTool>>,
}

impl McpToolExecutor {
    /// Create a new tool executor with the given MCP clients.
    pub fn new(clients: Vec<Arc<McpClient>>) -> Self {
        Self {
            clients,
            tool_cache: RwLock::new(Vec::new()),
        }
    }

    /// Initialize all connected MCP clients and build the tool cache.
    pub async fn initialize_all(&self) -> AppResult<()> {
        let mut all_tools = Vec::new();

        for client in &self.clients {
            let caps = client.initialize().await?;
            all_tools.extend(caps.tools);
        }

        let mut cache = self.tool_cache.write().await;
        *cache = all_tools;

        Ok(())
    }

    /// Get all available tools across all connected servers.
    pub async fn list_all_tools(&self) -> Vec<McpTool> {
        self.tool_cache.read().await.clone()
    }

    /// Execute a tool by name, searching across all connected servers.
    pub async fn execute(
        &self,
        name: &str,
        arguments: Value,
    ) -> AppResult<ToolCallResult> {
        // Try each client until we find one that has the tool
        // In practice, you'd maintain a tool→client mapping
        for client in &self.clients {
            match client.call_tool(name, arguments.clone()).await {
                Ok(result) => return Ok(result),
                Err(e) => {
                    // Check if it's a "tool not found" error
                    if let AppError::Mcp(McpError::ProtocolError { code, .. }) = &e {
                        if *code == error_codes::TOOL_NOT_FOUND
                            || *code == error_codes::METHOD_NOT_FOUND
                        {
                            continue; // Try next client
                        }
                    }
                    return Err(e);
                }
            }
        }

        Err(McpError::ToolNotFound(format!(
            "Tool '{}' not found on any connected server",
            name
        ))
        .into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_client_creation() {
        let client = McpClient::new("http://localhost:9000/mcp");
        assert_eq!(client.endpoint, "http://localhost:9000/mcp");
    }
}
