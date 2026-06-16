//! Common types, errors, and configuration shared across all crates.
//!
//! This crate provides the foundation for the entire rustagent platform:
//! - `errors` — unified error types with automatic HTTP status mapping
//! - `config` — layered configuration loading (file + env vars)
//! - `types` — shared data types used across crates

pub mod config;
pub mod errors;
pub mod types;

// Re-export commonly used items
pub use config::AppConfig;
pub use errors::{AppError, AppResult};
pub use types::*;
