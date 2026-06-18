//! Conversation repository — CRUD for chat conversations (MySQL).

use common::AppResult;
use chrono::{DateTime, Utc};
use sqlx::mysql::MySqlPool;
use uuid::Uuid;

/// A conversation row as stored in the database.
#[derive(Debug, Clone, sqlx::FromRow, serde::Serialize)]
pub struct ConversationRow {
    pub id: String,
    pub user_id: String,
    pub title: String,
    pub metadata: serde_json::Value,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Create a new conversation.
pub async fn create_conversation(
    pool: &MySqlPool,
    user_id: Uuid,
    title: &str,
) -> AppResult<ConversationRow> {
    let id = Uuid::new_v4().to_string();
    let uid = user_id.to_string();

    sqlx::query("INSERT INTO conversations (id, user_id, title) VALUES (?, ?, ?)")
        .bind(&id)
        .bind(&uid)
        .bind(title)
        .execute(pool)
        .await?;

    let conv = sqlx::query_as::<_, ConversationRow>(
        "SELECT id, user_id, title, metadata, created_at, updated_at FROM conversations WHERE id = ?"
    )
    .bind(&id)
    .fetch_one(pool)
    .await?;

    Ok(conv)
}

/// Find a conversation by ID.
pub async fn find_conversation(pool: &MySqlPool, id: Uuid) -> AppResult<Option<ConversationRow>> {
    let conv = sqlx::query_as::<_, ConversationRow>(
        "SELECT id, user_id, title, metadata, created_at, updated_at FROM conversations WHERE id = ?"
    )
    .bind(id.to_string())
    .fetch_optional(pool)
    .await?;
    Ok(conv)
}

/// List conversations for a user with pagination.
pub async fn list_user_conversations(
    pool: &MySqlPool,
    user_id: Uuid,
    page: u32,
    page_size: u32,
) -> AppResult<(Vec<ConversationRow>, i64)> {
    let uid = user_id.to_string();
    let total: i64 = sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM conversations WHERE user_id = ?"
    )
    .bind(&uid)
    .fetch_one(pool)
    .await?;

    let offset = (page as i64) * (page_size as i64);
    let convs = sqlx::query_as::<_, ConversationRow>(
        "SELECT id, user_id, title, metadata, created_at, updated_at
         FROM conversations WHERE user_id = ?
         ORDER BY updated_at DESC LIMIT ? OFFSET ?"
    )
    .bind(&uid)
    .bind(page_size as i64)
    .bind(offset)
    .fetch_all(pool)
    .await?;

    Ok((convs, total))
}

/// Update conversation title.
pub async fn update_title(pool: &MySqlPool, id: Uuid, title: &str) -> AppResult<()> {
    sqlx::query("UPDATE conversations SET title = ? WHERE id = ?")
        .bind(title)
        .bind(id.to_string())
        .execute(pool)
        .await?;
    Ok(())
}

/// Delete a conversation (cascades to messages).
pub async fn delete_conversation(pool: &MySqlPool, id: Uuid) -> AppResult<bool> {
    let result = sqlx::query("DELETE FROM conversations WHERE id = ?")
        .bind(id.to_string())
        .execute(pool)
        .await?;
    Ok(result.rows_affected() > 0)
}
