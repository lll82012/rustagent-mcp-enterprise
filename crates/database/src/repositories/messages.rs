//! Message repository — persistence for conversation messages (MySQL).

use common::AppResult;
use common::MessageRole;
use chrono::{DateTime, Utc};
use sqlx::mysql::MySqlPool;
use uuid::Uuid;

/// A message row as stored in the database.
#[derive(Debug, Clone, sqlx::FromRow, serde::Serialize)]
pub struct MessageRow {
    pub id: String,
    pub conversation_id: String,
    pub role: String,
    pub content: String,
    pub tool_name: Option<String>,
    pub tool_call_id: Option<String>,
    pub token_count: Option<i32>,
    pub created_at: DateTime<Utc>,
}

impl MessageRow {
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
    pool: &MySqlPool,
    conversation_id: Uuid,
    role: &MessageRole,
    content: &str,
    tool_name: Option<&str>,
    tool_call_id: Option<&str>,
) -> AppResult<MessageRow> {
    let id = Uuid::new_v4().to_string();
    let cid = conversation_id.to_string();
    let role_str = role.to_string();

    sqlx::query(
        "INSERT INTO messages (id, conversation_id, role, content, tool_name, tool_call_id)
         VALUES (?, ?, ?, ?, ?, ?)"
    )
    .bind(&id)
    .bind(&cid)
    .bind(&role_str)
    .bind(content)
    .bind(tool_name)
    .bind(tool_call_id)
    .execute(pool)
    .await?;

    let msg = sqlx::query_as::<_, MessageRow>(
        "SELECT id, conversation_id, role, content, tool_name, tool_call_id, token_count, created_at
         FROM messages WHERE id = ?"
    )
    .bind(&id)
    .fetch_one(pool)
    .await?;

    Ok(msg)
}

/// Get messages for a conversation, ordered by creation time.
pub async fn get_messages(
    pool: &MySqlPool,
    conversation_id: Uuid,
    limit: Option<i64>,
) -> AppResult<Vec<MessageRow>> {
    let limit = limit.unwrap_or(100);
    let msgs = sqlx::query_as::<_, MessageRow>(
        "SELECT id, conversation_id, role, content, tool_name, tool_call_id, token_count, created_at
         FROM messages WHERE conversation_id = ?
         ORDER BY created_at ASC LIMIT ?"
    )
    .bind(conversation_id.to_string())
    .bind(limit)
    .fetch_all(pool)
    .await?;
    Ok(msgs)
}

/// Delete all messages for a conversation.
pub async fn delete_conversation_messages(
    pool: &MySqlPool,
    conversation_id: Uuid,
) -> AppResult<u64> {
    let result = sqlx::query("DELETE FROM messages WHERE conversation_id = ?")
        .bind(conversation_id.to_string())
        .execute(pool)
        .await?;
    Ok(result.rows_affected())
}
