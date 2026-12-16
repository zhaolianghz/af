//! Unified v2.0 AI Runtime: LLM Gateway (with Keychain & monthly budget fuse),
//! deterministic ToolRegistry with evidence_id provenance, 4-mode AgentRuntime,
//! and Lightweight EventRouter for single-hop alert attribution.
pub mod gateway;
pub mod jev;
mod report;
pub mod router;
pub mod runtime;
pub mod tools;

#[cfg(test)]
mod tests;

pub use gateway::{LlmConfig, LlmGateway, mask_secret_hint};
pub use jev::{JevConfig, JevQuestion, JevResponse};
pub use router::{EventRouter, RoutedWatcherResult};
pub use runtime::{AgentRuntime, HarnessArtifact, HarnessPhaseEvent, HarnessReply, RuntimeMode};
pub use tools::{ToolCallResult, ToolDefinition, ToolRegistry};
