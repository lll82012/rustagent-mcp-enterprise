//! JWT authentication and authorization.
//!
//! Provides:
//! - JWT token generation and validation
//! - Password hashing with Argon2
//! - Auth middleware for protecting routes
//! - User extraction from validated tokens

use axum::{
    extract::FromRequestParts,
    http::{request::Parts, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use chrono::{Duration, Utc};
use common::errors::AuthError;
use common::AppError;
use jsonwebtoken::{decode, encode, DecodingKey, EncodingKey, Header, Validation};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use uuid::Uuid;

/// Claims stored in the JWT token.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Claims {
    /// Subject (user ID)
    pub sub: String,
    /// Username
    pub username: String,
    /// User role
    pub role: String,
    /// Issued at timestamp
    pub iat: usize,
    /// Expiration timestamp
    pub exp: usize,
    /// Issuer
    pub iss: String,
}

/// Service for JWT token operations.
pub struct AuthService {
    /// Secret key for signing tokens
    encoding_key: EncodingKey,
    /// Secret key for verifying tokens
    decoding_key: DecodingKey,
    /// Token expiration duration
    expiry: Duration,
    /// Token issuer
    issuer: String,
}

impl AuthService {
    /// Create a new auth service with the given JWT secret.
    pub fn new(secret: &str, expiry_secs: i64, issuer: &str) -> Self {
        Self {
            encoding_key: EncodingKey::from_secret(secret.as_bytes()),
            decoding_key: DecodingKey::from_secret(secret.as_bytes()),
            expiry: Duration::seconds(expiry_secs),
            issuer: issuer.to_string(),
        }
    }

    /// Generate a JWT token for a user with the given role.
    pub fn generate_token(&self, user_id: Uuid, username: &str, role: &str) -> Result<String, AppError> {
        let now = Utc::now();
        let claims = Claims {
            sub: user_id.to_string(),
            username: username.to_string(),
            role: role.to_string(),
            iat: now.timestamp() as usize,
            exp: (now + self.expiry).timestamp() as usize,
            iss: self.issuer.clone(),
        };

        encode(&Header::default(), &claims, &self.encoding_key)
            .map_err(|_e| AuthError::InvalidToken.into())
    }

    /// Validate a JWT token and return the claims.
    pub fn validate_token(&self, token: &str) -> Result<Claims, AppError> {
        let validation = Validation::default();
        let token_data = decode::<Claims>(token, &self.decoding_key, &validation)
            .map_err(|e| match e.kind() {
                jsonwebtoken::errors::ErrorKind::ExpiredSignature => AuthError::TokenExpired,
                _ => AuthError::InvalidToken,
            })?;

        Ok(token_data.claims)
    }

    /// Hash a password using Argon2.
    pub fn hash_password(password: &str) -> Result<String, AppError> {
        use argon2::{
            password_hash::{rand_core::OsRng, PasswordHasher, SaltString},
            Argon2,
        };

        let salt = SaltString::generate(&mut OsRng);
        let argon2 = Argon2::default();
        let hash = argon2
            .hash_password(password.as_bytes(), &salt)
            .map_err(|e| AppError::Internal(anyhow::anyhow!("Password hashing failed: {}", e)))?;

        Ok(hash.to_string())
    }

    /// Verify a password against an Argon2 hash.
    pub fn verify_password(password: &str, hash: &str) -> Result<bool, AppError> {
        use argon2::{password_hash::PasswordVerifier, Argon2};

        let parsed_hash = argon2::PasswordHash::new(hash)
            .map_err(|e| AppError::Internal(anyhow::anyhow!("Invalid password hash: {}", e)))?;

        Ok(Argon2::default()
            .verify_password(password.as_bytes(), &parsed_hash)
            .is_ok())
    }
}

/// Login request body.
#[derive(Debug, Deserialize)]
pub struct LoginRequest {
    pub username: String,
    pub password: String,
}

/// Authenticated user extracted from a JWT token.
///
/// Can be used as an Axum extractor on protected routes.
#[derive(Debug, Clone)]
pub struct AuthenticatedUser {
    pub user_id: Uuid,
    pub username: String,
    pub role: String,
}

/// Admin user extracted from JWT — rejects non-admin users.
///
/// Usage:
/// ```ignore
/// async fn admin_route(_admin: RequireAdmin) -> impl IntoResponse { ... }
/// ```
#[derive(Debug, Clone)]
pub struct RequireAdmin {
    pub user_id: Uuid,
    pub username: String,
}

/// Axum extractor that validates JWT and returns the authenticated user.
///
/// Usage:
/// ```ignore
/// async fn protected_route(user: AuthenticatedUser) -> impl IntoResponse {
///     format!("Hello, {}!", user.username)
/// }
/// ```
#[axum::async_trait]
impl FromRequestParts<Arc<crate::state::AppState>> for AuthenticatedUser
{
    type Rejection = Response;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &Arc<crate::state::AppState>,
    ) -> Result<Self, Self::Rejection> {
        let auth_service = state.auth_service.clone();

        // Get the Authorization header
        let auth_header = parts
            .headers
            .get("Authorization")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "));

        let token = match auth_header {
            Some(t) => t,
            None => {
                return Err((
                    StatusCode::UNAUTHORIZED,
                    Json(serde_json::json!({"error": "Missing Authorization header"})),
                )
                    .into_response());
            }
        };

        // Validate the token
        match auth_service.validate_token(token) {
            Ok(claims) => {
                let user_id = Uuid::parse_str(&claims.sub).unwrap_or_else(|_| Uuid::nil());
                Ok(AuthenticatedUser {
                    user_id,
                    username: claims.username.clone(),
                    role: claims.role.clone(),
                })
            }
            Err(e) => {
                let status = match e {
                    AppError::Auth(AuthError::TokenExpired) => StatusCode::UNAUTHORIZED,
                    _ => StatusCode::UNAUTHORIZED,
                };
                Err((
                    status,
                    Json(serde_json::json!({"error": e.to_string()})),
                )
                    .into_response())
            }
        }
    }
}

/// Axum extractor that validates JWT and requires admin role.
#[axum::async_trait]
impl FromRequestParts<Arc<crate::state::AppState>> for RequireAdmin
{
    type Rejection = Response;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &Arc<crate::state::AppState>,
    ) -> Result<Self, Self::Rejection> {
        // First, authenticate as normal user
        let user = AuthenticatedUser::from_request_parts(parts, state).await?;

        // Then, check admin role
        if user.role != "admin" {
            return Err((
                StatusCode::FORBIDDEN,
                Json(serde_json::json!({"error": "Admin access required"})),
            )
                .into_response());
        }

        Ok(RequireAdmin {
            user_id: user.user_id,
            username: user.username,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_token_generation_and_validation() {
        let auth = AuthService::new("test-secret-key-for-jwt-signing", 3600, "test");
        let user_id = Uuid::new_v4();

        let token = auth.generate_token(user_id, "testuser", "user").unwrap();
        let claims = auth.validate_token(&token).unwrap();

        assert_eq!(claims.sub, user_id.to_string());
        assert_eq!(claims.username, "testuser");
        assert_eq!(claims.role, "user");
        assert_eq!(claims.iss, "test");
    }

    #[test]
    fn test_invalid_token() {
        let auth = AuthService::new("test-secret", 3600, "test");
        let result = auth.validate_token("invalid.token.here");
        assert!(result.is_err());
    }

    #[test]
    fn test_password_hashing() {
        let hash = AuthService::hash_password("mypassword123").unwrap();
        assert!(AuthService::verify_password("mypassword123", &hash).unwrap());
        assert!(!AuthService::verify_password("wrongpassword", &hash).unwrap());
    }
}
