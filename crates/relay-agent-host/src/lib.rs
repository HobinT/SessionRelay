use chrono::{DateTime, Utc};
use rusqlite::{Connection, OpenFlags, Row};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use thiserror::Error;
use url::Url;

mod import;
mod pack;
pub use import::{
    running_agent_host_processes, AgentHostImportOptions, AgentHostImportReport,
    AgentHostImportVerification,
};
pub use pack::{
    read_agent_host_manifest, verify_agent_host_pack, AgentHostExportOptions,
    AgentHostExportReport, AgentHostPackFile, AgentHostPackManifest, AgentHostPackScope,
    AgentHostPackSource, AgentHostPackVerification, AGENT_HOST_PACK_FORMAT,
};

#[derive(Debug, Error)]
pub enum AgentHostError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("SQLite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("invalid Agent Host data: {0}")]
    Invalid(String),
    #[error("Agent Host project not found: {0}")]
    NotFound(String),
    #[error("unsupported Agent Host data: {0}")]
    Unsupported(String),
    #[error("Agent Host pack error: {0}")]
    Pack(String),
    #[error("Agent Host import error: {0}")]
    Import(String),
    #[error("ZIP error: {0}")]
    Zip(#[from] zip::result::ZipError),
}

#[derive(Debug, Clone)]
pub struct AgentHostPaths {
    pub code_root: PathBuf,
    pub code_user_dir: PathBuf,
    pub agent_session_data_dir: PathBuf,
    pub claude_home: PathBuf,
}

impl AgentHostPaths {
    pub fn from_env() -> Self {
        let home = std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));

        #[cfg(target_os = "windows")]
        let code_root = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .map(|root| root.join("Code"))
            .unwrap_or_else(|| home.join("AppData").join("Roaming").join("Code"));

        #[cfg(target_os = "macos")]
        let code_root = home
            .join("Library")
            .join("Application Support")
            .join("Code");

        #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
        let code_root = home.join(".config").join("Code");

        let claude_home = std::env::var_os("CLAUDE_CONFIG_DIR")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".claude"));

        Self::from_code_root_with_claude(code_root, claude_home)
    }

    pub fn from_code_root(code_root: PathBuf) -> Self {
        let claude_home = std::env::var_os("CLAUDE_CONFIG_DIR")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                std::env::var_os("USERPROFILE")
                    .or_else(|| std::env::var_os("HOME"))
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from("."))
                    .join(".claude")
            });
        Self::from_code_root_with_claude(code_root, claude_home)
    }

    pub fn from_code_root_with_claude(code_root: PathBuf, claude_home: PathBuf) -> Self {
        Self {
            code_user_dir: code_root.join("User"),
            agent_session_data_dir: code_root.join("agentSessionData"),
            claude_home,
            code_root,
        }
    }

    /// The CLI flag is the VS Code `User` directory, i.e. `%APPDATA%\Code\User`.
    pub fn from_code_user_dir(code_user_dir: PathBuf) -> Self {
        let code_root = code_user_dir
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| code_user_dir.clone());
        Self::from_code_root(code_root)
    }

    pub fn agent_host_db(&self) -> PathBuf {
        self.code_user_dir.join("globalStorage").join("agent-host.db")
    }

    pub fn global_state_db(&self) -> PathBuf {
        self.code_user_dir.join("globalStorage").join("state.vscdb")
    }

    pub fn workspace_storage_dir(&self) -> PathBuf {
        self.code_user_dir.join("workspaceStorage")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentHostProjectSummary {
    pub project_path: Option<PathBuf>,
    pub project_uri: Option<String>,
    pub title: String,
    pub session_count: usize,
    pub internal_session_count: usize,
    pub external_session_count: usize,
    pub visible_chat_count: usize,
    pub all_chat_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentHostChatTree {
    pub uri: String,
    pub title: Option<String>,
    pub title_source: Option<String>,
    pub kind: Option<String>,
    pub order: Option<i64>,
    pub provider_session_id: Option<String>,
    pub parent_chat: Option<String>,
    pub origin: Option<Value>,
    pub visible: bool,
    pub is_default: bool,
    pub is_read: Option<bool>,
    pub archived: bool,
    pub working_directories: Vec<String>,
    pub storage_resource: Option<String>,
    pub origin_session_uri: Option<String>,
    pub changes: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentHostSessionTree {
    pub uri: String,
    pub provider: String,
    pub title: String,
    pub title_source: Option<String>,
    pub registration_source: Option<String>,
    pub external: bool,
    pub start_time: Option<DateTime<Utc>>,
    pub modified_time: Option<DateTime<Utc>>,
    pub visible_chat_count: usize,
    pub all_chat_count: usize,
    pub chats: Vec<AgentHostChatTree>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentHostProjectTree {
    pub project: AgentHostProjectSummary,
    pub sessions: Vec<AgentHostSessionTree>,
}

#[derive(Debug, Clone)]
pub struct AgentHostStore {
    paths: AgentHostPaths,
}

#[derive(Debug)]
struct ChatStateRow {
    title: Option<String>,
    title_source: Option<String>,
    is_default: bool,
    working_directories: Vec<String>,
}

#[derive(Debug, Clone)]
struct ChatRow {
    uri: String,
    owner_session_uri: String,
    order: Option<i64>,
    provider_data: Option<Value>,
    parent_chat: Option<String>,
    origin: Option<Value>,
    working_directories: Vec<String>,
    is_read: Option<bool>,
    archived: bool,
    storage_resource: Option<String>,
    origin_session_uri: Option<String>,
}

#[derive(Debug)]
struct LoadedSession {
    project_path: Option<PathBuf>,
    project_uri: Option<String>,
    session: AgentHostSessionTree,
}

impl AgentHostStore {
    pub fn new(paths: AgentHostPaths) -> Self {
        Self { paths }
    }

    pub fn paths(&self) -> &AgentHostPaths {
        &self.paths
    }

    pub fn schema_version(&self) -> Result<i64, AgentHostError> {
        let db = self.paths.agent_host_db();
        if !db.is_file() {
            return Err(AgentHostError::Invalid(format!(
                "Agent Host database not found: {}",
                db.display()
            )));
        }
        let connection = open_read_only(&db)?;
        Ok(connection.pragma_query_value(None, "user_version", |row| row.get(0))?)
    }

    pub fn list_projects(&self) -> Result<Vec<AgentHostProjectSummary>, AgentHostError> {
        let sessions = self.load_sessions()?;
        Ok(group_projects(&sessions))
    }

    pub fn project_tree(&self, project_path: &Path) -> Result<AgentHostProjectTree, AgentHostError> {
        let key = normalize_path_key(project_path);
        let sessions = self.load_sessions()?;
        group_project(&sessions, &key, project_path)
    }

    /// Accept a project path, file URI, or exact display title. A title must be unique.
    pub fn project_tree_for(&self, selector: &str) -> Result<AgentHostProjectTree, AgentHostError> {
        let sessions = self.load_sessions()?;
        let projects = group_projects(&sessions);

        let selector_key = selector_path_key(selector);
        if let Some(project) = projects.iter().find(|project| {
            project
                .project_path
                .as_ref()
                .is_some_and(|path| normalize_path_key(path) == selector_key)
                || project
                    .project_uri
                    .as_deref()
                    .is_some_and(|uri| uri.eq_ignore_ascii_case(selector))
        }) {
            return group_project(
                &sessions,
                &selector_key,
                project
                    .project_path
                    .as_deref()
                    .unwrap_or_else(|| Path::new(selector)),
            );
        }

        let title_matches: Vec<&AgentHostProjectSummary> = projects
            .iter()
            .filter(|project| project.title.eq_ignore_ascii_case(selector))
            .collect();
        match title_matches.as_slice() {
            [project] => {
                let key = project
                    .project_path
                    .as_ref()
                    .map(|path| normalize_path_key(path))
                    .unwrap_or_default();
                group_project(
                    &sessions,
                    &key,
                    project.project_path.as_deref().unwrap_or_else(|| Path::new("")),
                )
            }
            [] => Err(AgentHostError::NotFound(selector.to_string())),
            _ => Err(AgentHostError::Invalid(format!(
                "project title is not unique, use its full path: {selector}"
            ))),
        }
    }

    fn load_sessions(&self) -> Result<Vec<LoadedSession>, AgentHostError> {
        let db = self.paths.agent_host_db();
        if !db.is_file() {
            return Err(AgentHostError::Invalid(format!(
                "Agent Host database not found: {}",
                db.display()
            )));
        }
        let connection = open_read_only(&db)?;

        let mut chat_rows: Vec<ChatRow> = Vec::new();
        {
            let mut statement = connection.prepare(
                "select chat_uri, owner_session_uri, chat_order, provider_data, parent_chat, origin, working_directories, is_read, archived, storage_resource, origin_session_uri from chats_v2",
            )?;
            let rows = statement.query_map([], |row| {
                let provider_data = parse_json_text_row(row, 3);
                let origin = parse_json_text_row(row, 5);
                let working_directories = string_array(parse_json_text_row(row, 6).as_ref());
                Ok(ChatRow {
                    uri: row.get(0)?,
                    owner_session_uri: row.get(1)?,
                    order: row.get(2)?,
                    provider_data,
                    parent_chat: row.get(4)?,
                    origin,
                    working_directories,
                    is_read: row.get::<_, Option<i64>>(7)?.map(|value| value != 0),
                    archived: row.get::<_, Option<i64>>(8)?.unwrap_or(0) != 0,
                    storage_resource: row.get(9)?,
                    origin_session_uri: row.get(10)?,
                })
            })?;
            for row in rows {
                chat_rows.push(row?);
            }
        }
        let mut chats_by_owner: HashMap<String, Vec<ChatRow>> = HashMap::new();
        for chat in chat_rows {
            chats_by_owner
                .entry(chat.owner_session_uri.clone())
                .or_default()
                .push(chat);
        }

        let mut chat_states: HashMap<(String, String), ChatStateRow> = HashMap::new();
        {
            let mut statement = connection.prepare(
                "select session_uri, chat_uri, is_default, title, title_source, working_directories from session_chat_state",
            )?;
            let rows = statement.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    ChatStateRow {
                        is_default: row.get::<_, Option<i64>>(2)?.unwrap_or(0) != 0,
                        title: row.get(3)?,
                        title_source: row.get(4)?,
                        working_directories: string_array(
                            parse_json_text_row(row, 5).as_ref(),
                        ),
                    },
                ))
            })?;
            for row in rows {
                let (session, chat, state) = row?;
                chat_states.insert((session, chat), state);
            }
        }

        let mut session_state_working_dirs: HashMap<String, Vec<String>> = HashMap::new();
        {
            let mut statement = connection.prepare(
                "select session_uri, key, value from session_state_values",
            )?;
            let rows = statement.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                ))
            })?;
            for row in rows {
                let (session, key, value) = row?;
                if key == "agentHost.sessionWorkingDirectories"
                    || key == "copilot.workingDirectories"
                {
                    if let Some(value) = value {
                        let uris = serde_json::from_str::<Value>(&value)
                            .ok()
                            .map(|value| string_array(Some(&value)))
                            .unwrap_or_default();
                        if !uris.is_empty() {
                            session_state_working_dirs.entry(session).or_default().extend(uris);
                        }
                    }
                }
            }
        }

        let mut result = Vec::new();
        let mut statement = connection.prepare(
            "select session_uri, provider, start_time, external, registration_source, modified_time, payload from sessions_v2",
        )?;
        let rows = statement.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<i64>>(2)?,
                row.get::<_, Option<i64>>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, Option<i64>>(5)?,
                row.get::<_, Option<String>>(6)?,
            ))
        })?;
        for row in rows {
            let (
                session_uri,
                provider,
                start_time_ms,
                external_value,
                registration_source,
                modified_time_ms,
                payload_text,
            ) = row?;
            let payload: Value = payload_text
                .as_deref()
                .map(serde_json::from_str)
                .transpose()?
                .unwrap_or(Value::Null);
            let data = payload.get("data").unwrap_or(&Value::Null);
            let payload_chats = data
                .get("chats")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let payload_chat_map: HashMap<String, &Value> = payload_chats
                .iter()
                .filter_map(|chat| {
                    chat.get("uri")
                        .and_then(Value::as_str)
                        .map(|uri| (uri.to_string(), chat))
                })
                .collect();
            let visible_chat_uris: HashSet<String> = payload_chat_map.keys().cloned().collect();

            let mut session_chats = chats_by_owner
                .get(&session_uri)
                .cloned()
                .unwrap_or_default();
            session_chats.sort_by(|left, right| {
                left.order
                    .unwrap_or(i64::MAX)
                    .cmp(&right.order.unwrap_or(i64::MAX))
                    .then_with(|| left.uri.cmp(&right.uri))
            });

            let mut chats = Vec::new();
            for chat in &session_chats {
                let state = chat_states.get(&(session_uri.clone(), chat.uri.clone()));
                let payload_chat = payload_chat_map.get(&chat.uri).copied();
                let sdk_session_id = chat
                    .provider_data
                    .as_ref()
                    .and_then(|value| value.get("sdkSessionId"))
                    .and_then(Value::as_str)
                    .filter(|value| !value.is_empty())
                    .map(str::to_string);
                let kind = payload_chat
                    .and_then(|chat| chat.get("kind"))
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let title = payload_chat
                    .and_then(|chat| chat.get("summary"))
                    .and_then(Value::as_str)
                    .filter(|value| !value.is_empty())
                    .map(str::to_string)
                    .or_else(|| state.and_then(|state| state.title.clone()));
                let title_source = payload_chat
                    .and_then(|chat| chat.get("titleSource"))
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .or_else(|| state.and_then(|state| state.title_source.clone()));
                let order = payload_chat
                    .and_then(|chat| chat.get("order"))
                    .and_then(Value::as_i64)
                    .or(chat.order);
                let working_directories = if chat.working_directories.is_empty() {
                    let from_payload = payload_chat
                        .map(|chat| string_array(chat.get("workingDirectories")))
                        .unwrap_or_default();
                    if from_payload.is_empty() {
                        state
                            .map(|state| state.working_directories.clone())
                            .unwrap_or_default()
                    } else {
                        from_payload
                    }
                } else {
                    chat.working_directories.clone()
                };
                let changes = payload_chat
                    .and_then(|chat| chat.get("changes"))
                    .cloned();
                let is_default = state.is_some_and(|state| state.is_default)
                    || kind.as_deref() == Some("default");
                chats.push(AgentHostChatTree {
                    uri: chat.uri.clone(),
                    title,
                    title_source,
                    kind,
                    order,
                    provider_session_id: sdk_session_id,
                    parent_chat: chat.parent_chat.clone(),
                    origin: chat.origin.clone(),
                    visible: visible_chat_uris.contains(&chat.uri),
                    is_default,
                    is_read: chat.is_read,
                    archived: chat.archived,
                    working_directories,
                    storage_resource: chat.storage_resource.clone(),
                    origin_session_uri: chat.origin_session_uri.clone(),
                    changes,
                });
            }

            // A payload chat should normally have a matching chats_v2 row. Keep any
            // payload-only entry visible rather than silently dropping it.
            for payload_chat in &payload_chats {
                let Some(uri) = payload_chat.get("uri").and_then(Value::as_str) else {
                    continue;
                };
                if chats.iter().any(|chat| chat.uri == uri) {
                    continue;
                }
                let kind = payload_chat
                    .get("kind")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                chats.push(AgentHostChatTree {
                    uri: uri.to_string(),
                    title: payload_chat
                        .get("summary")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    title_source: payload_chat
                        .get("titleSource")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    order: payload_chat.get("order").and_then(Value::as_i64),
                    kind,
                    provider_session_id: None,
                    parent_chat: None,
                    origin: payload_chat.get("origin").cloned(),
                    visible: true,
                    is_default: false,
                    is_read: payload_chat.get("isRead").and_then(Value::as_bool),
                    archived: payload_chat
                        .get("archived")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    working_directories: string_array(payload_chat.get("workingDirectories")),
                    storage_resource: None,
                    origin_session_uri: payload_chat
                        .get("originSessionUri")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    changes: payload_chat.get("changes").cloned(),
                });
            }

            let mut project_uris = string_array(data.get("workingDirectories"));
            if project_uris.is_empty() {
                project_uris = session_state_working_dirs
                    .get(&session_uri)
                    .cloned()
                    .unwrap_or_default();
            }
            let project_uri = project_uris.first().cloned().or_else(|| {
                chats
                    .iter()
                    .find(|chat| !chat.working_directories.is_empty())
                    .and_then(|chat| chat.working_directories.first().cloned())
            });
            let project_path = project_uri.as_deref().and_then(file_uri_to_path);

            let title = data
                .get("summary")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| session_uri.clone());
            let visible_chat_count = chats.iter().filter(|chat| chat.visible).count();
            let all_chat_count = chats.len();

            result.push(LoadedSession {
                project_path,
                project_uri,
                session: AgentHostSessionTree {
                    uri: session_uri,
                    provider,
                    title,
                    title_source: data
                        .get("titleSource")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    registration_source,
                    external: external_value.unwrap_or(0) != 0,
                    start_time: start_time_ms.and_then(DateTime::<Utc>::from_timestamp_millis),
                    modified_time: modified_time_ms
                        .and_then(DateTime::<Utc>::from_timestamp_millis),
                    visible_chat_count,
                    all_chat_count,
                    chats,
                },
            });
        }

        result.sort_by(|left, right| {
            right
                .session
                .modified_time
                .cmp(&left.session.modified_time)
                .then_with(|| left.session.title.cmp(&right.session.title))
        });
        Ok(result)
    }
}

fn group_projects(sessions: &[LoadedSession]) -> Vec<AgentHostProjectSummary> {
    let mut groups: BTreeMap<String, (Option<PathBuf>, Option<String>, Vec<&LoadedSession>)> =
        BTreeMap::new();
    for session in sessions {
        let key = session
            .project_path
            .as_ref()
            .map(|path| normalize_path_key(path))
            .unwrap_or_default();
        let entry = groups
            .entry(key)
            .or_insert_with(|| (session.project_path.clone(), session.project_uri.clone(), Vec::new()));
        entry.2.push(session);
    }
    let mut projects: Vec<AgentHostProjectSummary> = groups
        .into_values()
        .map(|(project_path, project_uri, members)| {
            let title = project_title(project_path.as_deref());
            let internal_session_count = members
                .iter()
                .filter(|member| !member.session.external)
                .count();
            let external_session_count = members.len().saturating_sub(internal_session_count);
            let visible_chat_count = members.iter().map(|member| member.session.visible_chat_count).sum();
            let all_chat_count = members.iter().map(|member| member.session.all_chat_count).sum();
            AgentHostProjectSummary {
                project_path,
                project_uri,
                title,
                session_count: members.len(),
                internal_session_count,
                external_session_count,
                visible_chat_count,
                all_chat_count,
            }
        })
        .collect();
    projects.sort_by(|left, right| {
        left.title
            .to_lowercase()
            .cmp(&right.title.to_lowercase())
            .then_with(|| left.session_count.cmp(&right.session_count))
    });
    projects
}

fn group_project(
    sessions: &[LoadedSession],
    project_key: &str,
    display_path: &Path,
) -> Result<AgentHostProjectTree, AgentHostError> {
    let selected: Vec<&LoadedSession> = sessions
        .iter()
        .filter(|session| {
            session
                .project_path
                .as_ref()
                .map(|path| normalize_path_key(path))
                .unwrap_or_default()
                == project_key
        })
        .collect();
    if selected.is_empty() {
        return Err(AgentHostError::NotFound(display_path.display().to_string()));
    }
    let projects = group_projects(sessions);
    let project = projects
        .iter()
        .find(|project| {
            project
                .project_path
                .as_ref()
                .map(|path| normalize_path_key(path))
                .unwrap_or_default()
                == project_key
        })
        .cloned()
        .ok_or_else(|| AgentHostError::NotFound(display_path.display().to_string()))?;
    Ok(AgentHostProjectTree {
        project,
        sessions: selected.into_iter().map(|session| session.session.clone()).collect(),
    })
}

fn project_title(path: Option<&Path>) -> String {
    path.and_then(Path::file_name)
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .map(str::to_string)
        .or_else(|| path.map(|path| path.display().to_string()))
        .unwrap_or_else(|| "未记录工作目录".to_string())
}

fn normalize_path_key(path: &Path) -> String {
    path.to_string_lossy()
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_lowercase()
}

fn selector_path_key(selector: &str) -> String {
    if let Ok(url) = Url::parse(selector) {
        if let Ok(path) = url.to_file_path() {
            return normalize_path_key(&path);
        }
    }
    normalize_path_key(Path::new(selector))
}

fn file_uri_to_path(uri: &str) -> Option<PathBuf> {
    Url::parse(uri).ok()?.to_file_path().ok()
}

fn parse_json_text_row(row: &Row<'_>, index: usize) -> Option<Value> {
    let text = row.get::<_, Option<String>>(index).ok()??;
    serde_json::from_str(&text).ok()
}

fn string_array(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn open_read_only(path: &Path) -> Result<Connection, AgentHostError> {
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI;
    Ok(Connection::open_with_flags(path, flags)?)
}
