//! MCP (Model Context Protocol) — JSON-RPC 2.0 based AI tool integration.
//!
//! This crate implements the Model Context Protocol for standardized
//! communication between AI agents and external tools/services.
//!
//! # Architecture
//! - `protocol` — Core JSON-RPC 2.0 types and MCP message definitions
//! - `server` — MCP server for exposing tools to AI agents
//! - `client` — MCP client for connecting to external tool servers
//!
//! # Usage
//! ```ignore
//! use mcp_protocol::{McpServer, McpClient, register_builtin_tools};
//!
//! // Create server and register tools
//! let server = McpServer::new("my-server", "1.0");
//! register_builtin_tools(&server).await;
//!
//! // Handle incoming requests
//! let response = server.handle_message(r#"{"jsonrpc":"2.0","method":"tools/list","id":"1"}"#).await;
//! ```

pub mod client;
pub mod protocol;
pub mod server;

// Re-exports
pub use client::{McpClient, McpToolExecutor};
pub use protocol::{
    JsonRpcError, JsonRpcRequest, JsonRpcResponse, McpTool, ServerCapabilities, ToolCallParams,
    ToolCallResult, ToolContent,
};
pub use server::{register_builtin_tools, McpServer};
