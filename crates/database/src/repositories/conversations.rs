//! Conversation repository — CRUD for chat conversations.

use common::AppResult;
use chrono::{DateTime, Utc};
use sqlx::PgPool;
use uuid::Uuid;

/// A conversation row as stored in the database.
#[derive(Debug, Clone, sqlx::FromRow, serde::Serialize)]
pub struct ConversationRow {
    pub id: Uuid,
    pub user_id: Uuid,
    pub title: String,
    pub metadata: serde_json::Value,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Create a new conversation.
pub async fn create_conversation(
    pool: &PgPool,
    user_id: Uuid,
    title: &str,
) -> AppResult<ConversationRow> {
    let conv = sqlx::query_as::<_, ConversationRow>(
        "INSERT INTO conversations (id, user_id, title)
         VALUES ($1, $2, $3)
         RETURNING id, user_id, title, metadata, created_at, updated_at"
    )
    .bind(Uuid::new_v4())
    .bind(user_id)
    .bind(title)
    .fetch_one(pool)
    .await?;
    Ok(conv)
}

/// Find a conversation by ID.
pub async fn find_conversation(pool: &PgPool, id: Uuid) -> AppResult<Option<ConversationRow>> {
    let conv = sqlx::query_as::<_, ConversationRow>(
        "SELECT id, user_id, title, metadata, created_at, updated_at
         FROM conversations WHERE id = $1"
    )
    .bind(id)
    .fetch_optional(pool)
    .await?;
    Ok(conv)
}

/// List conversations for a user with pagination.
pub async fn list_user_conversations(
    pool: &PgPool,
    user_id: Uuid,
    page: u32,
    page_size: u32,
) -> AppResult<(Vec<ConversationRow>, i64)> {
    let total: i64 = sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM conversations WHERE user_id = $1"
    )
    .bind(user_id)
    .fetch_one(pool)
    .await?;

    let offset = (page as i64) * (page_size as i64);
    let convs = sqlx::query_as::<_, ConversationRow>(
        "SELECT id, user_id, title, metadata, created_at, updated_at
         FROM conversations WHERE user_id = $1
         ORDER BY updated_at DESC LIMIT $2 OFFSET $3"
    )
    .bind(user_id)
    .bind(page_size as i64)
    .bind(offset)
    .fetch_all(pool)
    .await?;

    Ok((convs, total))
}

/// Update conversation title.
pub async fn update_title(pool: &PgPool, id: Uuid, title: &str) -> AppResult<()> {
    sqlx::query("UPDATE conversations SET title = $1 WHERE id = $2")
        .bind(title)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

/// Delete a conversation (cascades to messages).
pub async fn delete_conversation(pool: &PgPool, id: Uuid) -> AppResult<bool> {
    let result = sqlx::query("DELETE FROM conversations WHERE id = $1")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(result.rows_affected() > 0)
}
