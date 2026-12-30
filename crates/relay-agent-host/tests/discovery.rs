use relay_agent_host::{AgentHostPaths, AgentHostStore};
use rusqlite::{params, Connection};
use serde_json::json;
use std::fs;
use std::path::Path;
use tempfile::tempdir;
use url::Url;

fn file_uri(path: &Path) -> String {
    Url::from_file_path(path).unwrap().to_string()
}

fn make_database(root: &Path) {
    let global_storage = root.join("User").join("globalStorage");
    fs::create_dir_all(&global_storage).unwrap();
    let connection = Connection::open(global_storage.join("agent-host.db")).unwrap();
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
                        "workingDirectories": ["file:///placeholder"],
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
                        "summary": "Legacy External",
                        "titleSource": "provider",
                        "workingDirectories": ["file:///placeholder"],
                        "chats": [
                            {"uri": "claude:/chat-default-a2", "kind": "default", "order": 0, "summary": "Legacy External"}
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
                        "summary": "Fallback Project",
                        "titleSource": "provider",
                        "chats": [
                            {"uri": "claude:/chat-default-b", "kind": "default", "order": 0, "summary": "Fallback Project"}
                        ]
                    }
                })
                .to_string(),
            ],
        )
        .unwrap();

    connection
        .execute(
            "insert into chats_v2 (chat_uri, owner_session_uri, chat_order, provider_data, parent_chat, origin, working_directories, is_read, archived) values (?, ?, ?, ?, ?, ?, ?, ?, ?)",
            params![
                "ahp-chat:/chat-default",
                "ahp-session:/session-a",
                0i64,
                json!({"sdkSessionId": "sdk-a1", "model": {"id": "opus"}}).to_string(),
                Option::<String>::None,
                json!({"kind": "user"}).to_string(),
                Option::<String>::None,
                1i64,
                0i64,
            ],
        )
        .unwrap();
    connection
        .execute(
            "insert into chats_v2 (chat_uri, owner_session_uri, chat_order, provider_data, parent_chat, origin, working_directories, is_read, archived) values (?, ?, ?, ?, ?, ?, ?, ?, ?)",
            params![
                "ahp-chat:/chat-peer",
                "ahp-session:/session-a",
                1i64,
                json!({"sdkSessionId": "sdk-a2"}).to_string(),
                Option::<String>::None,
                json!({"kind": "user"}).to_string(),
                Option::<String>::None,
                0i64,
                0i64,
            ],
        )
        .unwrap();
    connection
        .execute(
            "insert into chats_v2 (chat_uri, owner_session_uri, chat_order, provider_data, parent_chat, origin, working_directories, is_read, archived) values (?, ?, ?, ?, ?, ?, ?, ?, ?)",
            params![
                "ahp-chat:/chat-hidden",
                "ahp-session:/session-a",
                2i64,
                json!({"sdkSessionId": "sdk-hidden"}).to_string(),
                Option::<String>::None,
                json!({"kind": "tool"}).to_string(),
                Option::<String>::None,
                Option::<i64>::None,
                0i64,
            ],
        )
        .unwrap();
    connection
        .execute(
            "insert into chats_v2 (chat_uri, owner_session_uri, chat_order, provider_data, parent_chat, origin, working_directories, is_read, archived) values (?, ?, ?, ?, ?, ?, ?, ?, ?)",
            params![
                "claude:/chat-default-a2",
                "claude:/session-a2",
                0i64,
                json!({"sdkSessionId": "sdk-ext"}).to_string(),
                Option::<String>::None,
                json!({"kind": "user"}).to_string(),
                Option::<String>::None,
                1i64,
                0i64,
            ],
        )
        .unwrap();
    connection
        .execute(
            "insert into chats_v2 (chat_uri, owner_session_uri, chat_order, provider_data, parent_chat, origin, working_directories, is_read, archived) values (?, ?, ?, ?, ?, ?, ?, ?, ?)",
            params![
                "claude:/chat-default-b",
                "claude:/session-b",
                0i64,
                json!({"sdkSessionId": "sdk-b1"}).to_string(),
                Option::<String>::None,
                json!({"kind": "user"}).to_string(),
                Option::<String>::None,
                0i64,
                0i64,
            ],
        )
        .unwrap();

    for (session, chat, is_default, title) in [
        ("ahp-session:/session-a", "ahp-chat:/chat-default", 1, "Parent Session"),
        ("ahp-session:/session-a", "ahp-chat:/chat-peer", 0, "Peer Chat"),
        ("ahp-session:/session-a", "ahp-chat:/chat-hidden", 0, "Hidden Chat"),
        ("claude:/session-a2", "claude:/chat-default-a2", 1, "Legacy External"),
        ("claude:/session-b", "claude:/chat-default-b", 1, "Fallback Project"),
    ] {
        connection
            .execute(
                "insert into session_chat_state (session_uri, chat_uri, is_default, title, title_source, working_directories) values (?, ?, ?, ?, ?, ?)",
                params![session, chat, is_default, title, "user", Option::<String>::None],
            )
            .unwrap();
    }
    connection
        .execute(
            "insert into session_state_values (session_uri, key, value) values (?, ?, ?)",
            params!["claude:/session-b", "agentHost.sessionWorkingDirectories", "[\"file:///placeholder-b\"]"],
        )
        .unwrap();
    drop(connection);
}

#[test]
fn lists_projects_and_counts_sessions_and_chats() {
    let dir = tempdir().unwrap();
    let project_a = dir.path().join("示例项目");
    let project_b = dir.path().join("project-b");
    fs::create_dir_all(&project_a).unwrap();
    fs::create_dir_all(&project_b).unwrap();
    make_database(dir.path());

    // Replace the placeholder URIs with the temporary project paths. The database
    // was built before the URL values existed; patching them here keeps the fixture
    // compact while still exercising percent-decoded file URIs.
    let connection = Connection::open(dir.path().join("User").join("globalStorage").join("agent-host.db")).unwrap();
    let uri_a = file_uri(&project_a);
    let uri_b = file_uri(&project_b);
    connection
        .execute(
            "update sessions_v2 set payload = replace(payload, 'file:///placeholder', ?) where session_uri in ('ahp-session:/session-a', 'claude:/session-a2')",
            params![uri_a],
        )
        .unwrap();
    connection
        .execute(
            "update session_state_values set value = ? where session_uri = 'claude:/session-b' and key = 'agentHost.sessionWorkingDirectories'",
            params![json!([uri_b]).to_string()],
        )
        .unwrap();
    drop(connection);

    let paths = AgentHostPaths::from_code_root_with_claude(dir.path().to_path_buf(), dir.path().join(".claude"));
    let store = AgentHostStore::new(paths);
    assert_eq!(store.schema_version().unwrap(), 22);

    let projects = store.list_projects().unwrap();
    assert_eq!(projects.len(), 2);
    let project_a_summary = projects
        .iter()
        .find(|project| project.title == "示例项目")
        .unwrap();
    assert_eq!(project_a_summary.session_count, 2);
    assert_eq!(project_a_summary.internal_session_count, 1);
    assert_eq!(project_a_summary.external_session_count, 1);
    assert_eq!(project_a_summary.visible_chat_count, 3);
    assert_eq!(project_a_summary.all_chat_count, 4);
    assert_eq!(
        project_a_summary.project_path.as_deref(),
        Some(project_a.as_path())
    );

    let project_b_summary = projects
        .iter()
        .find(|project| project.title == "project-b")
        .unwrap();
    assert_eq!(project_b_summary.session_count, 1);
    assert_eq!(project_b_summary.internal_session_count, 1);
    assert_eq!(project_b_summary.visible_chat_count, 1);
    assert_eq!(
        project_b_summary.project_uri.as_deref(),
        Some(uri_b.as_str())
    );
}

#[test]
fn project_tree_preserves_peer_chats_and_external_sessions() {
    let dir = tempdir().unwrap();
    let project_a = dir.path().join("示例项目");
    fs::create_dir_all(&project_a).unwrap();
    make_database(dir.path());
    let connection = Connection::open(dir.path().join("User").join("globalStorage").join("agent-host.db")).unwrap();
    let uri_a = file_uri(&project_a);
    connection
        .execute(
            "update sessions_v2 set payload = replace(payload, 'file:///placeholder', ?) where session_uri in ('ahp-session:/session-a', 'claude:/session-a2')",
            params![uri_a],
        )
        .unwrap();
    drop(connection);

    let paths = AgentHostPaths::from_code_root_with_claude(dir.path().to_path_buf(), dir.path().join(".claude"));
    let store = AgentHostStore::new(paths);
    let tree = store.project_tree_for("示例项目").unwrap();
    assert_eq!(tree.project.title, "示例项目");
    assert_eq!(tree.sessions.len(), 2);
    assert_eq!(tree.sessions[0].title, "Parent Session");
    assert!(!tree.sessions[0].external);
    assert_eq!(tree.sessions[0].visible_chat_count, 2);
    assert_eq!(tree.sessions[0].all_chat_count, 3);
    let parent_chat = tree.sessions[0]
        .chats
        .iter()
        .find(|chat| chat.uri == "ahp-chat:/chat-default")
        .unwrap();
    assert!(parent_chat.is_default);
    assert!(parent_chat.visible);
    assert_eq!(parent_chat.kind.as_deref(), Some("default"));
    assert_eq!(parent_chat.provider_session_id.as_deref(), Some("sdk-a1"));
    let peer = tree.sessions[0]
        .chats
        .iter()
        .find(|chat| chat.uri == "ahp-chat:/chat-peer")
        .unwrap();
    assert!(peer.visible);
    assert_eq!(peer.kind.as_deref(), Some("peer"));
    assert_eq!(peer.title.as_deref(), Some("Peer Chat"));
    let hidden = tree.sessions[0]
        .chats
        .iter()
        .find(|chat| chat.uri == "ahp-chat:/chat-hidden")
        .unwrap();
    assert!(!hidden.visible);
    assert_eq!(hidden.title.as_deref(), Some("Hidden Chat"));
    assert_eq!(tree.sessions[1].uri, "claude:/session-a2");
    assert!(tree.sessions[1].external);

    let by_path = store.project_tree(&project_a).unwrap();
    assert_eq!(by_path.project.title, "示例项目");
    let json = serde_json::to_string(&tree).unwrap();
    assert!(json.contains("Peer Chat"));
}

