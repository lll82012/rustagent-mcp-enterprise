//! Conversation memory management for AI agents.
//!
//! Implements two-tier memory:
//! - **Short-term** — In-memory conversation history (last N messages)
//! - **Long-term** — PostgreSQL-backed persistent storage
//!
//! The agent uses memory to maintain context across turns and
//! to make informed decisions based on conversation history.

use common::{ChatMessage, MessageRole};
use std::collections::HashMap;
use tokio::sync::RwLock;
use uuid::Uuid;

/// Maximum number of messages to keep in short-term memory.
const MAX_SHORT_TERM_MESSAGES: usize = 50;

/// Conversation memory manager.
///
/// Thread-safe: uses internal RwLock for concurrent access.
/// Each conversation has its own short-term memory buffer.
pub struct MemoryManager {
    /// Short-term memory: conversation_id → messages
    short_term: RwLock<HashMap<Uuid, Vec<ChatMessage>>>,
    /// System prompts: conversation_id → custom system prompt
    system_prompts: RwLock<HashMap<Uuid, String>>,
}

impl MemoryManager {
    /// Create a new memory manager.
    pub fn new() -> Self {
        Self {
            short_term: RwLock::new(HashMap::new()),
            system_prompts: RwLock::new(HashMap::new()),
        }
    }

    /// Add a message to a conversation's short-term memory.
    ///
    /// Automatically trims old messages if the buffer exceeds the maximum size.
    pub async fn add_message(&self, conversation_id: Uuid, message: ChatMessage) {
        let mut memory = self.short_term.write().await;
        let messages = memory.entry(conversation_id).or_default();

        messages.push(message);

        // Trim to max size, keeping system messages
        while messages.len() > MAX_SHORT_TERM_MESSAGES {
            // Remove the oldest non-system message
            if let Some(pos) = messages.iter().position(|m| m.role != MessageRole::System) {
                messages.remove(pos);
            } else {
                // If all are system messages, remove the oldest
                messages.remove(0);
            }
        }
    }

    /// Get all messages for a conversation (formatted for LLM).
    ///
    /// Returns messages as (role, content) tuples suitable for the LLM client.
    /// Includes the system prompt as the first message if set.
    pub async fn get_messages_for_llm(&self, conversation_id: Uuid) -> Vec<(String, String)> {
        let memory = self.short_term.read().await;
        let prompts = self.system_prompts.read().await;

        let mut messages = Vec::new();

        // Add system prompt first
        if let Some(system_prompt) = prompts.get(&conversation_id) {
            messages.push(("system".to_string(), system_prompt.clone()));
        } else {
            messages.push((
                "system".to_string(),
                DEFAULT_SYSTEM_PROMPT.to_string(),
            ));
        }

        // Add conversation history
        if let Some(history) = memory.get(&conversation_id) {
            for msg in history.iter() {
                messages.push((msg.role.to_string(), msg.content.clone()));
            }
        }

        messages
    }

    /// Set a custom system prompt for a conversation.
    pub async fn set_system_prompt(&self, conversation_id: Uuid, prompt: String) {
        let mut prompts = self.system_prompts.write().await;
        prompts.insert(conversation_id, prompt);
    }

    /// Get conversation history.
    pub async fn get_history(&self, conversation_id: Uuid) -> Vec<ChatMessage> {
        let memory = self.short_term.read().await;
        memory.get(&conversation_id).cloned().unwrap_or_default()
    }

    /// Clear short-term memory for a conversation.
    pub async fn clear_conversation(&self, conversation_id: Uuid) {
        let mut memory = self.short_term.write().await;
        memory.remove(&conversation_id);
        let mut prompts = self.system_prompts.write().await;
        prompts.remove(&conversation_id);
    }

    /// Get the number of messages in a conversation.
    pub async fn message_count(&self, conversation_id: Uuid) -> usize {
        let memory = self.short_term.read().await;
        memory.get(&conversation_id).map(|m| m.len()).unwrap_or(0)
    }
}

impl Default for MemoryManager {
    fn default() -> Self {
        Self::new()
    }
}

/// Default system prompt for the AI agent.
///
/// Configures the agent's persona, capabilities, and constraints.
pub const DEFAULT_SYSTEM_PROMPT: &str = r#"You are RustAgent, an enterprise AI assistant with the following capabilities:

1. **Knowledge Retrieval (RAG)**: You can search through uploaded documents to find relevant information. Always cite your sources when using retrieved information.

2. **Tool Execution**: You have access to various tools through the MCP protocol. Use them when appropriate to fetch data, perform calculations, or interact with external systems.

3. **Multi-step Reasoning**: Break complex problems into smaller steps. Think through each step carefully before providing your final answer.

## Guidelines
- Be concise but thorough in your responses
- If you're uncertain, acknowledge it and suggest ways to get the needed information
- When using tool results, explain what you did and what you found
- Cite specific documents and sections when using RAG results
- Use proper formatting (markdown) for structured responses
- Never make up information — rely on your knowledge base and tools

You are professional, helpful, and focused on delivering accurate, actionable information."#;

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;

    fn make_message(conv_id: Uuid, role: MessageRole, content: &str) -> ChatMessage {
        ChatMessage {
            id: Uuid::new_v4(),
            conversation_id: conv_id,
            role,
            content: content.to_string(),
            tool_name: None,
            tool_call_id: None,
            created_at: Utc::now(),
        }
    }

    #[tokio::test]
    async fn test_add_and_retrieve_messages() {
        let manager = MemoryManager::new();
        let conv_id = Uuid::new_v4();

        manager
            .add_message(conv_id, make_message(conv_id, MessageRole::User, "Hello"))
            .await;
        manager
            .add_message(
                conv_id,
                make_message(conv_id, MessageRole::Assistant, "Hi there!"),
            )
            .await;

        let messages = manager.get_messages_for_llm(conv_id).await;
        // Should have system prompt + 2 messages = 3 entries
        assert_eq!(messages.len(), 3);
        assert_eq!(messages[0].0, "system");
        assert_eq!(messages[1].0, "user");
    }

    #[tokio::test]
    async fn test_custom_system_prompt() {
        let manager = MemoryManager::new();
        let conv_id = Uuid::new_v4();

        manager
            .set_system_prompt(conv_id, "Custom prompt".into())
            .await;

        let messages = manager.get_messages_for_llm(conv_id).await;
        assert_eq!(messages[0].1, "Custom prompt");
    }

    #[tokio::test]
    async fn test_clear_conversation() {
        let manager = MemoryManager::new();
        let conv_id = Uuid::new_v4();

        manager
            .add_message(conv_id, make_message(conv_id, MessageRole::User, "Test"))
            .await;
        assert_eq!(manager.message_count(conv_id).await, 1);

        manager.clear_conversation(conv_id).await;
        assert_eq!(manager.message_count(conv_id).await, 0);
    }
}
