//! API key repository — key generation, validation, and revocation.

use common::AppResult;
use chrono::{DateTime, Utc};
use sqlx::PgPool;
use uuid::Uuid;

/// An API key row (hashed).
#[derive(Debug, Clone, sqlx::FromRow, serde::Serialize)]
pub struct ApiKeyRow {
    pub id: Uuid,
    pub user_id: Uuid,
    pub name: String,
    #[serde(skip_serializing)]
    pub key_hash: String,
    pub last_used_at: Option<DateTime<Utc>>,
    pub expires_at: Option<DateTime<Utc>>,
    pub is_active: bool,
    pub created_at: DateTime<Utc>,
}

/// Create a new API key for a user.
/// Returns the generated plain-text key and the row.
pub async fn create_api_key(
    pool: &PgPool,
    user_id: Uuid,
    name: &str,
    key_hash: &str,
    expires_at: Option<DateTime<Utc>>,
) -> AppResult<ApiKeyRow> {
    let key = sqlx::query_as::<_, ApiKeyRow>(
        "INSERT INTO api_keys (id, user_id, name, key_hash, expires_at)
         VALUES ($1, $2, $3, $4, $5)
         RETURNING id, user_id, name, key_hash, last_used_at, expires_at, is_active, created_at"
    )
    .bind(Uuid::new_v4())
    .bind(user_id)
    .bind(name)
    .bind(key_hash)
    .bind(expires_at)
    .fetch_one(pool)
    .await?;
    Ok(key)
}

/// Find an API key by its hash.
pub async fn find_by_hash(pool: &PgPool, key_hash: &str) -> AppResult<Option<ApiKeyRow>> {
    let key = sqlx::query_as::<_, ApiKeyRow>(
        "SELECT id, user_id, name, key_hash, last_used_at, expires_at, is_active, created_at
         FROM api_keys WHERE key_hash = $1"
    )
    .bind(key_hash)
    .fetch_optional(pool)
    .await?;
    Ok(key)
}

/// Update the last_used_at timestamp for an API key.
pub async fn mark_key_used(pool: &PgPool, key_id: Uuid) -> AppResult<()> {
    sqlx::query("UPDATE api_keys SET last_used_at = now() WHERE id = $1")
        .bind(key_id)
        .execute(pool)
        .await?;
    Ok(())
}

/// Revoke (deactivate) an API key.
pub async fn revoke_key(pool: &PgPool, key_id: Uuid) -> AppResult<bool> {
    let result = sqlx::query("UPDATE api_keys SET is_active = false WHERE id = $1")
        .bind(key_id)
        .execute(pool)
        .await?;
    Ok(result.rows_affected() > 0)
}

/// List API keys for a user (without exposing hashes).
pub async fn list_user_keys(pool: &PgPool, user_id: Uuid) -> AppResult<Vec<ApiKeyRow>> {
    let keys = sqlx::query_as::<_, ApiKeyRow>(
        "SELECT id, user_id, name, key_hash, last_used_at, expires_at, is_active, created_at
         FROM api_keys WHERE user_id = $1 ORDER BY created_at DESC"
    )
    .bind(user_id)
    .fetch_all(pool)
    .await?;
    Ok(keys)
}
