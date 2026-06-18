//! Knowledge base repository — CRUD for RAG knowledge bases (MySQL).

use common::AppResult;
use chrono::{DateTime, Utc};
use sqlx::mysql::MySqlPool;
use uuid::Uuid;

/// A knowledge base row.
#[derive(Debug, Clone, sqlx::FromRow, serde::Serialize)]
pub struct KnowledgeBaseRow {
    pub id: String,
    pub user_id: String,
    pub name: String,
    pub description: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Create a new knowledge base.
pub async fn create_knowledge_base(
    pool: &MySqlPool,
    user_id: Uuid,
    name: &str,
    description: &str,
) -> AppResult<KnowledgeBaseRow> {
    let id = Uuid::new_v4().to_string();
    let uid = user_id.to_string();

    sqlx::query(
        "INSERT INTO knowledge_bases (id, user_id, name, description) VALUES (?, ?, ?, ?)"
    )
    .bind(&id)
    .bind(&uid)
    .bind(name)
    .bind(description)
    .execute(pool)
    .await?;

    let kb = sqlx::query_as::<_, KnowledgeBaseRow>(
        "SELECT id, user_id, name, description, created_at, updated_at
         FROM knowledge_bases WHERE id = ?"
    )
    .bind(&id)
    .fetch_one(pool)
    .await?;

    Ok(kb)
}

/// List knowledge bases for a user.
pub async fn list_user_knowledge_bases(
    pool: &MySqlPool,
    user_id: Uuid,
) -> AppResult<Vec<KnowledgeBaseRow>> {
    let kbs = sqlx::query_as::<_, KnowledgeBaseRow>(
        "SELECT id, user_id, name, description, created_at, updated_at
         FROM knowledge_bases WHERE user_id = ? ORDER BY created_at DESC"
    )
    .bind(user_id.to_string())
    .fetch_all(pool)
    .await?;
    Ok(kbs)
}

/// Find a knowledge base by ID.
pub async fn find_knowledge_base(pool: &MySqlPool, id: Uuid) -> AppResult<Option<KnowledgeBaseRow>> {
    let kb = sqlx::query_as::<_, KnowledgeBaseRow>(
        "SELECT id, user_id, name, description, created_at, updated_at
         FROM knowledge_bases WHERE id = ?"
    )
    .bind(id.to_string())
    .fetch_optional(pool)
    .await?;
    Ok(kb)
}

/// Add a document to a knowledge base.
pub async fn add_document_to_kb(
    pool: &MySqlPool,
    knowledge_base_id: Uuid,
    document_id: Uuid,
) -> AppResult<()> {
    sqlx::query(
        "INSERT IGNORE INTO kb_documents (knowledge_base_id, document_id) VALUES (?, ?)"
    )
    .bind(knowledge_base_id.to_string())
    .bind(document_id.to_string())
    .execute(pool)
    .await?;
    Ok(())
}

/// Remove a document from a knowledge base.
pub async fn remove_document_from_kb(
    pool: &MySqlPool,
    knowledge_base_id: Uuid,
    document_id: Uuid,
) -> AppResult<()> {
    sqlx::query(
        "DELETE FROM kb_documents WHERE knowledge_base_id = ? AND document_id = ?"
    )
    .bind(knowledge_base_id.to_string())
    .bind(document_id.to_string())
    .execute(pool)
    .await?;
    Ok(())
}

/// Delete a knowledge base (cascades to kb_documents).
pub async fn delete_knowledge_base(pool: &MySqlPool, id: Uuid) -> AppResult<bool> {
    let result = sqlx::query("DELETE FROM knowledge_bases WHERE id = ?")
        .bind(id.to_string())
        .execute(pool)
        .await?;
    Ok(result.rows_affected() > 0)
}
