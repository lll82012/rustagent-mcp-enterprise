//! Database connection pool initialization and migration running.
//!
//! Provides a graceful fallback when MySQL is unavailable,
//! allowing the server to start in degraded mode.

use sqlx::mysql::{MySqlPool, MySqlPoolOptions};
use std::time::Duration;
use tracing::{info, warn};

/// Initialize the database connection pool.
///
/// Attempts to connect to MySQL. If the connection fails,
/// logs a warning and returns `None` — the server will start
/// in degraded mode without persistence.
pub async fn init_pool(database_url: &str, max_connections: u32) -> Option<MySqlPool> {
    match MySqlPoolOptions::new()
        .max_connections(max_connections)
        .acquire_timeout(Duration::from_secs(5))
        .connect(database_url)
        .await
    {
        Ok(pool) => {
            info!(
                "MySQL database connected (max_connections={})",
                max_connections
            );
            Some(pool)
        }
        Err(e) => {
            warn!(
                "MySQL database unavailable — starting in degraded mode (no persistence): {}",
                e
            );
            warn!(
                "To enable persistence, ensure MySQL is running and DATABASE_URL is correct"
            );
            None
        }
    }
}

/// Run database migrations.
pub async fn run_migrations(pool: &MySqlPool) -> Result<(), sqlx::migrate::MigrateError> {
    let migrator = sqlx::migrate!("./migrations");
    migrator.run(pool).await?;
    info!("Database migrations applied successfully");
    Ok(())
}
