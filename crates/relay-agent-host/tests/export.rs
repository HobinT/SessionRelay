use relay_agent_host::{
    read_agent_host_manifest, verify_agent_host_pack, AgentHostExportOptions, AgentHostPaths,
    AgentHostStore,
};
use rusqlite::{params, Connection};
use serde_json::json;
use std::fs;
use std::io::Read;
use std::path::Path;
use tempfile::tempdir;
use url::Url;
use zip::ZipArchive;

const CACHE_KEY: &str = "localAgentHost.cachedSessions.v5";

fn file_uri(path: &Path) -> String {
    Url::from_file_path(path).unwrap().to_string()
}

fn make_session_db(path: &Path, marker: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let connection = Connection::open(path).unwrap();
    connection
        .execute_batch("create table if not exists marker_table (value text not null); pragma user_version = 20;")
        .unwrap();
    connection
        .execute("insert into marker_table (value) values (?1)", params![marker])
        .unwrap();
}

fn make_metadata_session_db(path: &Path, key: &str, value: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let connection = Connection::open(path).unwrap();
    connection
        .execute_batch(
            "create table session_metadata (key text primary key, value text);
             pragma user_version = 20;",
        )
        .unwrap();
    connection
        .execute(
            "insert into session_metadata (key, value) values (?1, ?2)",
            params![key, value],
        )
        .unwrap();
}

fn make_project_fixture() -> (tempfile::TempDir, String, String) {
    let dir = tempdir().unwrap();
    let project_a = dir.path().join("示例项目");
    let project_b = dir.path().join("other-project");
    fs::create_dir_all(&project_a).unwrap();
    fs::create_dir_all(&project_b).unwrap();
    let uri_a = file_uri(&project_a);
    let uri_b = file_uri(&project_b);

    let central = dir.path().join("User").join("globalStorage").join("agent-host.db");
    fs::create_dir_all(central.parent().unwrap()).unwrap();
    let connection = Connection::open(&central).unwrap();
    connection
        .execute_batch(
            r#"
            create table sessions_v2 (
                session_uri text primary key,
                provider text not null,
                start_time integer not null,
                external integer,
                registration_source text,
                modified_time integer not null,
                payload text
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
                origin_session_uri text
            );
            create table session_chat_state (
                session_uri text not null,
                chat_uri text not null,
                is_default integer not null,
                title text,
                title_source text,
                working_directories text,
                primary key (session_uri, chat_uri)
            );
            create table session_state_values (
                session_uri text not null,
                key text not null,
                value text,
                primary key (session_uri, key)
            );
            create table metadata (
                key text primary key,
                value text
            );
            pragma user_version = 22;
            "#,
        )
        .unwrap();

    connection
        .execute(
            "insert into sessions_v2 (session_uri, provider, start_time, external, registration_source, modified_time, payload) values (?, ?, ?, ?, ?, ?, ?)",
            params![
                "ahp-session:/session-a",
                "claude",
                1_000i64,
                0i64,
                "explicit",
                3_000i64,
                json!({
                    "data": {
                        "summary": "Parent Session",
                        "titleSource": "user",
                        "isArchived": false,
                        "isRead": false,
                        "workingDirectories": [uri_a],
                        "chats": [
                            {"uri": "ahp-chat:/chat-default", "kind": "default", "order": 0, "summary": "Parent Session", "changes": {"additions": 10, "deletions": 2}},
                            {"uri": "ahp-chat:/chat-peer", "kind": "peer", "order": 1, "summary": "Peer Chat"}
                        ]
                    }
                })
                .to_string(),
            ],
        )
        .unwrap();
    connection
        .execute(
            "insert into sessions_v2 (session_uri, provider, start_time, external, registration_source, modified_time, payload) values (?, ?, ?, ?, ?, ?, ?)",
            params![
                "claude:/session-a2",
                "claude",
                1_500i64,
                1i64,
                "discovered",
                2_000i64,
                json!({
                    "data": {
                        "summary": "External Session",
                        "titleSource": "provider",
                        "workingDirectories": [uri_a],
                        "chats": [
                            {"uri": "claude:/chat-ext", "kind": "default", "order": 0, "summary": "External Session"}
                        ]
                    }
                })
                .to_string(),
            ],
        )
        .unwrap();
    connection
        .execute(
            "insert into sessions_v2 (session_uri, provider, start_time, external, registration_source, modified_time, payload) values (?, ?, ?, ?, ?, ?, ?)",
            params![
                "claude:/session-b",
                "claude",
                1_700i64,
                0i64,
                "discovered",
                2_500i64,
                json!({
                    "data": {
                        "summary": "Other Project",
                        "titleSource": "provider",
                        "workingDirectories": [uri_b],
                        "chats": [
                            {"uri": "claude:/chat-b", "kind": "default", "order": 0, "summary": "Other Project"}
                        ]
                    }
                })
                .to_string(),
            ],
        )
        .unwrap();

    let chat_rows: [(&str, &str, i64, &str, Option<&str>, Option<&str>); 5] = [
        ("ahp-chat:/chat-default", "ahp-session:/session-a", 0, "sdk-a1", None, None),
        ("ahp-chat:/chat-peer", "ahp-session:/session-a", 1, "sdk-a2", None, None),
        ("ahp-chat:/chat-hidden", "ahp-session:/session-a", 2, "sdk-hidden", None, None),
        ("claude:/chat-ext", "claude:/session-a2", 0, "sdk-ext", None, None),
        ("claude:/chat-b", "claude:/session-b", 0, "sdk-b1", None, None),
    ];
    for (chat, owner, order, sdk, storage, origin) in chat_rows {
        connection
            .execute(
                "insert into chats_v2 (chat_uri, owner_session_uri, chat_order, provider_data, parent_chat, origin, working_directories, is_read, archived, storage_resource, origin_session_uri) values (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                params![
                    chat,
                    owner,
                    order,
                    json!({"sdkSessionId": sdk}).to_string(),
                    Option::<String>::None,
                    json!({"kind": "user"}).to_string(),
                    Option::<String>::None,
                    if chat == "ahp-chat:/chat-default" { 1i64 } else { 0i64 },
                    0i64,
                    storage,
                    origin,
                ],
            )
            .unwrap();
    }

    for (session, chat, is_default, title) in [
        ("ahp-session:/session-a", "ahp-chat:/chat-default", 1, "Parent Session"),
        ("ahp-session:/session-a", "ahp-chat:/chat-peer", 0, "Peer Chat"),
        ("ahp-session:/session-a", "ahp-chat:/chat-hidden", 0, "Hidden Chat"),
        ("claude:/session-a2", "claude:/chat-ext", 1, "External Session"),
        ("claude:/session-b", "claude:/chat-b", 1, "Other Project"),
    ] {
        connection
            .execute(
                "insert into session_chat_state (session_uri, chat_uri, is_default, title, title_source, working_directories) values (?, ?, ?, ?, ?, ?)",
                params![session, chat, is_default, title, "user", Option::<String>::None],
            )
            .unwrap();
    }
    connection
        .execute_batch(
            "insert into metadata (key, value) values
                ('sessionStorageCatalogHash:ahp-session:/session-a', 'hash1'),
                ('chatStorageIdentity:ahp-chat:/chat-default', 'hash2'),
                ('chatStorageIdentity:claude:/chat-ext', 'hash3'),
                ('chatStorageIdentity:claude:/chat-b', 'hash4'),
                ('sessionStorageIdentity:ahp-session:/session-a', 'identity'),
                ('globalKey', 'nothing');",
        )
        .unwrap();
    drop(connection);

    let data_root = dir.path().join("agentSessionData");
    for (directory, marker) in [
        ("session-a", "session-a"),
        ("sdk-a1", "sdk-a1"),
        ("sdk-a2", "sdk-a2"),
        ("sdk-hidden", "sdk-hidden"),
        ("session-a2", "session-a2"),
        ("sdk-ext", "sdk-ext"),
        ("session-b", "session-b"),
        ("sdk-b1", "sdk-b1"),
    ] {
        make_session_db(
            &data_root.join(directory).join("session.db"),
            marker,
        );
    }
    fs::write(data_root.join("session-a").join("note.txt"), "attachment-a").unwrap();
    fs::write(data_root.join("sdk-a1").join("note.txt"), "attachment-a1").unwrap();

    // Agent Host can name a chat's data directory with a hash (chat-<sha>) that
    // is not derivable from the session/chat URI. Its session_metadata still
    // names the SDK session, which must be enough to attach it to the export.
    make_metadata_session_db(
        &data_root.join("chat-selected").join("session.db"),
        "agentHost.chatProviderData",
        &json!({"sdkSessionId": "sdk-a1"}).to_string(),
    );
    fs::write(data_root.join("chat-selected").join("turn.txt"), "selected-chat-data").unwrap();
    make_metadata_session_db(
        &data_root.join("chat-decoy").join("session.db"),
        "agentHost.chatProviderData",
        &json!({"sdkSessionId": "sdk-ext"}).to_string(),
    );
    fs::write(data_root.join("chat-decoy").join("turn.txt"), "external-chat-data").unwrap();

    let projects = dir.path().join(".claude").join("projects").join("demo");
    fs::create_dir_all(projects.join("sdk-a1").join("subagents")).unwrap();
    for sdk in [
        "sdk-a1",
        "sdk-a2",
        "sdk-hidden",
        "sdk-ext",
        "sdk-b1",
        "session-a2",
    ] {
        fs::write(
            projects.join(format!("{sdk}.jsonl")),
            format!("{{\"type\":\"summary\",\"sdkSessionId\":\"{sdk}\"}}\n"),
        )
        .unwrap();
    }
    fs::write(
        projects.join("sdk-a1").join("subagents").join("agent-1.jsonl"),
        "{\"type\":\"summary\"}\n",
    )
    .unwrap();
    let decoy = dir.path().join(".claude").join("projects").join("other");
    fs::create_dir_all(&decoy).unwrap();
    fs::write(decoy.join("decoy.jsonl"), "{}").unwrap();

    let state_db = dir.path().join("User").join("globalStorage").join("state.vscdb");
    let state = Connection::open(&state_db).unwrap();
    state
        .execute_batch("create table ItemTable (key text primary key, value text);")
        .unwrap();
    let cache = json!([
        {"session": "ahp-session:/session-a", "summary": "Parent Session", "workingDirectory": uri_a, "chats": [{"chat": "ahp-chat:/chat-default"}]},
        {"session": "ahp-session:/session-a2", "summary": "External Session", "workingDirectory": uri_a, "chats": []},
        {"session": "claude:/session-b", "summary": "Other Project", "workingDirectory": uri_b, "chats": []}
    ]);
    state
        .execute(
            "insert into ItemTable (key, value) values (?, ?)",
            params![CACHE_KEY, cache.to_string()],
        )
        .unwrap();
    drop(state);

    (dir, uri_a, uri_b)
}

fn read_zip_entry(archive: &mut ZipArchive<impl std::io::Read + std::io::Seek>, name: &str) -> Vec<u8> {
    let mut entry = archive.by_name(name).unwrap();
    let mut bytes = Vec::new();
    entry.read_to_end(&mut bytes).unwrap();
    bytes
}

fn open_extracted_central_db(
    archive: &mut ZipArchive<impl std::io::Read + std::io::Seek>,
) -> (tempfile::NamedTempFile, Connection) {
    let bytes = read_zip_entry(archive, "agent-host/central.db");
    let file = tempfile::NamedTempFile::new().unwrap();
    fs::write(file.path(), bytes).unwrap();
    let connection = Connection::open(file.path()).unwrap();
    (file, connection)
}

#[test]
fn export_pack_is_filtered_and_self_consistent() {
    let (dir, _uri_a, _uri_b) = make_project_fixture();
    let paths = AgentHostPaths::from_code_root_with_claude(
        dir.path().to_path_buf(),
        dir.path().join(".claude"),
    );
    let store = AgentHostStore::new(paths);
    let output = dir.path().join("project.agent-host.relaypack");
    let report = store
        .export_project("示例项目", &output, &AgentHostExportOptions::default())
        .unwrap();
    assert_eq!(report.format, "sessionrelay.agent-host/1");
    assert_eq!(report.session_count, 1);
    assert_eq!(report.visible_chat_count, 2);
    assert_eq!(report.all_chat_count, 3);
    assert!(report.file_count >= 5);
    assert!(output.is_file());

    let verification = verify_agent_host_pack(&output).unwrap();
    assert_eq!(verification.format, "sessionrelay.agent-host/1");
    assert_eq!(verification.sessions, 1);
    assert_eq!(verification.files_checked, report.file_count);

    let manifest = read_agent_host_manifest(&output).unwrap();
    assert_eq!(manifest.project.sessions.len(), 1);
    assert_eq!(manifest.project.sessions[0].uri, "ahp-session:/session-a");
    assert_eq!(manifest.scope.session_uris, vec!["ahp-session:/session-a"]);
    assert_eq!(manifest.vscode_cache_key.as_deref(), Some(CACHE_KEY));
    assert_eq!(manifest.vscode_cache_entries, 1);
    assert!(manifest
        .warnings
        .iter()
        .any(|warning| warning.contains("file-history")));

    let mut archive = ZipArchive::new(fs::File::open(&output).unwrap()).unwrap();
    let names: Vec<String> = archive.file_names().map(str::to_string).collect();
    assert!(names.contains(&"agent-host/central.db".to_string()));
    assert!(names.contains(&"agent-session-data/session-a/session.db".to_string()));
    assert!(names.contains(&"agent-session-data/session-a/note.txt".to_string()));
    assert!(names.contains(&"agent-session-data/chat-selected/session.db".to_string()));
    assert!(names.contains(&"agent-session-data/chat-selected/turn.txt".to_string()));
    assert!(!names.iter().any(|name| name.contains("chat-decoy")));
    assert!(names.contains(&"claude/projects/demo/sdk-a1.jsonl".to_string()));
    assert!(names.contains(&"claude/projects/demo/sdk-a1/subagents/agent-1.jsonl".to_string()));
    assert!(names.contains(&"vscode/agent-host-cached-sessions.json".to_string()));
    assert!(!names.iter().any(|name| name.contains("sdk-ext")));
    assert!(!names.iter().any(|name| name.contains("session-a2")));
    assert!(!names.iter().any(|name| name.contains("session-b")));

    let cache: serde_json::Value = serde_json::from_slice(&read_zip_entry(
        &mut archive,
        "vscode/agent-host-cached-sessions.json",
    ))
    .unwrap();
    let cache_entries = cache.as_array().unwrap();
    assert_eq!(cache_entries.len(), 1);
    assert_eq!(cache_entries[0]["session"], "ahp-session:/session-a");

    let (_file, connection) = open_extracted_central_db(&mut archive);
    let session_count: i64 = connection
        .query_row("select count(*) from sessions_v2", [], |row| row.get(0))
        .unwrap();
    assert_eq!(session_count, 1);
    let sessions: Vec<String> = connection
        .prepare("select session_uri from sessions_v2")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(sessions, vec!["ahp-session:/session-a"]);
    let chat_count: i64 = connection
        .query_row("select count(*) from chats_v2", [], |row| row.get(0))
        .unwrap();
    assert_eq!(chat_count, 3);
    let metadata: Vec<(String, String)> = connection
        .prepare("select key, value from metadata order by key")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        metadata,
        vec![
            (
                "chatStorageIdentity:ahp-chat:/chat-default".to_string(),
                "hash2".to_string()
            ),
            (
                "sessionStorageCatalogHash:ahp-session:/session-a".to_string(),
                "hash1".to_string()
            ),
            (
                "sessionStorageIdentity:ahp-session:/session-a".to_string(),
                "identity".to_string()
            ),
        ]
    );
    let central_version: i64 = connection
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    assert_eq!(central_version, 22);
}

#[test]
fn export_can_include_external_sessions() {
    let (dir, _uri_a, _uri_b) = make_project_fixture();
    let paths = AgentHostPaths::from_code_root_with_claude(
        dir.path().to_path_buf(),
        dir.path().join(".claude"),
    );
    let store = AgentHostStore::new(paths);
    let output = dir.path().join("project-with-external.agent-host.relaypack");
    let report = store
        .export_project(
            "示例项目",
            &output,
            &AgentHostExportOptions {
                include_external: true,
            },
        )
        .unwrap();
    assert_eq!(report.session_count, 2);
    assert_eq!(report.visible_chat_count, 3);
    assert_eq!(report.all_chat_count, 4);
    assert!(report.warnings.iter().any(|warning| warning.contains("sdk")) == false);

    let manifest = read_agent_host_manifest(&output).unwrap();
    assert!(manifest
        .project
        .sessions
        .iter()
        .any(|session| session.external && session.uri == "claude:/session-a2"));
    assert_eq!(manifest.vscode_cache_entries, 2);

    let archive = ZipArchive::new(fs::File::open(&output).unwrap()).unwrap();
    let names: Vec<String> = archive.file_names().map(str::to_string).collect();
    assert!(names.iter().any(|name| name.contains("sdk-ext.jsonl")));
    assert!(names.iter().any(|name| name.contains("sdk-ext/session.db")));
    assert!(names.iter().any(|name| name.contains("chat-decoy/session.db")));
    assert!(!names.iter().any(|name| name.contains("session-b")));
    assert!(!names.iter().any(|name| name.contains("sdk-b1")));
}
