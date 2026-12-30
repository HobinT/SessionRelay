use crate::util::{
    parallel_map, parse_timestamp, read_json_lines, relative_native_path, short_text,
};
use crate::{AdapterError, AgentAdapter, ScanResult, SessionCapture};
use chrono::{DateTime, Utc};
use relay_core::{
    AgentId, DiscoveryContext, NativeFile, NativeFileRole, SessionSummary, SourceProfile, StoreKind,
};
use relay_ir::{
    Attachment, Block, CanonicalSession, Diagnostic, Node, Role, SessionInfo, Severity, SourceRef,
    Thread, ThreadKind,
};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

const DSH_FORMAT_VERSION: u32 = 4;

pub struct DshAdapter;

fn resolve_root(ctx: &DiscoveryContext) -> PathBuf {
    ctx.overrides
        .deepseek_harness
        .clone()
        .unwrap_or_else(|| ctx.home_dir.join(".dsh"))
}

fn sessions_root(root: &Path) -> PathBuf {
    root.join("sessions")
}

fn parse_generation(name: &str) -> Option<(u32, bool)> {
    let (base, compressed) = match name.strip_suffix(".zstd") {
        Some(base) => (base, true),
        None => (name, false),
    };
    let base = base.strip_suffix(".jsonl")?;
    let version = if base == "session" {
        0
    } else {
        base.strip_prefix("session.v")?.parse::<u32>().ok()?
    };
    Some((version, compressed))
}

#[derive(Debug, Clone)]
struct DshSessionFile {
    path: PathBuf,
    version: u32,
    compressed: bool,
}

fn session_files(root: &Path) -> Vec<DshSessionFile> {
    let sessions = sessions_root(root);
    if !sessions.is_dir() {
        return Vec::new();
    }
    let mut by_directory: HashMap<PathBuf, Vec<DshSessionFile>> = HashMap::new();
    for entry in WalkDir::new(&sessions)
        .follow_links(false)
        .into_iter()
        .filter_map(Result::ok)
    {
        if !entry.file_type().is_file() {
            continue;
        }
        let Some(name) = entry.file_name().to_str() else {
            continue;
        };
        let Some((version, compressed)) = parse_generation(name) else {
            continue;
        };
        let path = entry.into_path();
        let Some(parent) = path.parent() else {
            continue;
        };
        by_directory
            .entry(parent.to_path_buf())
            .or_default()
            .push(DshSessionFile {
                path,
                version,
                compressed,
            });
    }
    let mut selected: Vec<DshSessionFile> = by_directory
        .into_values()
        .filter_map(|mut files| {
            files.sort_by(|left, right| {
                right
                    .version
                    .cmp(&left.version)
                    .then_with(|| right.compressed.cmp(&left.compressed))
            });
            files.into_iter().next()
        })
        .collect();
    selected.sort_by(|left, right| left.path.cmp(&right.path));
    selected
}

fn decode_session_file(file: &DshSessionFile) -> Result<(Vec<u8>, Option<String>), AdapterError> {
    let bytes = fs::read(&file.path)?;
    if !file.compressed {
        return Ok((bytes, None));
    }
    let mut decoder = zstd::stream::read::Decoder::new(bytes.as_slice())?;
    let mut decoded = Vec::new();
    match decoder.read_to_end(&mut decoded) {
        Ok(_) => Ok((decoded, None)),
        Err(error) => {
            if decoded.is_empty() {
                return Err(AdapterError::Invalid(format!(
                    "unable to decompress DSH session {}: {error}",
                    file.path.display()
                )));
            }
            let Some(last_newline) = decoded.iter().rposition(|byte| *byte == b'\n') else {
                return Err(AdapterError::Invalid(format!(
                    "DSH session {} ended inside its first incomplete record: {error}",
                    file.path.display()
                )));
            };
            decoded.truncate(last_newline + 1);
            Ok((
                decoded,
                Some(format!(
                    "DSH session {} has a truncated or corrupt final zstd frame; kept the complete decoded prefix ({error}).",
                    file.path.display()
                )),
            ))
        }
    }
}

fn numeric_version(value: &Value) -> Option<u32> {
    value
        .as_u64()
        .and_then(|number| u32::try_from(number).ok())
        .or_else(|| value.as_str().and_then(|text| text.parse::<u32>().ok()))
}

#[derive(Default)]
struct DshAttachmentState {
    attachments: Vec<Attachment>,
    by_native_id: HashMap<String, String>,
    missing: usize,
    unresolved: usize,
    call_counter: usize,
}

fn attachment_relative_path(native_id: &str) -> Option<String> {
    let hash = native_id.strip_prefix("sha256:")?;
    if hash.len() != 64 || !hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let hash = hash.to_ascii_lowercase();
    Some(format!("attachments/v1/objects/{}/{}", &hash[..2], hash))
}

fn parse_arguments(value: Option<&Value>) -> Value {
    match value {
        Some(Value::String(text)) => {
            serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.clone()))
        }
        Some(other) => other.clone(),
        None => Value::Null,
    }
}

fn convert_image(item: &Value, root: &Path, state: &mut DshAttachmentState) -> Option<Block> {
    let attachment = item.get("attachment");
    let native_id = attachment
        .and_then(|value| value.get("attachmentId"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let mime = attachment
        .and_then(|value| value.get("mediaType"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let size_bytes = attachment
        .and_then(|value| value.get("bytes"))
        .and_then(Value::as_u64);

    if !native_id.is_empty() {
        if let Some(existing) = state.by_native_id.get(native_id) {
            return Some(Block::Attachment {
                attachment_id: existing.clone(),
                mime,
            });
        }
    }

    let id = if native_id.is_empty() {
        format!("dsh-image-{}", state.attachments.len() + 1)
    } else {
        native_id.to_string()
    };
    let native_ref = if native_id.is_empty() {
        state.unresolved += 1;
        None
    } else {
        match attachment_relative_path(native_id) {
            Some(relative) if root.join(&relative).is_file() => Some(relative),
            Some(_) => {
                state.missing += 1;
                None
            }
            None => {
                state.unresolved += 1;
                None
            }
        }
    };
    if !native_id.is_empty() {
        state.by_native_id.insert(native_id.to_string(), id.clone());
    }
    state.attachments.push(Attachment {
        id: id.clone(),
        mime: mime.clone(),
        size_bytes,
        native_ref,
    });
    Some(Block::Attachment {
        attachment_id: id,
        mime,
    })
}

fn convert_content(content: &Value, root: &Path, state: &mut DshAttachmentState) -> Vec<Block> {
    match content {
        Value::String(text) if !text.is_empty() => vec![Block::text(text.clone())],
        Value::Array(items) => items
            .iter()
            .filter_map(|item| convert_content_item(item, root, state))
            .collect(),
        Value::Object(_) => convert_content_item(content, root, state)
            .into_iter()
            .collect(),
        _ => Vec::new(),
    }
}

fn convert_content_item(
    item: &Value,
    root: &Path,
    state: &mut DshAttachmentState,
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
        "reasoning" => {
            let summary = object
                .get("text")
                .or_else(|| object.get("reasoning"))
                .and_then(Value::as_str)
                .filter(|text| !text.is_empty())?;
            let signature_present = object
                .get("signature")
                .and_then(Value::as_str)
                .is_some_and(|signature| !signature.is_empty());
            Some(Block::Reasoning {
                summary: summary.to_string(),
                signature_present,
            })
        }
        "tool-call" | "tool_call" | "toolCall" => {
            state.call_counter += 1;
            let call_id = object
                .get("id")
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| format!("dsh-call-{}", state.call_counter));
            let name = object
                .get("name")
                .and_then(Value::as_str)
                .filter(|name| !name.is_empty())
                .unwrap_or("unknown")
                .to_string();
            Some(Block::ToolCall {
                call_id,
                name,
                input: parse_arguments(object.get("arguments").or_else(|| object.get("input"))),
            })
        }
        "image" => convert_image(item, root, state),
        "tool-result" | "tool_result" | "toolResult" => {
            let call_id = object
                .get("toolCallId")
                .or_else(|| object.get("tool_use_id"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let content = object
                .get("content")
                .map(crate::util::content_value_to_string)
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

fn convert_tool_result(
    message: &Value,
    content: &Value,
    root: &Path,
    state: &mut DshAttachmentState,
) -> Vec<Block> {
    let call_id = message
        .get("toolCallId")
        .or_else(|| message.get("callId"))
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let is_error = message
        .get("isError")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let converted = convert_content(content, root, state);
    if let Some(call_id) = call_id {
        let text = converted
            .iter()
            .filter_map(|block| match block {
                Block::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n");
        let mut blocks = vec![Block::ToolResult {
            call_id,
            content: text,
            is_error,
        }];
        for block in converted {
            if !matches!(block, Block::Text { .. }) {
                blocks.push(block);
            }
        }
        blocks
    } else {
        converted
    }
}

#[allow(clippy::too_many_arguments)]
fn add_surface_node(
    role: Role,
    message: &Value,
    event: &Value,
    line_index: usize,
    root: &Path,
    state: &mut DshAttachmentState,
    nodes: &mut Vec<Node>,
    last_node_id: &mut Option<String>,
    session_id: &str,
) -> bool {
    let content = message.get("content").cloned().unwrap_or(Value::Null);
    let blocks = if role == Role::Tool {
        convert_tool_result(message, &content, root, state)
    } else {
        convert_content(&content, root, state)
    };
    if blocks.is_empty() {
        return false;
    }
    let node_id = message
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            let suffix = event
                .get("seq")
                .and_then(Value::as_u64)
                .map(|seq| seq.to_string())
                .unwrap_or_else(|| format!("line-{line_index}"));
            format!("dsh-{session_id}-{suffix}")
        });
    let model = message
        .get("source")
        .and_then(|source| source.get("model"))
        .and_then(Value::as_str)
        .filter(|model| !model.is_empty())
        .map(str::to_string);
    nodes.push(Node {
        id: node_id.clone(),
        parent_id: last_node_id.clone(),
        role,
        timestamp: parse_timestamp(event.get("time")),
        model,
        blocks,
    });
    *last_node_id = Some(node_id);
    true
}

#[derive(Debug, Clone)]
struct ParsedDsh {
    summary: SessionSummary,
    canonical: CanonicalSession,
    /// Complete current event log (header first, one JSON object per line)
    /// restored from the physical session file. The DSH bridge importer uses
    /// this instead of re-decoding multi-frame zstd in the DSH process.
    import_jsonl: Vec<u8>,
}

struct DecodedDshFile {
    values: Vec<Value>,
    line_errors: Vec<String>,
    tail_warning: Option<String>,
    session_id: String,
    cwd: Option<String>,
    created_at: Option<DateTime<Utc>>,
}

fn decode_dsh_records(file: &DshSessionFile) -> Result<DecodedDshFile, AdapterError> {
    if file.version != DSH_FORMAT_VERSION {
        return Err(AdapterError::Unsupported(format!(
            "DSH session format v{} in {} is not supported; this reader supports v{DSH_FORMAT_VERSION}",
            file.version,
            file.path.display()
        )));
    }
    let (decoded, tail_warning) = decode_session_file(file)?;
    let (values, line_errors) = read_json_lines(&decoded);
    let header = values.first().ok_or_else(|| {
        AdapterError::Invalid(format!(
            "no JSON records found in DSH session {}",
            file.path.display()
        ))
    })?;
    if header.get("type").and_then(Value::as_str) != Some("session") {
        return Err(AdapterError::Invalid(format!(
            "DSH session header is missing in {}",
            file.path.display()
        )));
    }
    let header_version = header.get("version").and_then(numeric_version);
    if header_version != Some(DSH_FORMAT_VERSION) {
        return Err(AdapterError::Unsupported(format!(
            "DSH session header in {} declares format v{}; this reader supports v{DSH_FORMAT_VERSION}",
            file.path.display(),
            header_version
                .map(|version| version.to_string())
                .unwrap_or_else(|| "<missing>".to_string())
        )));
    }

    let fallback_id = file
        .path
        .parent()
        .and_then(Path::file_name)
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .unwrap_or("unknown")
        .to_string();
    let session_id = header
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .unwrap_or(fallback_id);
    let cwd = header
        .get("cwd")
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let created_at = parse_timestamp(header.get("createdAt"));
    Ok(DecodedDshFile {
        values,
        line_errors,
        tail_warning,
        session_id,
        cwd,
        created_at,
    })
}

fn parse_dsh_file(root: &Path, file: &DshSessionFile) -> Result<ParsedDsh, AdapterError> {
    let DecodedDshFile {
        values,
        line_errors,
        tail_warning,
        session_id,
        cwd,
        created_at,
    } = decode_dsh_records(file)?;
    let mut import_jsonl = Vec::new();
    for value in &values {
        serde_json::to_writer(&mut import_jsonl, value)?;
        import_jsonl.push(b'\n');
    }
    let mut last_timestamp = created_at;
    let mut latest_title: Option<String> = None;
    let mut model: Option<String> = None;
    let mut nodes: Vec<Node> = Vec::new();
    let mut last_node_id: Option<String> = None;
    let mut state = DshAttachmentState::default();
    let mut turns = 0usize;
    let mut skipped_system = 0usize;
    let mut skipped_developer = 0usize;

    for (line_index, event) in values.iter().enumerate().skip(1) {
        if let Some(timestamp) = parse_timestamp(event.get("time")) {
            last_timestamp = Some(timestamp);
        }
        let event_type = event
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default();
        match event_type {
            "session/title" => {
                if let Some(title) = event
                    .get("data")
                    .and_then(|data| data.get("title"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|title| !title.is_empty())
                {
                    latest_title = Some(title.to_string());
                }
            }
            "request/context" => {
                if let Some(value) = event
                    .get("data")
                    .and_then(|data| data.get("model"))
                    .and_then(Value::as_str)
                    .filter(|value| !value.is_empty())
                {
                    model = Some(value.to_string());
                }
            }
            "turn/start" => {
                turns += 1;
            }
            "user/message" => {
                if let Some(message) = event.get("data") {
                    add_surface_node(
                        Role::User,
                        message,
                        event,
                        line_index,
                        root,
                        &mut state,
                        &mut nodes,
                        &mut last_node_id,
                        &session_id,
                    );
                }
            }
            "assistant/message" => {
                if let Some(message) = event.get("data").and_then(|data| data.get("message")) {
                    if let Some(value) = message
                        .get("source")
                        .and_then(|source| source.get("model"))
                        .and_then(Value::as_str)
                        .filter(|value| !value.is_empty())
                    {
                        model = Some(value.to_string());
                    }
                    add_surface_node(
                        Role::Assistant,
                        message,
                        event,
                        line_index,
                        root,
                        &mut state,
                        &mut nodes,
                        &mut last_node_id,
                        &session_id,
                    );
                }
            }
            "tool/result" => {
                if let Some(message) = event.get("data").and_then(|data| data.get("message")) {
                    add_surface_node(
                        Role::Tool,
                        message,
                        event,
                        line_index,
                        root,
                        &mut state,
                        &mut nodes,
                        &mut last_node_id,
                        &session_id,
                    );
                }
            }
            "system/message" => skipped_system += 1,
            "developer/message" => skipped_developer += 1,
            _ => {}
        }
    }

    let first_user_text = nodes
        .iter()
        .find(|node| node.role == Role::User)
        .and_then(|node| {
            node.blocks.iter().find_map(|block| match block {
                Block::Text { text } if !text.trim().is_empty() => Some(text.clone()),
                _ => None,
            })
        });
    let title = latest_title
        .or_else(|| {
            first_user_text
                .as_deref()
                .map(|text| short_text(text, 80))
                .filter(|text| !text.is_empty())
        })
        .unwrap_or_else(|| "未命名 DSH 会话".to_string());
    let updated_at = last_timestamp.or_else(|| crate::util::modified_time(&file.path));
    let attachments_count = state.attachments.len();
    let tools_count = nodes
        .iter()
        .flat_map(|node| node.blocks.iter())
        .filter(|block| matches!(block, Block::ToolCall { .. }))
        .count();
    let surfaces = vec!["DeepSeek Harness".to_string()];
    let native_relative = relative_native_path(root, &file.path);
    let size_bytes = fs::metadata(&file.path).map(|meta| meta.len()).unwrap_or(0);

    let mut diagnostics = Vec::new();
    for error in line_errors.iter().take(20) {
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            code: "dsh_invalid_json_line".into(),
            message: format!("{}: {error}", file.path.display()),
        });
    }
    if let Some(warning) = tail_warning {
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            code: "dsh_truncated_zstd_tail".into(),
            message: warning,
        });
    }
    if skipped_system + skipped_developer > 0 {
        diagnostics.push(Diagnostic {
            severity: Severity::Info,
            code: "dsh_skipped_setup_messages".into(),
            message: format!(
                "{}: skipped {} system and {} developer message(s); the raw DSH session log is preserved.",
                file.path.display(),
                skipped_system,
                skipped_developer
            ),
        });
    }
    if state.missing > 0 {
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            code: "dsh_attachment_missing".into(),
            message: format!(
                "{}: {} referenced DSH image attachment(s) are missing from the attachment store.",
                file.path.display(),
                state.missing
            ),
        });
    }
    if state.unresolved > 0 {
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            code: "dsh_attachment_unresolved".into(),
            message: format!(
                "{}: {} DSH image attachment(s) have no resolvable sha256 attachment id.",
                file.path.display(),
                state.unresolved
            ),
        });
    }

    let summary = SessionSummary {
        id: session_id.clone(),
        agent: AgentId::DeepSeekHarness,
        title: title.clone(),
        cwd: cwd.clone(),
        path: file.path.clone(),
        updated_at,
        size_bytes,
        turns,
        tools: tools_count,
        model: model.clone(),
        subagents: 0,
        attachments: attachments_count,
        surfaces: surfaces.clone(),
    };
    let canonical = CanonicalSession::new(
        SourceRef {
            agent: AgentId::DeepSeekHarness,
            surfaces,
            store_kind: "jsonl_tree".into(),
            format_version: Some(DSH_FORMAT_VERSION.to_string()),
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
        vec![Thread {
            id: "main".into(),
            kind: ThreadKind::Main,
            parent_thread_id: None,
            active_leaf: last_node_id,
            nodes,
        }],
        state.attachments,
        diagnostics,
    );

    Ok(ParsedDsh {
        summary,
        canonical,
        import_jsonl,
    })
}

#[derive(Default)]
struct DshAttachmentScan {
    native_ids: HashSet<String>,
    count: usize,
    missing: usize,
    unresolved: usize,
}

fn scan_attachment_image(item: &Value, root: &Path, state: &mut DshAttachmentScan) {
    let native_id = item
        .get("attachment")
        .and_then(|value| value.get("attachmentId"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    if !native_id.is_empty() && state.native_ids.contains(native_id) {
        return;
    }
    if native_id.is_empty() {
        state.unresolved += 1;
    } else {
        match attachment_relative_path(native_id) {
            Some(relative) => {
                if !root.join(&relative).is_file() {
                    state.missing += 1;
                }
            }
            None => state.unresolved += 1,
        }
        state.native_ids.insert(native_id.to_string());
    }
    state.count += 1;
}

#[derive(Default)]
struct DshContentScan {
    has_block: bool,
    first_text: Option<String>,
}

fn scan_content_item(
    item: &Value,
    root: &Path,
    state: &mut DshAttachmentScan,
    tools: &mut usize,
    scan_text: bool,
    result: &mut DshContentScan,
) {
    if let Some(text) = item.as_str() {
        if !text.is_empty() {
            result.has_block = true;
            if scan_text && result.first_text.is_none() {
                result.first_text = Some(text.to_string());
            }
        }
        return;
    }
    let Some(object) = item.as_object() else {
        return;
    };
    let kind = object
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or_default();
    match kind {
        "text" => {
            if let Some(text) = object
                .get("text")
                .and_then(Value::as_str)
                .filter(|text| !text.is_empty())
            {
                result.has_block = true;
                if scan_text && result.first_text.is_none() {
                    result.first_text = Some(text.to_string());
                }
            }
        }
        "reasoning" => {
            if object
                .get("text")
                .or_else(|| object.get("reasoning"))
                .and_then(Value::as_str)
                .is_some_and(|text| !text.is_empty())
            {
                result.has_block = true;
            }
        }
        "tool-call" | "tool_call" | "toolCall" => {
            *tools += 1;
            result.has_block = true;
        }
        "image" => {
            scan_attachment_image(item, root, state);
            result.has_block = true;
        }
        "tool-result" | "tool_result" | "toolResult" => {
            result.has_block = true;
        }
        other if !other.is_empty() => {
            result.has_block = true;
        }
        _ => {
            if let Some(text) = object
                .get("text")
                .and_then(Value::as_str)
                .filter(|text| !text.is_empty())
            {
                result.has_block = true;
                if scan_text && result.first_text.is_none() {
                    result.first_text = Some(text.to_string());
                }
            }
        }
    }
}

fn scan_content(
    content: &Value,
    root: &Path,
    state: &mut DshAttachmentScan,
    tools: &mut usize,
    scan_text: bool,
) -> DshContentScan {
    let mut result = DshContentScan::default();
    match content {
        Value::String(text) if !text.is_empty() => {
            result.has_block = true;
            if scan_text {
                result.first_text = Some(text.clone());
            }
        }
        Value::Array(items) => {
            for item in items {
                scan_content_item(item, root, state, tools, scan_text, &mut result);
            }
        }
        Value::Object(_) => {
            scan_content_item(content, root, state, tools, scan_text, &mut result);
        }
        _ => {}
    }
    result
}

fn scan_message_content(
    message: &Value,
    root: &Path,
    state: &mut DshAttachmentScan,
    tools: &mut usize,
    scan_text: bool,
) -> DshContentScan {
    scan_content(
        message.get("content").unwrap_or(&Value::Null),
        root,
        state,
        tools,
        scan_text,
    )
}

fn parse_dsh_summary(
    root: &Path,
    file: &DshSessionFile,
) -> Result<(SessionSummary, Vec<Diagnostic>), AdapterError> {
    let DecodedDshFile {
        values,
        line_errors,
        tail_warning,
        session_id,
        cwd,
        created_at,
    } = decode_dsh_records(file)?;
    let mut last_timestamp = created_at;
    let mut latest_title: Option<String> = None;
    let mut model: Option<String> = None;
    let mut attachment_scan = DshAttachmentScan::default();
    let mut tools_count = 0usize;
    let mut turns = 0usize;
    let mut skipped_system = 0usize;
    let mut skipped_developer = 0usize;
    let mut first_user_node_seen = false;
    let mut first_user_text: Option<String> = None;

    for event in values.iter().skip(1) {
        if let Some(timestamp) = parse_timestamp(event.get("time")) {
            last_timestamp = Some(timestamp);
        }
        let event_type = event
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default();
        match event_type {
            "session/title" => {
                if let Some(title) = event
                    .get("data")
                    .and_then(|data| data.get("title"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|title| !title.is_empty())
                {
                    latest_title = Some(title.to_string());
                }
            }
            "request/context" => {
                if let Some(value) = event
                    .get("data")
                    .and_then(|data| data.get("model"))
                    .and_then(Value::as_str)
                    .filter(|value| !value.is_empty())
                {
                    model = Some(value.to_string());
                }
            }
            "turn/start" => turns += 1,
            "user/message" => {
                if let Some(message) = event.get("data") {
                    let found = scan_message_content(
                        message,
                        root,
                        &mut attachment_scan,
                        &mut tools_count,
                        !first_user_node_seen,
                    );
                    if !first_user_node_seen && found.has_block {
                        first_user_node_seen = true;
                        first_user_text = found.first_text;
                    }
                }
            }
            "assistant/message" => {
                if let Some(message) = event.get("data").and_then(|data| data.get("message")) {
                    if let Some(value) = message
                        .get("source")
                        .and_then(|source| source.get("model"))
                        .and_then(Value::as_str)
                        .filter(|value| !value.is_empty())
                    {
                        model = Some(value.to_string());
                    }
                    scan_message_content(
                        message,
                        root,
                        &mut attachment_scan,
                        &mut tools_count,
                        false,
                    );
                }
            }
            "tool/result" => {
                if let Some(message) = event.get("data").and_then(|data| data.get("message")) {
                    scan_message_content(
                        message,
                        root,
                        &mut attachment_scan,
                        &mut tools_count,
                        false,
                    );
                }
            }
            "system/message" => skipped_system += 1,
            "developer/message" => skipped_developer += 1,
            _ => {}
        }
    }

    let title = latest_title
        .or_else(|| {
            first_user_text
                .as_deref()
                .map(|text| short_text(text, 80))
                .filter(|text| !text.is_empty())
        })
        .unwrap_or_else(|| "未命名 DSH 会话".to_string());
    let updated_at = last_timestamp.or_else(|| crate::util::modified_time(&file.path));
    let size_bytes = fs::metadata(&file.path).map(|meta| meta.len()).unwrap_or(0);

    let mut diagnostics = Vec::new();
    for error in line_errors.iter().take(20) {
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            code: "dsh_invalid_json_line".into(),
            message: format!("{}: {error}", file.path.display()),
        });
    }
    if let Some(warning) = tail_warning {
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            code: "dsh_truncated_zstd_tail".into(),
            message: warning,
        });
    }
    if skipped_system + skipped_developer > 0 {
        diagnostics.push(Diagnostic {
            severity: Severity::Info,
            code: "dsh_skipped_setup_messages".into(),
            message: format!(
                "{}: skipped {} system and {} developer message(s); the raw DSH session log is preserved.",
                file.path.display(),
                skipped_system,
                skipped_developer
            ),
        });
    }
    if attachment_scan.missing > 0 {
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            code: "dsh_attachment_missing".into(),
            message: format!(
                "{}: {} referenced DSH image attachment(s) are missing from the attachment store.",
                file.path.display(),
                attachment_scan.missing
            ),
        });
    }
    if attachment_scan.unresolved > 0 {
        diagnostics.push(Diagnostic {
            severity: Severity::Warning,
            code: "dsh_attachment_unresolved".into(),
            message: format!(
                "{}: {} DSH image attachment(s) have no resolvable sha256 attachment id.",
                file.path.display(),
                attachment_scan.unresolved
            ),
        });
    }

    let summary = SessionSummary {
        id: session_id,
        agent: AgentId::DeepSeekHarness,
        title,
        cwd,
        path: file.path.clone(),
        updated_at,
        size_bytes,
        turns,
        tools: tools_count,
        model,
        subagents: 0,
        attachments: attachment_scan.count,
        surfaces: vec!["DeepSeek Harness".to_string()],
    };
    Ok((summary, diagnostics))
}

fn build_capture(
    mut parsed: ParsedDsh,
    file: &DshSessionFile,
    profile: &SourceProfile,
) -> Result<SessionCapture, AdapterError> {
    let main_relative = relative_native_path(&profile.root, &file.path);
    let main_bytes = fs::read(&file.path)?;
    let mut native_files = vec![NativeFile::new(
        main_relative,
        main_bytes,
        NativeFileRole::MainTranscript,
    )];
    if !parsed.import_jsonl.is_empty() {
        let mut import_native = NativeFile::new(
            "dsh-sessionrelay/import.jsonl",
            parsed.import_jsonl.clone(),
            NativeFileRole::Other,
        );
        import_native.media_type = Some("application/jsonl".into());
        native_files.push(import_native);
    }
    let mut diagnostics = Vec::new();
    for attachment in &parsed.canonical.attachments {
        let Some(relative) = &attachment.native_ref else {
            continue;
        };
        let attachment_path = profile.root.join(relative);
        match fs::read(&attachment_path) {
            Ok(bytes) => {
                let mut native = NativeFile::new(relative, bytes, NativeFileRole::Attachment);
                native.media_type = attachment.mime.clone();
                native_files.push(native);
            }
            Err(error) => diagnostics.push(Diagnostic {
                severity: Severity::Warning,
                code: "dsh_attachment_read_failed".into(),
                message: format!(
                    "unable to read DSH attachment {}: {error}",
                    attachment_path.display()
                ),
            }),
        }
    }
    parsed.canonical.diagnostics.extend(diagnostics);
    Ok(SessionCapture {
        summary: parsed.summary,
        canonical: parsed.canonical,
        native_files,
    })
}

impl AgentAdapter for DshAdapter {
    fn agent(&self) -> AgentId {
        AgentId::DeepSeekHarness
    }

    fn discover(&self, ctx: &DiscoveryContext) -> Vec<SourceProfile> {
        let root = resolve_root(ctx);
        if sessions_root(&root).is_dir() {
            vec![SourceProfile {
                agent: AgentId::DeepSeekHarness,
                root,
                store_kind: StoreKind::JsonlTree,
                label: "DeepSeek Harness".into(),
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
            parallel_map(&files, |file| {
                match parse_dsh_summary(&profile.root, file) {
                    Ok((summary, diagnostics)) => Ok((
                        summary,
                        diagnostics
                            .into_iter()
                            .filter(|diagnostic| diagnostic.severity != Severity::Info)
                            .collect(),
                    )),
                    Err(AdapterError::Unsupported(message)) => Err(Diagnostic {
                        severity: Severity::Warning,
                        code: "dsh_unsupported_format".into(),
                        message,
                    }),
                    Err(error) => Err(Diagnostic {
                        severity: Severity::Warning,
                        code: "dsh_scan_failed".into(),
                        message: format!("{}: {error}", file.path.display()),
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
        let files = session_files(&profile.root);
        if let Some(file) = files.iter().find(|file| {
            file.path
                .parent()
                .and_then(Path::file_name)
                .and_then(|name| name.to_str())
                == Some(session_id)
        }) {
            let parsed = parse_dsh_file(&profile.root, file)?;
            return build_capture(parsed, file, profile);
        }
        for file in &files {
            let parsed = match parse_dsh_file(&profile.root, file) {
                Ok(parsed) => parsed,
                Err(AdapterError::NotFound(_)) => continue,
                Err(_) => continue,
            };
            if parsed.canonical.session.native_id == session_id {
                return build_capture(parsed, file, profile);
            }
        }
        Err(AdapterError::NotFound(session_id.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;
    use tempfile::tempdir;

    fn frame(value: &Value) -> Vec<u8> {
        let line = serde_json::to_string(value).unwrap() + "\n";
        zstd::stream::encode_all(line.as_bytes(), 0).unwrap()
    }

    fn fixture_header(session_id: &str, cwd: &str, created_at: i64) -> Value {
        json!({
            "type": "session",
            "version": 4,
            "id": session_id,
            "createdAt": created_at,
            "cwd": cwd,
            "isSeeded": false,
            "delegationDepth": 0,
            "agentPreset": "standard"
        })
    }

    fn write_session(
        root: &Path,
        workspace: &str,
        session_dir_name: &str,
        values: &[Value],
    ) -> PathBuf {
        let directory = root.join("sessions").join(workspace).join(session_dir_name);
        fs::create_dir_all(&directory).unwrap();
        let mut bytes = Vec::new();
        for value in values {
            bytes.extend(frame(value));
        }
        let path = directory.join(format!("session.v{DSH_FORMAT_VERSION}.jsonl.zstd"));
        fs::write(&path, bytes).unwrap();
        path
    }

    fn write_fixture(root: &Path) -> (PathBuf, String) {
        let session_id = "session-dsh-fixture";
        let cwd = "C:\\work\\dsh-demo";
        let hash = "a".repeat(64);
        let attachment_relative = format!("attachments/v1/objects/{}/{}", &hash[..2], hash);
        let attachment_path = root.join(&attachment_relative);
        fs::create_dir_all(attachment_path.parent().unwrap()).unwrap();
        fs::write(&attachment_path, b"PNG!").unwrap();

        let values = vec![
            fixture_header(session_id, cwd, 1_760_000_000_000),
            json!({
                "type": "session/title",
                "seq": 0,
                "time": 1_760_000_000_100i64,
                "data": {"title": "旧标题", "messageSeqs": [2], "source": {"kind": "fallback"}}
            }),
            json!({
                "type": "turn/start",
                "seq": 1,
                "time": 1_760_000_000_200i64,
                "data": {"turn": 1}
            }),
            json!({
                "type": "user/message",
                "seq": 2,
                "time": 1_760_000_000_300i64,
                "data": {
                    "id": "user-message-1",
                    "role": "user",
                    "source": {"kind": "user"},
                    "content": [
                        {"type": "text", "text": "把发布脚本改成可回滚"},
                        {
                            "type": "image",
                            "attachment": {
                                "attachmentId": format!("sha256:{hash}"),
                                "mediaType": "image/png",
                                "width": 16,
                                "height": 16,
                                "bytes": 4,
                                "name": "release.png"
                            }
                        }
                    ]
                }
            }),
            json!({
                "type": "system/message",
                "seq": 3,
                "time": 1_760_000_000_400i64,
                "data": {
                    "turn": 1,
                    "step": 1,
                    "message": {
                        "id": "system-1",
                        "role": "system",
                        "source": {"kind": "system-prompt"},
                        "content": [{"type": "text", "text": "system prompt fixture"}]
                    }
                }
            }),
            json!({
                "type": "assistant/message",
                "seq": 4,
                "time": 1_760_000_000_500i64,
                "data": {
                    "turn": 1,
                    "step": 1,
                    "message": {
                        "id": "assistant-1",
                        "role": "assistant",
                        "source": {
                            "kind": "provider",
                            "provider": "deepseek",
                            "model": "deepseek-v4"
                        },
                        "content": [
                            {"type": "reasoning", "text": "先检查现有脚本"},
                            {"type": "text", "text": "我先检查 release.ps1。"},
                            {
                                "type": "tool-call",
                                "id": "tool-call-1",
                                "name": "read",
                                "arguments": "{\"path\":\"scripts/release.ps1\"}"
                            }
                        ]
                    },
                    "usage": {"totalTokens": 123}
                }
            }),
            json!({
                "type": "tool/result",
                "seq": 5,
                "time": 1_760_000_000_600i64,
                "data": {
                    "turn": 1,
                    "step": 1,
                    "message": {
                        "id": "tool-result-1",
                        "role": "tool",
                        "source": {"kind": "tool", "callId": "tool-call-1"},
                        "toolCallId": "tool-call-1",
                        "isError": false,
                        "content": [{"type": "text", "text": "param([switch]$DryRun)"}]
                    }
                }
            }),
            json!({
                "type": "session/title",
                "seq": 6,
                "time": 1_760_000_000_700i64,
                "data": {
                    "title": "夹具：DSH 发布脚本",
                    "messageSeqs": [2],
                    "source": {"kind": "model"}
                }
            }),
        ];
        let path = write_session(root, "--C--work-dsh-demo--", session_id, &values);
        let attachment_relative = format!("attachments/v1/objects/{}/{}", &hash[..2], hash);
        (path, attachment_relative)
    }

    fn profile(root: &Path) -> SourceProfile {
        SourceProfile {
            agent: AgentId::DeepSeekHarness,
            root: root.to_path_buf(),
            store_kind: StoreKind::JsonlTree,
            label: "DeepSeek Harness".into(),
            readable: true,
            writable: false,
        }
    }

    fn context(root: &Path) -> DiscoveryContext {
        let mut context = DiscoveryContext::for_home(root.to_path_buf());
        context.overrides.deepseek_harness = Some(root.to_path_buf());
        context
    }

    #[test]
    fn discovers_and_scans_v4_dsh_session() {
        let dir = tempdir().unwrap();
        let (path, _) = write_fixture(dir.path());
        let adapter = DshAdapter;
        let profiles = adapter.discover(&context(dir.path()));
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0].root, dir.path());
        let result = adapter.scan(&profiles[0]);
        assert!(result.diagnostics.is_empty(), "{:?}", result.diagnostics);
        assert_eq!(result.sessions.len(), 1);
        let session = &result.sessions[0];
        assert_eq!(session.id, "session-dsh-fixture");
        assert_eq!(session.title, "夹具：DSH 发布脚本");
        assert_eq!(session.cwd.as_deref(), Some("C:\\work\\dsh-demo"));
        assert_eq!(session.turns, 1);
        assert_eq!(session.tools, 1);
        assert_eq!(session.attachments, 1);
        assert_eq!(session.model.as_deref(), Some("deepseek-v4"));
        assert_eq!(session.path, path);
        assert_eq!(
            session.updated_at.map(|value| value.timestamp_millis()),
            Some(1_760_000_000_700)
        );
    }

    #[test]
    fn capture_preserves_native_session_attachment_and_structure() {
        let dir = tempdir().unwrap();
        let (path, attachment_relative) = write_fixture(dir.path());
        let adapter = DshAdapter;
        let source = profile(dir.path());
        let capture = adapter.capture(&source, "session-dsh-fixture").unwrap();
        assert_eq!(capture.canonical.source.agent, AgentId::DeepSeekHarness);
        assert_eq!(
            capture.canonical.source.format_version.as_deref(),
            Some("4")
        );
        assert_eq!(capture.canonical.main_nodes().len(), 3);
        assert_eq!(capture.canonical.tool_call_count(), 1);
        assert_eq!(capture.canonical.attachments.len(), 1);
        let attachment = &capture.canonical.attachments[0];
        assert_eq!(attachment.id, format!("sha256:{}", "a".repeat(64)));
        assert_eq!(
            attachment.native_ref.as_deref(),
            Some(attachment_relative.as_str())
        );
        assert_eq!(attachment.size_bytes, Some(4));

        let nodes = capture.canonical.main_nodes();
        assert_eq!(nodes[0].role, Role::User);
        assert!(
            matches!(&nodes[0].blocks[0], Block::Text { text } if text == "把发布脚本改成可回滚")
        );
        assert!(matches!(&nodes[0].blocks[1], Block::Attachment { .. }));
        assert_eq!(nodes[1].role, Role::Assistant);
        assert!(matches!(&nodes[1].blocks[0], Block::Reasoning { .. }));
        assert!(
            matches!(&nodes[1].blocks[2], Block::ToolCall { call_id, name, input } if call_id == "tool-call-1" && name == "read" && input["path"] == "scripts/release.ps1")
        );
        assert_eq!(nodes[2].role, Role::Tool);
        assert!(
            matches!(&nodes[2].blocks[0], Block::ToolResult { call_id, content, is_error: false } if call_id == "tool-call-1" && content == "param([switch]$DryRun)")
        );

        assert_eq!(capture.native_files.len(), 3);
        assert_eq!(capture.native_files[0].role, NativeFileRole::MainTranscript);
        assert_eq!(capture.native_files[1].role, NativeFileRole::Other);
        assert_eq!(
            capture.native_files[1].path,
            "dsh-sessionrelay/import.jsonl"
        );
        assert_eq!(capture.native_files[2].role, NativeFileRole::Attachment);
        assert_eq!(capture.native_files[2].path, attachment_relative);
        assert_eq!(capture.native_files[0].bytes, fs::read(path).unwrap());
        let import_lines = String::from_utf8(capture.native_files[1].bytes.clone())
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(import_lines.len(), 8);
        assert_eq!(import_lines[0]["id"], "session-dsh-fixture");
        assert!(capture
            .canonical
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "dsh_skipped_setup_messages"));
    }

    #[test]
    fn includes_session_without_messages_with_fallback_title() {
        let dir = tempdir().unwrap();
        write_session(
            dir.path(),
            "--C--work-empty--",
            "session-dsh-empty",
            &[fixture_header(
                "session-dsh-empty",
                "C:\\work\\empty",
                1_760_000_000_000,
            )],
        );
        let adapter = DshAdapter;
        let result = adapter.scan(&profile(dir.path()));
        assert_eq!(result.sessions.len(), 1);
        assert_eq!(result.sessions[0].title, "未命名 DSH 会话");
        assert_eq!(result.sessions[0].turns, 0);
        assert_eq!(result.sessions[0].tools, 0);
    }

    #[test]
    fn skips_historical_format_with_explicit_diagnostic() {
        let dir = tempdir().unwrap();
        let directory = dir
            .path()
            .join("sessions")
            .join("--C--work-old--")
            .join("session-dsh-old");
        fs::create_dir_all(&directory).unwrap();
        let line = serde_json::to_string(&json!({
            "type": "session",
            "version": 3,
            "id": "session-dsh-old",
            "createdAt": 1_760_000_000_000i64,
            "cwd": "C:\\work\\old"
        }))
        .unwrap()
            + "\n";
        fs::write(
            directory.join("session.v3.jsonl.zstd"),
            zstd::stream::encode_all(line.as_bytes(), 0).unwrap(),
        )
        .unwrap();
        let adapter = DshAdapter;
        let result = adapter.scan(&profile(dir.path()));
        assert!(result.sessions.is_empty());
        assert!(result
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "dsh_unsupported_format"));
    }

    #[test]
    fn keeps_complete_prefix_from_torn_final_zstd_frame() {
        let dir = tempdir().unwrap();
        let values = vec![
            fixture_header("session-dsh-torn", "C:\\work\\torn", 1_760_000_000_000),
            json!({
                "type": "user/message",
                "seq": 0,
                "time": 1_760_000_000_100i64,
                "data": {
                    "id": "torn-user",
                    "role": "user",
                    "source": {"kind": "user"},
                    "content": [{"type": "text", "text": "截断尾部仍应保留"}]
                }
            }),
        ];
        let directory = dir
            .path()
            .join("sessions")
            .join("--C--work-torn--")
            .join("session-dsh-torn");
        fs::create_dir_all(&directory).unwrap();
        let mut bytes = Vec::new();
        for value in &values {
            bytes.extend(frame(value));
        }
        let mut torn = zstd::stream::encode_all(
            serde_json::to_string(&json!({
                "type": "session/title",
                "seq": 1,
                "time": 1_760_000_000_200i64,
                "data": {"title": "尾部标题", "messageSeqs": [0], "source": {"kind": "model"}}
            }))
            .unwrap()
            .as_bytes(),
            0,
        )
        .unwrap();
        torn.truncate(torn.len().saturating_sub(5));
        bytes.extend(torn);
        fs::write(directory.join("session.v4.jsonl.zstd"), bytes).unwrap();
        let adapter = DshAdapter;
        let result = adapter.scan(&profile(dir.path()));
        assert_eq!(result.sessions.len(), 1);
        assert!(result
            .diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code == "dsh_truncated_zstd_tail"));
        assert_eq!(result.sessions[0].title, "截断尾部仍应保留");
        assert_eq!(result.sessions[0].turns, 0);
    }
}
