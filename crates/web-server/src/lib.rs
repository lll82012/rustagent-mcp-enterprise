//! Web Server — Axum-based REST API server.
//!
//! Provides the HTTP interface for the rustagent platform:
//! - RESTful API with JWT authentication
//! - SSE streaming for real-time chat responses
//! - Rate limiting and request logging
//! - MCP JSON-RPC endpoint
//!
//! # Usage
//! ```ignore
//! use web_server::start_server;
//!
//! let config = AppConfig::load().unwrap();
//! start_server(config).await.unwrap();
//! ```

pub mod auth;
pub mod handlers;
pub mod middleware;
pub mod routes;
pub mod state;

use crate::state::AppState;
use common::AppConfig;
use std::net::SocketAddr;
use std::sync::Arc;
use tracing::info;

/// Start the web server.
///
/// Initializes all services, builds the router, and starts listening
/// for HTTP requests. This function blocks until the server shuts down.
pub async fn start_server(config: AppConfig) -> anyhow::Result<()> {
    // ─── Initialize database ─────────────────────────────────────────────

    let db_pool = database::init_pool(
        &config.database.url,
        config.database.max_connections,
    )
    .await;

    // Run migrations if database is available
    if let Some(ref pool) = db_pool {
        if let Err(e) = database::run_migrations(pool).await {
            tracing::warn!("Database migration failed (continuing): {}", e);
        }
    }

    // ─── Initialize services ───────────────────────────────────────────

    // Auth service
    let auth_service = Arc::new(auth::AuthService::new(
        &config.auth.jwt_secret,
        config.auth.token_expiry_secs,
        &config.auth.token_issuer,
    ));

    // LLM client (shared across all agents)
    let llm_client = Arc::new(llm_client::LlmClient::new(
        config.llm.api_key.clone(),
        config.llm.base_url.clone(),
        config.llm.model.clone(),
        config.llm.embedding_model.clone(),
        config.llm.max_tokens,
        config.llm.temperature,
        config.llm.max_retries,
    ));

    // RAG service (if configured) — with 3-second timeout for Qdrant connection
    let rag_service = match tokio::time::timeout(
        std::time::Duration::from_secs(3),
        create_rag_service(&config, llm_client.clone()),
    )
    .await
    {
        Ok(Ok(rag)) => {
            let rag = Arc::new(rag);
            match tokio::time::timeout(std::time::Duration::from_secs(3), rag.initialize()).await {
                Ok(Ok(())) => {
                    tracing::info!("RAG service initialized successfully");
                    Some(rag)
                }
                _ => {
                    tracing::warn!("RAG initialization timed out or failed (continuing without RAG)");
                    None
                }
            }
        }
        _ => {
            tracing::warn!("RAG service creation timed out or failed (continuing without RAG)");
            None
        }
    };

    // MCP server
    let mcp_server = Arc::new(mcp_protocol::McpServer::new(
        "rustagent-mcp",
        env!("CARGO_PKG_VERSION"),
    ));
    mcp_protocol::register_builtin_tools(&mcp_server).await;

    // Agent orchestrator — with database persistence if available
    let agent = Arc::new(agent_core::AgentOrchestrator::with_db(
        llm_client,
        rag_service.clone(),
        None, // MCP tool executor (created separately if needed)
        config.llm.max_retries,
        config.rag.vector_weight,
        db_pool.clone(),
    ));

    // Application state
    let state = Arc::new(AppState::new(
        config.clone(),
        db_pool,
        auth_service,
        agent,
        rag_service,
        mcp_server,
    ));

    // ─── Build router ──────────────────────────────────────────────────

    let router = routes::create_router(state);

    // ─── Start server ──────────────────────────────────────────────────

    let addr = SocketAddr::new(
        config.server.host.parse().unwrap_or_else(|_| "0.0.0.0".parse().unwrap()),
        config.server.port,
    );

    info!("🚀 RustAgent MCP Enterprise starting on http://{}", addr);

    let listener = tokio::net::TcpListener::bind(addr).await?;

    axum::serve(listener, router)
        .await
        .map_err(|e| anyhow::anyhow!("Server error: {}", e))?;

    Ok(())
}

/// Attempt to create the RAG service.
///
/// Falls back gracefully if Qdrant is not available.
async fn create_rag_service(
    config: &AppConfig,
    llm_client: Arc<llm_client::LlmClient>,
) -> anyhow::Result<rag_service::RagService> {
    use rag_service::chunking::ChunkConfig;
    use rag_service::embedding::EmbeddingService;
    use rag_service::retrieval::RetrievalConfig;

    let embedding_service = Arc::new(EmbeddingService::new(
        &config.qdrant.url,
        &config.qdrant.collection_name,
        config.qdrant.vector_dim,
        llm_client,
    )?);

    let chunk_config = ChunkConfig {
        chunk_size: config.rag.chunk_size,
        chunk_overlap: config.rag.chunk_overlap,
        semantic: true,
        min_chunk_size: 100,
    };

    let retrieval_config = RetrievalConfig {
        top_k: config.rag.top_k,
        use_llm_reranking: false,
    };

    Ok(rag_service::RagService::new(
        embedding_service,
        chunk_config,
        retrieval_config,
    ))
}
