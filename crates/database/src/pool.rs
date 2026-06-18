//! Database connection pool initialization and migration running.
//!
//! Provides a graceful fallback when PostgreSQL is unavailable,
//! allowing the server to start in degraded mode.

use sqlx::postgres::{PgPool, PgPoolOptions};
use std::time::Duration;
use tracing::{info, warn};

/// Initialize the database connection pool.
///
/// Attempts to connect to PostgreSQL. If the connection fails,
/// logs a warning and returns `None` — the server will start
/// in degraded mode without persistence.
pub async fn init_pool(database_url: &str, max_connections: u32) -> Option<PgPool> {
    match PgPoolOptions::new()
        .max_connections(max_connections)
        .acquire_timeout(Duration::from_secs(5))
        .connect(database_url)
        .await
    {
        Ok(pool) => {
            info!(
                "Database connected (max_connections={}, url={})",
                max_connections,
                mask_password(database_url)
            );
            Some(pool)
        }
        Err(e) => {
            warn!(
                "Database unavailable — starting in degraded mode (no persistence): {}",
                e
            );
            warn!(
                "To enable persistence, start PostgreSQL and set DATABASE_URL in .env"
            );
            None
        }
    }
}

/// Run database migrations.
///
/// Should be called once at startup after `init_pool`.
pub async fn run_migrations(pool: &PgPool) -> Result<(), sqlx::migrate::MigrateError> {
    let migrator = sqlx::migrate!("./migrations");
    migrator.run(pool).await?;
    info!("Database migrations applied successfully");
    Ok(())
}

/// Mask the password in a database URL for logging.
fn mask_password(url: &str) -> String {
    if let Some(at_pos) = url.rfind('@') {
        if let Some(colon_pos) = url[..at_pos].rfind(':') {
            let prefix = &url[..=colon_pos];
            return format!("{}****{}", prefix, &url[at_pos..]);
        }
    }
    url.to_string()
}
