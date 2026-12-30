use chrono::Utc;
use relay_adapters::claude::{encode_project_dir, ClaudeAdapter};
use relay_adapters::pi::{self, PiAdapter};
use relay_adapters::{
    built_in_adapters, AdapterError, AgentAdapter, SessionCapture,
};
use relay_archive::{
    load_pack, read_canonical, read_manifest, verify_pack, write_pack, write_project_pack,
    ArchiveError, SessionPack, VerificationReport,
};
use relay_core::{
    AgentId, DiscoveryContext, NativeFileRole, ProjectDescriptor, ProjectSummary, SessionSummary,
    SourceProfile, StoreKind,
};
use relay_ir::{Diagnostic, HandoffOptions, Severity};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum EngineError {
    #[error(transparent)]
    Adapter(#[from] AdapterError),
    #[error(transparent)]
    Archive(#[from] ArchiveError),
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("unsupported: {0}")]
    Unsupported(String),
    #[error("conflict: {0}")]
    Conflict(String),
    #[error("invalid archive: {0}")]
    InvalidArchive(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScanReport {
    pub sessions: Vec<SessionSummary>,
    pub profiles: Vec<SourceProfile>,
    pub diagnostics: Vec<Diagnostic>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportResult {
    pub archive_path: PathBuf,
    pub agent: AgentId,
    pub session_id: String,
    pub title: String,
    pub size_bytes: u64,
    pub sessions: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectExportResult {
    pub archive_path: PathBuf,
    pub agent: AgentId,
    pub project: ProjectDescriptor,
    pub sessions: usize,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportOperation {
    pub archive_path: String,
    pub target_path: PathBuf,
    pub role: NativeFileRole,
    pub backup_path: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportPlan {
    pub archive: PathBuf,
    pub archive_session_index: usize,
    pub target_agent: AgentId,
    pub target_root: PathBuf,
    pub source_session_id: String,
    pub title: String,
    pub method: String,
    pub cwd: String,
    pub operations: Vec<ImportOperation>,
    pub conflicts: Vec<PathBuf>,
    pub force: bool,
    pub can_apply: bool,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportReceipt {
    pub target_agent: AgentId,
    pub target_root: PathBuf,
    pub session_id: String,
    pub target_path: PathBuf,
    pub files_written: usize,
    pub backups: Vec<PathBuf>,
    pub verified: bool,
}

pub struct Engine {
    adapters: Vec<Box<dyn AgentAdapter>>,
}

impl Default for Engine {
    fn default() -> Self {
        Self::new()
    }
}

impl Engine {
    pub fn new() -> Self {
        Self {
            adapters: built_in_adapters(),
        }
    }

    pub fn supported_agents(&self) -> Vec<AgentId> {
        self.adapters.iter().map(|adapter| adapter.agent()).collect()
    }

    pub fn discover_profiles(&self, ctx: &DiscoveryContext) -> Vec<SourceProfile> {
        let mut profiles = Vec::new();
        for adapter in &self.adapters {
            profiles.extend(adapter.discover(ctx));
        }
        profiles
    }

    pub fn scan_all(&self, ctx: &DiscoveryContext) -> ScanReport {
        let mut profiles = Vec::new();
        let mut sessions = Vec::new();
        let mut diagnostics = Vec::new();
        for adapter in &self.adapters {
            for profile in adapter.discover(ctx) {
                let result = adapter.scan(&profile);
                sessions.extend(result.sessions);
                diagnostics.extend(result.diagnostics);
                profiles.push(profile);
            }
        }
        sessions.sort_by(|left, right| {
            right
                .updated_at
                .cmp(&left.updated_at)
                .then_with(|| left.agent.as_str().cmp(right.agent.as_str()))
                .then_with(|| left.title.cmp(&right.title))
        });
        ScanReport {
            sessions,
            profiles,
            diagnostics,
        }
    }

    pub fn scan_agent(&self, ctx: &DiscoveryContext, agent: AgentId) -> ScanReport {
        let Some(adapter) = self.adapters.iter().find(|adapter| adapter.agent() == agent) else {
            return ScanReport {
                sessions: Vec::new(),
                profiles: Vec::new(),
                diagnostics: vec![Diagnostic {
                    severity: Severity::Warning,
                    code: "adapter_not_available".into(),
                    message: format!("No read adapter is implemented for {agent}."),
                }],
            };
        };
        let mut profiles = Vec::new();
        let mut sessions = Vec::new();
        let mut diagnostics = Vec::new();
        for profile in adapter.discover(ctx) {
            let result = adapter.scan(&profile);
            sessions.extend(result.sessions);
            diagnostics.extend(result.diagnostics);
            profiles.push(profile);
        }
        ScanReport {
            sessions,
            profiles,
            diagnostics,
        }
    }

    /// Group scanned sessions into source projects by their recorded working
    /// directory. Sessions without a directory are intentionally left for
    /// single-session workflows.
    pub fn list_projects(
        &self,
        ctx: &DiscoveryContext,
        agent_filter: Option<AgentId>,
    ) -> Vec<ProjectSummary> {
        let report = match agent_filter {
            Some(agent) => self.scan_agent(ctx, agent),
            None => self.scan_all(ctx),
        };
        let mut projects: HashMap<String, ProjectSummary> = HashMap::new();
        for session in report.sessions {
            let Some(cwd) = session
                .cwd
                .as_deref()
                .map(str::trim)
                .filter(|cwd| !cwd.is_empty())
            else {
                continue;
            };
            let key = format!("{}\u{1f}{cwd}", session.agent.as_str());
            let entry = projects.entry(key).or_insert_with(|| ProjectSummary {
                agent: session.agent,
                title: project_title(cwd),
                path: Some(cwd.to_string()),
                session_count: 0,
                updated_at: None,
                size_bytes: 0,
            });
            entry.session_count += 1;
            entry.size_bytes = entry.size_bytes.saturating_add(session.size_bytes);
            if session.updated_at > entry.updated_at {
                entry.updated_at = session.updated_at;
            }
        }
        let mut projects: Vec<ProjectSummary> = projects.into_values().collect();
        projects.sort_by(|left, right| {
            right
                .updated_at
                .cmp(&left.updated_at)
                .then_with(|| left.agent.as_str().cmp(right.agent.as_str()))
                .then_with(|| left.title.cmp(&right.title))
        });
        projects
    }

    /// Export every session that belongs to one source project. The project
    /// descriptor and per-session native files preserve the source hierarchy
    /// inside one multi-session `.relaypack`.
    pub fn export_project(
        &self,
        ctx: &DiscoveryContext,
        agent: AgentId,
        project_path: &str,
        dest: &Path,
    ) -> Result<ProjectExportResult, EngineError> {
        let report = self.scan_agent(ctx, agent);
        let matching: Vec<SessionSummary> = report
            .sessions
            .into_iter()
            .filter(|session| session.cwd.as_deref() == Some(project_path))
            .collect();
        if matching.is_empty() {
            return Err(EngineError::NotFound(format!(
                "{agent} project {project_path}"
            )));
        }

        let mut seen = HashSet::new();
        let mut captures: Vec<SessionCapture> = Vec::new();
        for session in matching {
            if !seen.insert(session.id.clone()) {
                continue;
            }
            captures.push(self.capture(ctx, agent, &session.id)?);
        }
        captures.sort_by(|left, right| {
            left.canonical
                .session
                .created_at
                .cmp(&right.canonical.session.created_at)
                .then_with(|| left.summary.id.cmp(&right.summary.id))
        });

        let packs: Vec<SessionPack<'_>> = captures
            .iter()
            .map(|capture| SessionPack {
                canonical: &capture.canonical,
                native_files: &capture.native_files,
            })
            .collect();
        let project = ProjectDescriptor {
            agent,
            title: project_title(project_path),
            path: Some(project_path.to_string()),
        };
        let manifest = write_project_pack(
            dest,
            &packs,
            format!("sessionrelay/{}", env!("CARGO_PKG_VERSION")),
            project.clone(),
        )?;
        let size_bytes = manifest.files.iter().map(|file| file.size_bytes).sum();
        Ok(ProjectExportResult {
            archive_path: dest.to_path_buf(),
            agent,
            project,
            sessions: captures.len(),
            size_bytes,
        })
    }

    pub fn capture(
        &self,
        ctx: &DiscoveryContext,
        agent: AgentId,
        session_id: &str,
    ) -> Result<SessionCapture, EngineError> {
        let adapter = self
            .adapters
            .iter()
            .find(|adapter| adapter.agent() == agent)
            .ok_or_else(|| {
                EngineError::Unsupported(format!(
                    "No read adapter is implemented for {agent}."
                ))
            })?;
        let profiles = adapter.discover(ctx);
        if profiles.is_empty() {
            return Err(EngineError::NotFound(format!(
                "No storage location found for {agent}."
            )));
        }
        for profile in profiles {
            match adapter.capture(&profile, session_id) {
                Ok(capture) => return Ok(capture),
                Err(AdapterError::NotFound(_)) => continue,
                Err(error) => return Err(EngineError::Adapter(error)),
            }
        }
        Err(EngineError::NotFound(format!(
            "{agent} session {session_id}"
        )))
    }

    pub fn export_session(
        &self,
        ctx: &DiscoveryContext,
        agent: AgentId,
        session_id: &str,
        dest: &Path,
    ) -> Result<ExportResult, EngineError> {
        let capture = self.capture(ctx, agent, session_id)?;
        let manifest = write_pack(
            dest,
            &[SessionPack {
                canonical: &capture.canonical,
                native_files: &capture.native_files,
            }],
            format!("sessionrelay/{}", env!("CARGO_PKG_VERSION")),
        )?;
        let size_bytes = manifest.files.iter().map(|file| file.size_bytes).sum();
        Ok(ExportResult {
            archive_path: dest.to_path_buf(),
            agent,
            session_id: capture.summary.id.clone(),
            title: capture.summary.title.clone(),
            size_bytes,
            sessions: manifest.sessions.len(),
        })
    }

    pub fn handoff(
        &self,
        ctx: &DiscoveryContext,
        agent: AgentId,
        session_id: &str,
        target_name: &str,
        full_transcript: bool,
    ) -> Result<(SessionSummary, String), EngineError> {
        let capture = self.capture(ctx, agent, session_id)?;
        let text = capture.canonical.render_handoff(&HandoffOptions {
            target_name: target_name.to_string(),
            full_transcript,
            include_tools: true,
            include_tool_outputs: false,
        });
        Ok((capture.summary, text))
    }

    pub fn verify_archive(&self, path: &Path) -> Result<VerificationReport, EngineError> {
        Ok(verify_pack(path)?)
    }

    pub fn inspect_archive(&self, path: &Path) -> Result<relay_archive::ArchiveManifest, EngineError> {
        Ok(read_manifest(path)?)
    }

    pub fn plan_claude_import(
        &self,
        archive_path: &Path,
        ctx: &DiscoveryContext,
        force: bool,
    ) -> Result<ImportPlan, EngineError> {
        let manifest = read_manifest(archive_path)?;
        verify_pack(archive_path)?;

        let (session_index, manifest_session) = manifest
            .sessions
            .iter()
            .enumerate()
            .find(|(_, session)| {
                session.agent == AgentId::ClaudeCode
                    && session
                        .native_files
                        .iter()
                        .any(|file| file.role == NativeFileRole::MainTranscript)
            })
            .ok_or_else(|| {
                EngineError::Unsupported(
                    "This pack has no Claude Code session with a native transcript; L0 restore is unavailable."
                        .into(),
                )
            })?;
        let canonical = read_canonical(archive_path, &manifest_session.canonical_path)?;
        let cwd = canonical
            .session
            .workspaces
            .first()
            .filter(|value| !value.is_empty())
            .cloned()
            .ok_or_else(|| {
                EngineError::Unsupported(
                    "The Claude session has no recorded cwd, so its project directory cannot be reconstructed."
                        .into(),
                )
            })?;
        let target_root = claude_target_root(ctx);
        let project_dir = target_root
            .join("projects")
            .join(encode_project_dir(&cwd));
        let session_id = canonical.session.native_id.clone();
        if session_id.contains(['/', '\\']) || session_id.is_empty() {
            return Err(EngineError::Unsupported(
                "The Claude session id is not a safe file name.".into(),
            ));
        }

        let mut operations = Vec::new();
        let mut conflicts = Vec::new();
        for file in &manifest_session.native_files {
            let prefix = format!("native/{session_index}/");
            let relative = file.path.strip_prefix(&prefix).unwrap_or(&file.path);
            let target_path = match file.role {
                NativeFileRole::MainTranscript => project_dir.join(format!("{session_id}.jsonl")),
                NativeFileRole::SubagentTranscript => {
                    let name = subagent_tail(relative).ok_or_else(|| {
                        EngineError::InvalidArchive(format!(
                            "Cannot locate a subagent transcript path in {}",
                            file.path
                        ))
                    })?;
                    project_dir
                        .join(&session_id)
                        .join("subagents")
                        .join(name)
                }
                other => {
                    return Err(EngineError::Unsupported(format!(
                        "Unexpected native file role {other:?} for Claude L0 restore. The archive may be newer than this build."
                    )));
                }
            };
            let exists = target_path.exists();
            if exists {
                conflicts.push(target_path.clone());
            }
            operations.push(ImportOperation {
                archive_path: file.path.clone(),
                target_path,
                role: file.role,
                backup_path: None,
            });
        }

        if operations.is_empty() {
            return Err(EngineError::Unsupported(
                "The archive contains no restorable Claude native files.".into(),
            ));
        }
        let mut seen_targets = HashSet::new();
        for operation in &operations {
            if !seen_targets.insert(operation.target_path.clone()) {
                return Err(EngineError::InvalidArchive(format!(
                    "Two native files map to the same target path: {}",
                    operation.target_path.display()
                )));
            }
        }

        let can_apply = conflicts.is_empty() || force;
        if force {
            let timestamp = Utc::now().format("%Y%m%d-%H%M%S").to_string();
            for operation in &mut operations {
                if operation.target_path.exists() {
                    operation.backup_path = Some(unique_backup_path(
                        &operation.target_path,
                        &timestamp,
                    ));
                }
            }
        }

        let mut warnings = vec![
            "L0 restore preserves the original session id and recorded cwd; the matching project directory must be usable on the target machine.".to_string(),
            "Close Claude Code (CLI and VS Code extension) before applying the plan.".to_string(),
        ];
        if conflicts.is_empty() {
            // No extra warning.
        } else if force {
            warnings.push(
                "Existing target files will be backed up before they are replaced.".to_string(),
            );
        } else {
            warnings.push(format!(
                "{} target file(s) already exist. Re-plan with force=true to back them up and replace them.",
                conflicts.len()
            ));
        }

        Ok(ImportPlan {
            archive: archive_path.to_path_buf(),
            archive_session_index: session_index,
            target_agent: AgentId::ClaudeCode,
            target_root,
            source_session_id: session_id,
            title: canonical.session.title,
            method: "L0-native-restore".into(),
            cwd,
            operations,
            conflicts,
            force,
            can_apply,
            warnings,
        })
    }

    pub fn apply_claude_import(&self, plan: &ImportPlan) -> Result<ImportReceipt, EngineError> {
        self.apply_native_import(plan, AgentId::ClaudeCode)
    }

    pub fn plan_pi_import(
        &self,
        archive_path: &Path,
        ctx: &DiscoveryContext,
        force: bool,
    ) -> Result<ImportPlan, EngineError> {
        let manifest = read_manifest(archive_path)?;
        verify_pack(archive_path)?;

        let (session_index, manifest_session) = manifest
            .sessions
            .iter()
            .enumerate()
            .find(|(_, session)| {
                session.agent == AgentId::Pi
                    && session
                        .native_files
                        .iter()
                        .any(|file| file.role == NativeFileRole::MainTranscript)
            })
            .ok_or_else(|| {
                EngineError::Unsupported(
                    "This pack has no Pi session with a native transcript; L0 restore is unavailable."
                        .into(),
                )
            })?;
        let canonical = read_canonical(archive_path, &manifest_session.canonical_path)?;
        let target_root = pi::resolve_root(ctx);
        let session_id = canonical.session.native_id.clone();
        if session_id.is_empty() {
            return Err(EngineError::Unsupported(
                "The Pi session has no native session id.".into(),
            ));
        }
        let cwd = canonical
            .session
            .workspaces
            .first()
            .filter(|value| !value.is_empty())
            .cloned()
            .unwrap_or_default();

        // Pi stores one JSONL per session under an encoded-cwd directory and
        // the archived path is already that root-relative path, so restore it
        // verbatim under the target root instead of re-deriving the layout.
        let prefix = format!("native/{session_index}/");
        let mut operations = Vec::new();
        let mut conflicts = Vec::new();
        for file in &manifest_session.native_files {
            if file.role != NativeFileRole::MainTranscript {
                return Err(EngineError::Unsupported(format!(
                    "Unexpected native file role {:?} for Pi L0 restore. The archive may be newer than this build.",
                    file.role
                )));
            }
            let relative = file.path.strip_prefix(&prefix).ok_or_else(|| {
                EngineError::InvalidArchive(format!(
                    "Pi native file path {} is not relative to the session root.",
                    file.path
                ))
            })?;
            let target_path = join_under_root(&target_root, relative)?;
            if target_path.extension().and_then(|ext| ext.to_str()) != Some("jsonl") {
                return Err(EngineError::InvalidArchive(format!(
                    "Pi session files must have a .jsonl extension, got {}",
                    file.path
                )));
            }
            if target_path.exists() {
                conflicts.push(target_path.clone());
            }
            operations.push(ImportOperation {
                archive_path: file.path.clone(),
                target_path,
                role: file.role,
                backup_path: None,
            });
        }

        if operations.is_empty() {
            return Err(EngineError::Unsupported(
                "The archive contains no restorable Pi native files.".into(),
            ));
        }
        let mut seen_targets = HashSet::new();
        for operation in &operations {
            if !seen_targets.insert(operation.target_path.clone()) {
                return Err(EngineError::InvalidArchive(format!(
                    "Two native files map to the same target path: {}",
                    operation.target_path.display()
                )));
            }
        }

        let can_apply = conflicts.is_empty() || force;
        if force {
            let timestamp = Utc::now().format("%Y%m%d-%H%M%S").to_string();
            for operation in &mut operations {
                if operation.target_path.exists() {
                    operation.backup_path =
                        Some(unique_backup_path(&operation.target_path, &timestamp));
                }
            }
        }

        let mut warnings = vec![
            "L0 restore writes the session file back to its original root-relative path under the Pi session root.".to_string(),
            "Close Pi before applying the plan.".to_string(),
        ];
        if let Some(other) =
            pi::duplicate_session_file(&target_root, &session_id, &operations[0].target_path)
        {
            warnings.push(format!(
                "A file for this session id already exists at {}. Pi may list the session twice.",
                other.display()
            ));
        }
        if conflicts.is_empty() {
            // No extra warning.
        } else if force {
            warnings.push(
                "Existing target files will be backed up before they are replaced.".to_string(),
            );
        } else {
            warnings.push(format!(
                "{} target file(s) already exist. Re-plan with force=true to back them up and replace them.",
                conflicts.len()
            ));
        }

        Ok(ImportPlan {
            archive: archive_path.to_path_buf(),
            archive_session_index: session_index,
            target_agent: AgentId::Pi,
            target_root,
            source_session_id: session_id,
            title: canonical.session.title,
            method: "L0-native-restore".into(),
            cwd,
            operations,
            conflicts,
            force,
            can_apply,
            warnings,
        })
    }

    pub fn apply_pi_import(&self, plan: &ImportPlan) -> Result<ImportReceipt, EngineError> {
        self.apply_native_import(plan, AgentId::Pi)
    }

    fn apply_native_import(
        &self,
        plan: &ImportPlan,
        expected_agent: AgentId,
    ) -> Result<ImportReceipt, EngineError> {
        let adapter: &dyn AgentAdapter = match expected_agent {
            AgentId::ClaudeCode => &ClaudeAdapter,
            AgentId::Pi => &PiAdapter,
            other => {
                return Err(EngineError::Unsupported(format!(
                    "L0 native import is only implemented for Claude Code and Pi, not {other}."
                )));
            }
        };
        if plan.target_agent != expected_agent {
            return Err(EngineError::Unsupported(format!(
                "The import plan targets {}, not {}.",
                plan.target_agent, expected_agent
            )));
        }
        if !plan.can_apply {
            return Err(EngineError::Conflict(
                "The import plan has unresolved conflicts and was not created with force=true."
                    .into(),
            ));
        }

        let loaded = load_pack(&plan.archive)?;
        let session = loaded
            .manifest
            .sessions
            .get(plan.archive_session_index)
            .ok_or_else(|| EngineError::InvalidArchive("plan references a missing session".into()))?;
        if session.session_id != plan.source_session_id {
            return Err(EngineError::InvalidArchive(
                "plan session does not match the archive".into(),
            ));
        }
        let native_map: HashMap<&str, &[u8]> = loaded.natives[plan.archive_session_index]
            .iter()
            .map(|file| (file.path.as_str(), file.bytes.as_slice()))
            .collect();

        for operation in &plan.operations {
            if !native_map.contains_key(operation.archive_path.as_str()) {
                return Err(EngineError::InvalidArchive(format!(
                    "Archive entry missing: {}",
                    operation.archive_path
                )));
            }
            if operation.target_path.exists() && operation.backup_path.is_none() {
                return Err(EngineError::Conflict(format!(
                    "Target appeared after planning and would be overwritten: {}",
                    operation.target_path.display()
                )));
            }
            if operation
                .backup_path
                .as_ref()
                .is_some_and(|backup| backup.exists())
            {
                return Err(EngineError::Conflict(format!(
                    "Backup path already exists: {}",
                    operation.backup_path.as_ref().unwrap().display()
                )));
            }
        }

        let mut backups = Vec::new();
        let mut completed: Vec<CompletedWrite> = Vec::new();
        for operation in &plan.operations {
            let bytes = native_map[operation.archive_path.as_str()];
            let target_existed = operation.target_path.exists();
            if target_existed {
                let backup = operation
                    .backup_path
                    .as_ref()
                    .ok_or_else(|| EngineError::Conflict("backup path missing".into()))?;
                if let Some(parent) = backup.parent() {
                    fs::create_dir_all(parent)?;
                }
                fs::copy(&operation.target_path, backup)?;
                fs::remove_file(&operation.target_path)?;
                backups.push(backup.clone());
            }
            if let Some(parent) = operation.target_path.parent() {
                fs::create_dir_all(parent)?;
            }
            if let Err(error) = atomic_write(&operation.target_path, bytes) {
                rollback_completed(&completed);
                if target_existed {
                    if let Some(backup) = &operation.backup_path {
                        let _ = fs::copy(backup, &operation.target_path);
                    }
                }
                return Err(EngineError::Io(error));
            }
            let main_flag = operation.role == NativeFileRole::MainTranscript;
            completed.push(CompletedWrite {
                target_path: operation.target_path.clone(),
                backup_path: operation.backup_path.clone(),
                target_existed,
                main: main_flag,
            });
        }

        let profile = SourceProfile {
            agent: expected_agent,
            root: plan.target_root.clone(),
            store_kind: StoreKind::JsonlTree,
            label: if expected_agent == AgentId::Pi { "Pi" } else { "Claude Code" }.into(),
            readable: true,
            writable: true,
        };
        let verified = adapter
            .capture(&profile, &plan.source_session_id)
            .map(|capture| capture.canonical.session.native_id == plan.source_session_id);
        let verified = match verified {
            Ok(true) => true,
            Ok(false) => false,
            Err(error) => {
                rollback_completed(&completed);
                return Err(EngineError::Adapter(error));
            }
        };
        if !verified {
            rollback_completed(&completed);
            return Err(EngineError::Unsupported(
                "The target could not be re-read after writing; the import was rolled back.".into(),
            ));
        }

        let main_target = completed
            .iter()
            .find(|entry| entry.main)
            .map(|entry| entry.target_path.clone())
            .unwrap_or_else(|| plan.operations[0].target_path.clone());

        Ok(ImportReceipt {
            target_agent: expected_agent,
            target_root: plan.target_root.clone(),
            session_id: plan.source_session_id.clone(),
            target_path: main_target,
            files_written: completed.len(),
            backups,
            verified,
        })
    }
}

#[derive(Debug)]
struct CompletedWrite {
    target_path: PathBuf,
    backup_path: Option<PathBuf>,
    target_existed: bool,
    main: bool,
}

fn rollback_completed(completed: &[CompletedWrite]) {
    for entry in completed.iter().rev() {
        let _ = fs::remove_file(&entry.target_path);
        if entry.target_existed {
            if let Some(backup) = &entry.backup_path {
                let _ = fs::copy(backup, &entry.target_path);
            }
        }
    }
}

fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "target has no file name"))?;
    let temp = parent.join(format!(".{file_name}.tmp-{}", std::process::id()));
    fs::write(&temp, bytes)?;
    if path.exists() {
        fs::remove_file(path)?;
    }
    if let Err(error) = fs::rename(&temp, path) {
        let _ = fs::remove_file(&temp);
        return Err(error);
    }
    Ok(())
}

fn subagent_tail(relative: &str) -> Option<String> {
    let path = Path::new(relative);
    let components: Vec<String> = path
        .components()
        .filter_map(|component| match component {
            std::path::Component::Normal(value) => Some(value.to_string_lossy().to_string()),
            _ => None,
        })
        .collect();
    let index = components
        .iter()
        .position(|component| component == "subagents")?;
    let tail = &components[index + 1..];
    if tail.is_empty() {
        None
    } else {
        Some(tail.join("/"))
    }
}

fn unique_backup_path(target: &Path, timestamp: &str) -> PathBuf {
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    let name = target
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("session.jsonl");
    let mut counter = 0u32;
    loop {
        let suffix = if counter == 0 {
            String::new()
        } else {
            format!("-{counter}")
        };
        let candidate = parent.join(format!(
            "{name}.sessionrelay-backup-{timestamp}{suffix}"
        ));
        if !candidate.exists() {
            return candidate;
        }
        counter += 1;
    }
}

fn project_title(path: &str) -> String {
    let trimmed = path.trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        return path.to_string();
    }
    trimmed
        .rsplit(['/', '\\'])
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or(trimmed)
        .to_string()
}

fn claude_target_root(ctx: &DiscoveryContext) -> PathBuf {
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

/// Join an archive-relative path under `root`, rejecting anything that could
/// escape it (`..`, absolute paths, drive prefixes).
fn join_under_root(root: &Path, relative: &str) -> Result<PathBuf, EngineError> {
    let mut target = root.to_path_buf();
    for component in Path::new(relative).components() {
        match component {
            std::path::Component::Normal(name) => target.push(name),
            _ => {
                return Err(EngineError::InvalidArchive(format!(
                    "Native path {relative:?} must stay under the target root."
                )))
            }
        }
    }
    if target == root {
        return Err(EngineError::InvalidArchive(
            "Native path resolves to the target root itself.".into(),
        ));
    }
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;
    use tempfile::tempdir;

    fn write_claude_fixture(root: &Path, cwd: &str) -> PathBuf {
        let project = root.join("projects").join(encode_project_dir(cwd));
        let session_dir = project.join("0c2f8a1e");
        fs::create_dir_all(session_dir.join("subagents")).unwrap();
        let lines = [
            json!({"type":"summary","summary":"库存同步重构"}),
            json!({"type":"user","uuid":"u1","sessionId":"0c2f8a1e","cwd":cwd,"timestamp":"2026-12-20T09:00:00Z","message":{"role":"user","content":[{"type":"text","text":"把库存同步改幂等"}]}}),
            json!({"type":"assistant","uuid":"u2","parentUuid":"u1","sessionId":"0c2f8a1e","cwd":cwd,"timestamp":"2026-12-20T09:01:00Z","message":{"role":"assistant","model":"claude-sonnet","content":[{"type":"text","text":"我先看测试。"},{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls"}}]}}),
            json!({"type":"user","uuid":"u3","parentUuid":"u2","sessionId":"0c2f8a1e","cwd":cwd,"timestamp":"2026-12-20T09:02:00Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"README.md"}]}}),
        ];
        let mut body = lines
            .iter()
            .map(|line| serde_json::to_string(line).unwrap())
            .collect::<Vec<_>>()
            .join("\n");
        body.push('\n');
        let main = project.join("0c2f8a1e.jsonl");
        fs::write(&main, body).unwrap();
        fs::write(
            session_dir.join("subagents").join("agent-a.jsonl"),
            "{\"type\":\"user\"}\n",
        )
        .unwrap();
        main
    }

    fn context(temp: &Path, claude_root: &Path) -> DiscoveryContext {
        let mut ctx = DiscoveryContext::for_home(temp.to_path_buf());
        ctx.overrides.claude = Some(claude_root.to_path_buf());
        ctx
    }

    fn write_dsh_fixture(
        home: &Path,
        workspace: &str,
        session_id: &str,
        cwd: &str,
        title: &str,
        created_at: i64,
    ) -> PathBuf {
        let directory = home
            .join("sessions")
            .join(workspace)
            .join(session_id);
        fs::create_dir_all(&directory).unwrap();
        let lines = [
            json!({
                "type": "session",
                "version": 4,
                "id": session_id,
                "createdAt": created_at,
                "cwd": cwd,
                "isSeeded": false,
                "delegationDepth": 0,
                "agentPreset": "standard"
            }),
            json!({
                "type": "session/title",
                "seq": 0,
                "time": created_at + 1,
                "data": {"title": title, "messageSeqs": [2], "source": {"kind": "model"}}
            }),
            json!({
                "type": "turn/start",
                "seq": 1,
                "time": created_at + 2,
                "data": {"turn": 1}
            }),
            json!({
                "type": "user/message",
                "seq": 2,
                "time": created_at + 3,
                "data": {
                    "id": format!("{session_id}-user"),
                    "role": "user",
                    "source": {"kind": "user"},
                    "content": [{"type": "text", "text": "fixture message"}]
                }
            }),
        ];
        let body = lines
            .iter()
            .map(|line| serde_json::to_string(line).unwrap())
            .collect::<Vec<_>>()
            .join("\n")
            + "\n";
        let path = directory.join("session.v4.jsonl");
        fs::write(&path, body).unwrap();
        path
    }

    #[test]
    fn lists_and_exports_dsh_project_with_all_sessions() {
        let dir = tempdir().unwrap();
        let home = dir.path();
        write_dsh_fixture(
            home,
            "--C--work-project-a--",
            "session-a1",
            "C:\\work\\project-a",
            "Project A one",
            1_760_000_000_000,
        );
        write_dsh_fixture(
            home,
            "--C--work-project-a--",
            "session-a2",
            "C:\\work\\project-a",
            "Project A two",
            1_760_000_100_000,
        );
        write_dsh_fixture(
            home,
            "--C--work-project-b--",
            "session-b1",
            "C:\\work\\project-b",
            "Project B",
            1_760_000_200_000,
        );
        let mut ctx = DiscoveryContext::for_home(home.to_path_buf());
        ctx.overrides.deepseek_harness = Some(home.to_path_buf());
        let engine = Engine::new();

        let projects = engine.list_projects(&ctx, Some(AgentId::DeepSeekHarness));
        assert_eq!(projects.len(), 2, "{projects:?}");
        let project_a = projects
            .iter()
            .find(|project| project.path.as_deref() == Some("C:\\work\\project-a"))
            .unwrap();
        assert_eq!(project_a.title, "project-a");
        assert_eq!(project_a.session_count, 2);
        assert_eq!(project_a.agent, AgentId::DeepSeekHarness);

        let archive = home.join("project-a.relaypack");
        let result = engine
            .export_project(
                &ctx,
                AgentId::DeepSeekHarness,
                "C:\\work\\project-a",
                &archive,
            )
            .unwrap();
        assert_eq!(result.sessions, 2);
        assert_eq!(result.project.agent, AgentId::DeepSeekHarness);
        assert_eq!(result.project.title, "project-a");
        assert!(archive.is_file());

        let manifest = read_manifest(&archive).unwrap();
        assert_eq!(manifest.sessions.len(), 2);
        let project = manifest.project.as_ref().unwrap();
        assert_eq!(project.agent, AgentId::DeepSeekHarness);
        assert_eq!(project.title, "project-a");
        assert_eq!(project.path.as_deref(), Some("C:\\work\\project-a"));
        assert!(manifest
            .sessions
            .iter()
            .all(|session| session.agent == AgentId::DeepSeekHarness));
        assert_eq!(engine.verify_archive(&archive).unwrap().sessions, 2);
    }


    #[test]
    fn scan_export_handoff_and_l0_restore_round_trip() {
        let dir = tempdir().unwrap();
        let source_root = dir.path().join("source-claude");
        let target_root = dir.path().join("target-claude");
        let cwd = "C:\\work\\demo";
        write_claude_fixture(&source_root, cwd);
        let source_ctx = context(dir.path(), &source_root);
        let target_ctx = context(dir.path(), &target_root);
        let engine = Engine::new();

        let scan = engine.scan_all(&source_ctx);
        assert_eq!(scan.sessions.len(), 1);
        assert_eq!(scan.diagnostics.len(), 0);

        let pack = dir.path().join("demo.relaypack");
        let export = engine
            .export_session(&source_ctx, AgentId::ClaudeCode, "0c2f8a1e", &pack)
            .unwrap();
        assert_eq!(export.title, "库存同步重构");
        assert_eq!(export.sessions, 1);

        let (_, handoff) = engine
            .handoff(&source_ctx, AgentId::ClaudeCode, "0c2f8a1e", "Codex", false)
            .unwrap();
        assert!(handoff.contains("目标：Codex"));
        assert!(handoff.contains("把库存同步改幂等"));

        let plan = engine
            .plan_claude_import(&pack, &target_ctx, false)
            .unwrap();
        assert!(plan.can_apply);
        assert_eq!(plan.operations.len(), 2);
        const TARGET_ID: &str = "0c2f8a1e";
        assert_eq!(plan.source_session_id, TARGET_ID);

        let receipt = engine.apply_claude_import(&plan).unwrap();
        assert!(receipt.verified);
        assert_eq!(receipt.files_written, 2);
        assert!(receipt.target_path.exists());
        assert!(receipt.target_path.to_string_lossy().contains("target-claude"));

        let target_capture = engine
            .capture(&target_ctx, AgentId::ClaudeCode, TARGET_ID)
            .unwrap();
        assert_eq!(target_capture.summary.title, "库存同步重构");
        assert_eq!(target_capture.native_files.len(), 2);

        // A second restore must be refused without force and produce backups with force.
        let conflict = engine
            .plan_claude_import(&pack, &target_ctx, false)
            .unwrap();
        assert!(!conflict.can_apply);
        assert_eq!(conflict.conflicts.len(), 2);
        assert!(conflict.operations.iter().all(|op| op.backup_path.is_none()));

        let forced = engine.plan_claude_import(&pack, &target_ctx, true).unwrap();
        assert!(forced.can_apply);
        assert!(forced.operations.iter().all(|op| op.backup_path.is_some()));
        let forced_receipt = engine.apply_claude_import(&forced).unwrap();
        assert!(forced_receipt.verified);
        assert_eq!(forced_receipt.backups.len(), 2);
        assert!(forced_receipt.backups.iter().all(|path| path.exists()));
    }

    fn write_pi_fixture(root: &Path, directory_name: &str, session_file: &str, cwd: &str) -> PathBuf {
        let directory = root.join(directory_name);
        fs::create_dir_all(&directory).unwrap();
        let lines = [
            json!({"type":"session","version":3,"id":"pi-1","timestamp":"2026-12-20T10:00:00Z","cwd":cwd}),
            json!({"type":"message","id":"e1","parentId":null,"timestamp":"2026-12-20T10:00:01Z","message":{"role":"user","content":[{"type":"text","text":"迁移发布脚本"}]}}),
            json!({"type":"message","id":"e2","parentId":"e1","timestamp":"2026-12-20T10:00:02Z","message":{"role":"assistant","model":"gpt-5","content":[{"type":"text","text":"我会先读脚本。"}]}}),
        ];
        let body = lines
            .iter()
            .map(|line| serde_json::to_string(line).unwrap())
            .collect::<Vec<_>>()
            .join("\n")
            + "\n";
        let path = directory.join(session_file);
        fs::write(&path, body).unwrap();
        path
    }

    #[test]
    fn pi_l0_restore_round_trip() {
        let dir = tempdir().unwrap();
        let source_root = dir.path().join("source-pi");
        let target_root = dir.path().join("target-pi");
        let cwd = "C:\\work\\pi-demo";
        write_pi_fixture(
            &source_root,
            "--C--work-pi-demo--",
            "2026-12-20T10-00-00-000Z_pi-1.jsonl",
            cwd,
        );
        let mut source_ctx = DiscoveryContext::for_home(dir.path().to_path_buf());
        source_ctx.overrides.pi = Some(source_root);
        let mut target_ctx = DiscoveryContext::for_home(dir.path().to_path_buf());
        target_ctx.overrides.pi = Some(target_root.clone());
        let engine = Engine::new();

        let scan = engine.scan_agent(&source_ctx, AgentId::Pi);
        assert_eq!(scan.sessions.len(), 1, "{:?}", scan.diagnostics);

        let pack = dir.path().join("pi.relaypack");
        let export = engine
            .export_session(&source_ctx, AgentId::Pi, "pi-1", &pack)
            .unwrap();
        assert_eq!(export.title, "迁移发布脚本");

        let plan = engine.plan_pi_import(&pack, &target_ctx, false).unwrap();
        assert!(plan.can_apply);
        assert_eq!(plan.operations.len(), 1);
        assert_eq!(plan.source_session_id, "pi-1");
        assert_eq!(plan.cwd, cwd);
        assert!(plan.operations[0]
            .target_path
            .starts_with(&target_root));
        assert!(plan.operations[0]
            .target_path
            .to_string_lossy()
            .contains("--C--work-pi-demo--"));

        let receipt = engine.apply_pi_import(&plan).unwrap();
        assert!(receipt.verified);
        assert_eq!(receipt.files_written, 1);
        assert!(receipt.target_path.exists());

        let target_capture = engine
            .capture(&target_ctx, AgentId::Pi, "pi-1")
            .unwrap();
        assert_eq!(target_capture.summary.title, "迁移发布脚本");

        // A second restore must be refused without force and back up with force.
        let conflict = engine.plan_pi_import(&pack, &target_ctx, false).unwrap();
        assert!(!conflict.can_apply);
        assert_eq!(conflict.conflicts.len(), 1);
        assert!(conflict.operations[0].backup_path.is_none());

        let forced = engine.plan_pi_import(&pack, &target_ctx, true).unwrap();
        assert!(forced.can_apply);
        assert!(forced.operations[0].backup_path.is_some());
        let forced_receipt = engine.apply_pi_import(&forced).unwrap();
        assert!(forced_receipt.verified);
        assert_eq!(forced_receipt.backups.len(), 1);
        assert!(forced_receipt.backups[0].exists());
    }
}
