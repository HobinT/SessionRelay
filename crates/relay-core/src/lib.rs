use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::PathBuf;
use std::str::FromStr;
use thiserror::Error;

/// Stable, user-facing names for the agents supported by SessionRelay.
///
/// Keep these values stable: they appear in archives, CLI commands, and
/// eventually in the import lineage recorded by target adapters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AgentId {
    ClaudeCode,
    Codex,
    Pi,
    #[serde(rename = "deepseek-harness", alias = "deep-seek-harness")]
    DeepSeekHarness,
    Hermes,
    #[serde(rename = "workbuddy", alias = "work-buddy")]
    WorkBuddy,
    #[serde(rename = "zcode", alias = "z-code")]
    ZCode,
    #[serde(rename = "vscode-copilot", alias = "vs-code-copilot")]
    VsCodeCopilot,
}

impl AgentId {
    pub const ALL: [AgentId; 8] = [
        AgentId::ClaudeCode,
        AgentId::Codex,
        AgentId::Pi,
        AgentId::DeepSeekHarness,
        AgentId::Hermes,
        AgentId::WorkBuddy,
        AgentId::ZCode,
        AgentId::VsCodeCopilot,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            AgentId::ClaudeCode => "claude-code",
            AgentId::Codex => "codex",
            AgentId::Pi => "pi",
            AgentId::DeepSeekHarness => "deepseek-harness",
            AgentId::Hermes => "hermes",
            AgentId::WorkBuddy => "workbuddy",
            AgentId::ZCode => "zcode",
            AgentId::VsCodeCopilot => "vscode-copilot",
        }
    }

    pub const fn display_name(self) -> &'static str {
        match self {
            AgentId::ClaudeCode => "Claude Code",
            AgentId::Codex => "Codex",
            AgentId::Pi => "Pi",
            AgentId::DeepSeekHarness => "DeepSeek Harness",
            AgentId::Hermes => "Hermes Agent",
            AgentId::WorkBuddy => "WorkBuddy",
            AgentId::ZCode => "ZCode",
            AgentId::VsCodeCopilot => "VS Code Copilot",
        }
    }
}

impl fmt::Display for AgentId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Error)]
pub enum AgentIdParseError {
    #[error("unknown agent: {0}")]
    Unknown(String),
}

impl FromStr for AgentId {
    type Err = AgentIdParseError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let normalized = value.trim().to_ascii_lowercase().replace('_', "-");
        let agent = match normalized.as_str() {
            "claude" | "claude-code" | "claudecode" => AgentId::ClaudeCode,
            "codex" | "codex-cli" | "openai-codex" => AgentId::Codex,
            "pi" | "pi-coding-agent" => AgentId::Pi,
            "dsh" | "deepseek-harness" | "deepseekharness" => AgentId::DeepSeekHarness,
            "hermes" | "hermes-agent" | "hermesagent" => AgentId::Hermes,
            "workbuddy" | "work-buddy" | "workbuddy-ai" => AgentId::WorkBuddy,
            "zcode" | "z-code" => AgentId::ZCode,
            "vscode" | "vs-code" | "vscode-copilot" | "copilot" => AgentId::VsCodeCopilot,
            _ => return Err(AgentIdParseError::Unknown(value.to_string())),
        };
        Ok(agent)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StoreKind {
    JsonlTree,
    Sqlite,
    Hybrid,
    VsCodeChat,
}

/// A storage location discovered for one agent. One agent may have multiple
/// profiles (for example, stable and Insiders VS Code).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceProfile {
    pub agent: AgentId,
    pub root: PathBuf,
    pub store_kind: StoreKind,
    pub label: String,
    pub readable: bool,
    pub writable: bool,
}

/// Native files captured alongside the canonical IR. Paths are relative to the
/// archive's `native/` root and always use forward slashes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NativeFileRole {
    MainTranscript,
    SubagentTranscript,
    SessionIndex,
    Attachment,
    Other,
}

#[derive(Debug, Clone)]
pub struct NativeFile {
    pub path: String,
    pub bytes: Vec<u8>,
    pub role: NativeFileRole,
    pub media_type: Option<String>,
}

impl NativeFile {
    pub fn new(path: impl Into<String>, bytes: Vec<u8>, role: NativeFileRole) -> Self {
        Self {
            path: path.into().replace('\\', "/"),
            bytes,
            role,
            media_type: None,
        }
    }
}

/// Summary shown in lists and used to pick a session without loading its content.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionSummary {
    pub id: String,
    pub agent: AgentId,
    pub title: String,
    pub cwd: Option<String>,
    pub path: PathBuf,
    pub updated_at: Option<DateTime<Utc>>,
    pub size_bytes: u64,
    pub turns: usize,
    pub tools: usize,
    pub model: Option<String>,
    pub subagents: usize,
    pub attachments: usize,
    pub surfaces: Vec<String>,
}

impl SessionSummary {
    /// Stable key for profile-independent lookups.
    pub fn key(&self) -> String {
        format!("{}:{}", self.agent.as_str(), self.id)
    }
}

/// Source project identity carried by a project pack. `path` is the native
/// project/workspace directory when the source records one.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectDescriptor {
    pub agent: AgentId,
    pub title: String,
    #[serde(default)]
    pub path: Option<String>,
}

impl ProjectDescriptor {
    pub fn key(&self) -> String {
        format!(
            "{}:{}",
            self.agent.as_str(),
            self.path.as_deref().unwrap_or_default()
        )
    }
}

/// Project-level summary shown in the CLI/desktop project picker.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectSummary {
    pub agent: AgentId,
    pub title: String,
    #[serde(default)]
    pub path: Option<String>,
    pub session_count: usize,
    #[serde(default)]
    pub updated_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub size_bytes: u64,
}

impl ProjectSummary {
    pub fn descriptor(&self) -> ProjectDescriptor {
        ProjectDescriptor {
            agent: self.agent,
            title: self.title.clone(),
            path: self.path.clone(),
        }
    }

    pub fn key(&self) -> String {
        self.descriptor().key()
    }
}

/// Explicit overrides for storage roots. Tests use these so they never touch a
/// real user's agent data. When absent, an adapter falls back to the standard
/// per-user location and known environment variables.
#[derive(Debug, Clone, Default)]
pub struct RootOverrides {
    pub claude: Option<PathBuf>,
    pub codex: Option<PathBuf>,
    pub pi: Option<PathBuf>,
    pub deepseek_harness: Option<PathBuf>,
    pub hermes: Option<PathBuf>,
    pub workbuddy: Option<PathBuf>,
    pub zcode: Option<PathBuf>,
    pub vscode_user_dir: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct DiscoveryContext {
    pub home_dir: PathBuf,
    pub overrides: RootOverrides,
}

impl DiscoveryContext {
    /// Resolve the current user's home and the environment variables used by
    /// the supported agents. Environment reads happen here, once, so adapters
    /// and the engine receive a plain, testable context.
    pub fn from_env() -> Self {
        let home_dir = home_dir();
        let overrides = RootOverrides {
            claude: env_path("CLAUDE_CONFIG_DIR"),
            codex: env_path("CODEX_HOME"),
            pi: env_path("PI_CODING_AGENT_SESSION_DIR"),
            deepseek_harness: env_path("DSH_HOME"),
            hermes: env_path("HERMES_HOME"),
            workbuddy: None,
            zcode: env_path("ZCODE_HOME"),
            vscode_user_dir: env_path("SESSIONRELAY_VSCODE_USER_DIR"),
        };
        Self { home_dir, overrides }
    }

    pub fn for_home(home_dir: PathBuf) -> Self {
        Self {
            home_dir,
            overrides: RootOverrides::default(),
        }
    }
}

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).and_then(|value| {
        if value.is_empty() {
            None
        } else {
            Some(PathBuf::from(value))
        }
    })
}

pub fn home_dir() -> PathBuf {
    if let Some(profile) = env_path("USERPROFILE") {
        return profile;
    }
    if let (Some(drive), Some(path)) = (env_path("HOMEDRIVE"), env_path("HOMEPATH")) {
        return drive.join(path.strip_prefix(std::path::MAIN_SEPARATOR_STR).unwrap_or(&path));
    }
    if let Some(home) = env_path("HOME") {
        return home;
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

/// A typed, serializable error envelope for future engine/UI boundaries.
#[derive(Debug, Clone, Serialize, Deserialize, Error)]
#[error("{code}: {message}")]
pub struct RelayError {
    pub code: String,
    pub message: String,
}

impl RelayError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent_id_round_trips_stable_names() {
        for agent in AgentId::ALL {
            assert_eq!(agent.as_str().parse::<AgentId>().unwrap(), agent);
            let json = serde_json::to_string(&agent).unwrap();
            assert_eq!(json, format!("\"{}\"", agent.as_str()));
            let parsed: AgentId = serde_json::from_str(&json).unwrap();
            assert_eq!(parsed, agent);
        }
    }

    #[test]
    fn agent_id_accepts_historical_serde_hyphen_aliases() {
        assert_eq!(
            serde_json::from_str::<AgentId>("\"deep-seek-harness\"").unwrap(),
            AgentId::DeepSeekHarness
        );
        assert_eq!(
            serde_json::from_str::<AgentId>("\"work-buddy\"").unwrap(),
            AgentId::WorkBuddy
        );
        assert_eq!(
            serde_json::from_str::<AgentId>("\"z-code\"").unwrap(),
            AgentId::ZCode
        );
        assert_eq!(
            serde_json::from_str::<AgentId>("\"vs-code-copilot\"").unwrap(),
            AgentId::VsCodeCopilot
        );
    }

    #[test]
    fn agent_id_accepts_common_aliases() {
        assert_eq!("claude".parse::<AgentId>().unwrap(), AgentId::ClaudeCode);
        assert_eq!("dsh".parse::<AgentId>().unwrap(), AgentId::DeepSeekHarness);
        assert_eq!("hermes-agent".parse::<AgentId>().unwrap(), AgentId::Hermes);
        assert_eq!("vscode".parse::<AgentId>().unwrap(), AgentId::VsCodeCopilot);
        assert!("unknown-agent".parse::<AgentId>().is_err());
    }

    #[test]
    fn summary_key_is_agent_qualified() {
        let summary = SessionSummary {
            id: "abc".into(),
            agent: AgentId::ClaudeCode,
            title: "demo".into(),
            cwd: None,
            path: PathBuf::from("demo.jsonl"),
            updated_at: None,
            size_bytes: 0,
            turns: 0,
            tools: 0,
            model: None,
            subagents: 0,
            attachments: 0,
            surfaces: vec!["Claude Code".into()],
        };
        assert_eq!(summary.key(), "claude-code:abc");
    }
}
