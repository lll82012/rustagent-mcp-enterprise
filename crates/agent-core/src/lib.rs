//! Agent Core — Multi-agent orchestration engine.
//!
//! # Architecture
//! The agent system uses a multi-agent collaborative architecture:
//!
//! - **Planner** — Decomposes user queries into executable steps
//! - **Executor** — Carries out each step (RAG retrieval, tool calls, LLM generation)
//! - **State Machine** — Governs the agent lifecycle and retry logic
//! - **Memory Manager** — Maintains conversation context (short-term + long-term)
//!
//! # Execution Flow
//! ```text
//! User Query → Planner → ExecutionPlan
//!                          │
//!                          ▼
//!              Executor (per step):
//!                ├─ RAG retrieval (if needed)
//!                ├─ Tool execution (if specified)
//!                └─ LLM generation
//!                          │
//!                          ▼
//!                    Final Response
//! ```

pub mod executor;
pub mod memory;
pub mod planner;
pub mod state_machine;

use common::{AgentState, AppResult, ChatMessage, ChatResponse, MessageRole};
use executor::Executor;
use memory::MemoryManager;
use mcp_protocol::McpToolExecutor;
use planner::Planner;
use rag_service::RagService;
use sqlx::MySqlPool;
use state_machine::AgentStateMachine;
use std::sync::Arc;
use uuid::Uuid;

/// The main orchestrator that coordinates all agent components.
pub struct AgentOrchestrator {
    /// LLM client shared across all agents
    llm: Arc<llm_client::LlmClient>,
    /// Conversation memory manager
    memory: MemoryManager,
    /// State machine for lifecycle management
    state_machine: AgentStateMachine,
    /// Task planner
    planner: Planner,
    /// Step executor
    executor: Executor,
    /// Optional MCP tool executor for dynamic tool discovery
    tool_executor: Option<Arc<McpToolExecutor>>,
}

impl AgentOrchestrator {
    /// Create a new agent orchestrator.
    pub fn new(
        llm: Arc<llm_client::LlmClient>,
        rag_service: Option<Arc<RagService>>,
        tool_executor: Option<Arc<McpToolExecutor>>,
        max_retries: u32,
        vector_weight: f32,
    ) -> Self {
        Self::with_db(llm, rag_service, tool_executor, max_retries, vector_weight, None)
    }

    /// Create a new agent orchestrator with database persistence.
    pub fn with_db(
        llm: Arc<llm_client::LlmClient>,
        rag_service: Option<Arc<RagService>>,
        tool_executor: Option<Arc<McpToolExecutor>>,
        max_retries: u32,
        vector_weight: f32,
        db: Option<MySqlPool>,
    ) -> Self {
        let llm_clone = llm.clone();
        let state_machine = AgentStateMachine::new(max_retries);

        // Start with empty tools — they'll be refreshed before planning
        let planner = Planner::new(llm_clone.clone(), Vec::new());
        let executor = Executor::new(llm_clone, rag_service, tool_executor.clone(), vector_weight);

        let memory = match db {
            Some(pool) => MemoryManager::with_db(pool),
            None => MemoryManager::new(),
        };

        Self {
            llm,
            memory,
            state_machine,
            planner,
            executor,
            tool_executor,
        }
    }

    /// Refresh the planner's tool list from the MCP tool executor.
    async fn refresh_tools(&self) -> AppResult<()> {
        if let Some(ref te) = self.tool_executor {
            let tools = te.list_all_tools().await;
            self.planner.set_tools(tools).await;
            tracing::debug!("Refreshed agent tools from MCP executor");
        }
        Ok(())
    }

    /// Process a user query through the full agent pipeline.
    pub async fn process_query(
        &self,
        conversation_id: Uuid,
        query: &str,
        custom_system_prompt: Option<&str>,
    ) -> AppResult<ChatResponse> {
        // Step 0: Setup
        if let Some(prompt) = custom_system_prompt {
            self.memory
                .set_system_prompt(conversation_id, prompt.to_string())
                .await;
        }

        let user_msg = ChatMessage {
            id: Uuid::new_v4(),
            conversation_id,
            role: MessageRole::User,
            content: query.to_string(),
            tool_name: None,
            tool_call_id: None,
            created_at: chrono::Utc::now(),
        };
        self.memory.add_message(conversation_id, user_msg).await;

        // Step 1: Plan — refresh tools first
        self.state_machine.transition_to(AgentState::Planning).await?;
        let _ = self.refresh_tools().await;

        let plan = match self.planner.create_plan(query).await {
            Ok(plan) => plan,
            Err(e) => {
                tracing::error!("Planning failed: {}", e);
                self.state_machine.handle_error().await?;
                self.planner.create_plan(query).await.map_err(|e2| {
                    tracing::error!("Planning retry also failed: {}", e2);
                    e2
                })?
            }
        };

        // Step 2: Execute
        self.state_machine
            .transition_to(AgentState::Executing)
            .await?;

        let conversation_history = self.memory.get_messages_for_llm(conversation_id).await;

        let result = match self.executor.execute_plan(&plan, &conversation_history).await {
            Ok(result) => {
                self.state_machine.increment_step().await;
                result
            }
            Err(e) => {
                tracing::error!("Execution failed: {}", e);
                self.state_machine.handle_error().await?;
                self.executor
                    .execute_plan(&plan, &conversation_history)
                    .await
                    .map_err(|e2| {
                        tracing::error!("Execution retry also failed: {}", e2);
                        e2
                    })?
            }
        };

        // Step 3: Summarize
        self.state_machine
            .transition_to(AgentState::Summarizing)
            .await?;

        let assistant_msg = ChatMessage {
            id: Uuid::new_v4(),
            conversation_id,
            role: MessageRole::Assistant,
            content: result.response.clone(),
            tool_name: None,
            tool_call_id: None,
            created_at: chrono::Utc::now(),
        };
        self.memory.add_message(conversation_id, assistant_msg).await;

        let citations = if !result.context.search_results.is_empty() {
            Some(RagService::get_citations(&result.context.search_results))
        } else {
            None
        };

        let tool_calls = if !result.context.tool_results.is_empty() {
            Some(
                result
                    .context
                    .tool_results
                    .iter()
                    .map(|tr| common::ToolCall {
                        id: tr.call_id.clone(),
                        name: tr.name.clone(),
                        arguments: serde_json::Value::Null,
                    })
                    .collect(),
            )
        } else {
            None
        };

        self.state_machine
            .transition_to(AgentState::Complete)
            .await?;

        Ok(ChatResponse {
            conversation_id,
            content: result.response,
            citations,
            tool_calls,
            usage: None,
        })
    }

    /// Process a query with streaming response.
    ///
    /// Streaming includes RAG context injection for better responses
    /// while keeping the low-latency streaming experience.
    pub async fn process_query_stream(
        &self,
        conversation_id: Uuid,
        query: &str,
        custom_system_prompt: Option<&str>,
    ) -> AppResult<
        std::pin::Pin<
            Box<
                dyn tokio_stream::Stream<Item = AppResult<llm_client::StreamChunk>>
                    + Send,
            >,
        >,
    > {
        if let Some(prompt) = custom_system_prompt {
            self.memory
                .set_system_prompt(conversation_id, prompt.to_string())
                .await;
        }

        let user_msg = ChatMessage {
            id: Uuid::new_v4(),
            conversation_id,
            role: MessageRole::User,
            content: query.to_string(),
            tool_name: None,
            tool_call_id: None,
            created_at: chrono::Utc::now(),
        };
        self.memory.add_message(conversation_id, user_msg).await;

        // Attempt RAG retrieval for context injection
        let rag_context = if let Some(ref executor_rag) = self.executor.rag_service {
            let search_req = common::SearchRequest {
                query: query.to_string(),
                top_k: 3,
                threshold: 0.5,
                knowledge_base_ids: vec![],
            };
            match executor_rag.search(&search_req, 0.7).await {
                Ok(results) if !results.is_empty() => {
                    Some(rag_service::RagService::format_context(&results))
                }
                _ => None,
            }
        } else {
            None
        };

        // Get conversation messages and optionally inject RAG context
        let mut messages = self.memory.get_messages_for_llm(conversation_id).await;

        if let Some(context) = rag_context {
            // Inject RAG context into the system prompt
            if let Some((role, content)) = messages.first_mut() {
                if role == "system" {
                    *content = format!("{}\n\n## Relevant Knowledge Base Results\n{}", content, context);
                }
            }
        }

        // Refresh tools for streaming
        let _ = self.refresh_tools().await;

        self.llm.chat_stream(&messages, None).await
    }

    /// Clear a conversation from memory.
    pub async fn clear_conversation(&self, conversation_id: Uuid) {
        self.memory.clear_conversation(conversation_id).await;
    }

    /// Get conversation history.
    pub async fn get_history(&self, conversation_id: Uuid) -> Vec<ChatMessage> {
        self.memory.get_history(conversation_id).await
    }

    /// Get agent state statistics.
    pub async fn stats(&self) -> state_machine::AgentStats {
        self.state_machine.stats().await
    }
}
