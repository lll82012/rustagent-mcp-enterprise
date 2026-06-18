//! User repository — registration, authentication, and user management (MySQL).

use common::AppResult;
use chrono::{DateTime, Utc};
use sqlx::mysql::MySqlPool;
use uuid::Uuid;

/// A user row as stored in the database.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct UserRow {
    pub id: String,
    pub username: String,
    pub email: String,
    pub password_hash: String,
    pub is_active: i8,
    pub is_admin: i8,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Find a user by their username.
pub async fn find_by_username(pool: &MySqlPool, username: &str) -> AppResult<Option<UserRow>> {
    let user = sqlx::query_as::<_, UserRow>(
        "SELECT id, username, email, password_hash, is_active, is_admin, created_at, updated_at
         FROM users WHERE username = ?"
    )
    .bind(username)
    .fetch_optional(pool)
    .await?;
    Ok(user)
}

/// Find a user by their email.
pub async fn find_by_email(pool: &MySqlPool, email: &str) -> AppResult<Option<UserRow>> {
    let user = sqlx::query_as::<_, UserRow>(
        "SELECT id, username, email, password_hash, is_active, is_admin, created_at, updated_at
         FROM users WHERE email = ?"
    )
    .bind(email)
    .fetch_optional(pool)
    .await?;
    Ok(user)
}

/// Find a user by their ID.
pub async fn find_by_id(pool: &MySqlPool, user_id: Uuid) -> AppResult<Option<UserRow>> {
    let id_str = user_id.to_string();
    let user = sqlx::query_as::<_, UserRow>(
        "SELECT id, username, email, password_hash, is_active, is_admin, created_at, updated_at
         FROM users WHERE id = ?"
    )
    .bind(&id_str)
    .fetch_optional(pool)
    .await?;
    Ok(user)
}

/// Create a new user. Returns the created user.
pub async fn create_user(
    pool: &MySqlPool,
    username: &str,
    email: &str,
    password_hash: &str,
) -> AppResult<UserRow> {
    let id = Uuid::new_v4().to_string();

    sqlx::query(
        "INSERT INTO users (id, username, email, password_hash, is_active, is_admin)
         VALUES (?, ?, ?, ?, 1, 0)"
    )
    .bind(&id)
    .bind(username)
    .bind(email)
    .bind(password_hash)
    .execute(pool)
    .await?;

    // MySQL doesn't support RETURNING, fetch the inserted row
    let user = sqlx::query_as::<_, UserRow>(
        "SELECT id, username, email, password_hash, is_active, is_admin, created_at, updated_at
         FROM users WHERE id = ?"
    )
    .bind(&id)
    .fetch_one(pool)
    .await?;

    Ok(user)
}

/// List all users with pagination.
pub async fn list_users(pool: &MySqlPool, page: u32, page_size: u32) -> AppResult<(Vec<UserRow>, i64)> {
    let total: i64 = sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM users")
        .fetch_one(pool)
        .await?;

    let offset = (page as i64) * (page_size as i64);
    let users = sqlx::query_as::<_, UserRow>(
        "SELECT id, username, email, password_hash, is_active, is_admin, created_at, updated_at
         FROM users ORDER BY created_at DESC LIMIT ? OFFSET ?"
    )
    .bind(page_size as i64)
    .bind(offset)
    .fetch_all(pool)
    .await?;

    Ok((users, total))
}

/// Update a user's active status.
pub async fn set_user_active(pool: &MySqlPool, user_id: Uuid, is_active: bool) -> AppResult<()> {
    sqlx::query("UPDATE users SET is_active = ? WHERE id = ?")
        .bind(is_active as i8)
        .bind(user_id.to_string())
        .execute(pool)
        .await?;
    Ok(())
}

/// Update a user's admin status.
pub async fn set_user_admin(pool: &MySqlPool, user_id: Uuid, is_admin: bool) -> AppResult<()> {
    sqlx::query("UPDATE users SET is_admin = ? WHERE id = ?")
        .bind(is_admin as i8)
        .bind(user_id.to_string())
        .execute(pool)
        .await?;
    Ok(())
}

/// Delete a user.
pub async fn delete_user(pool: &MySqlPool, user_id: Uuid) -> AppResult<bool> {
    let result = sqlx::query("DELETE FROM users WHERE id = ?")
        .bind(user_id.to_string())
        .execute(pool)
        .await?;
    Ok(result.rows_affected() > 0)
}

/// Check if a username already exists.
pub async fn username_exists(pool: &MySqlPool, username: &str) -> AppResult<bool> {
    let row: (i32,) = sqlx::query_as("SELECT COUNT(*) FROM users WHERE username = ?")
        .bind(username)
        .fetch_one(pool)
        .await?;
    Ok(row.0 > 0)
}

/// Check if an email already exists.
pub async fn email_exists(pool: &MySqlPool, email: &str) -> AppResult<bool> {
    let row: (i32,) = sqlx::query_as("SELECT COUNT(*) FROM users WHERE email = ?")
        .bind(email)
        .fetch_one(pool)
        .await?;
    Ok(row.0 > 0)
}
