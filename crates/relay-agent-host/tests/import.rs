use percent_encoding::{percent_decode_str, utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use relay_agent_host::{
    read_agent_host_manifest, verify_agent_host_pack, AgentHostExportOptions,
    AgentHostImportOptions, AgentHostPaths, AgentHostStore,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use sha1::Sha1;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use tempfile::tempdir;
use url::Url;

const SESSION_URI: &str = "ahp-session:/s1";
const STORAGE_CHAT_URI: &str = "ahp-chat://default/storage-chat-1";
const RUNTIME_CHAT_URI: &str = "ahp-chat:/runtime-chat-1";
const PEER_CHAT_URI: &str = "ahp-chat:/runtime-chat-2";
const SDK_DEFAULT: &str = "sdk-default";
const SDK_PEER: &str = "sdk-peer";
const CACHE_KEY: &str = "localAgentHost.cachedSessions.v5";
const URI_QUOTE: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'/')
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

fn sha256_text(text: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(text.as_bytes());
    hex::encode(hasher.finalize())
}

fn sha1_text(text: &str) -> String {
    let mut hasher = Sha1::new();
    hasher.update(text.as_bytes());
    hex::encode(hasher.finalize())
}

fn comparison_key(uri: &str) -> String {
    if uri
        .get(..8)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("file:///"))
    {
        let decoded = percent_decode_str(&uri[8..]).decode_utf8_lossy();
        let lower = decoded.to_lowercase();
        let encoded = utf8_percent_encode(&lower, URI_QUOTE);
        format!("file:///{}", encoded)
    } else {
        uri.to_lowercase()
    }
}

fn scope_key(comparison: &str) -> (String, String) {
    let array_json = serde_json::to_string(&vec![comparison]).unwrap();
    let id = sha1_text(&array_json);
    (array_json, id)
}

fn file_uri(path: &Path) -> String {
    Url::from_file_path(path).unwrap().to_string()
}

fn native_path(path: &Path) -> String {
    path.to_string_lossy().replace('/', "\\")
}

fn encode_claude_dir(path: &Path) -> String {
    path.to_string_lossy()
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() {
                character
            } else {
                '-'
            }
        })
        .collect()
}

struct Fixture {
    _root: tempfile::TempDir,
    source_project: PathBuf,
    target_project: PathBuf,
    source_uri: String,
    target_uri: String,
    source_code: PathBuf,
    source_claude: PathBuf,
    target_code: PathBuf,
    target_claude: PathBuf,
    pack: PathBuf,
    source_payload: String,
    source_catalog: String,
    source_storage_hash: String,
    source_runtime_hash: String,
    source_peer_metadata: String,
    source_chat_identity: String,
    source_legacy_mirror: String,
    source_working_directories: String,
}

impl Fixture {
    fn target_store(&self) -> AgentHostStore {
        AgentHostStore::new(AgentHostPaths::from_code_root_with_claude(
            self.target_code.clone(),
            self.target_claude.clone(),
        ))
    }

    fn source_central(&self) -> PathBuf {
        self.source_code
            .join("User")
            .join("globalStorage")
            .join("agent-host.db")
    }

    fn target_central(&self) -> PathBuf {
        self.target_code
            .join("User")
            .join("globalStorage")
            .join("agent-host.db")
    }

    fn target_state(&self) -> PathBuf {
        self.target_code
            .join("User")
            .join("globalStorage")
            .join("state.vscdb")
    }
}

fn make_fixture() -> Fixture {
    let root = tempdir().unwrap();
    let source_project = root.path().join("源项目SourceProject");
    let target_project = root.path().join("目标项目TargetProject");
    let source_code = root.path().join("source-code");
    let source_claude = root.path().join("source-claude");
    let target_code = root.path().join("target-code");
    let target_claude = root.path().join("target-claude");
    fs::create_dir_all(&source_project).unwrap();
    fs::create_dir_all(&target_project).unwrap();
    fs::create_dir_all(source_code.join("User").join("globalStorage")).unwrap();
    fs::create_dir_all(source_code.join("agentSessionData").join("s1")).unwrap();
    fs::create_dir_all(target_code.join("User").join("globalStorage")).unwrap();
    fs::create_dir_all(target_claude.join("projects")).unwrap();
    let source_uri = file_uri(&source_project);
    let target_uri = file_uri(&target_project);

    let payload_value = json!({
        "data": {
            "summary": "Source Session",
            "titleSource": "user",
            "workingDirectories": [source_uri],
            "isArchived": false,
            "isRead": false,
            "chats": [
                {
                    "uri": STORAGE_CHAT_URI,
                    "kind": "default",
                    "order": 0,
                    "summary": "Source Session",
                    "workingDirectories": [source_uri]
                },
                {
                    "uri": PEER_CHAT_URI,
                    "kind": "peer",
                    "order": 1,
                    "summary": "Peer Chat",
                    "workingDirectories": [source_uri]
                }
            ]
        }
    });
    let source_payload = serde_json::to_string(&payload_value).unwrap();
    let source_storage_hash = sha256_text(&source_payload);
    let runtime_payload = source_payload.replace(STORAGE_CHAT_URI, RUNTIME_CHAT_URI);
    let source_runtime_hash = sha256_text(&runtime_payload);
    let source_catalog = serde_json::to_string(&json!([
        &source_runtime_hash,
        &source_storage_hash
    ]))
    .unwrap();

    let default_chat_metadata = serde_json::to_string(&json!({
        "data": {
            "changes": {"additions": 10, "deletions": 2},
            "interactivity": "full",
            "summary": "Source Session",
            "titleSource": "user"
        },
        "metadataVersion": 1
    }))
    .unwrap();
    let source_peer_metadata = serde_json::to_string(&json!({
        "data": {
            "changes": {"additions": 4, "deletions": 1},
            "interactivity": "full",
            "summary": "Peer Chat",
            "titleSource": "user",
            "project": {"workingDirectory": source_uri}
        },
        "metadataVersion": 1
    }))
    .unwrap();
    let source_chat_identity = json!({
        "runtime": RUNTIME_CHAT_URI,
        "storage": STORAGE_CHAT_URI
    })
    .to_string();
    let source_legacy_mirror = json!({
        "value": {"workingDirectory": source_uri}
    })
    .to_string();
    let source_working_directories = json!([source_uri]).to_string();

    let central = Connection::open(source_code.join("User").join("globalStorage").join("agent-host.db"))
        .unwrap();
    central
        .execute_batch(
            r#"
            create table sessions_v2 (
                session_uri text primary key,
                provider text not null,
                start_time integer not null,
                external integer,
                registration_source text,
                modified_time integer not null,
                payload text not null,
                payload_hash text not null
            );
            create table chats_v2 (
                chat_uri text primary key,
                owner_session_uri text not null,
                chat_order integer,
                provider_data text,
                parent_chat text,
                origin text,
                working_directories text,
                is_read integer,
                archived integer,
                storage_resource text,
                origin_session_uri text,
                metadata text,
                metadata_hash text,
                tombstoned integer not null default 0
            );
            create table session_chat_state (
                session_uri text not null,
                chat_uri text not null,
                is_default integer not null,
                title text,
                title_source text,
                working_directories text,
                launch_working_directories text,
                primary key (session_uri, chat_uri)
            );
            create table session_state_values (
                session_uri text not null,
                key text not null,
                value text,
                primary key (session_uri, key)
            );
            create table metadata (key text primary key, value text);
            pragma user_version = 22;
            "#,
        )
        .unwrap();
    central
        .execute(
            "insert into sessions_v2 (session_uri, provider, start_time, external, registration_source, modified_time, payload, payload_hash) values (?, ?, ?, ?, ?, ?, ?, ?)",
            params![
                SESSION_URI,
                "claude",
                1_700_000_000_000i64,
                0i64,
                "explicit",
                1_700_000_010_000i64,
                source_payload,
                source_storage_hash,
            ],
        )
        .unwrap();
    central
        .execute(
            "insert into chats_v2 (chat_uri, owner_session_uri, chat_order, provider_data, parent_chat, origin, working_directories, is_read, archived, storage_resource, origin_session_uri, metadata, metadata_hash) values (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            params![
                STORAGE_CHAT_URI,
                SESSION_URI,
                0i64,
                json!({"sdkSessionId": SDK_DEFAULT}).to_string(),
                Option::<String>::None,
                json!({"kind": "user"}).to_string(),
                source_working_directories,
                1i64,
                0i64,
                STORAGE_CHAT_URI,
                Option::<String>::None,
                default_chat_metadata,
                sha256_text(&default_chat_metadata),
            ],
        )
        .unwrap();
    central
        .execute(
            "insert into chats_v2 (chat_uri, owner_session_uri, chat_order, provider_data, parent_chat, origin, working_directories, is_read, archived, storage_resource, origin_session_uri, metadata, metadata_hash) values (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            params![
                PEER_CHAT_URI,
                SESSION_URI,
                1i64,
                json!({"sdkSessionId": SDK_PEER}).to_string(),
                Option::<String>::None,
                json!({"kind": "user"}).to_string(),
                source_working_directories,
                0i64,
                0i64,
                PEER_CHAT_URI,
                Option::<String>::None,
                source_peer_metadata,
                sha256_text(&source_peer_metadata),
            ],
        )
        .unwrap();
    for (chat, title, is_default) in [
        (STORAGE_CHAT_URI, "Source Session", true),
        (PEER_CHAT_URI, "Peer Chat", false),
    ] {
        central
            .execute(
                "insert into session_chat_state (session_uri, chat_uri, is_default, title, title_source, working_directories, launch_working_directories) values (?, ?, ?, ?, ?, ?, ?)",
                params![
                    SESSION_URI,
                    chat,
                    if is_default { 1i64 } else { 0i64 },
                    title,
                    "user",
                    source_working_directories,
                    source_working_directories,
                ],
            )
            .unwrap();
    }
    central
        .execute(
            "insert into session_state_values (session_uri, key, value) values (?, ?, ?), (?, ?, ?)",
            params![
                SESSION_URI,
                "agentHost.sessionWorkingDirectories",
                source_working_directories,
                SESSION_URI,
                "sessionArtifacts",
                json!([{"link": source_uri}]).to_string(),
            ],
        )
        .unwrap();
    for (key, value) in [
        (
            format!("sessionStorageCatalogHash:{SESSION_URI}"),
            source_catalog.clone(),
        ),
        (
            format!("chatStorageIdentity:{RUNTIME_CHAT_URI}"),
            source_chat_identity.clone(),
        ),
        (
            format!("sessionStateLegacyMirror:{SESSION_URI}"),
            source_legacy_mirror.clone(),
        ),
    ] {
        central
            .execute(
                "insert into metadata (key, value) values (?, ?)",
                params![key, value],
            )
            .unwrap();
    }
    drop(central);

    let session_db = source_code
        .join("agentSessionData")
        .join("s1")
        .join("session.db");
    let source_session = Connection::open(&session_db).unwrap();
    source_session
        .execute_batch(
            r#"
            create table session_metadata (key text primary key, value text, turn_id text);
            create table catalog_sync_snapshot (
                singleton_id integer primary key,
                session_generation text,
                source_revision integer,
                projection_version integer,
                acknowledged_hash text,
                pending_hash text,
                pending_payload text
            );
            create table file_edits (
                turn_id text,
                tool_call_id text,
                file_path text,
                edit_type text,
                original_path text,
                before_content text,
                after_content text,
                added_lines integer,
                removed_lines integer
            );
            pragma user_version = 20;
            "#,
        )
        .unwrap();
    let source_native = native_path(&source_project);
    let source_file_path = format!("{source_native}\\src\\main.rs");
    let before_content = format!("before {source_native}");
    let after_content = format!("after {source_native}");
    source_session
        .execute_batch(
            "insert into session_metadata (key, value, turn_id) values
                ('customTitle', 'Source Session', null),
                ('claude.workingDirectories', '[\"file:///placeholder\"]', null),
                ('sessionStorageCatalogHash', '[]', null);",
        )
        .unwrap();
    source_session
        .execute(
            "update session_metadata set value = ?1 where key = 'claude.workingDirectories'",
            params![source_working_directories],
        )
        .unwrap();
    source_session
        .execute(
            "update session_metadata set value = ?1 where key = 'sessionStorageCatalogHash'",
            params![source_catalog],
        )
        .unwrap();
    source_session
        .execute(
            "insert into catalog_sync_snapshot (singleton_id, session_generation, source_revision, projection_version, acknowledged_hash, pending_hash, pending_payload) values (1, 'generation-1', 1, 2, ?, null, null)",
            params![source_storage_hash],
        )
        .unwrap();
    source_session
        .execute(
            "insert into file_edits (turn_id, tool_call_id, file_path, edit_type, original_path, before_content, after_content, added_lines, removed_lines) values ('t1', 'tool-1', ?, 'update', null, ?, ?, 1, 1)",
            params![source_file_path, before_content, after_content],
        )
        .unwrap();
    drop(source_session);

    let source_state = Connection::open(source_code.join("User").join("globalStorage").join("state.vscdb"))
        .unwrap();
    source_state
        .execute_batch("create table ItemTable (key text primary key, value text);")
        .unwrap();
    let source_comparison = comparison_key(&source_uri);
    let (source_scope_key, source_scope_id) = scope_key(&source_comparison);
    let source_cache = json!([{
        "session": SESSION_URI,
        "provider": "claude",
        "summary": "Source Session",
        "startTime": 1_700_000_000_000i64,
        "modifiedTime": 1_700_000_010_000i64,
        "workingDirectory": source_uri,
        "chats": [
            {"chat": STORAGE_CHAT_URI, "kind": "default", "summary": "Source Session"},
            {"chat": PEER_CHAT_URI, "kind": "peer", "summary": "Peer Chat"}
        ],
        "workingDirectoryKeys": { source_uri.clone(): source_comparison },
        "workingDirectoryScopeIds": { source_scope_key: source_scope_id }
    }]);
    source_state
        .execute(
            "insert into ItemTable (key, value) values (?, ?)",
            params![CACHE_KEY, serde_json::to_string(&source_cache).unwrap()],
        )
        .unwrap();
    drop(source_state);

    let source_project_dir = source_claude.join("projects").join(encode_claude_dir(&source_project));
    fs::create_dir_all(source_project_dir.join(SDK_DEFAULT).join("subagents")).unwrap();
    let source_transcript_line = serde_json::to_string(&json!({
        "type": "user",
        "cwd": source_native.clone(),
        "message": {"role": "user", "content": format!("check {source_native}")},
        "note": format!("historical {source_native}")
    }))
    .unwrap()
        + "\n";
    fs::write(
        source_project_dir.join(format!("{SDK_DEFAULT}.jsonl")),
        &source_transcript_line,
    )
    .unwrap();
    fs::write(
        source_project_dir.join(format!("{SDK_PEER}.jsonl")),
        &source_transcript_line,
    )
    .unwrap();
    fs::write(
        source_project_dir
            .join(SDK_DEFAULT)
            .join("subagents")
            .join("agent-1.jsonl"),
        &source_transcript_line,
    )
    .unwrap();

    let pack = root.path().join("source.agent-host.relaypack");
    let source_store = AgentHostStore::new(AgentHostPaths::from_code_root_with_claude(
        source_code.clone(),
        source_claude.clone(),
    ));
    source_store
        .export_project(
            source_project.to_string_lossy().as_ref(),
            &pack,
            &AgentHostExportOptions::default(),
        )
        .unwrap();

    // Target catalog: the copied source schema with all catalog rows removed, plus one
    // unrelated session that must survive the import.
    let target_central = target_code
        .join("User")
        .join("globalStorage")
        .join("agent-host.db");
    fs::copy(
        source_code
            .join("User")
            .join("globalStorage")
            .join("agent-host.db"),
        &target_central,
    )
    .unwrap();
    let target_connection = Connection::open(&target_central).unwrap();
    target_connection
        .execute_batch("PRAGMA foreign_keys = OFF;")
        .unwrap();
    let tables: Vec<String> = {
        let mut statement = target_connection
            .prepare("select name from sqlite_master where type='table' and name not like 'sqlite_%'")
            .unwrap();
        let rows = statement.query_map([], |row| row.get::<_, String>(0)).unwrap();
        rows.map(Result::unwrap).collect()
    };
    for table in tables {
        target_connection
            .execute_batch(&format!("DELETE FROM \"{table}\";"))
            .unwrap();
    }
    let dummy_payload = serde_json::to_string(&json!({
        "data": {
            "summary": "Other Session",
            "titleSource": "user",
            "workingDirectories": ["file:///other"],
            "chats": []
        }
    }))
    .unwrap();
    let dummy_hash = sha256_text(&dummy_payload);
    target_connection
        .execute(
            "insert into sessions_v2 (session_uri, provider, start_time, external, registration_source, modified_time, payload, payload_hash) values (?, ?, ?, ?, ?, ?, ?, ?)",
            params![
                "ahp-session:/other",
                "claude",
                1_600_000_000_000i64,
                0i64,
                "explicit",
                1_600_000_010_000i64,
                dummy_payload,
                dummy_hash,
            ],
        )
        .unwrap();
    drop(target_connection);

    let target_state = target_code
        .join("User")
        .join("globalStorage")
        .join("state.vscdb");
    let target_state_connection = Connection::open(&target_state).unwrap();
    target_state_connection
        .execute_batch("create table ItemTable (key text primary key, value text);")
        .unwrap();
    let dummy_cache = json!([{
        "session": "ahp-session:/other",
        "summary": "Other Session",
        "modifiedTime": 1i64
    }]);
    target_state_connection
        .execute(
            "insert into ItemTable (key, value) values (?, ?)",
            params![CACHE_KEY, serde_json::to_string(&dummy_cache).unwrap()],
        )
        .unwrap();
    drop(target_state_connection);

    Fixture {
        _root: root,
        source_project,
        target_project,
        source_uri,
        target_uri,
        source_code,
        source_claude,
        target_code,
        target_claude,
        pack,
        source_payload,
        source_catalog,
        source_storage_hash,
        source_runtime_hash,
        source_peer_metadata,
        source_chat_identity,
        source_legacy_mirror,
        source_working_directories,
    }
}

fn target_expected_catalog(fixture: &Fixture) -> (String, String) {
    let target_payload = fixture.source_payload.replace(&fixture.source_uri, &fixture.target_uri);
    let target_storage = sha256_text(&target_payload);
    let target_runtime_payload = target_payload.replace(STORAGE_CHAT_URI, RUNTIME_CHAT_URI);
    let target_runtime = sha256_text(&target_runtime_payload);
    let catalog = serde_json::to_string(&json!([target_runtime, target_storage])).unwrap();
    (catalog, target_storage)
}

#[test]
fn dry_run_then_import_preserves_tree_data_and_remaps_paths() {
    let fixture = make_fixture();
    assert!(fixture.pack.is_file());
    assert_eq!(verify_agent_host_pack(&fixture.pack).unwrap().sessions, 1);
    let manifest = read_agent_host_manifest(&fixture.pack).unwrap();
    assert_eq!(manifest.source.project_path, fixture.source_project);
    assert!(
        manifest
            .files
            .iter()
            .any(|file| file.kind == "session_data_db"),
        "export should include the session database"
    );
    assert!(
        manifest.files.iter().filter(|file| file.kind == "claude_transcript").count() >= 2,
        "export should include the Claude transcripts"
    );

    let target_store = fixture.target_store();
    let dry_options = AgentHostImportOptions {
        target_project_path: fixture.target_project.clone(),
        apply: false,
        backup_root: None,
    };
    let dry_report = target_store.import_project(&fixture.pack, &dry_options).unwrap();
    assert!(dry_report.ready, "{:?}", dry_report.conflicts);
    assert!(!dry_report.applied);
    assert_eq!(dry_report.sessions, 1);
    assert_eq!(dry_report.visible_chats, 2);
    assert_eq!(dry_report.all_chats, 2);
    assert_eq!(dry_report.cache_entries, 1);
    assert_eq!(dry_report.session_data_dbs, 1);
    assert_eq!(dry_report.transcript_files, 3);
    assert_eq!(dry_report.target_session_data_dirs, vec!["s1"]);
    assert!(
        dry_report
            .target_claude_project_dirs
            .iter()
            .any(|dir| dir.ends_with(encode_claude_dir(&fixture.target_project)))
    );

    // A dry run must not write any target data.
    let target_central = fixture.target_central();
    let connection = Connection::open(&target_central).unwrap();
    let count: i64 = connection
        .query_row("select count(*) from sessions_v2", [], |row| row.get(0))
        .unwrap();
    assert_eq!(count, 1, "the unrelated target session must remain");
    let pre_apply_sessions: Vec<String> = {
        let mut statement = connection
            .prepare("select session_uri from sessions_v2 order by session_uri")
            .unwrap();
        statement
            .query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    assert_eq!(pre_apply_sessions, vec!["ahp-session:/other"]);
    drop(connection);
    let target_state = fixture.target_state();
    let state = Connection::open(&target_state).unwrap();
    let cache_value: String = state
        .query_row("select value from ItemTable where key = ?1", [CACHE_KEY], |row| row.get(0))
        .unwrap();
    let cache_entries: Vec<Value> = serde_json::from_str(&cache_value).unwrap();
    assert_eq!(cache_entries.len(), 1);
    assert_eq!(cache_entries[0]["session"], "ahp-session:/other");
    drop(state);
    let target_transcript = fixture
        .target_claude
        .join("projects")
        .join(encode_claude_dir(&fixture.target_project))
        .join(format!("{SDK_DEFAULT}.jsonl"));
    assert!(!target_transcript.exists(), "dry run must not copy transcript files");
    assert!(!fixture.target_code.join("agentSessionData").join("s1").exists());

    let apply_options = AgentHostImportOptions {
        target_project_path: fixture.target_project.clone(),
        apply: true,
        backup_root: None,
    };
    let report = target_store
        .import_project(&fixture.pack, &apply_options)
        .unwrap();
    assert!(report.applied, "{:?}", report.conflicts);
    assert!(report.ready);
    let verification = report.verification.as_ref().expect("verification missing");
    assert!(verification.passed(), "{:?}", verification.issues);
    assert_eq!(verification.sessions_found, 1);
    assert_eq!(verification.chats_found, 2);
    assert_eq!(verification.cache_entries_found, 1);
    assert_eq!(verification.session_db_files_checked, 1);
    assert_eq!(verification.transcript_files_checked, 3);
    let backup_dir = report.backup_dir.as_ref().expect("backup directory missing");
    assert!(backup_dir.is_dir());
    assert!(backup_dir.join("backup-manifest.json").is_file());
    let backup_db = backup_dir.join("agent-host.db");
    assert!(backup_db.is_file());
    {
        let backup_connection = Connection::open(&backup_db).unwrap();
        let backup_count: i64 = backup_connection
            .query_row("select count(*) from sessions_v2", [], |row| row.get(0))
            .unwrap();
        assert_eq!(backup_count, 1);
    }

    let (target_catalog, target_storage_hash) = target_expected_catalog(&fixture);
    let target_payload = fixture.source_payload.replace(&fixture.source_uri, &fixture.target_uri);
    let target_peer_metadata = fixture
        .source_peer_metadata
        .replace(&fixture.source_uri, &fixture.target_uri);
    let target_legacy_mirror = fixture
        .source_legacy_mirror
        .replace(&fixture.source_uri, &fixture.target_uri);
    let target_working_directories = fixture
        .source_working_directories
        .replace(&fixture.source_uri, &fixture.target_uri);

    let connection = Connection::open(&target_central).unwrap();
    let total_sessions: i64 = connection
        .query_row("select count(*) from sessions_v2", [], |row| row.get(0))
        .unwrap();
    assert_eq!(total_sessions, 2, "the unrelated target session must be preserved");
    let (payload, payload_hash): (String, String) = connection
        .query_row(
            "select payload, payload_hash from sessions_v2 where session_uri = ?1",
            [SESSION_URI],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(payload, target_payload);
    assert_eq!(payload_hash, target_storage_hash);
    assert!(!payload.contains(&fixture.source_uri));
    assert!(payload.contains(&fixture.target_uri));

    let catalog: String = connection
        .query_row(
            "select value from metadata where key = ?1",
            [format!("sessionStorageCatalogHash:{SESSION_URI}")],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(catalog, target_catalog);
    let stored_chat_identity: String = connection
        .query_row(
            "select value from metadata where key = ?1",
            [format!("chatStorageIdentity:{RUNTIME_CHAT_URI}")],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(stored_chat_identity, fixture.source_chat_identity);
    let legacy_mirror: String = connection
        .query_row(
            "select value from metadata where key = ?1",
            [format!("sessionStateLegacyMirror:{SESSION_URI}")],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(legacy_mirror, target_legacy_mirror);
    assert!(!legacy_mirror.contains(&fixture.source_uri));
    assert!(legacy_mirror.contains(&fixture.target_uri));

    let chat_count: i64 = connection
        .query_row(
            "select count(*) from chats_v2 where owner_session_uri = ?1",
            [SESSION_URI],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(chat_count, 2);
    let (peer_metadata, peer_metadata_hash): (String, String) = connection
        .query_row(
            "select metadata, metadata_hash from chats_v2 where chat_uri = ?1",
            [PEER_CHAT_URI],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(peer_metadata, target_peer_metadata);
    assert_eq!(peer_metadata_hash, sha256_text(&target_peer_metadata));
    let (working_dirs, state_launch_dirs): (String, String) = connection
        .query_row(
            "select working_directories, launch_working_directories from session_chat_state where session_uri = ?1 and chat_uri = ?2",
            params![SESSION_URI, PEER_CHAT_URI],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(working_dirs, target_working_directories);
    assert_eq!(state_launch_dirs, target_working_directories);
    let state_values: String = connection
        .query_row(
            "select value from session_state_values where session_uri = ?1 and key = 'agentHost.sessionWorkingDirectories'",
            [SESSION_URI],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(state_values, target_working_directories);
    let artifacts: String = connection
        .query_row(
            "select value from session_state_values where session_uri = ?1 and key = 'sessionArtifacts'",
            [SESSION_URI],
            |row| row.get(0),
        )
        .unwrap();
    assert!(artifacts.contains(&fixture.target_uri));
    drop(connection);

    let target_session_db = fixture
        .target_code
        .join("agentSessionData")
        .join("s1")
        .join("session.db");
    let session_connection = Connection::open(&target_session_db).unwrap();
    let session_working: String = session_connection
        .query_row(
            "select value from session_metadata where key = 'claude.workingDirectories'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(session_working, target_working_directories);
    let session_catalog: String = session_connection
        .query_row(
            "select value from session_metadata where key = 'sessionStorageCatalogHash'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(session_catalog, target_catalog);
    let acknowledged: String = session_connection
        .query_row(
            "select acknowledged_hash from catalog_sync_snapshot where singleton_id = 1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(acknowledged, target_storage_hash);
    let (file_path, before_content, after_content): (String, String, String) = session_connection
        .query_row(
            "select file_path, before_content, after_content from file_edits where turn_id = 't1'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        file_path,
        format!("{}\\src\\main.rs", native_path(&fixture.target_project))
    );
    assert!(before_content.contains(&native_path(&fixture.source_project)));
    assert!(after_content.contains(&native_path(&fixture.source_project)));
    assert_eq!(
        before_content,
        format!("before {}", native_path(&fixture.source_project))
    );
    assert_eq!(
        after_content,
        format!("after {}", native_path(&fixture.source_project))
    );
    drop(session_connection);

    let source_project_dir = fixture
        .source_claude
        .join("projects")
        .join(encode_claude_dir(&fixture.source_project));
    let target_project_dir = fixture
        .target_claude
        .join("projects")
        .join(encode_claude_dir(&fixture.target_project));
    for relative in [
        PathBuf::from(format!("{SDK_DEFAULT}.jsonl")),
        PathBuf::from(format!("{SDK_PEER}.jsonl")),
        PathBuf::from(SDK_DEFAULT).join("subagents").join("agent-1.jsonl"),
    ] {
        let source_file = source_project_dir.join(&relative);
        let target_file = target_project_dir.join(&relative);
        assert!(target_file.is_file(), "missing transcript {}", relative.display());
        let source_value: Value = serde_json::from_slice(&fs::read(&source_file).unwrap()).unwrap();
        let target_value: Value = serde_json::from_slice(&fs::read(&target_file).unwrap()).unwrap();
        assert_eq!(source_value["cwd"], native_path(&fixture.source_project));
        let mut expected = source_value.clone();
        expected["cwd"] = json!(native_path(&fixture.target_project));
        assert_eq!(
            target_value, expected,
            "transcript cwd must be remapped while message/note paths stay historical: {}",
            relative.display()
        );
    }

    let target_comparison = comparison_key(&fixture.target_uri);
    let (target_scope_key, target_scope_id) = scope_key(&target_comparison);
    let state = Connection::open(&fixture.target_state()).unwrap();
    let cache_value: String = state
        .query_row("select value from ItemTable where key = ?1", [CACHE_KEY], |row| row.get(0))
        .unwrap();
    let cache_entries: Vec<Value> = serde_json::from_str(&cache_value).unwrap();
    assert_eq!(cache_entries.len(), 2);
    assert!(cache_entries.iter().any(|entry| entry["session"] == "ahp-session:/other"));
    let imported = cache_entries
        .iter()
        .find(|entry| entry["session"] == SESSION_URI)
        .expect("imported cache entry missing");
    assert_eq!(imported["workingDirectory"], fixture.target_uri);
    assert_eq!(imported["workingDirectoryKeys"][&fixture.target_uri], target_comparison);
    assert_eq!(imported["workingDirectoryScopeIds"][target_scope_key], target_scope_id);
    assert!(!cache_value.contains(&fixture.source_uri));
    drop(state);

    // The source schema/cache snapshot must not have been overwritten by the export.
    let manifest = read_agent_host_manifest(&fixture.pack).unwrap();
    assert_eq!(manifest.format, "sessionrelay.agent-host/1");
    assert_eq!(fixture.source_catalog, serde_json::to_string(&json!([fixture.source_runtime_hash, fixture.source_storage_hash])).unwrap());
    assert!(target_catalog.ends_with(&format!("\"{target_storage_hash}\"]")));
    assert_eq!(target_catalog.matches(&format!("\"{target_storage_hash}\"")).count(), 1);
    assert_eq!(target_working_directories, json!([fixture.target_uri]).to_string());

    let reimport = target_store.import_project(&fixture.pack, &dry_options).unwrap();
    assert!(!reimport.ready);
    assert!(!reimport.applied);
    assert!(!reimport.conflicts.is_empty());
    assert!(reimport.conflicts.iter().any(|conflict| conflict.contains("会话身份")
        || conflict.contains("同名") || conflict.contains("已存在")));

    // The source fixture itself must remain untouched by export and import.
    let source_connection = Connection::open(fixture.source_central()).unwrap();
    let source_sessions: Vec<String> = {
        let mut statement = source_connection
            .prepare("select session_uri from sessions_v2 order by session_uri")
            .unwrap();
        statement
            .query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    assert_eq!(source_sessions, vec![SESSION_URI]);
}

#[test]
fn import_reuses_tombstoned_chat_residue_and_clears_session_tombstones() {
    let fixture = make_fixture();
    {
        let target = Connection::open(fixture.target_central()).unwrap();
        target
            .execute_batch(
                "insert into chats_v2 (chat_uri, owner_session_uri, chat_order, tombstoned) values
                    ('ahp-chat://default/storage-chat-1', 'claude:/deleted-session', 0, 1),
                    ('ahp-chat:/runtime-chat-2', 'claude:/deleted-session', 1, 1);",
            )
            .unwrap();
        for (key, value) in [
            ("sessionTombstone:ahp-session:/s1".to_string(), "true".to_string()),
            (
                "sessionTombstone:claude:/deleted-session".to_string(),
                "true".to_string(),
            ),
            (
                format!("chatStorageIdentity:{RUNTIME_CHAT_URI}"),
                fixture.source_chat_identity.clone(),
            ),
        ] {
            target
                .execute(
                    "insert into metadata (key, value) values (?, ?)",
                    params![key, value],
                )
                .unwrap();
        }
    }
    let store = fixture.target_store();
    let dry = store
        .import_project(
            &fixture.pack,
            &AgentHostImportOptions {
                target_project_path: fixture.target_project.clone(),
                apply: false,
                backup_root: None,
            },
        )
        .unwrap();
    assert!(dry.ready, "{:?}", dry.conflicts);
    {
        let target = Connection::open(fixture.target_central()).unwrap();
        let tombstone: String = target
            .query_row(
                "select value from metadata where key = 'sessionTombstone:ahp-session:/s1'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(tombstone, "true", "a dry run must not clear tombstones");
    }

    let report = store
        .import_project(
            &fixture.pack,
            &AgentHostImportOptions {
                target_project_path: fixture.target_project.clone(),
                apply: true,
                backup_root: None,
            },
        )
        .unwrap();
    assert!(report.applied, "{:?}", report.conflicts);
    assert!(report.verification.as_ref().unwrap().passed());

    let target = Connection::open(fixture.target_central()).unwrap();
    let mut statement = target
        .prepare("select owner_session_uri, tombstoned from chats_v2 where chat_uri in (?, ?) order by chat_order")
        .unwrap();
    let chats: Vec<(String, i64)> = statement
        .query_map(params![STORAGE_CHAT_URI, PEER_CHAT_URI], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        chats,
        vec![
            (SESSION_URI.to_string(), 0),
            (SESSION_URI.to_string(), 0)
        ],
        "stale chats must be re-owned by the imported session"
    );
    let imported_tombstone: Option<String> = target
        .query_row(
            "select value from metadata where key = 'sessionTombstone:ahp-session:/s1'",
            [],
            |row| row.get(0),
        )
        .optional()
        .unwrap();
    assert_eq!(imported_tombstone, None);
    let unrelated_tombstone: Option<String> = target
        .query_row(
            "select value from metadata where key = 'sessionTombstone:claude:/deleted-session'",
            [],
            |row| row.get(0),
        )
        .optional()
        .unwrap();
    assert_eq!(unrelated_tombstone.as_deref(), Some("true"));
}

#[test]
fn live_chat_rows_and_different_metadata_are_still_conflicts() {
    let fixture = make_fixture();
    {
        let target = Connection::open(fixture.target_central()).unwrap();
        target
            .execute(
                "insert into chats_v2 (chat_uri, owner_session_uri, chat_order, tombstoned) values (?, 'ahp-session:/other', 0, 0)",
                [STORAGE_CHAT_URI],
            )
            .unwrap();
        target
            .execute(
                "insert into metadata (key, value) values (?, ?)",
                params![format!("chatStorageIdentity:{RUNTIME_CHAT_URI}"), "{}"],
            )
            .unwrap();
    }
    let report = fixture
        .target_store()
        .import_project(
            &fixture.pack,
            &AgentHostImportOptions {
                target_project_path: fixture.target_project.clone(),
                apply: false,
                backup_root: None,
            },
        )
        .unwrap();
    assert!(!report.ready);
    assert!(
        report
            .conflicts
            .iter()
            .any(|conflict| conflict.contains("chats_v2")),
        "{:?}",
        report.conflicts
    );
    assert!(
        report
            .conflicts
            .iter()
            .any(|conflict| conflict.contains("metadata")),
        "{:?}",
        report.conflicts
    );
}

#[test]
fn missing_target_project_is_a_conflict_not_a_write() {
    let fixture = make_fixture();
    let target_store = fixture.target_store();
    let missing_target = fixture._root.path().join("missing-target-project");
    let report = target_store
        .import_project(
            &fixture.pack,
            &AgentHostImportOptions {
                target_project_path: missing_target,
                apply: true,
                backup_root: None,
            },
        )
        .unwrap();
    assert!(!report.ready);
    assert!(!report.applied);
    assert!(
        report
            .conflicts
            .iter()
            .any(|conflict| conflict.contains("目标项目目录不存在")),
        "{:?}",
        report.conflicts
    );

    let connection = Connection::open(fixture.target_central()).unwrap();
    let sessions: Vec<String> = {
        let mut statement = connection
            .prepare("select session_uri from sessions_v2 order by session_uri")
            .unwrap();
        statement
            .query_map([], |row| row.get::<_, String>(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    assert_eq!(sessions, vec!["ahp-session:/other"]);
}
