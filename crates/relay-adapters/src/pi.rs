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
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

pub struct PiAdapter;

pub fn resolve_root(ctx: &DiscoveryContext) -> PathBuf {
    ctx.overrides
        .pi
        .clone()
        .or_else(|| {
            std::env::var_os("PI_CODING_AGENT_SESSION_DIR")
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        })
        .unwrap_or_else(|| ctx.home_dir.join(".pi").join("agent").join("sessions"))
}

/// Find another session file under `root` whose name carries `session_id`,
/// excluding `expected` (the planned restore target). Restore itself is not
/// blocked, but a second file with the same id makes Pi list it twice.
pub fn duplicate_session_file(
    root: &Path,
    session_id: &str,
    expected: &Path,
) -> Option<PathBuf> {
    if !root.is_dir() {
        return None;
    }
    let suffix = format!("_{session_id}");
    WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_file())
        .map(|entry| entry.into_path())
        .filter(|path| {
            path.extension().and_then(|ext| ext.to_str()) == Some("jsonl")
                && path != expected
                && path
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .is_some_and(|stem| stem == session_id || stem.ends_with(&suffix))
        })
        .next()
}

fn session_files(root: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_file())
        .map(|entry| entry.into_path())
        .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("jsonl"))
        .collect();
    files.sort();
    files
}

#[derive(Debug, Clone)]
struct ParsedPi {
    summary: SessionSummary,
    canonical: CanonicalSession,
}

fn parse_pi_file(root: &Path, path: &Path) -> Result<ParsedPi, AdapterError> {
    let bytes = fs::read(path)?;
    let (values, line_errors) = read_json_lines(&bytes);
    let Some(header) = values.first() else {
        return Err(AdapterError::Invalid(format!(
            "empty Pi session file {}",
            path.display()
        )));
    };
    if header.get("type").and_then(Value::as_str) != Some("session") {
        return Err(AdapterError::Invalid(format!(
            "Pi session header is missing in {}",
            path.display()
        )));
    }

    let fallback_id = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("unknown")
        .to_string();
    let session_id = header
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .unwrap_or(fallback_id);
    let version = header.get("version").and_then(|value| match value {
        Value::Number(number) => Some(number.to_string()),
        Value::String(text) => Some(text.clone()),
        _ => None,
    });
    let cwd = header
        .get("cwd")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let header_timestamp = parse_timestamp(header.get("timestamp"));
    let created_at = header_timestamp;

    let mut nodes: Vec<Node> = Vec::new();
    let mut attachments: Vec<Attachment> = Vec::new();
    let mut first_user_text: Option<String> = None;
    let mut model: Option<String> = None;
    let mut last_timestamp = header_timestamp;
    let mut last_entry_id: Option<String> = None;
    let mut call_counter = 0usize;
    let mut unknown_roles = 0usize;

    for (line_index, entry) in values.iter().enumerate().skip(1) {
        if let Some(entry_id) = entry.get("id").and_then(Value::as_str) {
            if !entry_id.is_empty() {
                last_entry_id = Some(entry_id.to_string());
            }
        }
        if entry.get("type").and_then(Value::as_str) != Some("message") {
            continue;
        }
        let message = entry.get("message").cloned().unwrap_or(Value::Null);
        let role_name = message
            .get("role")
            .or_else(|| entry.get("role"))
            .and_then(Value::as_str)
            .unwrap_or("unknown");
        let role = match role_name {
            "user" => Role::User,
            "assistant" => Role::Assistant,
            "toolResult" | "tool_result" | "tool" => Role::Tool,
            "system" => Role::System,
            "developer" => Role::Developer,
            _ => {
                unknown_roles += 1;
                continue;
            }
        };
        let timestamp = parse_timestamp(entry.get("timestamp"))
            .or_else(|| parse_timestamp(message.get("timestamp")));
        if let Some(timestamp) = timestamp {
            last_timestamp = Some(timestamp);
        }
        let message_model = message
            .get("model")
            .or_else(|| entry.get("model"))
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        if let Some(current_model) = &message_model {
            model = Some(current_model.clone());
        }

        let content = message
            .get("content")
            .or_else(|| entry.get("content"))
            .cloned()
            .unwrap_or(Value::Null);
        let mut blocks = Vec::new();
        if role == Role::Tool {
            let call_id = message
                .get("toolCallId")
                .or_else(|| message.get("tool_call_id"))
                .or_else(|| entry.get("toolCallId"))
                .and_then(Value::as_str)
                .map(str::to_string);
            if let Some(call_id) = call_id {
                let is_error = message
                    .get("isError")
                    .or_else(|| message.get("is_error"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let text = content_value_to_string(&content);
                blocks.push(Block::ToolResult {
                    call_id,
                    content: text,
                    is_error,
                });
            } else {
                blocks = convert_content(&content, &mut attachments, &mut call_counter);
            }
        } else {
            blocks = convert_content(&content, &mut attachments, &mut call_counter);
        }
        if blocks.is_empty() {
            continue;
        }

        if role == Role::User && first_user_text.is_none() {
            let text = blocks.iter().find_map(|block| match block {
                Block::Text { text } if !text.trim().is_empty() => Some(text.clone()),
                _ => None,
            });
            if text.is_some() {
                first_user_text = text;
            }
        }

        let node_id = entry
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("pi-{session_id}-node-{line_index}"));
        let parent_id = entry
            .get("parentId")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .map(str::to_string);
        nodes.push(Node {
            id: node_id,
            parent_id,
            role,
            timestamp,
            model: message_model,
            blocks,
        });
    }

    if nodes.is_empty() {
        return Err(AdapterError::Invalid(format!(
            "no Pi conversation messages found in {}",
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
    let turns = nodes.iter().filter(|node| node.role == Role::User).count();
    let surfaces = vec!["Pi".to_string()];
    let native_relative = relative_native_path(root, path);

    let mut diagnostics = Vec::new();
    for error in line_errors.iter().take(20) {
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            code: "pi_invalid_json_line".into(),
            message: format!("{}: {error}", path.display()),
        });
    }
    if unknown_roles > 0 {
        diagnostics.push(Diagnostic {
            severity: Severity::Info,
            code: "pi_unknown_message_role".into(),
            message: format!("Skipped {unknown_roles} Pi message(s) with an unrecognized role."),
        });
    }

    let summary = SessionSummary {
        id: session_id.clone(),
        agent: AgentId::Pi,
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

    let mut thread = Thread {
        id: "main".into(),
        kind: ThreadKind::Main,
        parent_thread_id: None,
        active_leaf: last_entry_id.or_else(|| nodes.last().map(|node| node.id.clone())),
        nodes,
    };
    if thread.active_leaf.is_none() {
        thread.active_leaf = thread.nodes.last().map(|node| node.id.clone());
    }

    let canonical = CanonicalSession::new(
        SourceRef {
            agent: AgentId::Pi,
            surfaces,
            store_kind: "jsonl_tree".into(),
            format_version: version,
            app_version: None,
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

    Ok(ParsedPi { summary, canonical })
}

fn convert_content(
    content: &Value,
    attachments: &mut Vec<Attachment>,
    call_counter: &mut usize,
) -> Vec<Block> {
    let mut blocks = Vec::new();
    if let Some(text) = content.as_str() {
        if !text.is_empty() {
            blocks.push(Block::text(text));
        }
        return blocks;
    }
    if let Some(array) = content.as_array() {
        for item in array {
            if let Some(block) = convert_content_item(item, attachments, call_counter) {
                blocks.push(block);
            }
        }
    } else if content.is_object() {
        if let Some(block) = convert_content_item(content, attachments, call_counter) {
            blocks.push(block);
        }
    }
    blocks
}

fn convert_content_item(
    item: &Value,
    attachments: &mut Vec<Attachment>,
    call_counter: &mut usize,
) -> Option<Block> {
    if let Some(text) = item.as_str() {
        return (!text.is_empty()).then(|| Block::text(text));
    }
    let object = item.as_object()?;
    let kind = object
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or_default();
    match kind {
        "text" => object
            .get("text")
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .map(Block::text),
        "thinking" => {
            let summary = object
                .get("thinking")
                .or_else(|| object.get("text"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            if summary.is_empty() {
                None
            } else {
                let signature_present = object
                    .get("thinkingSignature")
                    .or_else(|| object.get("signature"))
                    .and_then(Value::as_str)
                    .is_some_and(|signature| !signature.is_empty());
                Some(Block::Reasoning {
                    summary: summary.to_string(),
                    signature_present,
                })
            }
        }
        "toolCall" | "tool_call" => {
            *call_counter += 1;
            let call_id = object
                .get("id")
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| format!("pi-call-{call_counter}"));
            let name = object
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("unknown")
                .to_string();
            Some(Block::ToolCall {
                call_id,
                name,
                input: object
                    .get("arguments")
                    .or_else(|| object.get("input"))
                    .cloned()
                    .unwrap_or(Value::Null),
            })
        }
        "toolResult" | "tool_result" => {
            let call_id = object
                .get("toolCallId")
                .or_else(|| object.get("tool_use_id"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let content = object
                .get("content")
                .map(content_value_to_string)
                .unwrap_or_default();
            let is_error = object
                .get("isError")
                .or_else(|| object.get("is_error"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            Some(Block::ToolResult {
                call_id,
                content,
                is_error,
            })
        }
        "image" => {
            let mime = object
                .get("mimeType")
                .or_else(|| object.get("media_type"))
                .and_then(Value::as_str)
                .map(str::to_string);
            let id = format!("pi-image-{}", attachments.len() + 1);
            attachments.push(Attachment {
                id: id.clone(),
                mime: mime.clone(),
                size_bytes: None,
                native_ref: None,
            });
            Some(Block::Attachment {
                attachment_id: id,
                mime,
            })
        }
        other if !other.is_empty() => Some(Block::Unknown {
            native_type: other.to_string(),
            data: item.clone(),
        }),
        _ => object
            .get("text")
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .map(Block::text),
    }
}

impl AgentAdapter for PiAdapter {
    fn agent(&self) -> AgentId {
        AgentId::Pi
    }

    fn discover(&self, ctx: &DiscoveryContext) -> Vec<SourceProfile> {
        let root = resolve_root(ctx);
        if root.is_dir() {
            vec![SourceProfile {
                agent: AgentId::Pi,
                root,
                store_kind: StoreKind::JsonlTree,
                label: "Pi".into(),
                readable: true,
                writable: false,
            }]
        } else {
            Vec::new()
        }
    }

    fn scan(&self, profile: &SourceProfile) -> ScanResult {
        let files = session_files(&profile.root);
        let results: Vec<Result<(SessionSummary, Vec<Diagnostic>), Diagnostic>> =
            parallel_map(&files, |path| match parse_pi_file(&profile.root, path) {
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
                    code: "pi_scan_failed".into(),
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
        let mut main_path: Option<PathBuf> = None;
        let mut parsed: Option<ParsedPi> = None;
        for path in &files {
            let stem = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or_default();
            if stem == session_id || stem.ends_with(&format!("_{session_id}")) {
                parsed = Some(parse_pi_file(&profile.root, path)?);
                main_path = Some(path.clone());
                break;
            }
        }
        if parsed.is_none() {
            for path in &files {
                let candidate = parse_pi_file(&profile.root, path)?;
                if candidate.canonical.session.native_id == session_id {
                    parsed = Some(candidate);
                    main_path = Some(path.clone());
                    break;
                }
            }
        }
        let parsed = parsed.ok_or_else(|| AdapterError::NotFound(session_id.to_string()))?;
        let main_path = main_path.expect("main path is set with parsed session");
        let native_files = vec![NativeFile::new(
            relative_native_path(&profile.root, &main_path),
            fs::read(&main_path)?,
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
    use std::fs;
    use tempfile::tempdir;

    fn write_fixture(root: &Path) -> PathBuf {
        let directory = root.join("demo-project");
        fs::create_dir_all(&directory).unwrap();
        let lines = [
            json!({"type":"session","version":3,"id":"pi-1","timestamp":"2026-12-20T10:00:00Z","cwd":"C:\\work\\pi-demo"}),
            json!({"type":"message","id":"e1","parentId":null,"timestamp":"2026-12-20T10:00:01Z","message":{"role":"user","content":[{"type":"text","text":"迁移发布脚本"}]}}),
            json!({"type":"message","id":"e2","parentId":"e1","timestamp":"2026-12-20T10:00:02Z","message":{"role":"assistant","model":"gpt-5","content":[{"type":"thinking","thinking":"先读脚本"},{"type":"text","text":"我会先读脚本。"},{"type":"toolCall","id":"tc1","name":"read","arguments":{"path":"README.md"}}]}}),
            json!({"type":"message","id":"e3","parentId":"e2","timestamp":"2026-12-20T10:00:03Z","message":{"role":"toolResult","toolCallId":"tc1","content":[{"type":"text","text":"# Demo"}]}}),
        ];
        let mut body = lines
            .iter()
            .map(|line| serde_json::to_string(line).unwrap())
            .collect::<Vec<_>>()
            .join("\n");
        body.push('\n');
        let path = directory.join("2026-12-20_pi-1.jsonl");
        fs::write(&path, body).unwrap();
        path
    }

    fn profile(root: &Path) -> SourceProfile {
        SourceProfile {
            agent: AgentId::Pi,
            root: root.to_path_buf(),
            store_kind: StoreKind::JsonlTree,
            label: "Pi".into(),
            readable: true,
            writable: false,
        }
    }

    #[test]
    fn scan_reads_header_and_message_tree() {
        let dir = tempdir().unwrap();
        write_fixture(dir.path());
        let adapter = PiAdapter;
        let result = adapter.scan(&profile(dir.path()));
        assert!(result.diagnostics.is_empty());
        assert_eq!(result.sessions.len(), 1);
        let summary = &result.sessions[0];
        assert_eq!(summary.id, "pi-1");
        assert_eq!(summary.title, "迁移发布脚本");
        assert_eq!(summary.cwd.as_deref(), Some("C:\\work\\pi-demo"));
        assert_eq!(summary.turns, 1);
        assert_eq!(summary.tools, 1);
        assert_eq!(summary.model.as_deref(), Some("gpt-5"));
    }

    #[test]
    fn capture_exposes_tree_and_tool_call() {
        let dir = tempdir().unwrap();
        write_fixture(dir.path());
        let adapter = PiAdapter;
        let capture = adapter.capture(&profile(dir.path()), "pi-1").unwrap();
        assert_eq!(capture.native_files.len(), 1);
        assert_eq!(capture.native_files[0].role, NativeFileRole::MainTranscript);
        let thread = &capture.canonical.threads[0];
        assert_eq!(thread.kind, ThreadKind::Main);
        assert_eq!(thread.nodes.len(), 3);
        assert_eq!(thread.nodes[1].parent_id.as_deref(), Some("e1"));
        assert_eq!(thread.active_leaf.as_deref(), Some("e3"));
        assert_eq!(capture.canonical.tool_call_count(), 1);
        assert_eq!(
            capture.canonical.source.format_version.as_deref(),
            Some("3")
        );
        assert_eq!(capture.canonical.attachments.len(), 0);
    }
}
