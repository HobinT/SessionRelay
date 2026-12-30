use crate::util::{
    content_value_to_string, modified_time, parallel_map, parse_timestamp, read_json_lines,
    relative_native_path, short_text,
};
use crate::{AdapterError, AgentAdapter, ScanResult, SessionCapture};
use chrono::{DateTime, Utc};
use relay_core::{
    AgentId, DiscoveryContext, NativeFile, NativeFileRole, SessionSummary, SourceProfile, StoreKind,
};
use relay_ir::{
    Attachment, Block, CanonicalSession, Diagnostic, Node, Role, SessionInfo, Severity, SourceRef,
    Thread,
};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

pub struct ClaudeAdapter;

pub fn encode_project_dir(cwd: &str) -> String {
    cwd.chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() {
                character
            } else {
                '-'
            }
        })
        .collect()
}

fn resolve_root(ctx: &DiscoveryContext) -> PathBuf {
    ctx.overrides
        .claude
        .clone()
        .or_else(|| {
            std::env::var_os("CLAUDE_CONFIG_DIR")
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        })
        .unwrap_or_else(|| ctx.home_dir.join(".claude"))
}

fn project_dirs(claude_root: &Path) -> Vec<PathBuf> {
    let projects = claude_root.join("projects");
    let Ok(entries) = fs::read_dir(projects) else {
        return Vec::new();
    };
    let mut dirs: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false))
        .map(|entry| entry.path())
        .collect();
    dirs.sort();
    dirs
}

/// Main transcripts live directly at
/// `projects/<encoded-cwd>/<session-id>.jsonl`. Files below a session directory
/// are subagent logs and are captured separately.
fn main_transcript_files(claude_root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for project_dir in project_dirs(claude_root) {
        let Ok(entries) = fs::read_dir(project_dir) else {
            continue;
        };
        for entry in entries.filter_map(Result::ok) {
            if !entry
                .file_type()
                .map(|kind| kind.is_file())
                .unwrap_or(false)
            {
                continue;
            }
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) == Some("jsonl") {
                files.push(path);
            }
        }
    }
    files.sort();
    files
}

fn subagent_files(main_path: &Path) -> Vec<PathBuf> {
    let Some(parent) = main_path.parent() else {
        return Vec::new();
    };
    let Some(stem) = main_path.file_stem().and_then(|stem| stem.to_str()) else {
        return Vec::new();
    };
    let directory = parent.join(stem).join("subagents");
    let Ok(entries) = fs::read_dir(directory) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_type()
                .map(|kind| kind.is_file())
                .unwrap_or(false)
        })
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("jsonl"))
        .collect();
    files.sort();
    files
}

#[derive(Debug, Clone)]
struct ParsedClaude {
    summary: SessionSummary,
    canonical: CanonicalSession,
}

fn parse_claude_file(root: &Path, path: &Path) -> Result<ParsedClaude, AdapterError> {
    let bytes = fs::read(path)?;
    let (values, line_errors) = read_json_lines(&bytes);
    if values.is_empty() {
        return Err(AdapterError::Invalid(format!(
            "no JSON records found in {}",
            path.display()
        )));
    }

    let fallback_id = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("unknown")
        .to_string();

    let mut session_id: Option<String> = None;
    let mut cwd: Option<String> = None;
    let mut app_version: Option<String> = None;
    let mut summary_title: Option<String> = None;
    let mut first_user_text: Option<String> = None;
    let mut model: Option<String> = None;
    let mut first_timestamp: Option<DateTime<Utc>> = None;
    let mut last_timestamp: Option<DateTime<Utc>> = None;
    let mut nodes: Vec<Node> = Vec::new();
    let mut attachments: Vec<Attachment> = Vec::new();
    let mut call_counter = 0usize;
    let mut skipped_sidechain = 0usize;

    for (line_index, value) in values.iter().enumerate() {
        let record_type = value
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if let Some(version) = value.get("version").and_then(Value::as_str) {
            if !version.is_empty() {
                app_version = Some(version.to_string());
            }
        }
        if record_type == "summary" {
            if let Some(summary) = value.get("summary").and_then(Value::as_str) {
                if !summary.trim().is_empty() {
                    summary_title = Some(summary.to_string());
                }
            }
            continue;
        }
        if record_type != "user" && record_type != "assistant" {
            continue;
        }
        if value.get("isSidechain").and_then(Value::as_bool) == Some(true) {
            skipped_sidechain += 1;
            continue;
        }
        if let Some(id) = value.get("sessionId").and_then(Value::as_str) {
            if !id.is_empty() {
                session_id = Some(id.to_string());
            }
        }
        if let Some(directory) = value.get("cwd").and_then(Value::as_str) {
            if !directory.is_empty() {
                cwd = Some(directory.to_string());
            }
        }
        let timestamp = parse_timestamp(value.get("timestamp"));
        if let Some(timestamp) = timestamp {
            if first_timestamp.is_none() {
                first_timestamp = Some(timestamp);
            }
            last_timestamp = Some(timestamp);
        }

        let message = value.get("message").cloned().unwrap_or(Value::Null);
        let message_model = message
            .get("model")
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        if let Some(current_model) = &message_model {
            model = Some(current_model.clone());
        }

        let content = message
            .get("content")
            .or_else(|| value.get("content"))
            .cloned()
            .unwrap_or(Value::Null);
        let blocks = convert_content(&content, &mut attachments, &mut call_counter);
        if blocks.is_empty() {
            continue;
        }
        let only_tool_results = blocks
            .iter()
            .all(|block| matches!(block, Block::ToolResult { .. }));
        let role = match record_type {
            "assistant" => Role::Assistant,
            "user" if only_tool_results => Role::Tool,
            "user" => Role::User,
            _ => continue,
        };
        if role == Role::User && first_user_text.is_none() {
            let text = blocks.iter().find_map(|block| match block {
                Block::Text { text } if !text.trim().is_empty() => Some(text.clone()),
                _ => None,
            });
            if text.is_some() {
                first_user_text = text;
            }
        }

        let id = value
            .get("uuid")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("claude-{}-node-{}", fallback_id, line_index));
        let parent_id = value
            .get("parentUuid")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .map(str::to_string);
        nodes.push(Node {
            id,
            parent_id,
            role,
            timestamp,
            model: message_model,
            blocks,
        });
    }

    if nodes.is_empty() {
        return Err(AdapterError::Invalid(format!(
            "no Claude conversation messages found in {}",
            path.display()
        )));
    }

    let id = session_id.unwrap_or(fallback_id);
    let title = summary_title
        .clone()
        .or_else(|| first_user_text.as_deref().map(|text| short_text(text, 80)))
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| id.clone());
    let attachments_count = attachments.len();
    let tools_count = nodes
        .iter()
        .flat_map(|node| node.blocks.iter())
        .filter(|block| matches!(block, Block::ToolCall { .. }))
        .count();
    let turns = nodes.iter().filter(|node| node.role == Role::User).count();
    let subagents = subagent_files(path).len();
    let updated_at = last_timestamp.or_else(|| modified_time(path));
    let now_size = fs::metadata(path)
        .map(|metadata| metadata.len())
        .unwrap_or(0);
    let root_relative = relative_native_path(root, path);
    let surfaces = vec!["Claude Code".to_string()];

    let mut diagnostics = Vec::new();
    for error in line_errors.iter().take(20) {
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            code: "claude_invalid_json_line".into(),
            message: format!("{}: {error}", path.display()),
        });
    }
    if skipped_sidechain > 0 {
        diagnostics.push(Diagnostic {
            severity: Severity::Info,
            code: "claude_sidechain_skipped".into(),
            message: format!(
                "Skipped {skipped_sidechain} sidechain entries while building the main IR; subagent files are preserved as native files."
            ),
        });
    }
    if subagents > 0 {
        diagnostics.push(Diagnostic {
            severity: Severity::Info,
            code: "claude_subagents_native_only".into(),
            message: format!(
                "{subagents} subagent transcript(s) are kept as native files and are not merged into the main conversation."
            ),
        });
    }

    let summary = SessionSummary {
        id: id.clone(),
        agent: AgentId::ClaudeCode,
        title: title.clone(),
        cwd: cwd.clone(),
        path: path.to_path_buf(),
        updated_at,
        size_bytes: now_size,
        turns,
        tools: tools_count,
        model: model.clone(),
        subagents,
        attachments: attachments_count,
        surfaces: surfaces.clone(),
    };

    let mut main_thread = Thread::main();
    main_thread.active_leaf = nodes.last().map(|node| node.id.clone());
    main_thread.nodes = nodes;
    let canonical = CanonicalSession::new(
        SourceRef {
            agent: AgentId::ClaudeCode,
            surfaces,
            store_kind: "jsonl_tree".into(),
            format_version: None,
            app_version,
        },
        SessionInfo {
            native_id: id,
            title,
            created_at: first_timestamp,
            updated_at,
            workspaces: cwd.into_iter().collect(),
            model,
            native_path: Some(root_relative),
        },
        vec![main_thread],
        attachments,
        diagnostics,
    );

    Ok(ParsedClaude { summary, canonical })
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
                    .get("signature")
                    .and_then(Value::as_str)
                    .is_some_and(|signature| !signature.is_empty());
                Some(Block::Reasoning {
                    summary: summary.to_string(),
                    signature_present,
                })
            }
        }
        "tool_use" => {
            *call_counter += 1;
            let call_id = object
                .get("id")
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| format!("claude-call-{call_counter}"));
            let name = object
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("unknown")
                .to_string();
            Some(Block::ToolCall {
                call_id,
                name,
                input: object.get("input").cloned().unwrap_or(Value::Null),
            })
        }
        "tool_result" => {
            let call_id = object
                .get("tool_use_id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let content = object
                .get("content")
                .map(content_value_to_string)
                .unwrap_or_default();
            let is_error = object
                .get("is_error")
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
                .get("source")
                .and_then(|source| source.get("media_type"))
                .or_else(|| object.get("media_type"))
                .and_then(Value::as_str)
                .map(str::to_string);
            let id = format!("claude-image-{}", attachments.len() + 1);
            attachments.push(Attachment {
                id: id.clone(),
                mime,
                size_bytes: None,
                native_ref: None,
            });
            Some(Block::Attachment {
                attachment_id: id,
                mime: attachments.last().and_then(|item| item.mime.clone()),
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

impl AgentAdapter for ClaudeAdapter {
    fn agent(&self) -> AgentId {
        AgentId::ClaudeCode
    }

    fn discover(&self, ctx: &DiscoveryContext) -> Vec<SourceProfile> {
        let root = resolve_root(ctx);
        if root.join("projects").is_dir() {
            vec![SourceProfile {
                agent: AgentId::ClaudeCode,
                root,
                store_kind: StoreKind::JsonlTree,
                label: "Claude Code".into(),
                readable: true,
                writable: false,
            }]
        } else {
            Vec::new()
        }
    }

    fn scan(&self, profile: &SourceProfile) -> ScanResult {
        let files = main_transcript_files(&profile.root);
        let results: Vec<Result<(SessionSummary, Vec<Diagnostic>), Diagnostic>> =
            parallel_map(&files, |path| {
                match parse_claude_file(&profile.root, path) {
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
                        code: "claude_scan_failed".into(),
                        message: format!("{}: {error}", path.display()),
                    }),
                }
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
        let files = main_transcript_files(&profile.root);
        let mut parsed: Option<ParsedClaude> = None;
        let mut main_path: Option<PathBuf> = None;

        for path in &files {
            if path.file_stem().and_then(|stem| stem.to_str()) == Some(session_id) {
                parsed = Some(parse_claude_file(&profile.root, path)?);
                main_path = Some(path.clone());
                break;
            }
        }
        if parsed.is_none() {
            for path in &files {
                let candidate = parse_claude_file(&profile.root, path)?;
                if candidate.canonical.session.native_id == session_id {
                    parsed = Some(candidate);
                    main_path = Some(path.clone());
                    break;
                }
            }
        }
        let parsed = parsed.ok_or_else(|| AdapterError::NotFound(session_id.to_string()))?;
        let main_path = main_path.expect("main path is set with parsed session");
        let bytes = fs::read(&main_path)?;
        let mut native_files = vec![NativeFile::new(
            relative_native_path(&profile.root, &main_path),
            bytes,
            NativeFileRole::MainTranscript,
        )];
        for path in subagent_files(&main_path) {
            native_files.push(NativeFile::new(
                relative_native_path(&profile.root, &path),
                fs::read(&path)?,
                NativeFileRole::SubagentTranscript,
            ));
        }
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

    fn profile(root: &Path) -> SourceProfile {
        SourceProfile {
            agent: AgentId::ClaudeCode,
            root: root.to_path_buf(),
            store_kind: StoreKind::JsonlTree,
            label: "Claude Code".into(),
            readable: true,
            writable: false,
        }
    }

    fn write_fixture(root: &Path) -> PathBuf {
        let project = root
            .join("projects")
            .join(encode_project_dir("C:\\work\\demo"));
        let session_dir = project.join("0c2f8a1e");
        fs::create_dir_all(session_dir.join("subagents")).unwrap();
        let lines = [
            json!({"type":"summary","summary":"重构库存同步","leafUuid":"u3"}),
            json!({"type":"user","uuid":"u1","sessionId":"0c2f8a1e","cwd":"C:\\work\\demo","timestamp":"2026-12-20T09:00:00Z","version":"2.1.0","message":{"role":"user","content":[{"type":"text","text":"把库存同步改幂等"}]}}),
            json!({"type":"assistant","uuid":"u2","parentUuid":"u1","sessionId":"0c2f8a1e","cwd":"C:\\work\\demo","timestamp":"2026-12-20T09:01:00Z","message":{"role":"assistant","model":"claude-sonnet","content":[{"type":"thinking","thinking":"先看测试","signature":"sig"},{"type":"text","text":"我先检查现有测试。"},{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls"}}]}}),
            json!({"type":"user","uuid":"u3","parentUuid":"u2","sessionId":"0c2f8a1e","cwd":"C:\\work\\demo","timestamp":"2026-12-20T09:02:00Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"README.md\nsrc"}]}}),
        ];
        let mut body = lines
            .iter()
            .map(|line| serde_json::to_string(line).unwrap())
            .collect::<Vec<_>>()
            .join("\n");
        body.push('\n');
        let main_path = project.join("0c2f8a1e.jsonl");
        fs::write(&main_path, body).unwrap();
        fs::write(
            session_dir.join("subagents").join("agent-a.jsonl"),
            "{\"type\":\"user\"}\n",
        )
        .unwrap();
        main_path
    }

    #[test]
    fn encodes_windows_cwd_like_claude_project_dirs() {
        assert_eq!(encode_project_dir("C:\\work\\demo"), "C--work-demo");
        assert_eq!(encode_project_dir("D:/work/inventory"), "D--work-inventory");
    }

    #[test]
    fn scan_finds_messages_tools_and_subagent_count() {
        let dir = tempdir().unwrap();
        write_fixture(dir.path());
        let adapter = ClaudeAdapter;
        let profiles = adapter.discover(&DiscoveryContext::for_home(dir.path().to_path_buf()));
        let profile = profile(dir.path());
        assert!(profiles.is_empty()); // default discovery uses <home>/.claude, not <home> itself
        let result = adapter.scan(&profile);
        assert!(result.diagnostics.is_empty());
        assert_eq!(result.sessions.len(), 1);
        let summary = &result.sessions[0];
        assert_eq!(summary.id, "0c2f8a1e");
        assert_eq!(summary.title, "重构库存同步");
        assert_eq!(summary.cwd.as_deref(), Some("C:\\work\\demo"));
        assert_eq!(summary.turns, 1);
        assert_eq!(summary.tools, 1);
        assert_eq!(summary.subagents, 1);
        assert_eq!(summary.model.as_deref(), Some("claude-sonnet"));
    }

    #[test]
    fn capture_preserves_native_files_and_canonical_structure() {
        let dir = tempdir().unwrap();
        write_fixture(dir.path());
        let adapter = ClaudeAdapter;
        let capture = adapter.capture(&profile(dir.path()), "0c2f8a1e").unwrap();
        assert_eq!(capture.native_files.len(), 2);
        assert_eq!(capture.native_files[0].role, NativeFileRole::MainTranscript);
        assert_eq!(
            capture.native_files[1].role,
            NativeFileRole::SubagentTranscript
        );
        assert_eq!(capture.canonical.source.agent, AgentId::ClaudeCode);
        assert_eq!(capture.canonical.main_nodes().len(), 3);
        assert_eq!(capture.canonical.tool_call_count(), 1);
        assert!(capture
            .canonical
            .source
            .app_version
            .as_deref()
            .is_some_and(|version| version == "2.1.0"));
        assert_eq!(capture.canonical.attachments.len(), 0);
    }
}
