//! RustAgent MCP Enterprise — Main entry point.
//!
//! Initializes logging, loads configuration, and starts the web server.
//! This is a production-grade AI super-agent platform built entirely in Rust.

use tracing::info;
use tracing_subscriber::{fmt, prelude::*, EnvFilter};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // ─── Load .env file (if present) ───────────────────────────────────────
    let _ = dotenvy::dotenv();

    // ─── Initialize logging ────────────────────────────────────────────────

    // Load log level from environment or default to "info"
    let env_filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("info"));

    // Pretty console output with optional JSON formatting
    let format = std::env::var("LOG_FORMAT").unwrap_or_else(|_| "pretty".into());

    if format == "json" {
        tracing_subscriber::registry()
            .with(env_filter)
            .with(fmt::layer().json())
            .init();
    } else {
        tracing_subscriber::registry()
            .with(env_filter)
            .with(fmt::layer().pretty())
            .init();
    }

    info!("🦀 RustAgent MCP Enterprise v{}", env!("CARGO_PKG_VERSION"));
    info!("Starting initialization...");

    // ─── Load configuration ────────────────────────────────────────────────

    let config = match common::AppConfig::load() {
        Ok(c) => {
            info!("Configuration loaded successfully");
            info!("  Server: {}:{}", c.server.host, c.server.port);
            info!("  LLM Model: {}", c.llm.model);
            info!("  Qdrant: {}", c.qdrant.url);
            c
        }
        Err(e) => {
            tracing::error!("Failed to load configuration: {}", e);
            tracing::info!("Using default configuration...");
            // Continue with defaults — the AppConfig::load already has defaults
            return Err(anyhow::anyhow!("Configuration error: {}", e));
        }
    };

    // ─── Print startup banner ──────────────────────────────────────────────

    print_banner(&config);

    // ─── Start web server ──────────────────────────────────────────────────

    web_server::start_server(config).await?;

    Ok(())
}

/// Print a friendly startup banner with key configuration info.
fn print_banner(config: &common::AppConfig) {
    info!("═══════════════════════════════════════════════");
    info!("  RustAgent MCP Enterprise");
    info!("  Version: {}", env!("CARGO_PKG_VERSION"));
    info!("═══════════════════════════════════════════════");
    info!("  API:   http://{}:{}/api", config.server.host, config.server.port);
    info!("  Health: http://{}:{}/api/health", config.server.host, config.server.port);
    info!("  MCP:   http://{}:{}/api/mcp", config.server.host, config.server.port);
    info!("  Log Level: {}", config.logging.level);
    info!("  Run Mode: {}", std::env::var("RUN_MODE").unwrap_or_else(|_| "development".into()));
    info!("═══════════════════════════════════════════════");
}
