//! API key repository — key generation, validation, and revocation (MySQL).

use common::AppResult;
use chrono::{DateTime, Utc};
use sqlx::mysql::MySqlPool;
use uuid::Uuid;

/// An API key row (hashed).
#[derive(Debug, Clone, sqlx::FromRow, serde::Serialize)]
pub struct ApiKeyRow {
    pub id: String,
    pub user_id: String,
    pub name: String,
    #[serde(skip_serializing)]
    pub key_hash: String,
    pub last_used_at: Option<DateTime<Utc>>,
    pub expires_at: Option<DateTime<Utc>>,
    pub is_active: i8,
    pub created_at: DateTime<Utc>,
}

/// Create a new API key for a user.
pub async fn create_api_key(
    pool: &MySqlPool,
    user_id: Uuid,
    name: &str,
    key_hash: &str,
    expires_at: Option<DateTime<Utc>>,
) -> AppResult<ApiKeyRow> {
    let id = Uuid::new_v4().to_string();
    let uid = user_id.to_string();

    sqlx::query(
        "INSERT INTO api_keys (id, user_id, name, key_hash, expires_at) VALUES (?, ?, ?, ?, ?)"
    )
    .bind(&id)
    .bind(&uid)
    .bind(name)
    .bind(key_hash)
    .bind(expires_at)
    .execute(pool)
    .await?;

    let key = sqlx::query_as::<_, ApiKeyRow>(
        "SELECT id, user_id, name, key_hash, last_used_at, expires_at, is_active, created_at
         FROM api_keys WHERE id = ?"
    )
    .bind(&id)
    .fetch_one(pool)
    .await?;

    Ok(key)
}

/// Find an API key by its hash.
pub async fn find_by_hash(pool: &MySqlPool, key_hash: &str) -> AppResult<Option<ApiKeyRow>> {
    let key = sqlx::query_as::<_, ApiKeyRow>(
        "SELECT id, user_id, name, key_hash, last_used_at, expires_at, is_active, created_at
         FROM api_keys WHERE key_hash = ?"
    )
    .bind(key_hash)
    .fetch_optional(pool)
    .await?;
    Ok(key)
}

/// Update the last_used_at timestamp for an API key.
pub async fn mark_key_used(pool: &MySqlPool, key_id: Uuid) -> AppResult<()> {
    sqlx::query("UPDATE api_keys SET last_used_at = NOW() WHERE id = ?")
        .bind(key_id.to_string())
        .execute(pool)
        .await?;
    Ok(())
}

/// Revoke (deactivate) an API key.
pub async fn revoke_key(pool: &MySqlPool, key_id: Uuid) -> AppResult<bool> {
    let result = sqlx::query("UPDATE api_keys SET is_active = 0 WHERE id = ?")
        .bind(key_id.to_string())
        .execute(pool)
        .await?;
    Ok(result.rows_affected() > 0)
}

/// List API keys for a user (without exposing hashes).
pub async fn list_user_keys(pool: &MySqlPool, user_id: Uuid) -> AppResult<Vec<ApiKeyRow>> {
    let keys = sqlx::query_as::<_, ApiKeyRow>(
        "SELECT id, user_id, name, key_hash, last_used_at, expires_at, is_active, created_at
         FROM api_keys WHERE user_id = ? ORDER BY created_at DESC"
    )
    .bind(user_id.to_string())
    .fetch_all(pool)
    .await?;
    Ok(keys)
}
