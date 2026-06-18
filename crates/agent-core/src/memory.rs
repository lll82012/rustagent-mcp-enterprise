//! Conversation memory management for AI agents.
//!
//! Implements two-tier memory:
//! - **Short-term** — In-memory conversation history (last N messages, HashMap)
//! - **Long-term** — PostgreSQL-backed persistent storage (optional, via MySqlPool)
//!
//! When a database pool is provided, messages are persisted to PostgreSQL
//! on every `add_message()` call, and `get_history()` falls back to the
//! database for complete history beyond the in-memory window.

use common::{ChatMessage, MessageRole};
use sqlx::MySqlPool;
use std::collections::HashMap;
use tokio::sync::RwLock;
use uuid::Uuid;

/// Maximum number of messages to keep in short-term memory.
const MAX_SHORT_TERM_MESSAGES: usize = 50;

/// Conversation memory manager.
///
/// Thread-safe: uses internal RwLock for concurrent access.
/// Each conversation has its own short-term memory buffer.
/// Optionally persists to PostgreSQL when a pool is provided.
pub struct MemoryManager {
    /// Short-term memory: conversation_id → messages
    short_term: RwLock<HashMap<Uuid, Vec<ChatMessage>>>,
    /// System prompts: conversation_id → custom system prompt
    system_prompts: RwLock<HashMap<Uuid, String>>,
    /// Optional database pool for persistence
    db: Option<MySqlPool>,
}

impl MemoryManager {
    /// Create a new memory manager without persistence.
    pub fn new() -> Self {
        Self {
            short_term: RwLock::new(HashMap::new()),
            system_prompts: RwLock::new(HashMap::new()),
            db: None,
        }
    }

    /// Create a new memory manager with PostgreSQL persistence.
    pub fn with_db(db: MySqlPool) -> Self {
        Self {
            short_term: RwLock::new(HashMap::new()),
            system_prompts: RwLock::new(HashMap::new()),
            db: Some(db),
        }
    }

    /// Add a message to a conversation's memory.
    ///
    /// Stores in both the in-memory buffer and (if configured) PostgreSQL.
    /// Automatically trims old messages if the buffer exceeds the maximum size.
    pub async fn add_message(&self, conversation_id: Uuid, message: ChatMessage) {
        // Persist to database if available
        if let Some(ref db) = self.db {
            let _ = sqlx::query(
                "INSERT IGNORE INTO messages (id, conversation_id, role, content, tool_name, tool_call_id)
                 VALUES (?, ?, ?, ?, ?, ?)"
            )
            .bind(message.id.to_string())
            .bind(conversation_id.to_string())
            .bind(message.role.to_string())
            .bind(&message.content)
            .bind(&message.tool_name)
            .bind(&message.tool_call_id)
            .execute(db)
            .await;
        }

        // Store in short-term memory
        let mut memory = self.short_term.write().await;
        let messages = memory.entry(conversation_id).or_default();
        messages.push(message);

        // Trim to max size, keeping system messages
        while messages.len() > MAX_SHORT_TERM_MESSAGES {
            if let Some(pos) = messages.iter().position(|m| m.role != MessageRole::System) {
                messages.remove(pos);
            } else {
                messages.remove(0);
            }
        }
    }

    /// Get all messages for a conversation (formatted for LLM).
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
    ///
    /// Returns from in-memory cache. If the cache is empty and a database
    /// is configured, loads from PostgreSQL.
    pub async fn get_history(&self, conversation_id: Uuid) -> Vec<ChatMessage> {
        let memory = self.short_term.read().await;
        if let Some(msgs) = memory.get(&conversation_id) {
            if !msgs.is_empty() {
                return msgs.clone();
            }
        }
        drop(memory);

        // Fall back to database
        if let Some(ref db) = self.db {
            if let Ok(rows) = sqlx::query_as::<_, MessageRow>(
                "SELECT id, conversation_id, role, content, tool_name, tool_call_id, token_count, created_at
                 FROM messages WHERE conversation_id = ? ORDER BY created_at ASC LIMIT 100"
            )
            .bind(conversation_id.to_string())
            .fetch_all(db)
            .await
            {
                let msgs: Vec<ChatMessage> = rows.into_iter().map(|r| r.into()).collect();
                if !msgs.is_empty() {
                    // Populate cache
                    let mut memory = self.short_term.write().await;
                    memory.insert(conversation_id, msgs.clone());
                }
                return msgs;
            }
        }

        Vec::new()
    }

    /// Clear memory for a conversation.
    pub async fn clear_conversation(&self, conversation_id: Uuid) {
        let mut memory = self.short_term.write().await;
        memory.remove(&conversation_id);
        let mut prompts = self.system_prompts.write().await;
        prompts.remove(&conversation_id);

        // Also delete from database
        if let Some(ref db) = self.db {
            let _ = sqlx::query("DELETE FROM messages WHERE conversation_id = ?")
                .bind(conversation_id.to_string())
                .execute(db)
                .await;
        }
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

/// Row type for loading messages from PostgreSQL.
#[derive(Debug, sqlx::FromRow)]
struct MessageRow {
    id: String,
    conversation_id: String,
    role: String,
    content: String,
    tool_name: Option<String>,
    tool_call_id: Option<String>,
    token_count: Option<i32>,
    created_at: chrono::DateTime<chrono::Utc>,
}

impl From<MessageRow> for ChatMessage {
    fn from(r: MessageRow) -> Self {
        ChatMessage {
            id: Uuid::parse_str(&r.id).unwrap_or_else(|_| Uuid::new_v4()),
            conversation_id: Uuid::parse_str(&r.conversation_id).unwrap_or_else(|_| Uuid::new_v4()),
            role: match r.role.as_str() {
                "system" => MessageRole::System,
                "user" => MessageRole::User,
                "assistant" => MessageRole::Assistant,
                "tool" => MessageRole::Tool,
                _ => MessageRole::User,
            },
            content: r.content,
            tool_name: r.tool_name,
            tool_call_id: r.tool_call_id,
            created_at: r.created_at,
        }
    }
}

/// Default system prompt for the AI agent.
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

        manager.add_message(conv_id, make_message(conv_id, MessageRole::User, "Hello")).await;
        manager.add_message(conv_id, make_message(conv_id, MessageRole::Assistant, "Hi there!")).await;

        let messages = manager.get_messages_for_llm(conv_id).await;
        assert_eq!(messages.len(), 3);
        assert_eq!(messages[0].0, "system");
        assert_eq!(messages[1].0, "user");
    }

    #[tokio::test]
    async fn test_custom_system_prompt() {
        let manager = MemoryManager::new();
        let conv_id = Uuid::new_v4();

        manager.set_system_prompt(conv_id, "Custom prompt".into()).await;

        let messages = manager.get_messages_for_llm(conv_id).await;
        assert_eq!(messages[0].1, "Custom prompt");
    }

    #[tokio::test]
    async fn test_clear_conversation() {
        let manager = MemoryManager::new();
        let conv_id = Uuid::new_v4();

        manager.add_message(conv_id, make_message(conv_id, MessageRole::User, "Test")).await;
        assert_eq!(manager.message_count(conv_id).await, 1);

        manager.clear_conversation(conv_id).await;
        assert_eq!(manager.message_count(conv_id).await, 0);
    }
}
