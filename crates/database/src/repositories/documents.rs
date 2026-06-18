//! Document repository — metadata persistence for uploaded documents (MySQL).

use common::AppResult;
use chrono::{DateTime, Utc};
use sqlx::mysql::MySqlPool;
use uuid::Uuid;

/// A document row as stored in the database.
#[derive(Debug, Clone, sqlx::FromRow, serde::Serialize)]
pub struct DocumentRow {
    pub id: String,
    pub user_id: String,
    pub filename: String,
    pub mime_type: String,
    #[serde(skip_serializing)]
    pub content: String,
    pub chunk_count: i32,
    pub size_bytes: i64,
    pub tags: Option<serde_json::Value>,
    pub metadata: serde_json::Value,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Insert a new document metadata record.
pub async fn insert_document(
    pool: &MySqlPool,
    user_id: Uuid,
    filename: &str,
    mime_type: &str,
    content: &str,
    chunk_count: i32,
    size_bytes: i64,
    tags: &[String],
) -> AppResult<DocumentRow> {
    let id = Uuid::new_v4().to_string();
    let uid = user_id.to_string();
    let tags_json = serde_json::to_value(tags).unwrap_or(serde_json::json!([]));

    sqlx::query(
        "INSERT INTO documents (id, user_id, filename, mime_type, content, chunk_count, size_bytes, tags)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)"
    )
    .bind(&id)
    .bind(&uid)
    .bind(filename)
    .bind(mime_type)
    .bind(content)
    .bind(chunk_count)
    .bind(size_bytes)
    .bind(&tags_json)
    .execute(pool)
    .await?;

    let doc = sqlx::query_as::<_, DocumentRow>(
        "SELECT id, user_id, filename, mime_type, content, chunk_count, size_bytes, tags, metadata, created_at, updated_at
         FROM documents WHERE id = ?"
    )
    .bind(&id)
    .fetch_one(pool)
    .await?;

    Ok(doc)
}

/// Find a document by ID.
pub async fn find_document(pool: &MySqlPool, id: Uuid) -> AppResult<Option<DocumentRow>> {
    let doc = sqlx::query_as::<_, DocumentRow>(
        "SELECT id, user_id, filename, mime_type, content, chunk_count, size_bytes, tags, metadata, created_at, updated_at
         FROM documents WHERE id = ?"
    )
    .bind(id.to_string())
    .fetch_optional(pool)
    .await?;
    Ok(doc)
}

/// List documents for a user with pagination and optional tag filter.
pub async fn list_user_documents(
    pool: &MySqlPool,
    user_id: Uuid,
    page: u32,
    page_size: u32,
    tag_filter: Option<&str>,
) -> AppResult<(Vec<DocumentRow>, i64)> {
    let uid = user_id.to_string();

    let (total, docs) = if let Some(tag) = tag_filter {
        let tag_json = serde_json::to_string(tag).unwrap_or_default();
        let total: i64 = sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM documents WHERE user_id = ? AND JSON_CONTAINS(tags, ?)"
        )
        .bind(&uid)
        .bind(&tag_json)
        .fetch_one(pool)
        .await?;

        let offset = (page as i64) * (page_size as i64);
        let docs = sqlx::query_as::<_, DocumentRow>(
            "SELECT id, user_id, filename, mime_type, content, chunk_count, size_bytes, tags, metadata, created_at, updated_at
             FROM documents WHERE user_id = ? AND JSON_CONTAINS(tags, ?)
             ORDER BY created_at DESC LIMIT ? OFFSET ?"
        )
        .bind(&uid)
        .bind(&tag_json)
        .bind(page_size as i64)
        .bind(offset)
        .fetch_all(pool)
        .await?;
        (total, docs)
    } else {
        let total: i64 = sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM documents WHERE user_id = ?"
        )
        .bind(&uid)
        .fetch_one(pool)
        .await?;

        let offset = (page as i64) * (page_size as i64);
        let docs = sqlx::query_as::<_, DocumentRow>(
            "SELECT id, user_id, filename, mime_type, content, chunk_count, size_bytes, tags, metadata, created_at, updated_at
             FROM documents WHERE user_id = ?
             ORDER BY created_at DESC LIMIT ? OFFSET ?"
        )
        .bind(&uid)
        .bind(page_size as i64)
        .bind(offset)
        .fetch_all(pool)
        .await?;
        (total, docs)
    };

    Ok((docs, total))
}

/// Delete a document and its metadata.
pub async fn delete_document(pool: &MySqlPool, id: Uuid) -> AppResult<bool> {
    let result = sqlx::query("DELETE FROM documents WHERE id = ?")
        .bind(id.to_string())
        .execute(pool)
        .await?;
    Ok(result.rows_affected() > 0)
}
