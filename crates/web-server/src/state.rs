//! Application state shared across all Axum handlers.
//!
//! `AppState` holds references to all services and is passed to handlers
//! via Axum's state extraction mechanism.

use agent_core::AgentOrchestrator;
use common::AppConfig;
use mcp_protocol::McpServer;
use rag_service::RagService;
use sqlx::mysql::MySqlPool;
use std::sync::Arc;

use crate::auth::AuthService;
use crate::middleware::RateLimiter;

/// Shared application state injected into every request handler.
///
/// All fields are `Arc`-wrapped for cheap cloning across handler invocations.
/// Services are initialized once at startup and shared across all requests.
pub struct AppState {
    /// Application configuration
    pub config: AppConfig,

    /// Database connection pool (None if PostgreSQL is unavailable)
    pub db: Option<MySqlPool>,

    /// JWT authentication service
    pub auth_service: Arc<AuthService>,

    /// Agent orchestrator (planner + executor + memory)
    pub agent: Arc<AgentOrchestrator>,

    /// RAG service (document processing + retrieval)
    pub rag_service: Option<Arc<RagService>>,

    /// MCP server (tool registration and execution)
    pub mcp_server: Arc<McpServer>,

    /// Rate limiter
    pub rate_limiter: Arc<RateLimiter>,
}

impl AppState {
    /// Create a new application state.
    pub fn new(
        config: AppConfig,
        db: Option<MySqlPool>,
        auth_service: Arc<AuthService>,
        agent: Arc<AgentOrchestrator>,
        rag_service: Option<Arc<RagService>>,
        mcp_server: Arc<McpServer>,
    ) -> Self {
        let rate_limiter = Arc::new(RateLimiter::new(config.rate_limit.requests_per_minute));

        Self {
            config,
            db,
            auth_service,
            agent,
            rag_service,
            mcp_server,
            rate_limiter,
        }
    }
}
