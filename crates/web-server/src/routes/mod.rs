//! API route definitions for the Axum web server.
//!
//! All routes are defined here and mounted in the main application.
//! Routes are grouped by domain: auth, chat, knowledge, tools, mcp.

use crate::handlers;
use crate::state::AppState;
use axum::{
    middleware,
    routing::{delete, get, post},
    Router,
};
use std::sync::Arc;

/// Build the complete API router with all routes mounted.
///
/// # Route Structure
/// ```text
/// /api
/// ├── /health                          GET     Health check
/// ├── /auth/login                      POST    Authentication
/// ├── /chat                            POST    Non-streaming chat
/// ├── /chat/stream                     POST    Streaming chat (SSE)
/// ├── /knowledge/documents             POST    Upload document
/// ├── /knowledge/documents             GET     List documents
/// ├── /knowledge/documents/:id         DELETE  Delete document
/// ├── /knowledge/search                POST    Search knowledge base
/// ├── /tools                           GET     List tools
/// ├── /tools/:name                     POST    Execute tool
/// ├── /conversations/:id               GET     Get conversation
/// ├── /conversations/:id               DELETE  Clear conversation
/// └── /mcp                             POST    MCP JSON-RPC endpoint
/// ```
pub fn create_router(state: Arc<AppState>) -> Router {
    // Public routes (no authentication required)
    let public_routes = Router::new()
        .route("/api/health", get(handlers::health_check))
        .route("/api/auth/login", post(handlers::login));

    // Protected routes (authentication required)
    let protected_routes = Router::new()
        // Chat
        .route("/api/chat", post(handlers::chat))
        .route("/api/chat/stream", post(handlers::chat_stream))
        // Knowledge base
        .route("/api/knowledge/documents", post(handlers::upload_document))
        .route("/api/knowledge/documents", get(handlers::list_documents))
        .route(
            "/api/knowledge/documents/:id",
            delete(handlers::delete_document),
        )
        .route("/api/knowledge/search", post(handlers::search_knowledge))
        // MCP tools
        .route("/api/tools", get(handlers::list_tools))
        .route("/api/tools/:name", post(handlers::execute_tool))
        // Conversations
        .route("/api/conversations/:id", get(handlers::get_conversation))
        .route(
            "/api/conversations/:id",
            delete(handlers::clear_conversation),
        );

    // MCP protocol endpoint (public — MCP clients handle their own auth)
    let mcp_routes = Router::new().route("/api/mcp", post(handlers::mcp_endpoint));

    // Merge all routes
    Router::new()
        .merge(public_routes)
        .merge(mcp_routes)
        .merge(protected_routes)
        // Add middleware layers
        .layer(middleware::from_fn(
            crate::middleware::request_logging_middleware,
        ))
        .layer(middleware::from_fn(
            crate::middleware::rate_limit_middleware,
        ))
        .layer(crate::middleware::create_cors_layer())
        .layer(crate::middleware::create_trace_layer())
        .with_state(state)
}
