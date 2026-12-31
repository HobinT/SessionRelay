use relay_agent_host::{
    read_agent_host_manifest, running_agent_host_processes, AgentHostExportOptions,
    AgentHostImportOptions, AgentHostImportReport, AgentHostPaths, AgentHostProjectSummary,
    AgentHostProjectTree, AgentHostStore,
};
use relay_core::{AgentId, DiscoveryContext, NativeFileRole};
use relay_engine::{Engine, ExportResult, ImportPlan, ImportReceipt, ScanReport};
use serde::Serialize;
use std::path::{Path, PathBuf};
use tauri::Manager;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SessionView {
    summary: relay_core::SessionSummary,
    canonical: relay_ir::CanonicalSession,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ExportView {
    archive_path: String,
    file_name: String,
    size_bytes: u64,
    title: String,
    session_id: String,
    agent: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct BackendScan {
    scan: ScanReport,
    supported_agents: Vec<String>,
}

#[derive(Debug, Serialize)]
struct ImportPackInfo {
    path: String,
    kind: String,
    format: String,
    title: String,
    sessions: usize,
    agent: Option<String>,
    source_project_path: Option<String>,
    source_project_exists: bool,
    visible_chats: usize,
    all_chats: usize,
    claude_transcripts: usize,
    warnings: Vec<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AgentHostProjectsView {
    projects: Vec<AgentHostProjectSummary>,
    schema_version: Option<i64>,
    code_root: String,
    code_user_dir: String,
    agent_session_data_dir: String,
    claude_home: String,
    db_path: String,
    state_db_path: String,
    running_processes: Vec<String>,
    error: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct AgentHostExportView {
    archive_path: String,
    file_name: String,
    size_bytes: u64,
    title: String,
    session_count: usize,
    visible_chat_count: usize,
    all_chat_count: usize,
    file_count: usize,
    total_file_bytes: u64,
    warnings: Vec<String>,
    include_external: bool,
}

fn context() -> DiscoveryContext {
    DiscoveryContext::from_env()
}

fn parse_agent(value: &str) -> Result<AgentId, String> {
    value.parse::<AgentId>().map_err(|error| error.to_string())
}

#[tauri::command]
fn native_scan() -> Result<BackendScan, String> {
    let engine = Engine::new();
    let ctx = context();
    Ok(BackendScan {
        scan: engine.scan_all(&ctx),
        supported_agents: engine
            .supported_agents()
            .iter()
            .map(|agent| agent.as_str().to_string())
            .collect(),
    })
}

#[cfg(test)]
mod import_pack_tests {
    use super::*;
    use serde_json::json;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    fn write_pack(name: &str, manifest: &serde_json::Value) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!(
            "sessionrelay-pack-{}-{name}.relaypack",
            std::process::id()
        ));
        let file = std::fs::File::create(&path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        zip.start_file("manifest.json", SimpleFileOptions::default())
            .unwrap();
        zip.write_all(serde_json::to_string(manifest).unwrap().as_bytes())
            .unwrap();
        zip.finish().unwrap();
        path
    }

    #[test]
    fn detects_agent_host_claude_and_pi_packs() {
        let agent_host = write_pack(
            "agent-host",
            &json!({
                "format": "sessionrelay.agent-host/1",
                "created_at": "2026-12-29T00:00:00Z",
                "generator": "test",
                "project": {
                    "project": {
                        "project_path": "C:\\source\\demo",
                        "project_uri": null,
                        "title": "Demo Agent Host",
                        "session_count": 3,
                        "internal_session_count": 2,
                        "external_session_count": 1,
                        "visible_chat_count": 4,
                        "all_chat_count": 5
                    },
                    "sessions": []
                },
                "scope": {
                    "include_external": true,
                    "session_uris": [],
                    "visible_chat_count": 4,
                    "all_chat_count": 5
                },
                "source": {
                    "project_path": "C:\\source\\demo",
                    "project_uri": null,
                    "project_title": "Demo Agent Host",
                    "agent_host_user_version": 22
                },
                "files": [],
                "warnings": []
            }),
        );
        let info = import_pack_info(&agent_host).unwrap();
        assert_eq!(info.kind, "agent-host");
        assert_eq!(info.title, "Demo Agent Host");
        assert_eq!(info.sessions, 3);
        assert_eq!(info.visible_chats, 4);
        assert_eq!(info.all_chats, 5);
        assert_eq!(info.claude_transcripts, 0);

        let claude = write_pack(
            "claude",
            &json!({
                "format": "sessionrelay.archive/1",
                "created_at": "2026-12-29T00:00:00Z",
                "generator": "test",
                "sessions": [{
                    "agent": "claude-code",
                    "session_id": "s1",
                    "title": "Demo Claude",
                    "canonical_path": "canonical/0.json",
                    "native_files": [{
                        "path": "native/0/s1.jsonl",
                        "role": "main_transcript",
                        "media_type": null
                    }],
                    "diagnostics": []
                }],
                "files": []
            }),
        );
        let info = import_pack_info(&claude).unwrap();
        assert_eq!(info.kind, "claude");
        assert_eq!(info.title, "Demo Claude");
        assert_eq!(info.sessions, 1);
        assert_eq!(info.agent.as_deref(), Some("claude-code"));
        assert_eq!(info.claude_transcripts, 1);

        let pi = write_pack(
            "pi",
            &json!({
                "format": "sessionrelay.archive/1",
                "created_at": "2026-12-29T00:00:00Z",
                "generator": "test",
                "sessions": [{
                    "agent": "pi",
                    "session_id": "p1",
                    "title": "Demo Pi",
                    "canonical_path": "canonical/0.json",
                    "native_files": [{
                        "path": "native/0/demo/p1.jsonl",
                        "role": "main_transcript",
                        "media_type": null
                    }],
                    "diagnostics": []
                }],
                "files": []
            }),
        );
        let info = import_pack_info(&pi).unwrap();
        assert_eq!(info.kind, "pi");
        assert_eq!(info.title, "Demo Pi");
        assert_eq!(info.sessions, 1);
        assert_eq!(info.agent.as_deref(), Some("pi"));

        let _ = std::fs::remove_file(agent_host);
        let _ = std::fs::remove_file(claude);
        let _ = std::fs::remove_file(pi);
    }
}

#[tauri::command]
fn native_session(agent: String, id: String) -> Result<SessionView, String> {
    let agent = parse_agent(&agent)?;
    let engine = Engine::new();
    let capture = engine
        .capture(&context(), agent, &id)
        .map_err(|error| error.to_string())?;
    Ok(SessionView {
        summary: capture.summary,
        canonical: capture.canonical,
    })
}

#[tauri::command]
fn native_export(
    app: tauri::AppHandle,
    agent: String,
    id: String,
    file_name: Option<String>,
) -> Result<ExportView, String> {
    let agent = parse_agent(&agent)?;
    let engine = Engine::new();
    let path = export_directory(&app)?.join(safe_pack_name(file_name.as_deref(), agent, &id));
    let result: ExportResult = engine
        .export_session(&context(), agent, &id, &path)
        .map_err(|error| error.to_string())?;
    let file_size = std::fs::metadata(&path)
        .map(|metadata| metadata.len())
        .unwrap_or(result.size_bytes);
    Ok(export_view(&result, file_size))
}

#[tauri::command]
fn native_verify(path: String) -> Result<String, String> {
    let engine = Engine::new();
    let report = engine
        .verify_archive(&PathBuf::from(&path))
        .map_err(|error| error.to_string())?;
    Ok(format!(
        "OK · {} sessions · {} files verified",
        report.sessions, report.files_checked
    ))
}

fn import_pack_info(path: &Path) -> Result<ImportPackInfo, String> {
    if let Ok(manifest) = read_agent_host_manifest(path) {
        return Ok(ImportPackInfo {
            path: path.to_string_lossy().to_string(),
            kind: "agent-host".into(),
            format: manifest.format,
            title: manifest.source.project_title,
            sessions: manifest.project.project.session_count,
            agent: None,
            source_project_path: Some(manifest.source.project_path.to_string_lossy().to_string()),
            source_project_exists: manifest.source.project_path.is_dir(),
            visible_chats: manifest.scope.visible_chat_count,
            all_chats: manifest.scope.all_chat_count,
            claude_transcripts: manifest
                .files
                .iter()
                .filter(|file| file.kind == "claude_transcript")
                .count(),
            warnings: manifest.warnings,
        });
    }
    let engine = Engine::new();
    let manifest = engine.inspect_archive(path).map_err(|error| {
        format!("无法识别这个导入包：{error}。目前支持 Claude Code / Pi 会话包和 VS Code Agent Host 项目包。")
    })?;
    let find_main = |agent: AgentId| {
        manifest.sessions.iter().find(|session| {
            session.agent == agent
                && session
                    .native_files
                    .iter()
                    .any(|file| file.role == NativeFileRole::MainTranscript)
        })
    };
    let (kind, session) = find_main(AgentId::ClaudeCode)
        .map(|session| ("claude", session))
        .or_else(|| find_main(AgentId::Pi).map(|session| ("pi", session)))
        .ok_or_else(|| {
            if find_main(AgentId::Codex).is_some() {
                "已识别为 Codex 会话包：Codex 目前支持扫描与导出，L0 导入将在后续版本接入。"
                    .to_string()
            } else {
                "已识别为会话包，但其中没有可恢复的 Claude Code 或 Pi 转录；当前桌面版仅支持 Claude Code / Pi 单会话 L0 导入。"
                    .to_string()
            }
        })?;
    Ok(ImportPackInfo {
        path: path.to_string_lossy().to_string(),
        kind: kind.into(),
        format: manifest.format,
        title: session.title.clone(),
        sessions: manifest.sessions.len(),
        agent: Some(session.agent.as_str().to_string()),
        source_project_path: None,
        source_project_exists: false,
        visible_chats: 0,
        all_chats: 0,
        claude_transcripts: manifest
            .sessions
            .iter()
            .filter(|session| {
                session
                    .native_files
                    .iter()
                    .any(|file| file.role == NativeFileRole::MainTranscript)
            })
            .count(),
        warnings: Vec::new(),
    })
}

fn default_import_dialog_dir() -> Option<std::path::PathBuf> {
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))?;
    let directory = std::path::PathBuf::from(home)
        .join("Documents")
        .join("SessionRelay")
        .join("exports");
    directory.is_dir().then_some(directory)
}

#[tauri::command]
fn native_pick_import_pack() -> Result<Option<String>, String> {
    let mut dialog = rfd::FileDialog::new()
        .set_title("选择 .relaypack 导入包")
        .add_filter("SessionRelay 导入包 (*.relaypack)", &["relaypack"])
        .add_filter("所有文件", &["*"]);
    if let Some(directory) = default_import_dialog_dir() {
        dialog = dialog.set_directory(directory);
    }
    Ok(dialog
        .pick_file()
        .map(|path| path.to_string_lossy().to_string()))
}

#[tauri::command]
fn native_pick_folder(start_dir: Option<String>) -> Result<Option<String>, String> {
    let mut dialog = rfd::FileDialog::new().set_title("选择目标项目文件夹");
    if let Some(start_dir) = start_dir {
        let path = PathBuf::from(start_dir);
        if path.is_dir() {
            dialog = dialog.set_directory(path);
        }
    }
    Ok(dialog
        .pick_folder()
        .map(|path| path.to_string_lossy().to_string()))
}

#[tauri::command]
fn native_import_pack_info(pack_path: String) -> Result<ImportPackInfo, String> {
    import_pack_info(&PathBuf::from(pack_path))
}

#[tauri::command]
fn native_claude_import_plan(
    pack_path: String,
    force: Option<bool>,
) -> Result<ImportPlan, String> {
    let engine = Engine::new();
    engine
        .plan_claude_import(
            &PathBuf::from(pack_path),
            &context(),
            force.unwrap_or(false),
        )
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn native_claude_import_apply(
    pack_path: String,
    force: Option<bool>,
) -> Result<ImportReceipt, String> {
    let engine = Engine::new();
    let plan = engine
        .plan_claude_import(
            &PathBuf::from(pack_path),
            &context(),
            force.unwrap_or(false),
        )
        .map_err(|error| error.to_string())?;
    if !plan.can_apply {
        return Err(format!(
            "目标位置已有 {} 个同名文件；请勾选“备份后覆盖”并重新预演。",
            plan.conflicts.len()
        ));
    }
    engine
        .apply_claude_import(&plan)
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn native_pi_import_plan(pack_path: String, force: Option<bool>) -> Result<ImportPlan, String> {
    let engine = Engine::new();
    engine
        .plan_pi_import(
            &PathBuf::from(pack_path),
            &context(),
            force.unwrap_or(false),
        )
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn native_pi_import_apply(pack_path: String, force: Option<bool>) -> Result<ImportReceipt, String> {
    let engine = Engine::new();
    let plan = engine
        .plan_pi_import(
            &PathBuf::from(pack_path),
            &context(),
            force.unwrap_or(false),
        )
        .map_err(|error| error.to_string())?;
    if !plan.can_apply {
        return Err(format!(
            "目标位置已有 {} 个同名文件；请勾选“备份后覆盖”并重新预演。",
            plan.conflicts.len()
        ));
    }
    engine
        .apply_pi_import(&plan)
        .map_err(|error| error.to_string())
}

fn agent_host_store() -> AgentHostStore {
    AgentHostStore::new(AgentHostPaths::from_env())
}

#[tauri::command]
fn native_agent_host_projects() -> AgentHostProjectsView {
    let paths = AgentHostPaths::from_env();
    let store = AgentHostStore::new(paths.clone());
    let schema_version = store.schema_version().ok();
    let (projects, error) = match store.list_projects() {
        Ok(projects) => (projects, None),
        Err(error) => (Vec::new(), Some(error.to_string())),
    };
    AgentHostProjectsView {
        projects,
        schema_version,
        code_root: paths.code_root.to_string_lossy().to_string(),
        code_user_dir: paths.code_user_dir.to_string_lossy().to_string(),
        agent_session_data_dir: paths.agent_session_data_dir.to_string_lossy().to_string(),
        claude_home: paths.claude_home.to_string_lossy().to_string(),
        db_path: paths.agent_host_db().to_string_lossy().to_string(),
        state_db_path: paths.global_state_db().to_string_lossy().to_string(),
        running_processes: running_agent_host_processes(),
        error,
    }
}

#[tauri::command]
fn native_agent_host_tree(project: String) -> Result<AgentHostProjectTree, String> {
    agent_host_store()
        .project_tree_for(&project)
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn native_agent_host_export(
    app: tauri::AppHandle,
    project: String,
    include_external: Option<bool>,
    file_name: Option<String>,
) -> Result<AgentHostExportView, String> {
    let store = agent_host_store();
    let tree = store
        .project_tree_for(&project)
        .map_err(|error| error.to_string())?;
    let directory = export_directory(&app)?;
    std::fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    let include_external = include_external.unwrap_or(false);
    let title = tree.project.title.clone();
    let base_name = file_name
        .as_deref()
        .map(|value| sanitize_pack_base(value))
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| format!("agent-host-{}", sanitize_pack_base(&title)));
    let name = format!(
        "{}-{}.agent-host.relaypack",
        base_name.trim_end_matches("-"),
        chrono::Utc::now().format("%Y%m%d-%H%M%S")
    );
    let output = unique_path(&directory.join(&name));
    let report = store
        .export_project(
            &project,
            &output,
            &AgentHostExportOptions { include_external },
        )
        .map_err(|error| error.to_string())?;
    let size_bytes = std::fs::metadata(&output)
        .map(|metadata| metadata.len())
        .unwrap_or(report.archive_bytes);
    let archive_path = report.output.to_string_lossy().to_string();
    let final_name = report
        .output
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| name.clone());
    Ok(AgentHostExportView {
        archive_path,
        file_name: final_name,
        size_bytes,
        title,
        session_count: report.session_count,
        visible_chat_count: report.visible_chat_count,
        all_chat_count: report.all_chat_count,
        file_count: report.file_count,
        total_file_bytes: report.total_file_bytes,
        warnings: report.warnings,
        include_external,
    })
}

#[tauri::command]
fn native_agent_host_import_plan(
    pack_path: String,
    target_project: String,
) -> Result<AgentHostImportReport, String> {
    agent_host_store()
        .import_project(
            &PathBuf::from(pack_path),
            &AgentHostImportOptions {
                target_project_path: PathBuf::from(target_project),
                apply: false,
                backup_root: None,
            },
        )
        .map_err(|error| error.to_string())
}

#[tauri::command]
fn native_agent_host_import_apply(
    pack_path: String,
    target_project: String,
) -> Result<AgentHostImportReport, String> {
    let processes = running_agent_host_processes();
    if !processes.is_empty() {
        return Err(format!(
            "VS Code / Agent Host 仍在运行（{}）。请先完全关闭 VS Code 和 copilot-runtime，再重试；本次没有写入任何文件。",
            processes.join(", ")
        ));
    }
    agent_host_store()
        .import_project(
            &PathBuf::from(pack_path),
            &AgentHostImportOptions {
                target_project_path: PathBuf::from(target_project),
                apply: true,
                backup_root: None,
            },
        )
        .map_err(|error| error.to_string())
}

fn sanitize_pack_base(value: &str) -> String {
    let mut result = String::new();
    for character in value.chars() {
        if character.is_alphanumeric() || matches!(character, '-' | '_' | '.') {
            result.push(character);
        } else if !result.ends_with('-') {
            result.push('-');
        }
    }
    result.trim_matches('-').to_string()
}

fn unique_path(path: &Path) -> PathBuf {
    if !path.exists() {
        return path.to_path_buf();
    }
    let stem = path
        .file_stem()
        .map(|value| value.to_string_lossy().to_string())
        .unwrap_or_else(|| "agent-host".to_string());
    let extension = path
        .extension()
        .map(|value| value.to_string_lossy().to_string())
        .unwrap_or_default();
    let parent = path.parent().map(Path::to_path_buf).unwrap_or_default();
    let mut index = 1usize;
    loop {
        let candidate_name = if extension.is_empty() {
            format!("{stem}-{index}")
        } else {
            format!("{stem}-{index}.{extension}")
        };
        let candidate = parent.join(candidate_name);
        if !candidate.exists() {
            return candidate;
        }
        index += 1;
    }
}

#[tauri::command]
fn window_minimize(window: tauri::Window) -> Result<(), String> {
    window.minimize().map_err(|error| error.to_string())
}

#[tauri::command]
fn window_toggle_maximize(window: tauri::Window) -> Result<(), String> {
    if window.is_maximized().map_err(|error| error.to_string())? {
        window.unmaximize().map_err(|error| error.to_string())
    } else {
        window.maximize().map_err(|error| error.to_string())
    }
}

#[tauri::command]
fn window_close(window: tauri::Window) -> Result<(), String> {
    window.close().map_err(|error| error.to_string())
}

#[tauri::command]
fn window_drag(window: tauri::Window) -> Result<(), String> {
    window.start_dragging().map_err(|error| error.to_string())
}

fn export_directory(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    let base = app
        .path()
        .document_dir()
        .or_else(|_| app.path().app_data_dir())
        .map_err(|error| error.to_string())?;
    Ok(base.join("SessionRelay").join("exports"))
}

fn safe_pack_name(requested: Option<&str>, agent: AgentId, id: &str) -> String {
    let raw = requested.unwrap_or("");
    let mut name = raw
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.') {
                character
            } else {
                '-'
            }
        })
        .collect::<String>();
    name = name.trim_matches('-').to_string();
    if name.is_empty() {
        name = format!("{}-{}", agent.as_str(), id);
    }
    if !name.ends_with(".relaypack") {
        name.push_str(".relaypack");
    }
    name
}

fn export_view(result: &ExportResult, size_bytes: u64) -> ExportView {
    ExportView {
        archive_path: result.archive_path.to_string_lossy().to_string(),
        file_name: result
            .archive_path
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| "session.relaypack".into()),
        size_bytes,
        title: result.title.clone(),
        session_id: result.session_id.clone(),
        agent: result.agent.as_str().to_string(),
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            native_scan,
            native_session,
            native_export,
            native_verify,
            native_pick_import_pack,
            native_pick_folder,
            native_import_pack_info,
            native_claude_import_plan,
            native_claude_import_apply,
            native_pi_import_plan,
            native_pi_import_apply,
            native_agent_host_projects,
            native_agent_host_tree,
            native_agent_host_export,
            native_agent_host_import_plan,
            native_agent_host_import_apply,
            window_minimize,
            window_toggle_maximize,
            window_close,
            window_drag
        ])
        .run(tauri::generate_context!())
        .expect("error while running SessionRelay");
}
