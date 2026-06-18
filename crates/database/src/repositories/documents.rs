//! Document repository — metadata persistence for uploaded documents.

use common::AppResult;
use chrono::{DateTime, Utc};
use sqlx::PgPool;
use uuid::Uuid;

/// A document row as stored in the database.
#[derive(Debug, Clone, sqlx::FromRow, serde::Serialize)]
pub struct DocumentRow {
    pub id: Uuid,
    pub user_id: Uuid,
    pub filename: String,
    pub mime_type: String,
    pub content: String,
    pub chunk_count: i32,
    pub size_bytes: i64,
    pub tags: Option<Vec<String>>,
    pub metadata: serde_json::Value,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Insert a new document metadata record.
pub async fn insert_document(
    pool: &PgPool,
    user_id: Uuid,
    filename: &str,
    mime_type: &str,
    content: &str,
    chunk_count: i32,
    size_bytes: i64,
    tags: &[String],
) -> AppResult<DocumentRow> {
    let doc = sqlx::query_as::<_, DocumentRow>(
        "INSERT INTO documents (id, user_id, filename, mime_type, content, chunk_count, size_bytes, tags)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
         RETURNING id, user_id, filename, mime_type, content, chunk_count, size_bytes, tags, metadata, created_at, updated_at"
    )
    .bind(Uuid::new_v4())
    .bind(user_id)
    .bind(filename)
    .bind(mime_type)
    .bind(content)
    .bind(chunk_count)
    .bind(size_bytes)
    .bind(tags)
    .fetch_one(pool)
    .await?;
    Ok(doc)
}

/// Find a document by ID.
pub async fn find_document(pool: &PgPool, id: Uuid) -> AppResult<Option<DocumentRow>> {
    let doc = sqlx::query_as::<_, DocumentRow>(
        "SELECT id, user_id, filename, mime_type, content, chunk_count, size_bytes, tags, metadata, created_at, updated_at
         FROM documents WHERE id = $1"
    )
    .bind(id)
    .fetch_optional(pool)
    .await?;
    Ok(doc)
}

/// List documents for a user with pagination and optional tag filter.
pub async fn list_user_documents(
    pool: &PgPool,
    user_id: Uuid,
    page: u32,
    page_size: u32,
    tag_filter: Option<&str>,
) -> AppResult<(Vec<DocumentRow>, i64)> {
    let (total, docs) = if let Some(tag) = tag_filter {
        let total: i64 = sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM documents WHERE user_id = $1 AND $2 = ANY(tags)"
        )
        .bind(user_id)
        .bind(tag)
        .fetch_one(pool)
        .await?;

        let offset = (page as i64) * (page_size as i64);
        let docs = sqlx::query_as::<_, DocumentRow>(
            "SELECT id, user_id, filename, mime_type, content, chunk_count, size_bytes, tags, metadata, created_at, updated_at
             FROM documents WHERE user_id = $1 AND $2 = ANY(tags)
             ORDER BY created_at DESC LIMIT $3 OFFSET $4"
        )
        .bind(user_id)
        .bind(tag)
        .bind(page_size as i64)
        .bind(offset)
        .fetch_all(pool)
        .await?;
        (total, docs)
    } else {
        let total: i64 = sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM documents WHERE user_id = $1"
        )
        .bind(user_id)
        .fetch_one(pool)
        .await?;

        let offset = (page as i64) * (page_size as i64);
        let docs = sqlx::query_as::<_, DocumentRow>(
            "SELECT id, user_id, filename, mime_type, content, chunk_count, size_bytes, tags, metadata, created_at, updated_at
             FROM documents WHERE user_id = $1
             ORDER BY created_at DESC LIMIT $2 OFFSET $3"
        )
        .bind(user_id)
        .bind(page_size as i64)
        .bind(offset)
        .fetch_all(pool)
        .await?;
        (total, docs)
    };

    Ok((docs, total))
}

/// Delete a document and its metadata.
pub async fn delete_document(pool: &PgPool, id: Uuid) -> AppResult<bool> {
    let result = sqlx::query("DELETE FROM documents WHERE id = $1")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(result.rows_affected() > 0)
}
