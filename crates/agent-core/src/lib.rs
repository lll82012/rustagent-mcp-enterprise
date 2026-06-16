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
use state_machine::AgentStateMachine;
use std::sync::Arc;
use uuid::Uuid;

/// The main orchestrator that coordinates all agent components.
///
/// `AgentOrchestrator` is the top-level entry point for processing user queries.
/// It manages the full lifecycle: planning → retrieval → execution → summarization.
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
}

impl AgentOrchestrator {
    /// Create a new agent orchestrator.
    ///
    /// # Arguments
    /// * `llm` - Shared LLM client
    /// * `rag_service` - Optional RAG service for knowledge retrieval
    /// * `tool_executor` - Optional MCP tool executor
    /// * `max_retries` - Maximum retries on failure
    /// * `vector_weight` - Weight for vector vs keyword in hybrid search
    pub fn new(
        llm: Arc<llm_client::LlmClient>,
        rag_service: Option<Arc<RagService>>,
        tool_executor: Option<Arc<McpToolExecutor>>,
        max_retries: u32,
        vector_weight: f32,
    ) -> Self {
        // Get available tools from the tool executor
        let tools = Vec::new(); // Will be populated async

        let llm_clone = llm.clone();
        let state_machine = AgentStateMachine::new(max_retries);
        let planner = Planner::new(llm_clone.clone(), tools);
        let executor = Executor::new(llm_clone, rag_service, tool_executor, vector_weight);

        Self {
            llm,
            memory: MemoryManager::new(),
            state_machine,
            planner,
            executor,
        }
    }

    /// Process a user query through the full agent pipeline.
    ///
    /// # Pipeline
    /// 1. Add user message to memory
    /// 2. Transition to Planning state
    /// 3. Create execution plan
    /// 4. Execute plan steps
    /// 5. Generate and return response
    /// 6. Store response in memory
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

        // Step 1: Plan
        self.state_machine.transition_to(AgentState::Planning).await?;

        let plan = match self.planner.create_plan(query).await {
            Ok(plan) => plan,
            Err(e) => {
                tracing::error!("Planning failed: {}", e);
                self.state_machine.handle_error().await?;
                // If retry succeeded, try planning again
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
            Ok(result) => result,
            Err(e) => {
                tracing::error!("Execution failed: {}", e);
                self.state_machine.handle_error().await?;
                // Retry execution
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

        // Store assistant response in memory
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

        // Extract citations from context
        let citations = if !result.context.search_results.is_empty() {
            Some(RagService::get_citations(&result.context.search_results))
        } else {
            None
        };

        // Extract tool calls from context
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
            usage: None, // Token usage tracked at LLM client level
        })
    }

    /// Process a query with streaming response.
    ///
    /// Returns a stream of response chunks suitable for SSE delivery.
    /// Note: Streaming bypasses the full plan→execute→summarize pipeline
    /// for simplicity; it uses direct LLM chat with RAG context.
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

        let messages = self.memory.get_messages_for_llm(conversation_id).await;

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
