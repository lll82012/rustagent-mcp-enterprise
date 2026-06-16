//! Agent state machine for orchestrating multi-step task execution.
//!
//! The state machine governs the agent's lifecycle:
//! ```text
//! Idle → Planning → Retrieving → Executing → Summarizing → Complete
//!   │        │          │           │            │
//!   └────────┴──────────┴───────────┴────────────┘
//!                      Error (retry → Planning)
//! ```
//!
//! Each state transition is validated — invalid transitions are rejected.
//! The state machine tracks execution metrics (steps, retries, duration).

use common::errors::AgentError;
use common::{AgentState, AppResult};
use std::fmt;
use std::time::{Duration, Instant};
use tokio::sync::RwLock;

/// Validates and executes state transitions for an agent.
///
/// Thread-safe: internal state protected by RwLock.
/// Tracks metrics including retries, elapsed time, and step counts.
pub struct AgentStateMachine {
    /// Current state
    state: RwLock<AgentState>,
    /// Previous state (for rollback)
    previous_state: RwLock<Option<AgentState>>,
    /// Number of retries in current execution
    retry_count: RwLock<u32>,
    /// Maximum allowed retries
    max_retries: u32,
    /// When the current task started
    task_start_time: RwLock<Option<Instant>>,
    /// Number of execution steps completed
    step_count: RwLock<usize>,
}

impl AgentStateMachine {
    /// Create a new state machine in the Idle state.
    pub fn new(max_retries: u32) -> Self {
        Self {
            state: RwLock::new(AgentState::Idle),
            previous_state: RwLock::new(None),
            retry_count: RwLock::new(0),
            max_retries,
            task_start_time: RwLock::new(None),
            step_count: RwLock::new(0),
        }
    }

    /// Get the current state.
    pub async fn current_state(&self) -> AgentState {
        self.state.read().await.clone()
    }

    /// Transition to a new state.
    ///
    /// # Errors
    /// Returns `AgentError::StateTransition` if the transition is invalid.
    pub async fn transition_to(&self, target: AgentState) -> AppResult<()> {
        let current = self.state.read().await.clone();
        self.validate_transition(&current, &target)?;

        let mut previous = self.previous_state.write().await;
        *previous = Some(current.clone());

        let mut state = self.state.write().await;
        *state = target.clone();

        tracing::debug!("Agent state: {} → {}", current, target);

        // Track task lifecycle
        match &target {
            AgentState::Planning => {
                let mut start = self.task_start_time.write().await;
                *start = Some(Instant::now());
            }
            AgentState::Complete | AgentState::Error => {
                let start = self.task_start_time.read().await;
                if let Some(start_time) = *start {
                    let elapsed = start_time.elapsed();
                    tracing::info!(
                        "Task finished in {:?}, state={}, retries={}, steps={}",
                        elapsed,
                        target,
                        *self.retry_count.read().await,
                        *self.step_count.read().await
                    );
                }
            }
            _ => {}
        }

        Ok(())
    }

    /// Increment the retry counter.
    ///
    /// # Errors
    /// Returns `AgentError::MaxRetriesExceeded` if the retry limit is reached.
    pub async fn increment_retry(&self) -> AppResult<()> {
        let mut retries = self.retry_count.write().await;
        *retries += 1;

        if *retries > self.max_retries {
            return Err(AgentError::MaxRetriesExceeded(self.max_retries).into());
        }

        tracing::warn!(
            "Retry {}/{} triggered",
            *retries,
            self.max_retries
        );

        Ok(())
    }

    /// Increment the step counter.
    pub async fn increment_step(&self) {
        let mut steps = self.step_count.write().await;
        *steps += 1;
    }

    /// Reset the state machine for a new task.
    pub async fn reset(&self) {
        let mut state = self.state.write().await;
        *state = AgentState::Idle;

        let mut previous = self.previous_state.write().await;
        *previous = None;

        let mut retries = self.retry_count.write().await;
        *retries = 0;

        let mut start = self.task_start_time.write().await;
        *start = None;

        let mut steps = self.step_count.write().await;
        *steps = 0;
    }

    /// Handle an error by transitioning to Error state and potentially retrying.
    ///
    /// If retries remain, transitions back to Planning.
    /// If max retries exceeded, stays in Error state.
    pub async fn handle_error(&self) -> AppResult<()> {
        let mut state = self.state.write().await;
        *state = AgentState::Error;

        // Try to increment retry — if it succeeds, we can retry
        drop(state); // Release lock before calling increment_retry

        match self.increment_retry().await {
            Ok(()) => {
                // Retry: go back to Planning
                self.transition_to(AgentState::Planning).await?;
                Ok(())
            }
            Err(e) => {
                // Max retries exceeded: stay in Error
                let mut state = self.state.write().await;
                *state = AgentState::Error;
                Err(e)
            }
        }
    }

    /// Validate that a state transition is permitted.
    fn validate_transition(&self, from: &AgentState, to: &AgentState) -> AppResult<()> {
        use AgentState::*;

        let valid = matches!(
            (from, to),
            // Normal flow
            (Idle, Planning)
                | (Planning, Retrieving)
                | (Planning, Executing)
                | (Retrieving, Executing)
                | (Retrieving, Summarizing)
                | (Executing, Summarizing)
                | (Executing, Retrieving) // Go back for more context
                | (Summarizing, Complete)
                // Error handling
                | (_, Error)
                | (Error, Planning)  // Retry
                | (Error, Idle)     // Abort
                // All states can go to Idle (reset)
                | (_, Idle)
                // Complete can start new task
                | (Complete, Idle)
                | (Complete, Planning)
        );

        if !valid {
            return Err(AgentError::StateTransition {
                from: from.to_string(),
                to: to.to_string(),
            }
            .into());
        }

        Ok(())
    }

    /// Get execution statistics.
    pub async fn stats(&self) -> AgentStats {
        let elapsed = self
            .task_start_time
            .read()
            .await
            .map(|t| t.elapsed());

        AgentStats {
            current_state: self.state.read().await.clone(),
            retry_count: *self.retry_count.read().await,
            step_count: *self.step_count.read().await,
            elapsed,
        }
    }
}

/// Execution statistics for monitoring.
#[derive(Debug, Clone)]
pub struct AgentStats {
    pub current_state: AgentState,
    pub retry_count: u32,
    pub step_count: usize,
    pub elapsed: Option<Duration>,
}

impl fmt::Display for AgentStats {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "State: {}, Steps: {}, Retries: {}, Elapsed: {:?}",
            self.current_state, self.step_count, self.retry_count, self.elapsed
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_normal_flow() {
        let sm = AgentStateMachine::new(3);

        assert!(sm.transition_to(AgentState::Planning).await.is_ok());
        assert_eq!(sm.current_state().await, AgentState::Planning);

        assert!(sm.transition_to(AgentState::Executing).await.is_ok());
        assert_eq!(sm.current_state().await, AgentState::Executing);

        assert!(sm.transition_to(AgentState::Summarizing).await.is_ok());
        assert_eq!(sm.current_state().await, AgentState::Summarizing);

        assert!(sm.transition_to(AgentState::Complete).await.is_ok());
        assert_eq!(sm.current_state().await, AgentState::Complete);
    }

    #[tokio::test]
    async fn test_invalid_transition() {
        let sm = AgentStateMachine::new(3);

        // Cannot go directly from Idle to Summarizing
        let result = sm.transition_to(AgentState::Summarizing).await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn test_error_retry_flow() {
        let sm = AgentStateMachine::new(2);

        sm.transition_to(AgentState::Planning).await.unwrap();
        sm.transition_to(AgentState::Executing).await.unwrap();

        // Simulate error
        assert!(sm.handle_error().await.is_ok());
        assert_eq!(sm.current_state().await, AgentState::Planning);
    }

    #[tokio::test]
    async fn test_max_retries_exceeded() {
        let sm = AgentStateMachine::new(1);

        sm.transition_to(AgentState::Planning).await.unwrap();

        // First error — should retry
        assert!(sm.handle_error().await.is_ok());

        // Second error — should fail
        assert!(sm.handle_error().await.is_err());
        assert_eq!(sm.current_state().await, AgentState::Error);
    }

    #[tokio::test]
    async fn test_reset() {
        let sm = AgentStateMachine::new(3);

        sm.transition_to(AgentState::Planning).await.unwrap();
        sm.transition_to(AgentState::Executing).await.unwrap();

        sm.reset().await;
        assert_eq!(sm.current_state().await, AgentState::Idle);
        assert_eq!(sm.stats().await.retry_count, 0);
    }
}
