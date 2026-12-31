use crate::util::{
    content_value_to_string, modified_time, parallel_map, parse_timestamp, read_json_lines,
    relative_native_path, short_text,
};
use crate::{AdapterError, AgentAdapter, ScanResult, SessionCapture};
use relay_core::{
    AgentId, DiscoveryContext, NativeFile, NativeFileRole, SessionSummary, SourceProfile, StoreKind,
};
use relay_ir::{
    Attachment, Block, CanonicalSession, Diagnostic, Node, Role, SessionInfo, Severity, SourceRef,
    Thread, ThreadKind,
};
use serde_json::Value;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

pub struct CodexAdapter;

/// Resolve the session root. `CODEX_HOME` (or the test override) points at the
/// Codex home; rollouts live under its `sessions/` directory. Overrides that
/// already contain rollout files are accepted as roots directly.
pub fn sessions_root(ctx: &DiscoveryContext) -> PathBuf {
    match ctx.overrides.codex.clone() {
        Some(override_root) => prefer_sessions(&override_root),
        None => ctx.home_dir.join(".codex").join("sessions"),
    }
}

/// Older Codex builds move threads out of `sessions/` into a sibling
/// `archived_sessions/` directory. Same rollout format, listed separately.
pub fn archived_root(ctx: &DiscoveryContext) -> Option<PathBuf> {
    let home = match ctx.overrides.codex.as_ref() {
        Some(override_root) => {
            if override_root.join("sessions").is_dir() {
                override_root.clone()
            } else {
                override_root.parent()?.to_path_buf()
            }
        }
        None => ctx.home_dir.join(".codex"),
    };
    let archived = home.join("archived_sessions");
    archived.is_dir().then_some(archived)
}

fn prefer_sessions(dir: &Path) -> PathBuf {
    let sessions = dir.join("sessions");
    if sessions.is_dir() {
        sessions
    } else {
        dir.to_path_buf()
    }
}

fn is_rollout(path: &Path) -> bool {
    let name = path.file_name().and_then(|name| name.to_str()).unwrap_or_default();
    name.starts_with("rollout-")
        && (name.ends_with(".jsonl") || name.ends_with(".jsonl.zst"))
}

fn session_files(root: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_file() && is_rollout(entry.path()))
        .map(|entry| entry.into_path())
        .collect();
    files.sort();
    files
}

/// Session id as embedded in `rollout-<timestamp>-<uuid>.jsonl[.zst]`.
fn file_session_id(path: &Path) -> Option<&str> {
    let name = path.file_name()?.to_str()?;
    let stem = name.strip_suffix(".zst").unwrap_or(name);
    let stem = stem.strip_suffix(".jsonl").unwrap_or(stem);
    if stem.len() < 36 {
        return None;
    }
    let tail = &stem[stem.len() - 36..];
    let looks_like_uuid = tail.matches('-').count() == 4
        && tail.chars().enumerate().all(|(index, c)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                c == '-'
            } else {
                c.is_ascii_hexdigit()
            }
        });
    looks_like_uuid.then_some(tail)
}

/// Decode a rollout file into JSON lines, transparently handling `.jsonl.zst`.
/// A corrupt tail inside the compressed stream keeps the complete decoded
/// prefix, matching how live Codex files can be captured mid-write.
fn read_rollout_lines(
    path: &Path,
) -> Result<(Vec<Value>, Vec<String>, Option<String>), AdapterError> {
    let raw = fs::read(path)?;
    let compressed = path
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.ends_with(".zst"));
    let mut decode_warning = None;
    let buffer = if compressed {
        let mut decoded = Vec::new();
        let mut decoder = zstd::stream::read::Decoder::new(raw.as_slice())?;
        if let Err(error) = decoder.read_to_end(&mut decoded) {
            let Some(last_newline) = decoded.iter().rposition(|byte| *byte == b'\n') else {
                return Err(AdapterError::Invalid(format!(
                    "unable to decompress Codex session {}: {error}",
                    path.display()
                )));
            };
            decoded.truncate(last_newline + 1);
            decode_warning = Some(format!(
                "Codex session {} has a truncated or corrupt zstd tail; kept the decoded prefix ({error}).",
                path.display()
            ));
        }
        decoded
    } else {
        raw
    };
    let (lines, errors) = read_json_lines(&buffer);
    Ok((lines, errors, decode_warning))
}

#[derive(Debug, Clone)]
struct ParsedCodex {
    summary: SessionSummary,
    canonical: CanonicalSession,
}

fn string_field<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
}

/// User-role texts that are injected context blocks (environment, plugins)
/// rather than something the human typed.
fn is_injected_context(text: &str) -> bool {
    let trimmed = text.trim_start();
    trimmed.starts_with("<environment_context")
        || trimmed.starts_with("<app-context")
        || trimmed.starts_with("<user_instructions")
        || trimmed.starts_with("<turn_aborted")
        || trimmed.starts_with("<permissions")
        || trimmed.starts_with(">>> RETAINED USER INSTRUCTIONS")
        || trimmed.starts_with("Host notice:")
        || trimmed.starts_with("# AGENTS.md instructions")
        || trimmed.starts_with("The following is the Codex agent history")
        || trimmed.starts_with("# Files mentioned by the user")
}

/// A user node carrying only injected context is not a real human turn.
fn is_injected_node(node: &Node) -> bool {
    let mut saw_text = false;
    for block in &node.blocks {
        match block {
            Block::Text { text } if is_injected_context(text) => saw_text = true,
            _ => return false,
        }
    }
    saw_text
}

fn message_content_blocks(
    content: &Value,
    attachments: &mut Vec<Attachment>,
    session_id: &str,
) -> Vec<Block> {
    let mut blocks = Vec::new();
    let Some(items) = content.as_array() else {
        if let Some(text) = content.as_str() {
            if !text.is_empty() {
                blocks.push(Block::text(text));
            }
        }
        return blocks;
    };
    for item in items {
        let kind = item.get("type").and_then(Value::as_str).unwrap_or_default();
        match kind {
            "input_text" | "output_text" | "text" => {
                if let Some(text) = item
                    .get("text")
                    .and_then(Value::as_str)
                    .filter(|text| !text.is_empty())
                {
                    blocks.push(Block::text(text));
                }
            }
            "input_image" | "image_url" => {
                let reference = item
                    .get("image_url")
                    .and_then(|url| url.as_str().map(str::to_string).or_else(|| {
                        url.get("url").and_then(Value::as_str).map(str::to_string)
                    }))
                    .or_else(|| item.get("file").and_then(Value::as_str).map(str::to_string));
                let mime = item.get("mimeType").and_then(Value::as_str).map(str::to_string);
                let id = format!("codex-image-{}", attachments.len() + 1);
                attachments.push(Attachment {
                    id: id.clone(),
                    mime: mime.clone(),
                    size_bytes: None,
                    native_ref: reference,
                });
                blocks.push(Block::Attachment {
                    attachment_id: id,
                    mime,
                });
            }
            other if !other.is_empty() => blocks.push(Block::Unknown {
                native_type: other.to_string(),
                data: item.clone(),
            }),
            _ => {}
        }
    }
    let _ = session_id;
    blocks
}

fn parse_codex_file(root: &Path, path: &Path) -> Result<ParsedCodex, AdapterError> {
    let (values, line_errors, decode_warning) = read_rollout_lines(path)?;
    let header = values
        .iter()
        .find(|value| value.get("type").and_then(Value::as_str) == Some("session_meta"));
    let Some(header) = header else {
        return Err(AdapterError::Unsupported(format!(
            "no session_meta header in {} (not a Codex rollout?)",
            path.display()
        )));
    };
    let meta = header.get("payload").cloned().unwrap_or(Value::Null);
    let fallback_id = file_session_id(path)
        .map(str::to_string)
        .or_else(|| {
            path.file_stem()
                .and_then(|stem| stem.to_str())
                .map(str::to_string)
        })
        .unwrap_or_else(|| "unknown".to_string());
    // The filename UUID is the only stable per-file identity: Codex reuses
    // `session_meta.session_id` across forked, resumed, and sub-agent rollout
    // files (one real store had 148 files sharing a single session id).
    let session_id = file_session_id(path)
        .map(str::to_string)
        .or_else(|| {
            string_field(&meta, "session_id")
                .or_else(|| string_field(&meta, "id"))
                .map(str::to_string)
        })
        .unwrap_or(fallback_id);
    let cwd = string_field(&meta, "cwd").map(str::to_string);
    let created_at = parse_timestamp(meta.get("timestamp")).or_else(|| parse_timestamp(header.get("timestamp")));
    let originator = string_field(&meta, "originator").unwrap_or("Codex").to_string();
    let surfaces = vec![originator];

    let mut nodes: Vec<Node> = Vec::new();
    let mut attachments: Vec<Attachment> = Vec::new();
    let mut first_user_text: Option<String> = None;
    let mut model: Option<String> = None;
    let mut last_timestamp = created_at;
    let mut unknown_payloads: Vec<String> = Vec::new();
    let mut previous_id: Option<String> = None;

    for (line_index, value) in values.iter().enumerate() {
        let line_type = value.get("type").and_then(Value::as_str).unwrap_or_default();
        let timestamp = parse_timestamp(value.get("timestamp"));
        if let Some(timestamp) = timestamp {
            last_timestamp = Some(timestamp);
        }
        let payload = value.get("payload").cloned().unwrap_or(Value::Null);
        let (role, blocks): (Role, Vec<Block>) = match line_type {
            "response_item" => {
                let payload_type = payload
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                match payload_type {
                    "message" => {
                        let role_name = payload.get("role").and_then(Value::as_str).unwrap_or("user");
                        let role = match role_name {
                            "user" => Role::User,
                            "assistant" => Role::Assistant,
                            "developer" => Role::Developer,
                            "system" => Role::System,
                            _ => Role::User,
                        };
                        if role == Role::User && first_user_text.is_none() {
                            if let Some(text) = payload
                                .get("content")
                                .and_then(Value::as_array)
                                .and_then(|items| {
                                    items.iter().find_map(|item| {
                                        item.get("text")
                                            .and_then(Value::as_str)
                                            .filter(|text| !is_injected_context(text))
                                    })
                                })
                            {
                                if !text.trim().is_empty() {
                                    first_user_text = Some(text.to_string());
                                }
                            }
                        }
                        let content = payload
                            .get("content")
                            .cloned()
                            .unwrap_or(Value::Null);
                        let blocks =
                            message_content_blocks(&content, &mut attachments, &session_id);
                        (role, blocks)
                    }
                    "reasoning" => {
                        let summary = payload
                            .get("summary")
                            .and_then(Value::as_array)
                            .map(|items| {
                                items
                                    .iter()
                                    .filter_map(Value::as_str)
                                    .filter(|text| !text.is_empty())
                                    .collect::<Vec<_>>()
                                    .join("\n")
                            })
                            .unwrap_or_default();
                        let signature_present = payload
                            .get("encrypted_content")
                            .and_then(Value::as_str)
                            .is_some_and(|text| !text.is_empty());
                        if summary.is_empty() && !signature_present {
                            continue;
                        }
                        (
                            Role::Assistant,
                            vec![Block::Reasoning {
                                summary,
                                signature_present,
                            }],
                        )
                    }
                    "function_call" | "custom_tool_call" => {
                        let call_id = string_field(&payload, "call_id")
                            .or_else(|| string_field(&payload, "id"))
                            .unwrap_or("unknown")
                            .to_string();
                        let name = string_field(&payload, "name")
                            .unwrap_or(if line_type == "custom_tool_call" { "custom" } else { "unknown" })
                            .to_string();
                        let input = match payload.get("arguments").or_else(|| payload.get("input")) {
                            Some(Value::String(text)) => {
                                serde_json::from_str::<Value>(text).unwrap_or(Value::String(text.clone()))
                            }
                            Some(value) => value.clone(),
                            None => Value::Null,
                        };
                        (
                            Role::Assistant,
                            vec![Block::ToolCall { call_id, name, input }],
                        )
                    }
                    "function_call_output" | "custom_tool_call_output" => {
                        let call_id = string_field(&payload, "call_id").unwrap_or("unknown").to_string();
                        let content = payload
                            .get("output")
                            .or_else(|| payload.get("content"))
                            .cloned()
                            .unwrap_or(Value::Null);
                        let is_error = payload
                            .get("is_error")
                            .and_then(Value::as_bool)
                            .unwrap_or_else(|| {
                                payload
                                    .get("status")
                                    .and_then(Value::as_str)
                                    .is_some_and(|status| status == "failed")
                            });
                        (
                            Role::Tool,
                            vec![Block::ToolResult {
                                call_id,
                                content: content_value_to_string(&content),
                                is_error,
                            }],
                        )
                    }
                    other if !other.is_empty() => {
                        if !unknown_payloads.contains(&other.to_string()) {
                            unknown_payloads.push(other.to_string());
                        }
                        (
                            Role::Assistant,
                            vec![Block::Unknown {
                                native_type: other.to_string(),
                                data: payload.clone(),
                            }],
                        )
                    }
                    _ => continue,
                }
            }
            "compacted" => {
                let message = payload
                    .get("message")
                    .and_then(Value::as_str)
                    .filter(|text| !text.trim().is_empty());
                match message {
                    Some(message) => (Role::System, vec![Block::text(message)]),
                    None => continue,
                }
            }
            "turn_context" => {
                if let Some(current) =
                    string_field(&payload, "model").map(str::to_string)
                {
                    model = Some(current);
                }
                continue;
            }
            "event_msg" => {
                if payload.get("type").and_then(Value::as_str) == Some("thread_settings_applied") {
                    if let Some(current) = payload
                        .get("thread_settings")
                        .and_then(|settings| string_field(settings, "model"))
                        .map(str::to_string)
                    {
                        model = Some(current);
                    }
                }
                continue;
            }
            _ => continue,
        };
        if blocks.is_empty() {
            continue;
        }
        let node_id = payload
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("codex-{session_id}-node-{line_index}"));
        nodes.push(Node {
            id: node_id.clone(),
            parent_id: previous_id.replace(node_id),
            role,
            timestamp,
            model: None,
            blocks,
        });
    }

    if nodes.is_empty() {
        return Err(AdapterError::Invalid(format!(
            "no Codex conversation items found in {}",
            path.display()
        )));
    }

    let title = first_user_text
        .as_deref()
        .map(|text| short_text(text, 80))
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| session_id.clone());
    let updated_at = last_timestamp.or_else(|| modified_time(path));
    let attachments_count = attachments.len();
    let tools_count = nodes
        .iter()
        .flat_map(|node| node.blocks.iter())
        .filter(|block| matches!(block, Block::ToolCall { .. }))
        .count();
    let turns = nodes
        .iter()
        .filter(|node| node.role == Role::User && !is_injected_node(node))
        .count();
    let native_relative = relative_native_path(root, path);

    let mut diagnostics = Vec::new();
    if let Some(warning) = decode_warning {
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            code: "codex_truncated_zstd_tail".into(),
            message: warning,
        });
    }
    for error in line_errors.iter().take(20) {
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            code: "codex_invalid_json_line".into(),
            message: error.clone(),
        });
    }
    for payload_type in unknown_payloads {
        diagnostics.push(Diagnostic {
            severity: Severity::Info,
            code: "codex_unmapped_payload_type".into(),
            message: format!(
                "Kept Codex response items of type `{payload_type}` verbatim as unknown blocks."
            ),
        });
    }

    let summary = SessionSummary {
        id: session_id.clone(),
        agent: AgentId::Codex,
        title: title.clone(),
        cwd: cwd.clone(),
        path: path.to_path_buf(),
        updated_at,
        size_bytes: fs::metadata(path).map(|meta| meta.len()).unwrap_or(0),
        turns,
        tools: tools_count,
        model: model.clone(),
        subagents: 0,
        attachments: attachments_count,
        surfaces: surfaces.clone(),
    };

    let thread = Thread {
        id: "main".into(),
        kind: ThreadKind::Main,
        parent_thread_id: None,
        active_leaf: nodes.last().map(|node| node.id.clone()),
        nodes,
    };

    let canonical = CanonicalSession::new(
        SourceRef {
            agent: AgentId::Codex,
            surfaces,
            store_kind: "rollout_jsonl".into(),
            format_version: string_field(&meta, "history_mode").map(str::to_string),
            app_version: string_field(&meta, "cli_version").map(str::to_string),
        },
        SessionInfo {
            native_id: session_id,
            title,
            created_at,
            updated_at,
            workspaces: cwd.into_iter().collect(),
            model,
            native_path: Some(native_relative),
        },
        vec![thread],
        attachments,
        diagnostics,
    );

    Ok(ParsedCodex { summary, canonical })
}

impl AgentAdapter for CodexAdapter {
    fn agent(&self) -> AgentId {
        AgentId::Codex
    }

    fn discover(&self, ctx: &DiscoveryContext) -> Vec<SourceProfile> {
        let mut profiles = Vec::new();
        let root = sessions_root(ctx);
        if root.is_dir() {
            profiles.push(SourceProfile {
                agent: AgentId::Codex,
                root,
                store_kind: StoreKind::JsonlTree,
                label: "Codex".into(),
                readable: true,
                writable: false,
            });
        }
        if let Some(archived) = archived_root(ctx) {
            profiles.push(SourceProfile {
                agent: AgentId::Codex,
                root: archived,
                store_kind: StoreKind::JsonlTree,
                label: "Codex 归档".into(),
                readable: true,
                writable: false,
            });
        }
        profiles
    }

    fn scan(&self, profile: &SourceProfile) -> ScanResult {
        let files = session_files(&profile.root);
        let results: Vec<Result<(SessionSummary, Vec<Diagnostic>), Diagnostic>> =
            parallel_map(&files, |path| match parse_codex_file(&profile.root, path) {
                Ok(parsed) => {
                    let diagnostics = parsed
                        .canonical
                        .diagnostics
                        .iter()
                        .filter(|diagnostic| diagnostic.severity != Severity::Info)
                        .cloned()
                        .collect();
                    Ok((parsed.summary, diagnostics))
                }
                Err(error) => Err(Diagnostic {
                    severity: Severity::Warning,
                    code: "codex_scan_failed".into(),
                    message: format!("{}: {error}", path.display()),
                }),
            });
        let mut sessions = Vec::new();
        let mut diagnostics = Vec::new();
        for result in results {
            match result {
                Ok((summary, found)) => {
                    sessions.push(summary);
                    diagnostics.extend(found);
                }
                Err(diagnostic) => diagnostics.push(diagnostic),
            }
        }
        ScanResult {
            sessions,
            diagnostics,
        }
    }

    fn capture(
        &self,
        profile: &SourceProfile,
        session_id: &str,
    ) -> Result<SessionCapture, AdapterError> {
        let files = session_files(&profile.root);
        let mut matched: Option<&PathBuf> = None;
        for path in &files {
            if file_session_id(path).is_some_and(|id| id == session_id) {
                matched = Some(path);
                break;
            }
        }
        if matched.is_none() {
            for path in &files {
                let parsed = parse_codex_file(&profile.root, path)?;
                if parsed.canonical.session.native_id == session_id {
                    matched = Some(path);
                    break;
                }
            }
        }
        let path = matched
            .cloned()
            .ok_or_else(|| AdapterError::NotFound(session_id.to_string()))?;
        let parsed = parse_codex_file(&profile.root, &path)?;
        let native_files = vec![NativeFile::new(
            relative_native_path(&profile.root, &path),
            fs::read(&path)?,
            NativeFileRole::MainTranscript,
        )];
        Ok(SessionCapture {
            summary: parsed.summary,
            canonical: parsed.canonical,
            native_files,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tempfile::tempdir;

    fn rollout_lines() -> Vec<Value> {
        vec![
            json!({"timestamp":"2026-12-20T10:00:00Z","ordinal":0,"type":"session_meta","payload":{
                "session_id":"01a1c0de-0000-7000-8000-000000000001",
                "id":"01a1c0de-0000-7000-8000-000000000001",
                "timestamp":"2026-12-20T09:59:59Z",
                "cwd":"C:\\work\\codex-demo",
                "originator":"Codex Desktop",
                "cli_version":"0.167.0",
                "model_provider":"openai",
                "history_mode":"paginated"
            }}),
            json!({"timestamp":"2026-12-20T10:00:01Z","ordinal":1,"type":"response_item","payload":{
                "type":"message","id":"msg-dev","role":"developer",
                "content":[{"type":"input_text","text":"<app-context>base</app-context>"}]
            }}),
            json!({"timestamp":"2026-12-20T10:00:02Z","ordinal":2,"type":"response_item","payload":{
                "type":"message","id":"msg-env","role":"user",
                "content":[{"type":"input_text","text":"<environment_context><cwd>C:\\work</cwd></environment_context>"}]
            }}),
            json!({"timestamp":"2026-12-20T10:00:03Z","ordinal":3,"type":"turn_context","payload":{
                "turn_id":"t1","cwd":"C:\\work\\codex-demo","model":"gpt-5-codex"
            }}),
            json!({"timestamp":"2026-12-20T10:00:04Z","ordinal":4,"type":"response_item","payload":{
                "type":"message","id":"msg-user","role":"user",
                "content":[{"type":"input_text","text":"修一下构建脚本"}]
            }}),
            json!({"timestamp":"2026-12-20T10:00:05Z","ordinal":5,"type":"response_item","payload":{
                "type":"reasoning","id":"rs-1","summary":["先看脚本"],"encrypted_content":"gAAAA..."
            }}),
            json!({"timestamp":"2026-12-20T10:00:06Z","ordinal":6,"type":"response_item","payload":{
                "type":"function_call","id":"fc-1","call_id":"call-1","name":"shell",
                "arguments":"{\"command\":\"just build\"}"
            }}),
            json!({"timestamp":"2026-12-20T10:00:07Z","ordinal":7,"type":"response_item","payload":{
                "type":"function_call_output","id":"fco-1","call_id":"call-1",
                "output":{"content":[{"type":"text","text":"build ok"}]}
            }}),
            json!({"timestamp":"2026-12-20T10:00:08Z","ordinal":8,"type":"response_item","payload":{
                "type":"web_search_call","id":"ws-1","status":"completed",
                "action":{"type":"search","query":"just manual"}
            }}),
            json!({"timestamp":"2026-12-20T10:00:09Z","ordinal":9,"type":"response_item","payload":{
                "type":"message","id":"msg-answer","role":"assistant","status":"completed",
                "content":[{"type":"output_text","text":"已修复，构建通过。"},{"type":"input_image","image_url":"file:///C:/tmp/shot.png"}]
            }}),
            json!({"timestamp":"2026-12-20T10:00:10Z","ordinal":10,"type":"compacted","payload":{
                "message":"上下文已压缩：交接摘要"
            }}),
            json!({"timestamp":"2026-12-20T10:00:11Z","ordinal":11,"type":"token_usage_record","payload":{"thread_id":"x"}}),
        ]
    }

    fn write_fixture(root: &Path) -> PathBuf {
        let directory = root.join("2026-12-20");
        fs::create_dir_all(&directory).unwrap();
        let body = rollout_lines()
            .iter()
            .map(|line| serde_json::to_string(line).unwrap())
            .collect::<Vec<_>>()
            .join("\n")
            + "\n";
        let path = directory.join("rollout-2026-12-20T10-00-00-01a1c0de-0000-7000-8000-000000000001.jsonl");
        fs::write(&path, body).unwrap();
        path
    }

    fn profile(root: &Path) -> SourceProfile {
        SourceProfile {
            agent: AgentId::Codex,
            root: root.to_path_buf(),
            store_kind: StoreKind::JsonlTree,
            label: "Codex".into(),
            readable: true,
            writable: false,
        }
    }

    #[test]
    fn scan_reads_rollout_summary() {
        let dir = tempdir().unwrap();
        write_fixture(dir.path());
        let adapter = CodexAdapter;
        let result = adapter.scan(&profile(dir.path()));
        assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
        assert_eq!(result.sessions.len(), 1);
        let summary = &result.sessions[0];
        assert_eq!(summary.agent, AgentId::Codex);
        // Title skips the injected <environment_context> user message.
        assert_eq!(summary.title, "修一下构建脚本");
        assert_eq!(summary.cwd.as_deref(), Some("C:\\work\\codex-demo"));
        assert_eq!(summary.turns, 1);
        assert_eq!(summary.tools, 1);
        assert_eq!(summary.model.as_deref(), Some("gpt-5-codex"));
        assert_eq!(summary.surfaces, vec!["Codex Desktop".to_string()]);
    }

    #[test]
    fn capture_maps_items_and_keeps_attachment() {
        let dir = tempdir().unwrap();
        write_fixture(dir.path());
        let adapter = CodexAdapter;
        let capture = adapter
            .capture(&profile(dir.path()), "01a1c0de-0000-7000-8000-000000000001")
            .unwrap();
        assert_eq!(capture.native_files.len(), 1);
        assert_eq!(
            capture.native_files[0].role,
            NativeFileRole::MainTranscript
        );
        let thread = &capture.canonical.threads[0];
        // event/token/world records dropped; env-context user message kept as node.
        let roles: Vec<Role> = thread.nodes.iter().map(|node| node.role.clone()).collect();
        assert_eq!(
            roles,
            vec![
                Role::Developer,
                Role::User,
                Role::User,
                Role::Assistant,
                Role::Assistant,
                Role::Tool,
                Role::Assistant,
                Role::Assistant,
                Role::System,
            ]
        );
        // Linear parent chain.
        for window in thread.nodes.windows(2) {
            assert_eq!(window[1].parent_id.as_deref(), Some(window[0].id.as_str()));
        }
        assert_eq!(capture.canonical.tool_call_count(), 1);
        assert_eq!(capture.canonical.attachments.len(), 1);
        let tool_call = thread
            .nodes
            .iter()
            .flat_map(|node| node.blocks.iter())
            .find_map(|block| match block {
                Block::ToolCall { call_id, name, input } => {
                    Some((call_id.clone(), name.clone(), input.clone()))
                }
                _ => None,
            })
            .expect("tool call");
        assert_eq!(tool_call.0, "call-1");
        assert_eq!(tool_call.1, "shell");
        assert_eq!(tool_call.2["command"], "just build");
        assert_eq!(
            capture.canonical.source.format_version.as_deref(),
            Some("paginated")
        );
        assert_eq!(
            capture.canonical.source.app_version.as_deref(),
            Some("0.167.0")
        );
    }

    #[test]
    fn reads_zstd_rollouts_and_survives_truncated_tail() {
        let dir = tempdir().unwrap();
        let body = rollout_lines()
            .iter()
            .map(|line| serde_json::to_string(line).unwrap() + "\n")
            .collect::<String>();
        let compressed = zstd::stream::encode_all(body.as_bytes(), 0).unwrap();

        let directory = dir.path().join("2026-12-21");
        fs::create_dir_all(&directory).unwrap();
        fs::write(
            directory.join("rollout-2026-12-21T10-00-00-01a1c0de-0000-7000-8000-000000000002.jsonl.zst"),
            &compressed,
        )
        .unwrap();
        let adapter = CodexAdapter;
        let result = adapter.scan(&profile(dir.path()));
        assert_eq!(result.sessions.len(), 1);
        assert_eq!(result.sessions[0].title, "修一下构建脚本");

        // Truncate the compressed stream: the decoded prefix must survive.
        let mut torn = compressed.clone();
        torn.truncate(compressed.len() / 2);
        fs::write(
            directory.join("rollout-2026-12-21T11-00-00-01a1c0de-0000-7000-8000-000000000003.jsonl.zst"),
            &torn,
        )
        .unwrap();
        let result = adapter.scan(&profile(dir.path()));
        assert!(result.sessions.iter().any(|s| s.id.ends_with("002")));
        let torn_session = result.sessions.iter().find(|session| session.id.ends_with("003"));
        // Torn tail either yields a prefix session or a diagnostic — never a panic.
        let noted = result
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "codex_truncated_zstd_tail" || diagnostic.code == "codex_scan_failed");
        assert!(torn_session.is_some() || noted);
    }

    #[test]
    fn capture_ignores_non_rollout_files() {
        let dir = tempdir().unwrap();
        write_fixture(dir.path());
        fs::write(dir.path().join("2026-12-20").join("notes.jsonl"), "[]\n").unwrap();
        fs::write(dir.path().join("2026-12-20").join("rollout-not-a-session.jsonl"), "[]\n").unwrap();
        let adapter = CodexAdapter;
        let result = adapter.scan(&profile(dir.path()));
        assert_eq!(result.sessions.len(), 1);
        assert!(result
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "codex_scan_failed"));
    }

    #[test]
    fn reused_meta_session_ids_stay_distinct_per_file() {
        let dir = tempdir().unwrap();
        write_fixture(dir.path());
        // A forked rollout inherits the parent's session_meta.session_id; the
        // files must still scan as two sessions keyed by their filename uuids.
        let directory = dir.path().join("2026-12-21");
        fs::create_dir_all(&directory).unwrap();
        let body = rollout_lines()
            .iter()
            .map(|line| serde_json::to_string(line).unwrap())
            .collect::<Vec<_>>()
            .join("\n")
            + "\n";
        fs::write(
            directory.join("rollout-2026-12-21T10-00-00-01a1c0de-0000-7000-8000-000000000009.jsonl"),
            body,
        )
        .unwrap();
        let result = CodexAdapter.scan(&profile(dir.path()));
        let ids: Vec<&str> = result.sessions.iter().map(|session| session.id.as_str()).collect();
        assert_eq!(result.sessions.len(), 2);
        assert!(ids.contains(&"01a1c0de-0000-7000-8000-000000000001"));
        assert!(ids.contains(&"01a1c0de-0000-7000-8000-000000000009"));
    }
}
