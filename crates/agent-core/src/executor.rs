//! Task executor — runs the execution plan step by step.
//!
//! The Executor agent:
//! 1. Iterates through plan steps
//! 2. Performs RAG retrieval when needed
//! 3. Executes tool calls via MCP
//! 4. Generates responses via the LLM
//! 5. Collects and returns results

use common::{AppResult, ExecutionPlan, PlanStep, SearchRequest, SearchResult, ToolResult};
use llm_client::LlmClient;
use mcp_protocol::McpToolExecutor;
use rag_service::RagService;
use std::sync::Arc;

/// Context accumulated during plan execution.
///
/// Passed between steps so later steps can reference
/// results from earlier steps.
#[derive(Debug, Clone, Default)]
pub struct ExecutionContext {
    /// Search results from RAG retrieval
    pub search_results: Vec<SearchResult>,
    /// Results from tool calls
    pub tool_results: Vec<ToolResult>,
    /// Intermediate LLM responses
    pub intermediate_responses: Vec<String>,
}

impl ExecutionContext {
    /// Format all accumulated context for the next LLM call.
    pub fn format_for_llm(&self) -> String {
        let mut ctx = String::new();

        if !self.search_results.is_empty() {
            ctx.push_str("## Retrieved Documents\n\n");
            for (i, result) in self.search_results.iter().enumerate() {
                ctx.push_str(&format!(
                    "**[{}]** (from {}, score: {:.2})\n{}\n\n",
                    i + 1,
                    result.filename,
                    result.score,
                    result.chunk_text
                ));
            }
        }

        if !self.tool_results.is_empty() {
            ctx.push_str("## Tool Execution Results\n\n");
            for result in &self.tool_results {
                let status = if result.success { "✓" } else { "✗" };
                ctx.push_str(&format!(
                    "**{}** {}:\n{}\n\n",
                    status, result.name, result.content
                ));
            }
        }

        ctx
    }
}

/// The Executor agent — carries out plan steps.
pub struct Executor {
    /// LLM client for response generation
    pub(crate) llm: Arc<LlmClient>,
    /// RAG service for knowledge retrieval
    pub(crate) rag_service: Option<Arc<RagService>>,
    /// MCP tool executor
    pub(crate) tool_executor: Option<Arc<McpToolExecutor>>,
    /// Vector weight for hybrid search
    pub(crate) vector_weight: f32,
}

impl Executor {
    /// Create a new executor.
    pub fn new(
        llm: Arc<LlmClient>,
        rag_service: Option<Arc<RagService>>,
        tool_executor: Option<Arc<McpToolExecutor>>,
        vector_weight: f32,
    ) -> Self {
        Self {
            llm,
            rag_service,
            tool_executor,
            vector_weight,
        }
    }

    /// Execute a complete plan and return the final response.
    ///
    /// # Pipeline
    /// 1. Initialize execution context
    /// 2. For each step: execute it and accumulate context
    /// 3. Generate final summary with all context
    pub async fn execute_plan(
        &self,
        plan: &ExecutionPlan,
        conversation_history: &[(String, String)],
    ) -> AppResult<ExecutionResult> {
        let mut ctx = ExecutionContext::default();

        tracing::info!(
            "Executing plan {} with {} steps (complexity: {})",
            plan.id,
            plan.steps.len(),
            plan.complexity
        );

        for step in &plan.steps {
            tracing::debug!(
                "Step {}/{}: {}",
                step.step_number,
                plan.steps.len(),
                step.description
            );

            self.execute_step(step, &mut ctx).await?;
        }

        // Generate final summary
        let final_response = self.generate_summary(&plan.query, &ctx, conversation_history).await?;

        Ok(ExecutionResult {
            plan_id: plan.id,
            response: final_response,
            context: ctx,
        })
    }

    /// Execute a single plan step.
    async fn execute_step(
        &self,
        step: &PlanStep,
        ctx: &mut ExecutionContext,
    ) -> AppResult<()> {
        // Perform RAG retrieval if needed
        if step.requires_retrieval {
            if let Some(ref rag) = self.rag_service {
                let request = SearchRequest {
                    query: step.description.clone(),
                    top_k: 5,
                    threshold: 0.6,
                    knowledge_base_ids: vec![],
                };

                match rag.search(&request, self.vector_weight).await {
                    Ok(results) => {
                        tracing::info!(
                            "Step {}: Retrieved {} documents",
                            step.step_number,
                            results.len()
                        );
                        ctx.search_results.extend(results);
                    }
                    Err(e) => {
                        tracing::warn!("Step {}: RAG retrieval failed: {}", step.step_number, e);
                        // Non-fatal: continue without RAG results
                    }
                }
            }
        }

        // Execute tool if specified
        if let Some(ref tool_name) = step.tool_name {
            if let Some(ref executor) = self.tool_executor {
                let arguments = serde_json::json!({
                    "query": step.description,
                });

                match executor.execute(tool_name, arguments).await {
                    Ok(tool_result) => {
                        let result = ToolResult {
                            call_id: uuid::Uuid::new_v4().to_string(),
                            name: tool_name.clone(),
                            content: tool_result
                                .content
                                .iter()
                                .map(|c| c.text.clone())
                                .collect::<Vec<_>>()
                                .join("\n"),
                            success: !tool_result.is_error,
                            error: if tool_result.is_error {
                                Some("Tool execution error".into())
                            } else {
                                None
                            },
                        };
                        ctx.tool_results.push(result);
                    }
                    Err(e) => {
                        tracing::error!(
                            "Step {}: Tool '{}' failed: {}",
                            step.step_number,
                            tool_name,
                            e
                        );
                        ctx.tool_results.push(ToolResult {
                            call_id: uuid::Uuid::new_v4().to_string(),
                            name: tool_name.clone(),
                            content: format!("Error: {}", e),
                            success: false,
                            error: Some(e.to_string()),
                        });
                    }
                }
            }
        }

        Ok(())
    }

    /// Generate the final summary response using the LLM with all accumulated context.
    async fn generate_summary(
        &self,
        query: &str,
        ctx: &ExecutionContext,
        conversation_history: &[(String, String)],
    ) -> AppResult<String> {
        let context_str = ctx.format_for_llm();

        let summary_prompt = if context_str.is_empty() {
            format!(
                "Answer the user's question based on your knowledge.\n\nUser question: {}",
                query
            )
        } else {
            format!(
                r#"Answer the user's question using the information provided below.

## Context
{}

## Instructions
- Answer the question thoroughly using the provided context
- Cite specific sources when possible
- If the context doesn't contain the answer, say so honestly
- Format your answer clearly using markdown

User question: {}"#,
                context_str, query
            )
        };

        // Build messages: conversation history + summary request
        let mut messages = conversation_history.to_vec();
        messages.push(("user".to_string(), summary_prompt));

        let response = self.llm.chat(&messages, None).await?;

        Ok(response.content)
    }
}

/// Result of executing a plan.
#[derive(Debug, Clone)]
pub struct ExecutionResult {
    /// The plan that was executed
    pub plan_id: uuid::Uuid,
    /// Final response text
    pub response: String,
    /// Execution context (search results, tool outputs)
    pub context: ExecutionContext,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_context_format_empty() {
        let ctx = ExecutionContext::default();
        let formatted = ctx.format_for_llm();
        assert!(formatted.is_empty());
    }

    #[test]
    fn test_context_format_with_results() {
        let mut ctx = ExecutionContext::default();
        ctx.tool_results.push(ToolResult {
            call_id: "1".into(),
            name: "echo".into(),
            content: "hello world".into(),
            success: true,
            error: None,
        });

        let formatted = ctx.format_for_llm();
        assert!(formatted.contains("echo"));
        assert!(formatted.contains("hello world"));
        assert!(formatted.contains("✓"));
    }
}
