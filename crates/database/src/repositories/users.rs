//! User repository — registration, authentication, and user management.

use common::AppResult;
use chrono::{DateTime, Utc};
use sqlx::PgPool;
use uuid::Uuid;

/// A user row as stored in the database.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct UserRow {
    pub id: Uuid,
    pub username: String,
    pub email: String,
    pub password_hash: String,
    pub is_active: bool,
    pub is_admin: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Find a user by their username.
pub async fn find_by_username(pool: &PgPool, username: &str) -> AppResult<Option<UserRow>> {
    let user = sqlx::query_as::<_, UserRow>(
        "SELECT id, username, email, password_hash, is_active, is_admin, created_at, updated_at
         FROM users WHERE username = $1"
    )
    .bind(username)
    .fetch_optional(pool)
    .await?;
    Ok(user)
}

/// Find a user by their email.
pub async fn find_by_email(pool: &PgPool, email: &str) -> AppResult<Option<UserRow>> {
    let user = sqlx::query_as::<_, UserRow>(
        "SELECT id, username, email, password_hash, is_active, is_admin, created_at, updated_at
         FROM users WHERE email = $1"
    )
    .bind(email)
    .fetch_optional(pool)
    .await?;
    Ok(user)
}

/// Find a user by their ID.
pub async fn find_by_id(pool: &PgPool, user_id: Uuid) -> AppResult<Option<UserRow>> {
    let user = sqlx::query_as::<_, UserRow>(
        "SELECT id, username, email, password_hash, is_active, is_admin, created_at, updated_at
         FROM users WHERE id = $1"
    )
    .bind(user_id)
    .fetch_optional(pool)
    .await?;
    Ok(user)
}

/// Create a new user.
pub async fn create_user(
    pool: &PgPool,
    username: &str,
    email: &str,
    password_hash: &str,
) -> AppResult<UserRow> {
    let user = sqlx::query_as::<_, UserRow>(
        "INSERT INTO users (id, username, email, password_hash, is_active, is_admin)
         VALUES ($1, $2, $3, $4, true, false)
         RETURNING id, username, email, password_hash, is_active, is_admin, created_at, updated_at"
    )
    .bind(Uuid::new_v4())
    .bind(username)
    .bind(email)
    .bind(password_hash)
    .fetch_one(pool)
    .await?;
    Ok(user)
}

/// List all users with pagination.
pub async fn list_users(pool: &PgPool, page: u32, page_size: u32) -> AppResult<(Vec<UserRow>, i64)> {
    let total: i64 = sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM users")
        .fetch_one(pool)
        .await?;

    let offset = (page as i64) * (page_size as i64);
    let users = sqlx::query_as::<_, UserRow>(
        "SELECT id, username, email, password_hash, is_active, is_admin, created_at, updated_at
         FROM users ORDER BY created_at DESC LIMIT $1 OFFSET $2"
    )
    .bind(page_size as i64)
    .bind(offset)
    .fetch_all(pool)
    .await?;

    Ok((users, total))
}

/// Update a user's active status.
pub async fn set_user_active(pool: &PgPool, user_id: Uuid, is_active: bool) -> AppResult<()> {
    sqlx::query("UPDATE users SET is_active = $1 WHERE id = $2")
        .bind(is_active)
        .bind(user_id)
        .execute(pool)
        .await?;
    Ok(())
}

/// Update a user's admin status.
pub async fn set_user_admin(pool: &PgPool, user_id: Uuid, is_admin: bool) -> AppResult<()> {
    sqlx::query("UPDATE users SET is_admin = $1 WHERE id = $2")
        .bind(is_admin)
        .bind(user_id)
        .execute(pool)
        .await?;
    Ok(())
}

/// Delete a user.
pub async fn delete_user(pool: &PgPool, user_id: Uuid) -> AppResult<bool> {
    let result = sqlx::query("DELETE FROM users WHERE id = $1")
        .bind(user_id)
        .execute(pool)
        .await?;
    Ok(result.rows_affected() > 0)
}

/// Check if a username already exists.
pub async fn username_exists(pool: &PgPool, username: &str) -> AppResult<bool> {
    let exists: bool = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM users WHERE username = $1)"
    )
    .bind(username)
    .fetch_one(pool)
    .await?;
    Ok(exists)
}

/// Check if an email already exists.
pub async fn email_exists(pool: &PgPool, email: &str) -> AppResult<bool> {
    let exists: bool = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM users WHERE email = $1)"
    )
    .bind(email)
    .fetch_one(pool)
    .await?;
    Ok(exists)
}
