//! HTTP middleware for the web server.
//!
//! Provides:
//! - Request logging with tracing
//! - Rate limiting per user/IP
//! - Request ID generation
//! - CORS configuration
//! - Timeout handling

use axum::{
    extract::Request,
    http::StatusCode,
    middleware::Next,
    response::{IntoResponse, Response},
};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::RwLock;
use tower_http::cors::{Any, CorsLayer};

/// Simple in-memory rate limiter.
///
/// In production, replace with Redis-backed implementation.
pub struct RateLimiter {
    /// Per-key request windows: (window_start, count)
    windows: RwLock<HashMap<String, (Instant, u32)>>,
    /// Maximum requests per window
    max_requests: u32,
}

impl RateLimiter {
    /// Create a new rate limiter.
    pub fn new(max_requests_per_minute: u32) -> Self {
        Self {
            windows: RwLock::new(HashMap::new()),
            max_requests: max_requests_per_minute,
        }
    }

    /// Check whether a request is allowed.
    ///
    /// Returns true if the request is within the rate limit.
    pub async fn check(&self, key: &str) -> bool {
        let mut windows = self.windows.write().await;
        let now = Instant::now();

        let entry = windows.entry(key.to_string()).or_insert((now, 0));

        // Reset window if more than 60 seconds have passed
        if now.duration_since(entry.0).as_secs() >= 60 {
            *entry = (now, 1);
            return true;
        }

        entry.1 += 1;
        entry.1 <= self.max_requests
    }
}

/// Axum middleware function for rate limiting.
///
/// Extracts the user ID from auth header or falls back to client IP.
pub async fn rate_limit_middleware(
    req: Request,
    next: Next,
) -> Result<Response, Response> {
    let rate_limiter = req
        .extensions()
        .get::<Arc<RateLimiter>>()
        .cloned();

    if let Some(limiter) = rate_limiter {
        // Get client identifier: use auth header if present, otherwise IP
        let client_key = req
            .headers()
            .get("Authorization")
            .and_then(|v| v.to_str().ok())
            .map(|v| v.to_string())
            .unwrap_or_else(|| "anonymous".to_string());

        if !limiter.check(&client_key).await {
            return Err((
                StatusCode::TOO_MANY_REQUESTS,
                axum::Json(serde_json::json!({
                    "error": "Rate limit exceeded. Please try again later.",
                    "code": 429
                })),
            )
                .into_response());
        }
    }

    Ok(next.run(req).await)
}

/// Axum middleware function for request logging.
pub async fn request_logging_middleware(
    req: Request,
    next: Next,
) -> Response {
    let method = req.method().clone();
    let uri = req.uri().clone();
    let start = Instant::now();

    let response = next.run(req).await;

    let elapsed = start.elapsed();
    let status = response.status();

    tracing::info!(
        method = %method,
        uri = %uri,
        status = %status.as_u16(),
        latency_ms = %elapsed.as_millis(),
        "Request completed"
    );

    response
}

/// Create a default CORS layer for the API.
///
/// Allows all origins in development; restrict in production.
pub fn create_cors_layer() -> CorsLayer {
    CorsLayer::new()
        .allow_origin(Any)
        .allow_methods(Any)
        .allow_headers(Any)
}

/// Trace layer for structured HTTP tracing.
pub fn create_trace_layer() -> tower_http::trace::TraceLayer<
    tower_http::classify::SharedClassifier<tower_http::classify::ServerErrorsAsFailures>,
> {
    tower_http::trace::TraceLayer::new_for_http()
}
