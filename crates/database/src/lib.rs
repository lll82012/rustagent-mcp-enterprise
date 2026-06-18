//! Database layer for RustAgent MCP Enterprise.
//!
//! Provides MySQL connection pool management, migration running,
//! and typed repositories for all domain entities.
//!
//! Uses `CHAR(36)` for UUIDs (stored as strings) for maximum compatibility.

pub mod pool;
pub mod repositories;

pub use pool::{init_pool, run_migrations};
pub use repositories::*;
