//! Knowledge base repository — CRUD for RAG knowledge bases.

use common::AppResult;
use chrono::{DateTime, Utc};
use sqlx::PgPool;
use uuid::Uuid;

/// A knowledge base row.
#[derive(Debug, Clone, sqlx::FromRow, serde::Serialize)]
pub struct KnowledgeBaseRow {
    pub id: Uuid,
    pub user_id: Uuid,
    pub name: String,
    pub description: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Create a new knowledge base.
pub async fn create_knowledge_base(
    pool: &PgPool,
    user_id: Uuid,
    name: &str,
    description: &str,
) -> AppResult<KnowledgeBaseRow> {
    let kb = sqlx::query_as::<_, KnowledgeBaseRow>(
        "INSERT INTO knowledge_bases (id, user_id, name, description)
         VALUES ($1, $2, $3, $4)
         RETURNING id, user_id, name, description, created_at, updated_at"
    )
    .bind(Uuid::new_v4())
    .bind(user_id)
    .bind(name)
    .bind(description)
    .fetch_one(pool)
    .await?;
    Ok(kb)
}

/// List knowledge bases for a user.
pub async fn list_user_knowledge_bases(
    pool: &PgPool,
    user_id: Uuid,
) -> AppResult<Vec<KnowledgeBaseRow>> {
    let kbs = sqlx::query_as::<_, KnowledgeBaseRow>(
        "SELECT id, user_id, name, description, created_at, updated_at
         FROM knowledge_bases WHERE user_id = $1 ORDER BY created_at DESC"
    )
    .bind(user_id)
    .fetch_all(pool)
    .await?;
    Ok(kbs)
}

/// Find a knowledge base by ID.
pub async fn find_knowledge_base(pool: &PgPool, id: Uuid) -> AppResult<Option<KnowledgeBaseRow>> {
    let kb = sqlx::query_as::<_, KnowledgeBaseRow>(
        "SELECT id, user_id, name, description, created_at, updated_at
         FROM knowledge_bases WHERE id = $1"
    )
    .bind(id)
    .fetch_optional(pool)
    .await?;
    Ok(kb)
}

/// Add a document to a knowledge base.
pub async fn add_document_to_kb(
    pool: &PgPool,
    knowledge_base_id: Uuid,
    document_id: Uuid,
) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO kb_documents (knowledge_base_id, document_id)
         VALUES ($1, $2) ON CONFLICT DO NOTHING"
    )
    .bind(knowledge_base_id)
    .bind(document_id)
    .execute(pool)
    .await?;
    Ok(())
}

/// Remove a document from a knowledge base.
pub async fn remove_document_from_kb(
    pool: &PgPool,
    knowledge_base_id: Uuid,
    document_id: Uuid,
) -> AppResult<()> {
    sqlx::query(
        "DELETE FROM kb_documents WHERE knowledge_base_id = $1 AND document_id = $2"
    )
    .bind(knowledge_base_id)
    .bind(document_id)
    .execute(pool)
    .await?;
    Ok(())
}

/// Delete a knowledge base (cascades to kb_documents).
pub async fn delete_knowledge_base(pool: &PgPool, id: Uuid) -> AppResult<bool> {
    let result = sqlx::query("DELETE FROM knowledge_bases WHERE id = $1")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(result.rows_affected() > 0)
}
