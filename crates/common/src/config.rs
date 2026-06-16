//! Application configuration management.
//!
//! Loads configuration from multiple sources with the following precedence (highest wins):
//! 1. Environment variables (RUSTAGENT_ prefix)
//! 2. `config/production.toml` or `config/development.toml`
//! 3. `config/default.toml`
//!
//! The `RUN_MODE` environment variable selects which environment config to load.
//! Defaults to `development` when not set.

use serde::Deserialize;
use std::path::PathBuf;

/// Root configuration structure.
///
/// All settings are grouped by domain for clarity.
/// Configuration is loaded once at startup and shared immutably across the application.
#[derive(Debug, Clone, Deserialize)]
pub struct AppConfig {
    /// HTTP server settings
    pub server: ServerConfig,

    /// PostgreSQL database settings
    pub database: DatabaseConfig,

    /// Qdrant vector database settings
    pub qdrant: QdrantConfig,

    /// LLM / AI model settings
    #[serde(rename = "llm")]
    pub llm: LlmConfig,

    /// RAG retrieval settings
    #[serde(rename = "rag")]
    pub rag: RagConfig,

    /// Authentication settings
    pub auth: AuthConfig,

    /// Rate limiting settings
    pub rate_limit: RateLimitConfig,

    /// Logging settings
    pub logging: LoggingConfig,
}

/// HTTP server configuration.
#[derive(Debug, Clone, Deserialize)]
pub struct ServerConfig {
    /// Host address to bind to
    #[serde(default = "default_host")]
    pub host: String,

    /// Port to listen on
    #[serde(default = "default_port")]
    pub port: u16,

    /// Maximum request body size in bytes (default: 10MB)
    #[serde(default = "default_max_body_size")]
    pub max_body_size: usize,

    /// Request timeout in seconds
    #[serde(default = "default_timeout")]
    pub timeout_secs: u64,
}

/// PostgreSQL database configuration.
#[derive(Debug, Clone, Deserialize)]
pub struct DatabaseConfig {
    /// Database connection URL
    #[serde(default = "default_database_url")]
    pub url: String,

    /// Maximum number of connections in the pool
    #[serde(default = "default_max_connections")]
    pub max_connections: u32,

    /// Connection timeout in seconds
    #[serde(default = "default_connect_timeout")]
    pub connect_timeout_secs: u64,

    /// Enable SQL query logging
    #[serde(default)]
    pub log_queries: bool,
}

/// Qdrant vector database configuration.
#[derive(Debug, Clone, Deserialize)]
pub struct QdrantConfig {
    /// Qdrant server URL
    #[serde(default = "default_qdrant_url")]
    pub url: String,

    /// Default collection name for document embeddings
    #[serde(default = "default_collection_name")]
    pub collection_name: String,

    /// Vector dimension (must match the embedding model)
    #[serde(default = "default_vector_dim")]
    pub vector_dim: u64,

    /// Distance metric: Cosine, Dot, or Euclid
    #[serde(default = "default_distance")]
    pub distance: String,
}

/// LLM / AI model configuration.
#[derive(Debug, Clone, Deserialize)]
pub struct LlmConfig {
    /// API key for the LLM service
    pub api_key: String,

    /// API base URL (supports OpenAI-compatible services)
    #[serde(default = "default_llm_base_url")]
    pub base_url: String,

    /// Model name to use
    #[serde(default = "default_model")]
    pub model: String,

    /// Embedding model name
    #[serde(default = "default_embedding_model")]
    pub embedding_model: String,

    /// Maximum tokens per request
    #[serde(default = "default_max_tokens")]
    pub max_tokens: u32,

    /// Temperature for generation
    #[serde(default = "default_temperature")]
    pub temperature: f32,

    /// Request timeout in seconds
    #[serde(default = "default_llm_timeout")]
    pub timeout_secs: u64,

    /// Maximum retries on failure
    #[serde(default = "default_max_retries")]
    pub max_retries: u32,
}

/// RAG (Retrieval-Augmented Generation) configuration.
#[derive(Debug, Clone, Deserialize)]
pub struct RagConfig {
    /// Chunk size in characters for text splitting
    #[serde(default = "default_chunk_size")]
    pub chunk_size: usize,

    /// Overlap between adjacent chunks in characters
    #[serde(default = "default_chunk_overlap")]
    pub chunk_overlap: usize,

    /// Number of top results to retrieve
    #[serde(default = "default_top_k")]
    pub top_k: u64,

    /// Similarity threshold for retrieval (0.0 - 1.0)
    #[serde(default = "default_similarity_threshold")]
    pub similarity_threshold: f32,

    /// Weight for vector search vs keyword search (0.0 = all keyword, 1.0 = all vector)
    #[serde(default = "default_vector_weight")]
    pub vector_weight: f32,

    /// Maximum document size in bytes
    #[serde(default = "default_max_document_size")]
    pub max_document_size: usize,
}

/// Authentication configuration.
#[derive(Debug, Clone, Deserialize)]
pub struct AuthConfig {
    /// JWT signing secret (should be a strong random string)
    pub jwt_secret: String,

    /// Token expiration time in seconds
    #[serde(default = "default_token_expiry")]
    pub token_expiry_secs: i64,

    /// Token issuer claim
    #[serde(default = "default_token_issuer")]
    pub token_issuer: String,
}

/// Rate limiting configuration.
#[derive(Debug, Clone, Deserialize)]
pub struct RateLimitConfig {
    /// Maximum requests per minute per user
    #[serde(default = "default_requests_per_minute")]
    pub requests_per_minute: u32,

    /// Burst size (temporary allowance above the rate)
    #[serde(default = "default_burst_size")]
    pub burst_size: u32,
}

/// Logging configuration.
#[derive(Debug, Clone, Deserialize)]
pub struct LoggingConfig {
    /// Log level: trace, debug, info, warn, error
    #[serde(default = "default_log_level")]
    pub level: String,

    /// Log format: json, pretty, compact
    #[serde(default = "default_log_format")]
    pub format: String,

    /// Log file path (optional, stdout if not set)
    pub file_path: Option<String>,
}

// ─── Default values ───────────────────────────────────────────────────────────

fn default_host() -> String {
    "0.0.0.0".into()
}
fn default_port() -> u16 {
    8080
}
fn default_max_body_size() -> usize {
    10 * 1024 * 1024 // 10 MB
}
fn default_timeout() -> u64 {
    30
}
fn default_database_url() -> String {
    "postgres://rustagent:rustagent@localhost:5432/rustagent".into()
}
fn default_max_connections() -> u32 {
    10
}
fn default_connect_timeout() -> u64 {
    5
}
fn default_qdrant_url() -> String {
    "http://localhost:6334".into()
}
fn default_collection_name() -> String {
    "rustagent_documents".into()
}
fn default_vector_dim() -> u64 {
    1536 // OpenAI text-embedding-ada-002
}
fn default_distance() -> String {
    "Cosine".into()
}
fn default_llm_base_url() -> String {
    "https://api.openai.com/v1".into()
}
fn default_model() -> String {
    "gpt-4o".into()
}
fn default_embedding_model() -> String {
    "text-embedding-3-small".into()
}
fn default_max_tokens() -> u32 {
    4096
}
fn default_temperature() -> f32 {
    0.7
}
fn default_llm_timeout() -> u64 {
    120
}
fn default_max_retries() -> u32 {
    3
}
fn default_chunk_size() -> usize {
    512
}
fn default_chunk_overlap() -> usize {
    64
}
fn default_top_k() -> u64 {
    5
}
fn default_similarity_threshold() -> f32 {
    0.7
}
fn default_vector_weight() -> f32 {
    0.7
}
fn default_max_document_size() -> usize {
    50 * 1024 * 1024 // 50 MB
}
fn default_token_expiry() -> i64 {
    86400 // 24 hours
}
fn default_token_issuer() -> String {
    "rustagent-mcp".into()
}
fn default_requests_per_minute() -> u32 {
    60
}
fn default_burst_size() -> u32 {
    10
}
fn default_log_level() -> String {
    "info".into()
}
fn default_log_format() -> String {
    "pretty".into()
}

impl AppConfig {
    /// Load configuration from files and environment variables.
    ///
    /// The `RUN_MODE` env var selects the environment:
    /// - `production` → loads `config/production.toml`
    /// - `development` → loads `config/development.toml`
    /// - otherwise defaults to `development`
    pub fn load() -> Result<Self, config::ConfigError> {
        let run_mode = std::env::var("RUN_MODE").unwrap_or_else(|_| "development".into());

        // Determine config directory relative to the executable or cwd
        let config_dir = std::env::var("CONFIG_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("config"));

        let default_path = config_dir.join("default.toml");
        let env_path = config_dir.join(format!("{}.toml", run_mode));

        let builder = config::Config::builder()
            // 1. Load default configuration
            .add_source(config::File::from(default_path).required(false))
            // 2. Load environment-specific configuration
            .add_source(config::File::from(env_path).required(false))
            // 3. Override with environment variables prefixed with RUSTAGENT__
            //    e.g., RUSTAGENT__SERVER__PORT=9090 → server.port = 9090
            .add_source(
                config::Environment::with_prefix("RUSTAGENT")
                    .separator("__")
                    .try_parsing(true),
            );

        let config = builder.build()?;
        config.try_deserialize()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_values() {
        let config = AppConfig {
            server: ServerConfig {
                host: default_host(),
                port: default_port(),
                max_body_size: default_max_body_size(),
                timeout_secs: default_timeout(),
            },
            database: DatabaseConfig {
                url: default_database_url(),
                max_connections: default_max_connections(),
                connect_timeout_secs: default_connect_timeout(),
                log_queries: false,
            },
            qdrant: QdrantConfig {
                url: default_qdrant_url(),
                collection_name: default_collection_name(),
                vector_dim: default_vector_dim(),
                distance: default_distance(),
            },
            llm: LlmConfig {
                api_key: String::new(),
                base_url: default_llm_base_url(),
                model: default_model(),
                embedding_model: default_embedding_model(),
                max_tokens: default_max_tokens(),
                temperature: default_temperature(),
                timeout_secs: default_llm_timeout(),
                max_retries: default_max_retries(),
            },
            rag: RagConfig {
                chunk_size: default_chunk_size(),
                chunk_overlap: default_chunk_overlap(),
                top_k: default_top_k(),
                similarity_threshold: default_similarity_threshold(),
                vector_weight: default_vector_weight(),
                max_document_size: default_max_document_size(),
            },
            auth: AuthConfig {
                jwt_secret: String::new(),
                token_expiry_secs: default_token_expiry(),
                token_issuer: default_token_issuer(),
            },
            rate_limit: RateLimitConfig {
                requests_per_minute: default_requests_per_minute(),
                burst_size: default_burst_size(),
            },
            logging: LoggingConfig {
                level: default_log_level(),
                format: default_log_format(),
                file_path: None,
            },
        };

        assert_eq!(config.server.port, 8080);
        assert_eq!(config.qdrant.vector_dim, 1536);
    }
}
