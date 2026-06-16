//! HTTP request handlers for all API endpoints.

use crate::auth::{AuthenticatedUser, LoginRequest, LoginResponse};
use crate::state::AppState;
use axum::{
    extract::{Multipart, Path, State},
    http::StatusCode,
    response::{sse::Event, IntoResponse, Sse},
    Json,
};
use futures::StreamExt;
use mcp_protocol::protocol::JsonRpcRequest;
use rag_service::RagService;
use std::sync::Arc;
use uuid::Uuid;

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
        }
    }))
}

// ─── Auth ─────────────────────────────────────────────────────────────────────

pub async fn login(
    State(state): State<Arc<AppState>>,
    Json(req): Json<LoginRequest>,
) -> impl IntoResponse {
    if req.username.is_empty() || req.password.is_empty() {
        return (StatusCode::UNAUTHORIZED, Json(serde_json::json!({
            "success": false, "error": "Invalid credentials"
        })));
    }

    let user_id = Uuid::new_v4();

    match state.auth_service.generate_token(user_id, &req.username) {
        Ok(token) => (StatusCode::OK, Json(serde_json::json!({
            "success": true,
            "data": {
                "token": token,
                "token_type": "Bearer",
                "expires_in": state.config.auth.token_expiry_secs,
                "user_id": user_id.to_string(),
                "username": req.username,
            }
        }))),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({
            "success": false, "error": e.to_string()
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
    _user: AuthenticatedUser,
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
    match rag_service.index_document(document_id, &filename, &content).await {
        Ok(chunk_count) => (StatusCode::CREATED, Json(serde_json::json!({
            "success": true,
            "data": {
                "document_id": document_id,
                "filename": filename,
                "chunk_count": chunk_count,
                "size_bytes": file_data.len(),
            }
        }))),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({
            "success": false, "error": e.to_string()
        }))),
    }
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
    State(_state): State<Arc<AppState>>,
    _user: AuthenticatedUser,
) -> impl IntoResponse {
    Json(serde_json::json!({
        "success": true,
        "data": { "documents": [], "total": 0 },
        "message": "Database integration required"
    }))
}

pub async fn delete_document(
    State(state): State<Arc<AppState>>,
    _user: AuthenticatedUser,
    Path(document_id): Path<Uuid>,
) -> impl IntoResponse {
    let rag_service = match &state.rag_service {
        Some(rag) => rag.clone(),
        None => return (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({
            "success": false, "error": "RAG service is not enabled"
        }))),
    };

    match rag_service.delete_document(document_id).await {
        Ok(()) => (StatusCode::OK, Json(serde_json::json!({
            "success": true,
            "data": { "deleted": true, "document_id": document_id }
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
    Json(serde_json::json!({
        "success": true,
        "data": { "cleared": true, "conversation_id": conversation_id }
    }))
}
