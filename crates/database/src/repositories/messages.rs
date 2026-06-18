//! Message repository — persistence for conversation messages.

use common::AppResult;
use common::MessageRole;
use chrono::{DateTime, Utc};
use sqlx::PgPool;
use uuid::Uuid;

/// A message row as stored in the database.
#[derive(Debug, Clone, sqlx::FromRow, serde::Serialize)]
pub struct MessageRow {
    pub id: Uuid,
    pub conversation_id: Uuid,
    pub role: String,
    pub content: String,
    pub tool_name: Option<String>,
    pub tool_call_id: Option<String>,
    pub token_count: Option<i32>,
    pub created_at: DateTime<Utc>,
}

impl MessageRow {
    /// Convert role string to MessageRole enum.
    pub fn role_enum(&self) -> MessageRole {
        match self.role.as_str() {
            "system" => MessageRole::System,
            "user" => MessageRole::User,
            "assistant" => MessageRole::Assistant,
            "tool" => MessageRole::Tool,
            _ => MessageRole::User,
        }
    }
}

/// Persist a message to the database.
pub async fn insert_message(
    pool: &PgPool,
    conversation_id: Uuid,
    role: &MessageRole,
    content: &str,
    tool_name: Option<&str>,
    tool_call_id: Option<&str>,
) -> AppResult<MessageRow> {
    let role_str = role.to_string();
    let msg = sqlx::query_as::<_, MessageRow>(
        "INSERT INTO messages (id, conversation_id, role, content, tool_name, tool_call_id)
         VALUES ($1, $2, $3, $4, $5, $6)
         RETURNING id, conversation_id, role, content, tool_name, tool_call_id, token_count, created_at"
    )
    .bind(Uuid::new_v4())
    .bind(conversation_id)
    .bind(&role_str)
    .bind(content)
    .bind(tool_name)
    .bind(tool_call_id)
    .fetch_one(pool)
    .await?;
    Ok(msg)
}

/// Get messages for a conversation, ordered by creation time.
pub async fn get_messages(
    pool: &PgPool,
    conversation_id: Uuid,
    limit: Option<i64>,
) -> AppResult<Vec<MessageRow>> {
    let limit = limit.unwrap_or(100);
    let msgs = sqlx::query_as::<_, MessageRow>(
        "SELECT id, conversation_id, role, content, tool_name, tool_call_id, token_count, created_at
         FROM messages WHERE conversation_id = $1
         ORDER BY created_at ASC LIMIT $2"
    )
    .bind(conversation_id)
    .bind(limit)
    .fetch_all(pool)
    .await?;
    Ok(msgs)
}

/// Delete all messages for a conversation.
pub async fn delete_conversation_messages(
    pool: &PgPool,
    conversation_id: Uuid,
) -> AppResult<u64> {
    let result = sqlx::query("DELETE FROM messages WHERE conversation_id = $1")
        .bind(conversation_id)
        .execute(pool)
        .await?;
    Ok(result.rows_affected())
}
