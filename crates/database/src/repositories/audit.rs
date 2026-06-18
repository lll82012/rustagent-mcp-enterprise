//! Audit log repository — immutable event recording (MySQL).

use common::AppResult;
use chrono::{DateTime, Utc};
use sqlx::mysql::MySqlPool;
use uuid::Uuid;

/// An audit log entry.
#[derive(Debug, Clone, sqlx::FromRow, serde::Serialize)]
pub struct AuditLogRow {
    pub id: String,
    pub user_id: Option<String>,
    pub action: String,
    pub resource: String,
    pub resource_id: Option<String>,
    pub details: serde_json::Value,
    pub ip_address: Option<String>,
    pub created_at: DateTime<Utc>,
}

/// Record an audit event.
pub async fn log_event(
    pool: &MySqlPool,
    user_id: Option<Uuid>,
    action: &str,
    resource: &str,
    resource_id: Option<Uuid>,
    details: serde_json::Value,
    ip_address: Option<&str>,
) -> AppResult<AuditLogRow> {
    let id = Uuid::new_v4().to_string();
    let uid = user_id.map(|u| u.to_string());
    let rid = resource_id.map(|r| r.to_string());

    sqlx::query(
        "INSERT INTO audit_log (id, user_id, action, resource, resource_id, details, ip_address)
         VALUES (?, ?, ?, ?, ?, ?, ?)"
    )
    .bind(&id)
    .bind(&uid)
    .bind(action)
    .bind(resource)
    .bind(&rid)
    .bind(&details)
    .bind(ip_address)
    .execute(pool)
    .await?;

    let entry = sqlx::query_as::<_, AuditLogRow>(
        "SELECT id, user_id, action, resource, resource_id, details, ip_address, created_at
         FROM audit_log WHERE id = ?"
    )
    .bind(&id)
    .fetch_one(pool)
    .await?;

    Ok(entry)
}

/// List audit events with pagination, optionally filtered by user.
pub async fn list_audit_log(
    pool: &MySqlPool,
    user_id: Option<Uuid>,
    page: u32,
    page_size: u32,
) -> AppResult<(Vec<AuditLogRow>, i64)> {
    let (total, entries) = if let Some(uid) = user_id {
        let uid_str = uid.to_string();
        let total: i64 = sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM audit_log WHERE user_id = ?"
        )
        .bind(&uid_str)
        .fetch_one(pool)
        .await?;

        let offset = (page as i64) * (page_size as i64);
        let entries = sqlx::query_as::<_, AuditLogRow>(
            "SELECT id, user_id, action, resource, resource_id, details, ip_address, created_at
             FROM audit_log WHERE user_id = ?
             ORDER BY created_at DESC LIMIT ? OFFSET ?"
        )
        .bind(&uid_str)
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
             FROM audit_log ORDER BY created_at DESC LIMIT ? OFFSET ?"
        )
        .bind(page_size as i64)
        .bind(offset)
        .fetch_all(pool)
        .await?;
        (total, entries)
    };

    Ok((entries, total))
}
