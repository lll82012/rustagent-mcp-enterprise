//! API route definitions for the Axum web server.
//!
//! All routes are defined here and mounted in the main application.
//! Routes are grouped by domain: auth, chat, knowledge, tools, mcp, admin.

use crate::handlers;
use crate::state::AppState;
use axum::{
    middleware,
    routing::{delete, get, post},
    Router,
};
use std::sync::Arc;

/// Build the complete API router with all routes mounted.
pub fn create_router(state: Arc<AppState>) -> Router {
    // Home page — chat UI
    let home_routes = Router::new()
        .route("/", get(handlers::chat_page));

    // Public routes (no authentication required)
    let public_routes = Router::new()
        .route("/api/health", get(handlers::health_check))
        .route("/api/auth/register", post(handlers::register))
        .route("/api/auth/login", post(handlers::login));

    // Protected routes (authentication required)
    let protected_routes = Router::new()
        // Auth
        .route("/api/auth/me", get(handlers::me))
        // Chat
        .route("/api/chat", post(handlers::chat))
        .route("/api/chat/stream", post(handlers::chat_stream))
        // Conversations
        .route("/api/conversations", get(handlers::list_conversations))
        .route("/api/conversations/:id", get(handlers::get_conversation))
        .route("/api/conversations/:id", delete(handlers::delete_conversation))
        // Knowledge base — documents
        .route("/api/knowledge/documents", post(handlers::upload_document))
        .route("/api/knowledge/documents", get(handlers::list_documents))
        .route("/api/knowledge/documents/:id", delete(handlers::delete_document))
        .route("/api/knowledge/search", post(handlers::search_knowledge))
        // Knowledge base — KB management
        .route("/api/knowledge/kbs", get(handlers::list_knowledge_bases))
        .route("/api/knowledge/kbs", post(handlers::create_knowledge_base))
        .route("/api/knowledge/kbs/:id", delete(handlers::delete_knowledge_base))
        .route("/api/knowledge/kbs/:id/documents", post(handlers::add_document_to_kb))
        // MCP tools
        .route("/api/tools", get(handlers::list_tools))
        .route("/api/tools/:name", post(handlers::execute_tool))
        // Admin (RequireAdmin extractor enforces admin role)
        .route("/api/admin/users", get(handlers::list_users))
        .route("/api/admin/audit", get(handlers::audit_log));

    // MCP protocol endpoint (public — MCP clients handle their own auth)
    let mcp_routes = Router::new()
        .route("/api/mcp", post(handlers::mcp_endpoint));

    // Merge all routes
    Router::new()
        .merge(home_routes)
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
