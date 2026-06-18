//! Repository implementations for the rustagent platform.
//!
//! Each module provides CRUD operations for a specific domain entity.
//! Repositories use `&PgPool` (or `&mut PgConnection` for transactions)
//! and map between database rows and domain types from the `common` crate.

pub mod api_keys;
pub mod audit;
pub mod conversations;
pub mod documents;
pub mod knowledge_bases;
pub mod messages;
pub mod users;
