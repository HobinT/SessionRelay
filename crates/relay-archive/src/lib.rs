use chrono::{DateTime, Utc};
use relay_core::{AgentId, NativeFile, NativeFileRole, ProjectDescriptor};
use relay_ir::{CanonicalSession, Diagnostic, IR_PROTOCOL};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Component, Path};
use thiserror::Error;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

pub const ARCHIVE_FORMAT: &str = "sessionrelay.archive/1";
pub const MANIFEST_NAME: &str = "manifest.json";

#[derive(Debug, Error)]
pub enum ArchiveError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("archive already exists: {0}")]
    AlreadyExists(String),
    #[error("invalid archive: {0}")]
    Invalid(String),
    #[error("zip error: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArchiveManifest {
    pub format: String,
    pub created_at: DateTime<Utc>,
    pub generator: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectDescriptor>,
    pub sessions: Vec<ManifestSession>,
    pub files: Vec<FileEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManifestSession {
    pub agent: AgentId,
    pub session_id: String,
    pub title: String,
    pub canonical_path: String,
    pub native_files: Vec<ManifestNativeFile>,
    #[serde(default)]
    pub diagnostics: Vec<Diagnostic>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ManifestNativeFile {
    pub path: String,
    pub role: NativeFileRole,
    #[serde(default)]
    pub media_type: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileEntry {
    pub path: String,
    pub sha256: String,
    pub size_bytes: u64,
    /// "canonical" or "native".
    pub kind: String,
}

#[derive(Debug, Clone)]
pub struct SessionPack<'a> {
    pub canonical: &'a CanonicalSession,
    pub native_files: &'a [NativeFile],
}

#[derive(Debug, Clone)]
pub struct LoadedNativeFile {
    pub path: String,
    pub role: NativeFileRole,
    pub media_type: Option<String>,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct LoadedPack {
    pub manifest: ArchiveManifest,
    pub canonical: Vec<(String, CanonicalSession)>,
    pub natives: Vec<Vec<LoadedNativeFile>>,
}

/// Write a pack next to its final destination and publish it with a rename. The
/// destination is never replaced implicitly.
pub fn write_pack(
    dest: &Path,
    sessions: &[SessionPack<'_>],
    generator: impl Into<String>,
) -> Result<ArchiveManifest, ArchiveError> {
    write_pack_inner(dest, sessions, generator.into(), None)
}

/// Write a multi-session project pack carrying an explicit source-project
/// descriptor. The archive format and per-session payload layout are unchanged;
/// older readers simply ignore the optional project metadata.
pub fn write_project_pack(
    dest: &Path,
    sessions: &[SessionPack<'_>],
    generator: impl Into<String>,
    project: ProjectDescriptor,
) -> Result<ArchiveManifest, ArchiveError> {
    write_pack_inner(dest, sessions, generator.into(), Some(project))
}

fn write_pack_inner(
    dest: &Path,
    sessions: &[SessionPack<'_>],
    generator: String,
    project: Option<ProjectDescriptor>,
) -> Result<ArchiveManifest, ArchiveError> {
    if sessions.is_empty() {
        return Err(ArchiveError::Invalid(
            "a pack must contain at least one session".into(),
        ));
    }
    if dest.exists() {
        return Err(ArchiveError::AlreadyExists(dest.display().to_string()));
    }
    if let Some(parent) = dest.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    let manifest = build_manifest(sessions, generator, project)?;
    let file_name = dest
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| ArchiveError::Invalid("destination has no file name".into()))?;
    let temp_path = dest.with_file_name(format!(".{file_name}.tmp-{}", std::process::id()));
    if temp_path.exists() {
        fs::remove_file(&temp_path)?;
    }

    let file = File::create(&temp_path)?;
    let mut writer = ZipWriter::new(file);
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    for (index, session_pack) in sessions.iter().enumerate() {
        let canonical_json = serde_json::to_vec_pretty(session_pack.canonical)?;
        let canonical_path = manifest.sessions[index].canonical_path.clone();
        writer.start_file(canonical_path, deflated)?;
        writer.write_all(&canonical_json)?;

        for (native_index, native) in session_pack.native_files.iter().enumerate() {
            let entry = &manifest.sessions[index].native_files[native_index];
            let options = if entry.path.ends_with(".zstd") || entry.path.ends_with(".zst") {
                stored
            } else {
                deflated
            };
            writer.start_file(entry.path.clone(), options)?;
            writer.write_all(&native.bytes)?;
        }
    }

    let manifest_json = serde_json::to_vec_pretty(&manifest)?;
    writer.start_file(MANIFEST_NAME, deflated)?;
    writer.write_all(&manifest_json)?;
    writer.finish()?;

    fs::rename(&temp_path, dest)?;
    Ok(manifest)
}

fn build_manifest(
    sessions: &[SessionPack<'_>],
    generator: String,
    project: Option<ProjectDescriptor>,
) -> Result<ArchiveManifest, ArchiveError> {
    if let Some(project) = &project {
        if let Some(pack) = sessions
            .iter()
            .find(|pack| pack.canonical.source.agent != project.agent)
        {
            return Err(ArchiveError::Invalid(format!(
                "project agent {} does not match session agent {}",
                project.agent.as_str(),
                pack.canonical.source.agent.as_str()
            )));
        }
    }
    let mut manifest_sessions = Vec::with_capacity(sessions.len());
    let mut files = Vec::new();

    for (index, pack) in sessions.iter().enumerate() {
        let session = &pack.canonical.session;
        if session.native_id.trim().is_empty() {
            return Err(ArchiveError::Invalid(
                "session has an empty native id".into(),
            ));
        }
        let canonical_path = format!(
            "canonical/{index}-{}.json",
            safe_segment(&session.native_id)
        );
        validate_archive_path(&canonical_path)?;

        let canonical_json = serde_json::to_vec_pretty(pack.canonical)?;
        files.push(FileEntry {
            path: canonical_path.clone(),
            sha256: sha256_hex(&canonical_json),
            size_bytes: canonical_json.len() as u64,
            kind: "canonical".into(),
        });

        let mut native_manifest = Vec::with_capacity(pack.native_files.len());
        let mut seen_native_paths = HashSet::new();
        for native in pack.native_files {
            let relative = safe_native_path(&native.path)?;
            let path = format!("native/{index}/{relative}");
            validate_archive_path(&path)?;
            if !seen_native_paths.insert(path.clone()) {
                return Err(ArchiveError::Invalid(format!(
                    "duplicate native path in session: {path}"
                )));
            }
            files.push(FileEntry {
                path: path.clone(),
                sha256: sha256_hex(&native.bytes),
                size_bytes: native.bytes.len() as u64,
                kind: "native".into(),
            });
            native_manifest.push(ManifestNativeFile {
                path,
                role: native.role,
                media_type: native.media_type.clone(),
            });
        }

        manifest_sessions.push(ManifestSession {
            agent: pack.canonical.source.agent,
            session_id: session.native_id.clone(),
            title: session.title.clone(),
            canonical_path,
            native_files: native_manifest,
            diagnostics: pack.canonical.diagnostics.clone(),
        });
    }

    Ok(ArchiveManifest {
        format: ARCHIVE_FORMAT.to_string(),
        created_at: Utc::now(),
        generator,
        project,
        sessions: manifest_sessions,
        files,
    })
}

pub fn read_manifest(path: &Path) -> Result<ArchiveManifest, ArchiveError> {
    let file = File::open(path)?;
    let mut archive = ZipArchive::new(file)?;
    let mut manifest_file = archive
        .by_name(MANIFEST_NAME)
        .map_err(|_| ArchiveError::Invalid("manifest.json is missing".into()))?;
    let mut bytes = Vec::new();
    manifest_file.read_to_end(&mut bytes)?;
    let manifest: ArchiveManifest = serde_json::from_slice(&bytes)?;
    if manifest.format != ARCHIVE_FORMAT {
        return Err(ArchiveError::Invalid(format!(
            "unsupported archive format: {}",
            manifest.format
        )));
    }
    Ok(manifest)
}

pub fn read_canonical(
    path: &Path,
    canonical_path: &str,
) -> Result<CanonicalSession, ArchiveError> {
    validate_archive_path(canonical_path)?;
    let file = File::open(path)?;
    let mut archive = ZipArchive::new(file)?;
    let mut entry = archive
        .by_name(canonical_path)
        .map_err(|_| ArchiveError::Invalid(format!("canonical entry missing: {canonical_path}")))?;
    let mut bytes = Vec::new();
    entry.read_to_end(&mut bytes)?;
    let session: CanonicalSession = serde_json::from_slice(&bytes)?;
    if session.protocol != IR_PROTOCOL {
        return Err(ArchiveError::Invalid(format!(
            "unsupported IR protocol: {}",
            session.protocol
        )));
    }
    Ok(session)
}

pub fn read_native_files(
    path: &Path,
    manifest: &ArchiveManifest,
    session_index: usize,
) -> Result<Vec<LoadedNativeFile>, ArchiveError> {
    let session = manifest
        .sessions
        .get(session_index)
        .ok_or_else(|| ArchiveError::Invalid(format!("session {session_index} not found")))?;
    let file = File::open(path)?;
    let mut archive = ZipArchive::new(file)?;
    let mut loaded = Vec::with_capacity(session.native_files.len());
    for file_info in &session.native_files {
        validate_archive_path(&file_info.path)?;
        let mut entry = archive.by_name(&file_info.path).map_err(|_| {
            ArchiveError::Invalid(format!("native entry missing: {}", file_info.path))
        })?;
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes)?;
        loaded.push(LoadedNativeFile {
            path: file_info.path.clone(),
            role: file_info.role,
            media_type: file_info.media_type.clone(),
            bytes,
        });
    }
    Ok(loaded)
}

pub fn load_pack(path: &Path) -> Result<LoadedPack, ArchiveError> {
    let manifest = read_manifest(path)?;
    verify_pack(path)?;
    let mut canonical = Vec::with_capacity(manifest.sessions.len());
    for session in &manifest.sessions {
        canonical.push((
            session.canonical_path.clone(),
            read_canonical(path, &session.canonical_path)?,
        ));
    }
    let mut natives = Vec::with_capacity(manifest.sessions.len());
    for index in 0..manifest.sessions.len() {
        natives.push(read_native_files(path, &manifest, index)?);
    }
    Ok(LoadedPack {
        manifest,
        canonical,
        natives,
    })
}

#[derive(Debug, Clone)]
pub struct VerificationReport {
    pub files_checked: usize,
    pub sessions: usize,
    pub format: String,
    pub generator: String,
}

pub fn verify_pack(path: &Path) -> Result<VerificationReport, ArchiveError> {
    let manifest = read_manifest(path)?;
    let file = File::open(path)?;
    let mut archive = ZipArchive::new(file)?;
    for entry in &manifest.files {
        validate_archive_path(&entry.path)?;
        let mut zip_entry = archive.by_name(&entry.path).map_err(|_| {
            ArchiveError::Invalid(format!("listed entry missing from zip: {}", entry.path))
        })?;
        let mut bytes = Vec::new();
        zip_entry.read_to_end(&mut bytes)?;
        if bytes.len() as u64 != entry.size_bytes {
            return Err(ArchiveError::Invalid(format!(
                "size mismatch for {}",
                entry.path
            )));
        }
        let actual = sha256_hex(&bytes);
        if actual != entry.sha256 {
            return Err(ArchiveError::Invalid(format!(
                "checksum mismatch for {}",
                entry.path
            )));
        }
    }
    Ok(VerificationReport {
        files_checked: manifest.files.len(),
        sessions: manifest.sessions.len(),
        format: manifest.format.clone(),
        generator: manifest.generator.clone(),
    })
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

fn safe_native_path(path: &str) -> Result<String, ArchiveError> {
    let normalized = path.replace('\\', "/");
    if normalized.is_empty() {
        return Err(ArchiveError::Invalid("native path is empty".into()));
    }
    validate_archive_path(&normalized)?;
    Ok(normalized)
}

fn safe_segment(value: &str) -> String {
    let mut result = String::new();
    for character in value.chars() {
        if character.is_ascii_alphanumeric() || character == '-' || character == '_' {
            result.push(character);
        } else {
            result.push('_');
        }
    }
    if result.is_empty() {
        result.push_str("session");
    }
    result
}

fn validate_archive_path(path: &str) -> Result<(), ArchiveError> {
    if path.is_empty() {
        return Err(ArchiveError::Invalid("empty archive path".into()));
    }
    if path.contains('\\') {
        return Err(ArchiveError::Invalid(format!(
            "backslashes are not allowed in archive paths: {path}"
        )));
    }
    if path.starts_with('/') || path.contains(':') {
        return Err(ArchiveError::Invalid(format!(
            "archive path must be relative: {path}"
        )));
    }
    let candidate = Path::new(path);
    if candidate
        .components()
        .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(ArchiveError::Invalid(format!(
            "archive path contains an unsafe component: {path}"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use relay_core::NativeFile;
    use relay_ir::{Block, Node, Role, SessionInfo, SourceRef, Thread, ThreadKind};
    use tempfile::tempdir;

    fn session() -> CanonicalSession {
        CanonicalSession::new(
            SourceRef {
                agent: AgentId::ClaudeCode,
                surfaces: vec!["Claude Code".into()],
                store_kind: "jsonl_tree".into(),
                format_version: None,
                app_version: None,
            },
            SessionInfo {
                native_id: "0c2f8a1e".into(),
                title: "demo".into(),
                created_at: None,
                updated_at: None,
                workspaces: vec!["D:/work/demo".into()],
                model: None,
                native_path: None,
            },
            vec![Thread {
                id: "main".into(),
                kind: ThreadKind::Main,
                parent_thread_id: None,
                active_leaf: Some("n1".into()),
                nodes: vec![Node {
                    id: "n1".into(),
                    parent_id: None,
                    role: Role::User,
                    timestamp: None,
                    model: None,
                    blocks: vec![Block::text("hello")],
                }],
            }],
            vec![],
            vec![],
        )
    }

    fn native() -> NativeFile {
        NativeFile::new(
            "projects/D--work-demo/0c2f8a1e.jsonl",
            br#"{"type":"user"}"#.to_vec(),
            NativeFileRole::MainTranscript,
        )
    }

    #[test]
    fn pack_round_trip_verifies() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("demo.relaypack");
        let canonical = session();
        let native = native();
        let manifest = write_pack(
            &path,
            &[SessionPack {
                canonical: &canonical,
                native_files: &[native],
            }],
            "relay-test",
        )
        .unwrap();
        assert_eq!(manifest.sessions.len(), 1);
        let loaded = load_pack(&path).unwrap();
        assert_eq!(loaded.canonical[0].1.session.title, "demo");
        assert_eq!(loaded.natives[0][0].role, NativeFileRole::MainTranscript);
        assert_eq!(loaded.natives[0][0].bytes, br#"{"type":"user"}"#);
        let report = verify_pack(&path).unwrap();
        assert_eq!(report.sessions, 1);
        assert_eq!(report.files_checked, 2);
    }

    #[test]
    fn project_pack_round_trip_preserves_project_descriptor() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("project.relaypack");
        let canonical = session();
        let native = native();
        let descriptor = ProjectDescriptor {
            agent: AgentId::ClaudeCode,
            title: "Demo project".into(),
            path: Some("D:/work/demo".into()),
        };
        let manifest = write_project_pack(
            &path,
            &[SessionPack {
                canonical: &canonical,
                native_files: &[native],
            }],
            "relay-test",
            descriptor,
        )
        .unwrap();
        assert_eq!(
            manifest.project.as_ref().and_then(|project| project.path.as_deref()),
            Some("D:/work/demo")
        );
        assert_eq!(manifest.project.as_ref().map(|project| project.title.as_str()), Some("Demo project"));
        let loaded = load_pack(&path).unwrap();
        assert_eq!(
            loaded.manifest.project.as_ref().map(|project| project.title.as_str()),
            Some("Demo project")
        );
        assert_eq!(verify_pack(&path).unwrap().sessions, 1);
    }

    #[test]
    fn write_does_not_overwrite_existing_archive() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("demo.relaypack");
        let canonical = session();
        let native = native();
        let pack = [SessionPack {
            canonical: &canonical,
            native_files: &[native],
        }];
        write_pack(&path, &pack, "relay-test").unwrap();
        assert!(matches!(
            write_pack(&path, &pack, "relay-test"),
            Err(ArchiveError::AlreadyExists(_))
        ));
    }
}
