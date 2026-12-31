pub mod claude;
pub mod codex;
pub mod dsh;
pub mod pi;
mod util;

use relay_core::{AgentId, DiscoveryContext, NativeFile, SessionSummary, SourceProfile};
use relay_ir::{CanonicalSession, Diagnostic};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum AdapterError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("invalid session data: {0}")]
    Invalid(String),
    #[error("session not found: {0}")]
    NotFound(String),
    #[error("unsupported session format: {0}")]
    Unsupported(String),
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
}

#[derive(Debug, Clone)]
pub struct ScanResult {
    pub sessions: Vec<SessionSummary>,
    pub diagnostics: Vec<Diagnostic>,
}

#[derive(Debug, Clone)]
pub struct SessionCapture {
    pub summary: SessionSummary,
    pub canonical: CanonicalSession,
    pub native_files: Vec<NativeFile>,
}

pub trait AgentAdapter: Send + Sync {
    fn agent(&self) -> AgentId;

    /// Discover existing storage roots. Adapters return profiles only for roots
    /// that can actually be read; absent agents should not produce false
    /// "connected" entries in the UI.
    fn discover(&self, ctx: &DiscoveryContext) -> Vec<SourceProfile>;

    fn scan(&self, profile: &SourceProfile) -> ScanResult;

    fn capture(
        &self,
        profile: &SourceProfile,
        session_id: &str,
    ) -> Result<SessionCapture, AdapterError>;
}

pub fn built_in_adapters() -> Vec<Box<dyn AgentAdapter>> {
    vec![
        Box::new(claude::ClaudeAdapter),
        Box::new(codex::CodexAdapter),
        Box::new(dsh::DshAdapter),
        Box::new(pi::PiAdapter),
    ]
}

pub fn adapter_for(agent: AgentId) -> Option<Box<dyn AgentAdapter>> {
    built_in_adapters()
        .into_iter()
        .find(|adapter| adapter.agent() == agent)
}
