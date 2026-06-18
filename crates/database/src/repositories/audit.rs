//! Audit log repository — immutable event recording.

use common::AppResult;
use chrono::{DateTime, Utc};
use sqlx::PgPool;
use uuid::Uuid;

/// An audit log entry.
#[derive(Debug, Clone, sqlx::FromRow, serde::Serialize)]
pub struct AuditLogRow {
    pub id: Uuid,
    pub user_id: Option<Uuid>,
    pub action: String,
    pub resource: String,
    pub resource_id: Option<Uuid>,
    pub details: serde_json::Value,
    pub ip_address: Option<String>,
    pub created_at: DateTime<Utc>,
}

/// Record an audit event.
pub async fn log_event(
    pool: &PgPool,
    user_id: Option<Uuid>,
    action: &str,
    resource: &str,
    resource_id: Option<Uuid>,
    details: serde_json::Value,
    ip_address: Option<&str>,
) -> AppResult<AuditLogRow> {
    let entry = sqlx::query_as::<_, AuditLogRow>(
        "INSERT INTO audit_log (id, user_id, action, resource, resource_id, details, ip_address)
         VALUES ($1, $2, $3, $4, $5, $6, $7)
         RETURNING id, user_id, action, resource, resource_id, details, ip_address, created_at"
    )
    .bind(Uuid::new_v4())
    .bind(user_id)
    .bind(action)
    .bind(resource)
    .bind(resource_id)
    .bind(&details)
    .bind(ip_address)
    .fetch_one(pool)
    .await?;
    Ok(entry)
}

/// List audit events with pagination, optionally filtered by user.
pub async fn list_audit_log(
    pool: &PgPool,
    user_id: Option<Uuid>,
    page: u32,
    page_size: u32,
) -> AppResult<(Vec<AuditLogRow>, i64)> {
    let (total, entries) = if let Some(uid) = user_id {
        let total: i64 = sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM audit_log WHERE user_id = $1"
        )
        .bind(uid)
        .fetch_one(pool)
        .await?;

        let offset = (page as i64) * (page_size as i64);
        let entries = sqlx::query_as::<_, AuditLogRow>(
            "SELECT id, user_id, action, resource, resource_id, details, ip_address, created_at
             FROM audit_log WHERE user_id = $1
             ORDER BY created_at DESC LIMIT $2 OFFSET $3"
        )
        .bind(uid)
        .bind(page_size as i64)
        .bind(offset)
        .fetch_all(pool)
        .await?;
        (total, entries)
    } else {
        let total: i64 = sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM audit_log")
            .fetch_one(pool)
            .await?;

        let offset = (page as i64) * (page_size as i64);
        let entries = sqlx::query_as::<_, AuditLogRow>(
            "SELECT id, user_id, action, resource, resource_id, details, ip_address, created_at
             FROM audit_log ORDER BY created_at DESC LIMIT $1 OFFSET $2"
        )
        .bind(page_size as i64)
        .bind(offset)
        .fetch_all(pool)
        .await?;
        (total, entries)
    };

    Ok((entries, total))
}
