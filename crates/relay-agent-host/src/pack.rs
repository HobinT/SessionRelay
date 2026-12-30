use crate::{AgentHostError, AgentHostProjectTree, AgentHostStore};
use chrono::{DateTime, Utc};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashSet};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use walkdir::WalkDir;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

pub const AGENT_HOST_PACK_FORMAT: &str = "sessionrelay.agent-host/1";
pub const AGENT_HOST_SCHEMA_VERSION: i64 = 22;
pub const AGENT_HOST_CACHE_KEY: &str = "localAgentHost.cachedSessions.v5";
const CHUNK_SIZE: usize = 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentHostPackScope {
    pub include_external: bool,
    pub session_uris: Vec<String>,
    pub visible_chat_count: usize,
    pub all_chat_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentHostPackSource {
    pub project_path: PathBuf,
    #[serde(default)]
    pub project_uri: Option<String>,
    pub project_title: String,
    pub agent_host_user_version: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentHostPackFile {
    /// Path inside the pack, always using forward slashes.
    pub path: String,
    /// central_db, session_data_db, session_data, claude_transcript,
    /// vscode_cached_sessions, ...
    pub kind: String,
    pub sha256: String,
    pub size_bytes: u64,
    #[serde(default)]
    pub sqlite_user_version: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentHostPackManifest {
    pub format: String,
    pub created_at: DateTime<Utc>,
    pub generator: String,
    /// The selected project after applying include_external.
    pub project: AgentHostProjectTree,
    pub scope: AgentHostPackScope,
    pub source: AgentHostPackSource,
    pub files: Vec<AgentHostPackFile>,
    pub warnings: Vec<String>,
    #[serde(default)]
    pub vscode_cache_key: Option<String>,
    #[serde(default)]
    pub vscode_cache_entries: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentHostExportReport {
    pub output: PathBuf,
    pub format: String,
    pub session_count: usize,
    pub visible_chat_count: usize,
    pub all_chat_count: usize,
    pub file_count: usize,
    pub total_file_bytes: u64,
    pub archive_bytes: u64,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentHostPackVerification {
    pub format: String,
    pub files_checked: usize,
    pub sessions: usize,
    pub total_bytes: u64,
}

#[derive(Debug, Clone, Default)]
pub struct AgentHostExportOptions {
    /// Match the screenshot's visible list by default. External sessions are
    /// auto-discovered Claude compatibility sessions and are opted into explicitly.
    pub include_external: bool,
}

#[derive(Debug)]
struct PackItem {
    archive_path: String,
    source: PathBuf,
    kind: String,
    sqlite_user_version: Option<i64>,
}

#[derive(Debug, Default)]
struct SelectedIds {
    sessions: HashSet<String>,
    session_identities: HashSet<String>,
    chats: HashSet<String>,
    tokens: HashSet<String>,
    required_sdk_ids: HashSet<String>,
    all_sdk_ids: HashSet<String>,
    session_data_ids: HashSet<String>,
    session_data_exact_dirs: HashSet<String>,
}

impl AgentHostStore {
    pub fn export_project(
        &self,
        selector: &str,
        dest: &Path,
        options: &AgentHostExportOptions,
    ) -> Result<AgentHostExportReport, AgentHostError> {
        if dest.exists() {
            return Err(AgentHostError::Pack(format!(
                "output already exists: {}",
                dest.display()
            )));
        }
        let source_version = self.schema_version()?;
        if source_version != AGENT_HOST_SCHEMA_VERSION {
            return Err(AgentHostError::Unsupported(format!(
                "Agent Host schema user_version={source_version} is not supported; this build knows version {AGENT_HOST_SCHEMA_VERSION}."
            )));
        }

        let mut tree = self.project_tree_for(selector)?;
        if !options.include_external {
            tree.sessions.retain(|session| !session.external);
        }
        if tree.sessions.is_empty() {
            return Err(AgentHostError::Invalid(
                "no Agent Host sessions remain in this project after applying include_external"
                    .into(),
            ));
        }
        recompute_project_summary(&mut tree);
        let project_path = tree.project.project_path.clone().ok_or_else(|| {
            AgentHostError::Invalid(
                "the selected project has no primary working directory; export requires one"
                    .into(),
            )
        })?;
        let project_uri = tree.project.project_uri.clone();
        let title = tree.project.title.clone();

        let work = tempfile::Builder::new()
            .prefix("sessionrelay-agent-host-")
            .tempdir()?;
        let selected = collect_selected_ids(&tree);
        let mut warnings: Vec<String> = Vec::new();
        let mut items: Vec<PackItem> = Vec::new();

        let central_db = self.paths().agent_host_db();
        let central_snapshot = work.path().join("central.db");
        sqlite_snapshot(&central_db, &central_snapshot)?;
        filter_central_database(
            &central_snapshot,
            &selected.sessions,
            &selected.chats,
            &selected.tokens,
        )?;
        let central_user_version = sqlite_user_version(&central_snapshot)?;
        items.push(PackItem {
            archive_path: "agent-host/central.db".into(),
            source: central_snapshot,
            kind: "central_db".into(),
            sqlite_user_version: Some(central_user_version),
        });

        let non_claude_provider = tree
            .sessions
            .iter()
            .find(|session| session.provider != "claude")
            .map(|session| session.provider.clone());
        if let Some(provider) = &non_claude_provider {
            warnings.push(format!(
                "Native provider transcript capture is implemented for provider=claude; provider={provider} was not captured."
            ));
        }

        let mut session_db_counter = 0usize;
        collect_session_data(
            self.paths().agent_session_data_dir.as_path(),
            &selected.session_data_ids,
            &selected.session_data_exact_dirs,
            &selected.chats,
            &selected.all_sdk_ids,
            work.path(),
            &mut items,
            &mut session_db_counter,
        )?;

        let (transcript_files, found_sdk_ids) = collect_claude_transcripts(
            self.paths().claude_home.as_path(),
            &selected.all_sdk_ids,
        )?;
        for sdk in &selected.required_sdk_ids {
            if !found_sdk_ids.contains(sdk) {
                warnings.push(format!(
                    "No Claude native transcript file found for sdkSessionId {sdk}."
                ));
            }
        }
        for transcript in transcript_files {
            let relative = transcript
                .strip_prefix(self.paths().claude_home.join("projects"))
                .map_err(|_| {
                    AgentHostError::Pack(format!(
                        "Claude transcript is outside the projects directory: {}",
                        transcript.display()
                    ))
                })?;
            add_pack_item(
                &mut items,
                format!("claude/projects/{}", path_to_archive(&relative)?),
                transcript,
                "claude_transcript".into(),
                None,
            )?;
        }
        warnings.push(
            "Claude file-history, session-recovery, and session-env files are not included in this version; transcripts preserve the conversation content and resume identity."
                .into(),
        );
        warnings.push(
            "Absolute project files and sessionArtifacts referenced by path are not copied into the pack."
                .into(),
        );

        let cache_result = read_agent_host_cache(
            &self.paths().global_state_db(),
            &selected.sessions,
            &selected.session_identities,
            &tree,
        );
        let mut cache_key = None;
        let mut cache_entries = 0usize;
        match cache_result {
            Ok(cache) => {
                warnings.extend(cache.warnings);
                if !cache.entries.is_empty() {
                    let cache_file = work.path().join("agent-host-cached-sessions.json");
                    fs::write(&cache_file, serde_json::to_vec_pretty(&cache.entries)?)?;
                    cache_entries = cache.entries.len();
                    cache_key = Some(AGENT_HOST_CACHE_KEY.to_string());
                    items.push(PackItem {
                        archive_path: "vscode/agent-host-cached-sessions.json".into(),
                        source: cache_file,
                        kind: "vscode_cached_sessions".into(),
                        sqlite_user_version: None,
                    });
                }
            }
            Err(error) => {
                warnings.push(format!(
                    "VS Code Agents window cache was not captured: {error}"
                ));
            }
        }

        let session_uris: Vec<String> = tree
            .sessions
            .iter()
            .map(|session| session.uri.clone())
            .collect();
        let visible_chat_count = tree
            .sessions
            .iter()
            .map(|session| session.visible_chat_count)
            .sum();
        let all_chat_count = tree
            .sessions
            .iter()
            .map(|session| session.all_chat_count)
            .sum();
        let mut manifest = AgentHostPackManifest {
            format: AGENT_HOST_PACK_FORMAT.to_string(),
            created_at: Utc::now(),
            generator: format!("sessionrelay-agent-host/{}", env!("CARGO_PKG_VERSION")),
            project: tree,
            scope: AgentHostPackScope {
                include_external: options.include_external,
                session_uris,
                visible_chat_count,
                all_chat_count,
            },
            source: AgentHostPackSource {
                project_path,
                project_uri,
                project_title: title,
                agent_host_user_version: source_version,
            },
            files: Vec::new(),
            warnings: warnings.clone(),
            vscode_cache_key: cache_key,
            vscode_cache_entries: cache_entries,
        };

        items.sort_by(|left, right| left.archive_path.cmp(&right.archive_path));
        check_duplicate_archive_paths(&items)?;
        let (file_count, total_file_bytes, archive_bytes) =
            write_pack_zip(dest, &mut manifest, &items)?;
        Ok(AgentHostExportReport {
            output: dest.to_path_buf(),
            format: AGENT_HOST_PACK_FORMAT.to_string(),
            session_count: manifest.scope.session_uris.len(),
            visible_chat_count: manifest.scope.visible_chat_count,
            all_chat_count: manifest.scope.all_chat_count,
            file_count,
            total_file_bytes,
            archive_bytes,
            warnings,
        })
    }
}

pub fn read_agent_host_manifest(path: &Path) -> Result<AgentHostPackManifest, AgentHostError> {
    let file = File::open(path)?;
    let mut archive = ZipArchive::new(file)?;
    let mut entry = archive
        .by_name("manifest.json")
        .map_err(|_| AgentHostError::Pack("manifest.json is missing".into()))?;
    let mut bytes = Vec::new();
    entry.read_to_end(&mut bytes)?;
    let manifest: AgentHostPackManifest = serde_json::from_slice(&bytes)?;
    if manifest.format != AGENT_HOST_PACK_FORMAT {
        return Err(AgentHostError::Pack(format!(
            "unsupported Agent Host pack format: {}",
            manifest.format
        )));
    }
    Ok(manifest)
}

pub fn verify_agent_host_pack(path: &Path) -> Result<AgentHostPackVerification, AgentHostError> {
    let manifest = read_agent_host_manifest(path)?;
    let file = File::open(path)?;
    let mut archive = ZipArchive::new(file)?;
    let mut total_bytes = 0u64;
    for entry in &manifest.files {
        validate_archive_path(&entry.path)?;
        let mut zip_entry = archive.by_name(&entry.path).map_err(|_| {
            AgentHostError::Pack(format!("listed entry missing from zip: {}", entry.path))
        })?;
        let mut hasher = Sha256::new();
        let mut buffer = vec![0u8; CHUNK_SIZE];
        let mut size = 0u64;
        loop {
            let read = zip_entry.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            hasher.update(&buffer[..read]);
            size += read as u64;
        }
        if size != entry.size_bytes {
            return Err(AgentHostError::Pack(format!(
                "size mismatch for {}",
                entry.path
            )));
        }
        let digest = hex::encode(hasher.finalize());
        if digest != entry.sha256 {
            return Err(AgentHostError::Pack(format!(
                "checksum mismatch for {}",
                entry.path
            )));
        }
        total_bytes += size;
    }
    Ok(AgentHostPackVerification {
        format: manifest.format,
        files_checked: manifest.files.len(),
        sessions: manifest.project.sessions.len(),
        total_bytes,
    })
}

fn recompute_project_summary(tree: &mut AgentHostProjectTree) {
    let internal = tree.sessions.iter().filter(|session| !session.external).count();
    let external = tree.sessions.len().saturating_sub(internal);
    tree.project.session_count = tree.sessions.len();
    tree.project.internal_session_count = internal;
    tree.project.external_session_count = external;
    tree.project.visible_chat_count = tree
        .sessions
        .iter()
        .map(|session| session.visible_chat_count)
        .sum();
    tree.project.all_chat_count = tree
        .sessions
        .iter()
        .map(|session| session.all_chat_count)
        .sum();
}

fn collect_selected_ids(tree: &AgentHostProjectTree) -> SelectedIds {
    let mut selected = SelectedIds::default();
    for session in &tree.sessions {
        selected.sessions.insert(session.uri.clone());
        let identity = session_identity(&session.uri);
        selected.tokens.insert(session.uri.clone());
        selected.tokens.insert(identity.clone());
        selected.session_identities.insert(identity.clone());
        for name in directory_name_candidates(&session.uri) {
            selected.session_data_exact_dirs.insert(name);
        }
        if let Some(id) = uri_tail(&session.uri) {
            selected.session_data_ids.insert(id);
        }
        if session.provider == "claude" && session.uri.starts_with("claude:/") {
            if let Some(id) = uri_tail(&session.uri) {
                // Provider-owned internal sessions may have replaced their
                // original SDK transcript with a newer chat SDK session. The
                // original filename is still worth capturing when present, but
                // only external sessions require it.
                selected.all_sdk_ids.insert(id.clone());
                if session.external {
                    selected.required_sdk_ids.insert(id);
                }
            }
        }
        for chat in &session.chats {
            selected.chats.insert(chat.uri.clone());
            selected.tokens.insert(chat.uri.clone());
            for name in directory_name_candidates(&chat.uri) {
                selected.session_data_exact_dirs.insert(name);
            }
            if let Some(id) = uri_tail(&chat.uri) {
                selected.session_data_ids.insert(id);
            }
            if let Some(sdk) = &chat.provider_session_id {
                selected.tokens.insert(sdk.clone());
                selected.session_data_ids.insert(sdk.clone());
                selected.session_data_exact_dirs.insert(sdk.clone());
                if session.provider == "claude" {
                    selected.required_sdk_ids.insert(sdk.clone());
                    selected.all_sdk_ids.insert(sdk.clone());
                }
            }
            if let Some(resource) = &chat.storage_resource {
                selected.tokens.insert(resource.clone());
                for name in directory_name_candidates(resource) {
                    selected.session_data_exact_dirs.insert(name);
                }
                if let Some(id) = uri_tail(resource) {
                    selected.session_data_ids.insert(id);
                }
            }
            if let Some(origin) = &chat.origin_session_uri {
                selected.tokens.insert(origin.clone());
                for name in directory_name_candidates(origin) {
                    selected.session_data_exact_dirs.insert(name);
                }
                if let Some(id) = uri_tail(origin) {
                    selected.session_data_ids.insert(id.clone());
                    if session.provider == "claude" && origin.starts_with("claude:/") {
                        selected.all_sdk_ids.insert(id);
                    }
                }
            }
        }
    }
    if let Some(uri) = &tree.project.project_uri {
        selected.tokens.insert(uri.clone());
    }
    selected
}

fn uri_tail(uri: &str) -> Option<String> {
    let (_, tail) = uri.split_once(":/")?;
    if tail.is_empty() || tail.contains(['/', '\\', ':']) {
        None
    } else {
        Some(tail.to_string())
    }
}

fn session_identity(uri: &str) -> String {
    uri_tail(uri).unwrap_or_else(|| uri.to_string())
}

/// Agent Host session-data directories are generally named from the storage URI
/// by joining the authority/path components with '-'. Examples seen in the
/// catalog: `<chat-id>-<base64 provider URI>`, `default-<base64 URI>`, and
/// `<session-id>`. Provider SDK peer chats may instead use a hashed
/// `chat-<sha>` directory, which is resolved by inspecting session.db metadata.
fn directory_name_candidates(uri: &str) -> Vec<String> {
    let rest = if let Some((_, rest)) = uri.split_once("://") {
        rest
    } else if let Some((_, rest)) = uri.split_once(":/") {
        rest
    } else {
        return Vec::new();
    };
    if rest.is_empty() {
        return Vec::new();
    }
    let joined = rest.replace('/', "-");
    let mut candidates = vec![joined];
    if let Some(last) = rest.rsplit('/').next() {
        if !last.is_empty() && !candidates.iter().any(|item| item == last) {
            candidates.push(last.to_string());
        }
    }
    candidates
}

fn sqlite_snapshot(source: &Path, dest: &Path) -> Result<i64, AgentHostError> {
    if dest.exists() {
        fs::remove_file(dest)?;
    }
    let source_conn = Connection::open_with_flags(
        source,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )?;
    source_conn.backup(rusqlite::MAIN_DB, dest, None)?;
    let dest_conn = Connection::open_with_flags(dest, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let version = dest_conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
    Ok(version)
}

fn sqlite_user_version(path: &Path) -> Result<i64, AgentHostError> {
    let connection = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    Ok(connection.pragma_query_value(None, "user_version", |row| row.get(0))?)
}

fn filter_central_database(
    path: &Path,
    selected_sessions: &HashSet<String>,
    selected_chats: &HashSet<String>,
    tokens: &HashSet<String>,
) -> Result<(), AgentHostError> {
    let mut connection = Connection::open(path)?;
    connection.execute_batch("PRAGMA foreign_keys = OFF;")?;
    let transaction = connection.transaction()?;
    transaction.execute_batch(
        "CREATE TEMP TABLE _selected_sessions (value TEXT PRIMARY KEY);
         CREATE TEMP TABLE _selected_chats (value TEXT PRIMARY KEY);
         CREATE TEMP TABLE _selected_tokens (value TEXT PRIMARY KEY);",
    )?;
    for value in selected_sessions {
        transaction.execute(
            "INSERT OR IGNORE INTO temp._selected_sessions (value) VALUES (?1)",
            params![value],
        )?;
    }
    for value in selected_chats {
        transaction.execute(
            "INSERT OR IGNORE INTO temp._selected_chats (value) VALUES (?1)",
            params![value],
        )?;
    }
    for value in tokens {
        transaction.execute(
            "INSERT OR IGNORE INTO temp._selected_tokens (value) VALUES (?1)",
            params![value],
        )?;
    }

    let tables: Vec<String> = {
        let mut statement = transaction.prepare(
            "select name from sqlite_master where type = 'table' and name not like 'sqlite_%'",
        )?;
        let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
        let mut tables = Vec::new();
        for row in rows {
            tables.push(row?);
        }
        tables
    };

    for table in tables {
        match table.as_str() {
            "sessions"
            | "sessions_v2"
            | "session_chat_catalogs"
            | "session_chat_state"
            | "session_chats"
            | "session_folder_state"
            | "session_state"
            | "session_state_values"
            | "chat_row_mirror"
            | "worktree_co_owners" => {
                delete_not_selected(
                    &transaction,
                    &table,
                    "session_uri",
                    "_selected_sessions",
                )?;
            }
            "chats_v2" => {
                delete_not_selected(
                    &transaction,
                    &table,
                    "owner_session_uri",
                    "_selected_sessions",
                )?;
            }
            "scratch_folders" => {
                delete_not_selected(&transaction, &table, "chat_uri", "_selected_chats")?;
            }
            "pending_worktree_removals" => {
                transaction.execute_batch(
                    "DELETE FROM pending_worktree_removals
                     WHERE owner_session IS NOT NULL
                       AND owner_session NOT IN (SELECT value FROM temp._selected_sessions);",
                )?;
            }
            "metadata" => {
                transaction.execute_batch(
                    "DELETE FROM metadata
                     WHERE NOT EXISTS (
                       SELECT 1 FROM temp._selected_tokens t
                       WHERE instr(metadata.key, t.value) > 0
                          OR instr(COALESCE(metadata.value, ''), t.value) > 0
                     );",
                )?;
            }
            other => {
                return Err(AgentHostError::Unsupported(format!(
                    "Agent Host table {other} is not covered by the v{AGENT_HOST_SCHEMA_VERSION} export filter"
                )));
            }
        }
    }
    transaction.commit()?;
    let _ = connection.execute_batch("VACUUM;");
    Ok(())
}

fn delete_not_selected(
    transaction: &rusqlite::Transaction<'_>,
    table: &str,
    column: &str,
    selected_table: &str,
) -> Result<(), AgentHostError> {
    let sql = format!(
        "DELETE FROM {} WHERE {} IS NULL OR {} NOT IN (SELECT value FROM temp.{})",
        quote_identifier(table),
        quote_identifier(column),
        quote_identifier(column),
        quote_identifier(selected_table)
    );
    transaction.execute_batch(&sql)?;
    Ok(())
}

fn quote_identifier(identifier: &str) -> String {
    format!("\"{}\"", identifier.replace('"', "\"\""))
}

fn collect_session_data(
    agent_session_data_dir: &Path,
    candidate_ids: &HashSet<String>,
    exact_dirs: &HashSet<String>,
    selected_chat_uris: &HashSet<String>,
    selected_sdk_ids: &HashSet<String>,
    work_dir: &Path,
    items: &mut Vec<PackItem>,
    counter: &mut usize,
) -> Result<(), AgentHostError> {
    if !agent_session_data_dir.is_dir() {
        return Ok(());
    }
    let mut directories: Vec<PathBuf> = fs::read_dir(agent_session_data_dir)?
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false))
        .map(|entry| entry.path())
        .filter(|directory| {
            let name = directory
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default();
            candidate_ids
                .iter()
                .any(|id| name == id || name.starts_with(&format!("{id}-")))
                || exact_dirs.contains(name)
        })
        .collect();
    directories.sort();

    // Chat data directories can be stored under a hashed `chat-<sha256>` name
    // that cannot be derived from the chat URI. Their session_metadata still
    // names the runtime chat and/or SDK session, so use that relationship to
    // attach the remaining chat data directories to the selected chats.
    let selected_dir_names: HashSet<String> = directories
        .iter()
        .filter_map(|directory| directory.file_name().and_then(|name| name.to_str()))
        .map(str::to_string)
        .collect();
    for entry in fs::read_dir(agent_session_data_dir)?.filter_map(Result::ok) {
        if !entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) {
            continue;
        }
        let directory = entry.path();
        let Some(name) = directory.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if selected_dir_names.contains(name) {
            continue;
        }
        if session_data_dir_references_selection(
            &directory,
            selected_chat_uris,
            selected_sdk_ids,
        )? {
            directories.push(directory);
        }
    }
    directories.sort();
    directories.dedup();

    for directory in directories {
        let directory_name = directory
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| {
                AgentHostError::Pack(format!(
                    "session data directory has an invalid name: {}",
                    directory.display()
                ))
            })?;
        let mut files: Vec<PathBuf> = WalkDir::new(&directory)
            .follow_links(false)
            .sort_by_file_name()
            .into_iter()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_type().is_file())
            .map(|entry| entry.into_path())
            .collect();
        files.sort();
        for file in files {
            let file_name = file
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default();
            if file_name.ends_with("-wal")
                || file_name.ends_with("-shm")
                || file_name.ends_with("-journal")
            {
                continue;
            }
            let relative = file.strip_prefix(&directory).map_err(|_| {
                AgentHostError::Pack(format!(
                    "file is not under its session data directory: {}",
                    file.display()
                ))
            })?;
            let archive_path = format!(
                "agent-session-data/{}/{}",
                directory_name,
                path_to_archive(relative)?
            );
            if is_sqlite_file(&file) {
                *counter += 1;
                let snapshot = work_dir.join(format!("session-db-{counter}.db"));
                let version = sqlite_snapshot(&file, &snapshot)?;
                add_pack_item(
                    items,
                    archive_path,
                    snapshot,
                    "session_data_db".into(),
                    Some(version),
                )?;
            } else {
                add_pack_item(
                    items,
                    archive_path,
                    file,
                    "session_data".into(),
                    None,
                )?;
            }
        }
    }
    Ok(())
}

fn session_data_dir_references_selection(
    directory: &Path,
    selected_chat_uris: &HashSet<String>,
    selected_sdk_ids: &HashSet<String>,
) -> Result<bool, AgentHostError> {
    let session_db = directory.join("session.db");
    if !session_db.is_file() {
        return Ok(false);
    }
    let connection = match Connection::open_with_flags(
        &session_db,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    ) {
        Ok(connection) => connection,
        Err(_) => return Ok(false),
    };
    let has_metadata = connection
        .query_row(
            "select 1 from sqlite_master where type = 'table' and name = 'session_metadata'",
            [],
            |_| Ok(true),
        )
        .optional()?
        .unwrap_or(false);
    if !has_metadata {
        return Ok(false);
    }
    let mut statement = connection.prepare("select key, value from session_metadata")?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, Option<String>>(1)?,
        ))
    })?;
    for row in rows {
        let (key, value) = row?;
        let Some(value) = value else {
            continue;
        };
        match key.as_str() {
            "agentHost.chatProviderData" | "defaultChatProviderData" | "chatProviderData" => {
                if let Ok(json) = serde_json::from_str::<JsonValue>(&value) {
                    if json
                        .get("sdkSessionId")
                        .and_then(JsonValue::as_str)
                        .is_some_and(|sdk| selected_sdk_ids.contains(sdk))
                    {
                        return Ok(true);
                    }
                }
            }
            "peerChatBacking" => {
                if selected_sdk_ids
                    .iter()
                    .any(|sdk| value.contains(sdk))
                {
                    return Ok(true);
                }
            }
            "agentHost.chatConfigValues" => {
                if let Ok(json) = serde_json::from_str::<JsonValue>(&value) {
                    if json
                        .get("chat")
                        .and_then(JsonValue::as_str)
                        .is_some_and(|chat| selected_chat_uris.contains(chat))
                    {
                        return Ok(true);
                    }
                }
            }
            _ => {}
        }
    }
    Ok(false)
}

fn is_sqlite_file(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            extension.eq_ignore_ascii_case("db")
                || extension.eq_ignore_ascii_case("sqlite")
                || extension.eq_ignore_ascii_case("sqlite3")
        })
}

fn collect_claude_transcripts(
    claude_home: &Path,
    sdk_ids: &HashSet<String>,
) -> Result<(Vec<PathBuf>, HashSet<String>), AgentHostError> {
    let projects = claude_home.join("projects");
    if !projects.is_dir() || sdk_ids.is_empty() {
        return Ok((Vec::new(), HashSet::new()));
    }
    let mut files = BTreeSet::new();
    let mut found = HashSet::new();
    for entry in WalkDir::new(&projects)
        .follow_links(false)
        .sort_by_file_name()
        .into_iter()
        .filter_map(Result::ok)
    {
        let path = entry.path();
        if entry.file_type().is_file() {
            let file_stem = path.file_stem().and_then(|stem| stem.to_str());
            let file_match = path
                .extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| extension.eq_ignore_ascii_case("jsonl"))
                && file_stem.is_some_and(|stem| sdk_ids.contains(stem));
            if file_match {
                if let Some(stem) = file_stem {
                    found.insert(stem.to_string());
                }
                files.insert(path.to_path_buf());
            } else {
                let ancestor_match = path
                    .components()
                    .filter_map(|component| match component {
                        Component::Normal(value) => value.to_str(),
                        _ => None,
                    })
                    .filter(|component| sdk_ids.contains(*component))
                    .map(str::to_string)
                    .collect::<Vec<_>>();
                if !ancestor_match.is_empty() {
                    for id in ancestor_match {
                        found.insert(id);
                    }
                    files.insert(path.to_path_buf());
                }
            }
        } else if entry.file_type().is_dir() {
            if let Some(name) = path.file_name().and_then(|name| name.to_str()) {
                if sdk_ids.contains(name) {
                    found.insert(name.to_string());
                }
            }
        }
    }
    Ok((files.into_iter().collect(), found))
}

struct CacheExport {
    entries: Vec<JsonValue>,
    warnings: Vec<String>,
}

fn read_agent_host_cache(
    state_db: &Path,
    selected_sessions: &HashSet<String>,
    selected_identities: &HashSet<String>,
    tree: &AgentHostProjectTree,
) -> Result<CacheExport, AgentHostError> {
    if !state_db.is_file() {
        return Ok(CacheExport {
            entries: Vec::new(),
            warnings: vec![format!(
                "VS Code global state database not found at {}; the Agents window cache was not captured.",
                state_db.display()
            )],
        });
    }
    let connection = Connection::open_with_flags(
        state_db,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )?;
    let value: Option<String> = connection
        .query_row(
            "select CAST(value AS TEXT) from ItemTable where key = ?1",
            params![AGENT_HOST_CACHE_KEY],
            |row| row.get(0),
        )
        .optional()?;
    let Some(value) = value else {
        return Ok(CacheExport {
            entries: Vec::new(),
            warnings: vec![format!(
                "VS Code global state key {AGENT_HOST_CACHE_KEY} was not found; the Agents window cache was not captured."
            )],
        });
    };
    let list: JsonValue = serde_json::from_str(&value)?;
    let Some(list) = list.as_array() else {
        return Ok(CacheExport {
            entries: Vec::new(),
            warnings: vec![format!(
                "VS Code global state key {AGENT_HOST_CACHE_KEY} is not a JSON array; the Agents window cache was not captured."
            )],
        });
    };
    let entries: Vec<JsonValue> = list
        .iter()
        .filter(|entry| {
            entry
                .get("session")
                .and_then(JsonValue::as_str)
                .is_some_and(|session| {
                    selected_sessions.contains(session)
                        || selected_identities.contains(&session_identity(session))
                })
        })
        .cloned()
        .collect();
    let cached_identities: HashSet<String> = entries
        .iter()
        .filter_map(|entry| entry.get("session").and_then(JsonValue::as_str))
        .map(session_identity)
        .collect();
    let missing_internal = tree
        .sessions
        .iter()
        .filter(|session| !session.external)
        .filter(|session| !cached_identities.contains(&session_identity(&session.uri)))
        .map(|session| session.uri.clone())
        .collect::<Vec<_>>();
    let mut warnings = Vec::new();
    if !missing_internal.is_empty() {
        warnings.push(format!(
            "{} internal Agent Host session(s) were not present in {AGENT_HOST_CACHE_KEY}; the cache only contains {} selected entries.",
            missing_internal.len(),
            entries.len()
        ));
    }
    Ok(CacheExport { entries, warnings })
}

fn add_pack_item(
    items: &mut Vec<PackItem>,
    archive_path: String,
    source: PathBuf,
    kind: String,
    sqlite_user_version: Option<i64>,
) -> Result<(), AgentHostError> {
    validate_archive_path(&archive_path)?;
    items.push(PackItem {
        archive_path,
        source,
        kind,
        sqlite_user_version,
    });
    Ok(())
}

fn check_duplicate_archive_paths(items: &[PackItem]) -> Result<(), AgentHostError> {
    let mut seen = HashSet::new();
    for item in items {
        if !seen.insert(item.archive_path.as_str()) {
            return Err(AgentHostError::Pack(format!(
                "duplicate archive path: {}",
                item.archive_path
            )));
        }
    }
    Ok(())
}

fn write_pack_zip(
    dest: &Path,
    manifest: &mut AgentHostPackManifest,
    items: &[PackItem],
) -> Result<(usize, u64, u64), AgentHostError> {
    let parent = dest.parent().unwrap_or_else(|| Path::new("."));
    if !parent.as_os_str().is_empty() {
        fs::create_dir_all(parent)?;
    }
    let file_name = dest
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| AgentHostError::Pack("destination has no file name".into()))?;
    let temp_path = parent.join(format!(".{file_name}.tmp-{}", std::process::id()));
    if temp_path.exists() {
        fs::remove_file(&temp_path)?;
    }
    let result = (|| -> Result<(usize, u64, u64), AgentHostError> {
        let file = File::create(&temp_path)?;
        let mut writer = ZipWriter::new(file);
        let mut total_file_bytes = 0u64;
        for item in items {
            let metadata = fs::metadata(&item.source)?;
            let size = metadata.len();
            let options = file_options(&item.archive_path, size);
            writer.start_file(item.archive_path.clone(), options)?;
            let mut input = File::open(&item.source)?;
            let mut hasher = Sha256::new();
            let mut buffer = vec![0u8; CHUNK_SIZE];
            let mut written = 0u64;
            loop {
                let read = input.read(&mut buffer)?;
                if read == 0 {
                    break;
                }
                hasher.update(&buffer[..read]);
                writer.write_all(&buffer[..read])?;
                written += read as u64;
            }
            if written != size {
                return Err(AgentHostError::Pack(format!(
                    "file changed while packing: {}",
                    item.source.display()
                )));
            }
            manifest.files.push(AgentHostPackFile {
                path: item.archive_path.clone(),
                kind: item.kind.clone(),
                sha256: hex::encode(hasher.finalize()),
                size_bytes: written,
                sqlite_user_version: item.sqlite_user_version,
            });
            total_file_bytes += written;
        }
        let manifest_json = serde_json::to_vec_pretty(manifest)?;
        writer.start_file(
            "manifest.json",
            SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
        )?;
        writer.write_all(&manifest_json)?;
        writer.finish()?;
        let archive_bytes = fs::metadata(&temp_path)?.len();
        Ok((items.len(), total_file_bytes, archive_bytes))
    })();
    match result {
        Ok(value) => {
            if let Err(error) = fs::rename(&temp_path, dest) {
                let _ = fs::remove_file(&temp_path);
                return Err(AgentHostError::Io(error));
            }
            Ok(value)
        }
        Err(error) => {
            let _ = fs::remove_file(&temp_path);
            Err(error)
        }
    }
}

fn file_options(path: &str, size: u64) -> SimpleFileOptions {
    let lower = path.to_ascii_lowercase();
    let compressible = lower.ends_with(".json")
        || lower.ends_with(".jsonl")
        || lower.ends_with(".db")
        || lower.ends_with(".sqlite")
        || lower.ends_with(".sqlite3")
        || lower.ends_with(".txt")
        || lower.ends_with(".md");
    let method = if compressible && size <= 64 * 1024 * 1024 {
        CompressionMethod::Deflated
    } else {
        CompressionMethod::Stored
    };
    SimpleFileOptions::default().compression_method(method)
}

fn validate_archive_path(path: &str) -> Result<(), AgentHostError> {
    if path.is_empty() || path.contains('\\') || path.starts_with('/') || path.contains(':') {
        return Err(AgentHostError::Pack(format!(
            "unsafe archive path: {path}"
        )));
    }
    if Path::new(path)
        .components()
        .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(AgentHostError::Pack(format!(
            "unsafe archive path: {path}"
        )));
    }
    Ok(())
}

fn path_to_archive(path: &Path) -> Result<String, AgentHostError> {
    let mut parts = Vec::new();
    for component in path.components() {
        match component {
            Component::Normal(value) => parts.push(
                value
                    .to_str()
                    .ok_or_else(|| {
                        AgentHostError::Pack(format!(
                            "non-UTF-8 path component: {}",
                            path.display()
                        ))
                    })?
                    .to_string(),
            ),
            _ => {
                return Err(AgentHostError::Pack(format!(
                    "path contains an unsafe component: {}",
                    path.display()
                )))
            }
        }
    }
    Ok(parts.join("/"))
}
