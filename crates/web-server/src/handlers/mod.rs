//! HTTP request handlers for all API endpoints.

use crate::auth::{AuthenticatedUser, LoginRequest, RequireAdmin};
use crate::state::AppState;
use axum::{
    extract::{Multipart, Path, Query, State},
    http::StatusCode,
    response::{sse::Event, IntoResponse, Sse},
    Json,
};
// Types from common used in this module
use futures::StreamExt;
use mcp_protocol::protocol::JsonRpcRequest;
use rag_service::RagService;
use serde::Deserialize;
use std::sync::Arc;
use uuid::Uuid;

// ─── Chat Page ────────────────────────────────────────────────────────────────

/// Serve the web chat interface at the root path.
pub async fn chat_page() -> impl IntoResponse {
    (
        axum::http::StatusCode::OK,
        [("content-type", "text/html; charset=utf-8")],
        include_str!("../../../../web/index.html"),
    )
}

// ─── Health ───────────────────────────────────────────────────────────────────

pub async fn health_check(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let agent_stats = state.agent.stats().await;
    Json(serde_json::json!({
        "status": "healthy",
        "version": env!("CARGO_PKG_VERSION"),
        "agent_state": agent_stats.current_state.to_string(),
        "config": {
            "llm_model": state.config.llm.model,
            "rag_enabled": state.rag_service.is_some(),
            "database_connected": state.db.is_some(),
        }
    }))
}

// ─── Auth ─────────────────────────────────────────────────────────────────────

/// Register a new user account.
pub async fn register(
    State(state): State<Arc<AppState>>,
    Json(req): Json<common::RegisterRequest>,
) -> impl IntoResponse {
    // Validate input
    if req.username.len() < 3 || req.username.len() > 64 {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({
            "success": false, "error": "Username must be 3-64 characters"
        })));
    }
    if req.password.len() < 8 {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({
            "success": false, "error": "Password must be at least 8 characters"
        })));
    }
    if !req.email.contains('@') {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({
            "success": false, "error": "Invalid email address"
        })));
    }

    let db = match &state.db {
        Some(db) => db,
        None => {
            // Degraded mode: accept registration without persistence
            // User will be lost on restart — just for testing
            let password_hash = match crate::auth::AuthService::hash_password(&req.password) {
                Ok(h) => h,
                Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({
                    "success": false, "error": e.to_string()
                }))),
            };
            // Generate a deterministic-ish user ID
            let user_id = Uuid::new_v4();
            let role = "user";
            let token = match state.auth_service.generate_token(user_id, &req.username, role) {
                Ok(t) => t,
                Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({
                    "success": false, "error": e.to_string()
                }))),
            };
            tracing::warn!("Registration in degraded mode (no DB) — user '{}' will be lost on restart", req.username);
            return (StatusCode::CREATED, Json(serde_json::json!({
                "success": true,
                "message": "Registered in demo mode (no persistence — user will be lost on restart)",
                "data": {
                    "token": token,
                    "token_type": "Bearer",
                    "expires_in": state.config.auth.token_expiry_secs,
                    "user": {
                        "id": user_id,
                        "username": req.username,
                        "email": req.email,
                        "role": role,
                        "is_active": true,
                        "created_at": chrono::Utc::now(),
                    }
                }
            })));
        }
    };

    // Check for existing username or email
    if let Ok(true) = database::repositories::users::username_exists(db, &req.username).await {
        return (StatusCode::CONFLICT, Json(serde_json::json!({
            "success": false, "error": "Username already taken"
        })));
    }
    if let Ok(true) = database::repositories::users::email_exists(db, &req.email).await {
        return (StatusCode::CONFLICT, Json(serde_json::json!({
            "success": false, "error": "Email already registered"
        })));
    }

    // Hash password
    let password_hash = match crate::auth::AuthService::hash_password(&req.password) {
        Ok(h) => h,
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({
            "success": false, "error": e.to_string()
        }))),
    };

    // Create user
    match database::repositories::users::create_user(db, &req.username, &req.email, &password_hash).await {
        Ok(user) => {
            // Auto-login: generate token
            let user_uuid = Uuid::parse_str(&user.id).unwrap_or_else(|_| Uuid::new_v4());
            let role = if user.is_admin != 0 { "admin" } else { "user" };
            match state.auth_service.generate_token(user_uuid, &user.username, role) {
                Ok(token) => (StatusCode::CREATED, Json(serde_json::json!({
                    "success": true,
                    "data": {
                        "token": token,
                        "token_type": "Bearer",
                        "expires_in": state.config.auth.token_expiry_secs,
                        "user": {
                            "id": user.id,
                            "username": user.username,
                            "email": user.email,
                            "role": role,
                            "is_active": user.is_active != 0,
                            "created_at": user.created_at,
                        }
                    }
                }))),
                Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({
                    "success": false, "error": e.to_string()
                }))),
            }
        }
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({
            "success": false, "error": e.to_string()
        }))),
    }
}

/// Login with username and password.
pub async fn login(
    State(state): State<Arc<AppState>>,
    Json(req): Json<LoginRequest>,
) -> impl IntoResponse {
    // Validate input
    if req.username.is_empty() || req.password.is_empty() {
        return (StatusCode::UNAUTHORIZED, Json(serde_json::json!({
            "success": false, "error": "Username and password are required"
        })));
    }

    let db = match &state.db {
        Some(db) => db,
        None => {
            // Degraded mode: accept default credentials for testing
            if req.username == "admin" && req.password == "admin" {
                let user_id = Uuid::parse_str("00000000-0000-0000-0000-000000000001").unwrap_or_else(|_| Uuid::new_v4());
                match state.auth_service.generate_token(user_id, "admin", "admin") {
                    Ok(token) => return (StatusCode::OK, Json(serde_json::json!({
                        "success": true,
                        "data": {
                            "token": token,
                            "token_type": "Bearer",
                            "expires_in": state.config.auth.token_expiry_secs,
                            "user": {
                                "id": user_id.to_string(),
                                "username": "admin",
                                "email": "admin@localhost",
                                "role": "admin",
                                "is_active": true,
                            }
                        }
                    }))),
                    Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({
                        "success": false, "error": e.to_string()
                    }))),
                }
            }
            return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
                "success": false, "error": "Database not available — persistence is disabled"
            })));
        }
    };

    // Look up user
    let user = match database::repositories::users::find_by_username(db, &req.username).await {
        Ok(Some(u)) => u,
        _ => return (StatusCode::UNAUTHORIZED, Json(serde_json::json!({
            "success": false, "error": "Invalid username or password"
        }))),
    };

    // Check if active (MySQL returns i8: 0 or 1)
    if user.is_active == 0 {
        return (StatusCode::FORBIDDEN, Json(serde_json::json!({
            "success": false, "error": "Account is disabled"
        })));
    }

    // Verify password
    let valid = crate::auth::AuthService::verify_password(&req.password, &user.password_hash)
        .unwrap_or(false);
    if !valid {
        return (StatusCode::UNAUTHORIZED, Json(serde_json::json!({
            "success": false, "error": "Invalid username or password"
        })));
    }

    // Generate token
    let user_uuid = Uuid::parse_str(&user.id).unwrap_or_else(|_| Uuid::new_v4());
    let role = if user.is_admin != 0 { "admin" } else { "user" };
    match state.auth_service.generate_token(user_uuid, &user.username, role) {
        Ok(token) => (StatusCode::OK, Json(serde_json::json!({
            "success": true,
            "data": {
                "token": token,
                "token_type": "Bearer",
                "expires_in": state.config.auth.token_expiry_secs,
                "user": {
                    "id": user.id,
                    "username": user.username,
                    "email": user.email,
                    "role": role,
                    "is_active": user.is_active != 0,
                    "created_at": user.created_at,
                }
            }
        }))),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({
            "success": false, "error": e.to_string()
        }))),
    }
}

/// Get current user profile.
pub async fn me(
    State(state): State<Arc<AppState>>,
    user: AuthenticatedUser,
) -> impl IntoResponse {
    let db = match &state.db {
        Some(db) => db,
        None => return (StatusCode::OK, Json(serde_json::json!({
            "success": true,
            "data": {
                "id": user.user_id,
                "username": user.username,
                "role": user.role,
            }
        }))),
    };

    match database::repositories::users::find_by_id(db, user.user_id).await {
        Ok(Some(u)) => {
            let role = if u.is_admin != 0 { "admin" } else { "user" };
            (StatusCode::OK, Json(serde_json::json!({
                "success": true,
                "data": {
                    "id": u.id,
                    "username": u.username,
                    "email": u.email,
                    "role": role,
                    "is_active": u.is_active != 0,
                    "created_at": u.created_at,
                }
            })))
        }
        _ => (StatusCode::NOT_FOUND, Json(serde_json::json!({
            "success": false, "error": "User not found"
        }))),
    }
}

// ─── Chat ─────────────────────────────────────────────────────────────────────

pub async fn chat(
    State(state): State<Arc<AppState>>,
    _user: AuthenticatedUser,
    Json(req): Json<common::ChatRequest>,
) -> impl IntoResponse {
    let conversation_id = req.conversation_id.unwrap_or_else(Uuid::new_v4);

    match state.agent.process_query(conversation_id, &req.message, req.system_prompt.as_deref()).await {
        Ok(response) => (StatusCode::OK, Json(serde_json::json!({
            "success": true,
            "data": response
        }))),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({
            "success": false, "error": e.to_string()
        }))),
    }
}

pub async fn chat_stream(
    State(state): State<Arc<AppState>>,
    _user: AuthenticatedUser,
    Json(req): Json<common::ChatRequest>,
) -> impl IntoResponse {
    let conversation_id = req.conversation_id.unwrap_or_else(Uuid::new_v4);

    match state.agent.process_query_stream(conversation_id, &req.message, req.system_prompt.as_deref()).await {
        Ok(stream) => {
            let sse_stream = stream.map(|chunk_result| {
                match chunk_result {
                    Ok(chunk) => {
                        let data = serde_json::to_string(&chunk).unwrap_or_default();
                        Ok::<Event, std::convert::Infallible>(Event::default().data(data))
                    }
                    Err(e) => {
                        let error_json = serde_json::json!({"error": e.to_string()});
                        Ok(Event::default().data(error_json.to_string()).event("error"))
                    }
                }
            });
            Sse::new(sse_stream).into_response()
        }
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({
            "success": false, "error": e.to_string()
        }))).into_response(),
    }
}

// ─── Knowledge Base ───────────────────────────────────────────────────────────

pub async fn upload_document(
    State(state): State<Arc<AppState>>,
    user: AuthenticatedUser,
    mut multipart: Multipart,
) -> impl IntoResponse {
    let rag_service = match &state.rag_service {
        Some(rag) => rag.clone(),
        None => return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
            "success": false, "error": "RAG service is not enabled"
        }))),
    };

    let mut filename = String::new();
    let mut file_data = Vec::new();

    while let Ok(Some(field)) = multipart.next_field().await {
        let name = field.name().unwrap_or("").to_string();
        if name == "file" {
            filename = field.file_name().unwrap_or("unknown").to_string();
            file_data = field.bytes().await.unwrap_or_default().to_vec();
        }
    }

    if file_data.is_empty() {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({
            "success": false, "error": "No file provided"
        })));
    }

    if file_data.len() > state.config.rag.max_document_size {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({
            "success": false, "error": format!("File too large. Max: {} bytes", state.config.rag.max_document_size)
        })));
    }

    let content = match RagService::parse_document(&filename, &file_data) {
        Ok(c) => c,
        Err(e) => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({
            "success": false, "error": format!("Failed to parse: {}", e)
        }))),
    };

    let document_id = Uuid::new_v4();
    let chunk_count = match rag_service.index_document(document_id, &filename, &content).await {
        Ok(count) => count,
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({
            "success": false, "error": e.to_string()
        }))),
    };

    // Persist document metadata in database
    let mut db_doc = None;
    if let Some(ref db) = state.db {
        let mime = mime_guess::from_path(&filename)
            .first_or_octet_stream()
            .to_string();
        let _ = database::repositories::documents::insert_document(
            db, user.user_id, &filename, &mime, &content,
            chunk_count as i32, file_data.len() as i64, &[],
        )
        .await
        .map(|d| db_doc = Some(d));
    }

    (StatusCode::CREATED, Json(serde_json::json!({
        "success": true,
        "data": {
            "document_id": document_id,
            "filename": filename,
            "chunk_count": chunk_count,
            "size_bytes": file_data.len(),
        }
    })))
}

pub async fn search_knowledge(
    State(state): State<Arc<AppState>>,
    _user: AuthenticatedUser,
    Json(req): Json<common::SearchRequest>,
) -> impl IntoResponse {
    let rag_service = match &state.rag_service {
        Some(rag) => rag.clone(),
        None => return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
            "success": false, "error": "RAG service is not enabled"
        }))),
    };

    match rag_service.search(&req, state.config.rag.vector_weight).await {
        Ok(results) => {
            let citations = RagService::get_citations(&results);
            (StatusCode::OK, Json(serde_json::json!({
                "success": true,
                "data": {
                    "results": results,
                    "citations": citations,
                    "total": results.len(),
                }
            })))
        }
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({
            "success": false, "error": e.to_string()
        }))),
    }
}

pub async fn list_documents(
    State(state): State<Arc<AppState>>,
    user: AuthenticatedUser,
    Query(params): Query<DocumentListParams>,
) -> impl IntoResponse {
    let db = match &state.db {
        Some(db) => db,
        None => return (StatusCode::OK, Json(serde_json::json!({
            "success": true,
            "data": { "documents": <Vec<serde_json::Value>>::new(), "total": 0 },
            "message": "Database not available"
        }))),
    };

    let page = params.page.unwrap_or(0);
    let page_size = params.page_size.unwrap_or(20).min(100);
    let tag = params.tag.as_deref();

    match database::repositories::documents::list_user_documents(db, user.user_id, page, page_size, tag).await {
        Ok((docs, total)) => (StatusCode::OK, Json(serde_json::json!({
            "success": true,
            "data": {
                "documents": docs,
                "total": total,
                "page": page,
                "page_size": page_size,
            }
        }))),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({
            "success": false, "error": e.to_string()
        }))),
    }
}

pub async fn delete_document(
    State(state): State<Arc<AppState>>,
    _user: AuthenticatedUser,
    Path(document_id): Path<Uuid>,
) -> impl IntoResponse {
    // Delete from Qdrant
    if let Some(rag) = &state.rag_service {
        let _ = rag.delete_document(document_id).await;
    }

    // Delete from database
    if let Some(ref db) = state.db {
        let _ = database::repositories::documents::delete_document(db, document_id).await;
    }

    (StatusCode::OK, Json(serde_json::json!({
        "success": true,
        "data": { "deleted": true, "document_id": document_id }
    })))
}

// ─── Knowledge Bases ──────────────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
pub struct DocumentListParams {
    pub page: Option<u32>,
    pub page_size: Option<u32>,
    pub tag: Option<String>,
}

pub async fn list_knowledge_bases(
    State(state): State<Arc<AppState>>,
    user: AuthenticatedUser,
) -> impl IntoResponse {
    let db = match &state.db {
        Some(db) => db,
        None => return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
            "success": false, "error": "Database not available"
        }))),
    };

    match database::repositories::knowledge_bases::list_user_knowledge_bases(db, user.user_id).await {
        Ok(kbs) => (StatusCode::OK, Json(serde_json::json!({
            "success": true,
            "data": { "knowledge_bases": kbs, "total": kbs.len() }
        }))),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({
            "success": false, "error": e.to_string()
        }))),
    }
}

pub async fn create_knowledge_base(
    State(state): State<Arc<AppState>>,
    user: AuthenticatedUser,
    Json(req): Json<common::CreateKnowledgeBaseRequest>,
) -> impl IntoResponse {
    let db = match &state.db {
        Some(db) => db,
        None => return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
            "success": false, "error": "Database not available"
        }))),
    };

    if req.name.is_empty() {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({
            "success": false, "error": "Knowledge base name is required"
        })));
    }

    match database::repositories::knowledge_bases::create_knowledge_base(
        db, user.user_id, &req.name, &req.description,
    ).await {
        Ok(kb) => (StatusCode::CREATED, Json(serde_json::json!({
            "success": true,
            "data": kb
        }))),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({
            "success": false, "error": e.to_string()
        }))),
    }
}

pub async fn delete_knowledge_base(
    State(state): State<Arc<AppState>>,
    _user: AuthenticatedUser,
    Path(kb_id): Path<Uuid>,
) -> impl IntoResponse {
    let db = match &state.db {
        Some(db) => db,
        None => return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
            "success": false, "error": "Database not available"
        }))),
    };

    match database::repositories::knowledge_bases::delete_knowledge_base(db, kb_id).await {
        Ok(true) => (StatusCode::OK, Json(serde_json::json!({
            "success": true,
            "data": { "deleted": true }
        }))),
        Ok(false) => (StatusCode::NOT_FOUND, Json(serde_json::json!({
            "success": false, "error": "Knowledge base not found"
        }))),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({
            "success": false, "error": e.to_string()
        }))),
    }
}

pub async fn add_document_to_kb(
    State(state): State<Arc<AppState>>,
    _user: AuthenticatedUser,
    Path(kb_id): Path<Uuid>,
    Json(req): Json<common::AddDocumentToKbRequest>,
) -> impl IntoResponse {
    let db = match &state.db {
        Some(db) => db,
        None => return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
            "success": false, "error": "Database not available"
        }))),
    };

    match database::repositories::knowledge_bases::add_document_to_kb(db, kb_id, req.document_id).await {
        Ok(()) => (StatusCode::OK, Json(serde_json::json!({
            "success": true,
            "data": { "added": true }
        }))),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({
            "success": false, "error": e.to_string()
        }))),
    }
}

// ─── MCP Tools ────────────────────────────────────────────────────────────────

pub async fn list_tools(
    State(state): State<Arc<AppState>>,
    _user: AuthenticatedUser,
) -> impl IntoResponse {
    let tools = state.mcp_server.list_tools().await;
    Json(serde_json::json!({
        "success": true,
        "data": { "tools": tools, "total": tools.len() }
    }))
}

pub async fn execute_tool(
    State(state): State<Arc<AppState>>,
    _user: AuthenticatedUser,
    Path(tool_name): Path<String>,
    Json(body): Json<serde_json::Value>,
) -> impl IntoResponse {
    let request = JsonRpcRequest::new(
        "tools/call",
        Some(serde_json::json!({"name": tool_name, "arguments": body})),
    );

    match state.mcp_server.handle_request(request).await {
        Some(response) => match serde_json::from_str::<serde_json::Value>(&response) {
            Ok(json) => (StatusCode::OK, Json(serde_json::json!({
                "success": true, "data": json
            }))),
            Err(_) => (StatusCode::OK, Json(serde_json::json!({
                "success": true, "data": { "result": response }
            }))),
        },
        None => (StatusCode::OK, Json(serde_json::json!({
            "success": true, "data": { "result": "notification sent" }
        }))),
    }
}

pub async fn mcp_endpoint(
    State(state): State<Arc<AppState>>,
    Json(body): Json<serde_json::Value>,
) -> impl IntoResponse {
    let request_str = serde_json::to_string(&body).unwrap_or_default();
    match state.mcp_server.handle_message(&request_str).await {
        Some(response) => match serde_json::from_str::<serde_json::Value>(&response) {
            Ok(json) => (StatusCode::OK, Json(json)),
            Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({
                "error": "Invalid JSON-RPC response"
            }))),
        },
        None => (StatusCode::OK, Json(serde_json::json!({
            "jsonrpc": "2.0", "result": null, "id": null
        }))),
    }
}

// ─── Conversations ────────────────────────────────────────────────────────────

pub async fn get_conversation(
    State(state): State<Arc<AppState>>,
    _user: AuthenticatedUser,
    Path(conversation_id): Path<Uuid>,
) -> impl IntoResponse {
    let history = state.agent.get_history(conversation_id).await;
    Json(serde_json::json!({
        "success": true,
        "data": {
            "conversation_id": conversation_id,
            "messages": history,
            "count": history.len(),
        }
    }))
}

pub async fn clear_conversation(
    State(state): State<Arc<AppState>>,
    _user: AuthenticatedUser,
    Path(conversation_id): Path<Uuid>,
) -> impl IntoResponse {
    state.agent.clear_conversation(conversation_id).await;

    // Also delete from database if available
    if let Some(ref db) = state.db {
        let _ = database::repositories::messages::delete_conversation_messages(db, conversation_id).await;
    }

    Json(serde_json::json!({
        "success": true,
        "data": { "cleared": true, "conversation_id": conversation_id }
    }))
}

pub async fn list_conversations(
    State(state): State<Arc<AppState>>,
    user: AuthenticatedUser,
    Query(params): Query<DocumentListParams>,
) -> impl IntoResponse {
    let db = match &state.db {
        Some(db) => db,
        None => return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
            "success": false, "error": "Database not available"
        }))),
    };

    let page = params.page.unwrap_or(0);
    let page_size = params.page_size.unwrap_or(20).min(100);

    match database::repositories::conversations::list_user_conversations(db, user.user_id, page, page_size).await {
        Ok((convs, total)) => (StatusCode::OK, Json(serde_json::json!({
            "success": true,
            "data": {
                "conversations": convs,
                "total": total,
                "page": page,
                "page_size": page_size,
            }
        }))),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({
            "success": false, "error": e.to_string()
        }))),
    }
}

pub async fn delete_conversation(
    State(state): State<Arc<AppState>>,
    _user: AuthenticatedUser,
    Path(conversation_id): Path<Uuid>,
) -> impl IntoResponse {
    // Clear in-memory
    state.agent.clear_conversation(conversation_id).await;

    // Delete from database
    if let Some(ref db) = state.db {
        let _ = database::repositories::conversations::delete_conversation(db, conversation_id).await;
    }

    Json(serde_json::json!({
        "success": true,
        "data": { "deleted": true, "conversation_id": conversation_id }
    }))
}

// ─── Admin ────────────────────────────────────────────────────────────────────

pub async fn list_users(
    State(state): State<Arc<AppState>>,
    _admin: RequireAdmin,
    Query(params): Query<DocumentListParams>,
) -> impl IntoResponse {
    let db = match &state.db {
        Some(db) => db,
        None => return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
            "success": false, "error": "Database not available"
        }))),
    };

    let page = params.page.unwrap_or(0);
    let page_size = params.page_size.unwrap_or(20).min(100);

    match database::repositories::users::list_users(db, page, page_size).await {
        Ok((users, total)) => {
            let user_list: Vec<serde_json::Value> = users.iter().map(|u| {
                let role = if u.is_admin != 0 { "admin" } else { "user" };
                serde_json::json!({
                    "id": u.id,
                    "username": u.username,
                    "email": u.email,
                    "role": role,
                    "is_active": u.is_active != 0,
                    "created_at": u.created_at,
                })
            }).collect();

            (StatusCode::OK, Json(serde_json::json!({
                "success": true,
                "data": {
                    "users": user_list,
                    "total": total,
                    "page": page,
                    "page_size": page_size,
                }
            })))
        }
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({
            "success": false, "error": e.to_string()
        }))),
    }
}

pub async fn audit_log(
    State(state): State<Arc<AppState>>,
    _admin: RequireAdmin,
    Query(params): Query<DocumentListParams>,
) -> impl IntoResponse {
    let db = match &state.db {
        Some(db) => db,
        None => return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
            "success": false, "error": "Database not available"
        }))),
    };

    let page = params.page.unwrap_or(0);
    let page_size = params.page_size.unwrap_or(50).min(100);

    match database::repositories::audit::list_audit_log(db, None, page, page_size).await {
        Ok((entries, total)) => (StatusCode::OK, Json(serde_json::json!({
            "success": true,
            "data": {
                "entries": entries,
                "total": total,
                "page": page,
                "page_size": page_size,
            }
        }))),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({
            "success": false, "error": e.to_string()
        }))),
    }
}
