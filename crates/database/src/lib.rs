//! Database layer for RustAgent MCP Enterprise.
//!
//! Provides PostgreSQL connection pool management, migration running,
//! and typed repositories for all domain entities.
//!
//! # Architecture
//!
//! Each repository operates on `&PgPool` for read operations and
//! `&mut Transaction` for write operations within a transaction scope.
//! UUIDs are generated in the application layer (via `uuid::Uuid::new_v4()`)
//! to avoid dependency on PostgreSQL extensions.

pub mod pool;
pub mod repositories;

pub use pool::{init_pool, run_migrations};
pub use repositories::*;
