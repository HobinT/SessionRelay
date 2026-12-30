use crate::pack::AGENT_HOST_SCHEMA_VERSION;
use crate::{
    read_agent_host_manifest, verify_agent_host_pack, AgentHostError, AgentHostPackFile,
    AgentHostPackManifest, AgentHostStore,
};
use chrono::Utc;
use percent_encoding::{percent_decode_str, utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use rusqlite::{params_from_iter, types::Value as SqlValue, Connection, OpenFlags, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{Map as JsonMap, Value as JsonValue};
use sha1::Sha1;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, BufWriter, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;
use url::Url;
use zip::ZipArchive;

const CHUNK_SIZE: usize = 1024 * 1024;
const URI_QUOTE_SET: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'/')
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

#[derive(Debug, Clone)]
pub struct AgentHostImportOptions {
    /// Destination project path on this machine. It may differ from the source path.
    pub target_project_path: PathBuf,
    /// Dry-run when false.
    pub apply: bool,
    /// Defaults to <Code root>/SessionRelay/backups.
    pub backup_root: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentHostImportVerification {
    pub sessions_found: usize,
    pub chats_found: usize,
    pub cache_entries_found: usize,
    pub session_data_files_checked: usize,
    pub session_db_files_checked: usize,
    pub transcript_files_checked: usize,
    pub issues: Vec<String>,
}

impl AgentHostImportVerification {
    pub fn passed(&self) -> bool {
        self.issues.is_empty()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentHostImportReport {
    pub pack: PathBuf,
    pub format: String,
    pub applied: bool,
    pub ready: bool,
    pub source_project_path: PathBuf,
    pub target_project_path: PathBuf,
    pub target_agent_host_db: PathBuf,
    pub target_state_db: PathBuf,
    pub backup_dir: Option<PathBuf>,
    pub sessions: usize,
    pub visible_chats: usize,
    pub all_chats: usize,
    /// Rows in the filtered central database, by table.
    pub central_rows: BTreeMap<String, usize>,
    pub session_data_dirs: usize,
    pub session_data_files: usize,
    pub session_data_dbs: usize,
    pub transcript_files: usize,
    pub cache_entries: usize,
    pub target_session_data_dirs: Vec<String>,
    pub target_claude_project_dirs: Vec<PathBuf>,
    pub conflicts: Vec<String>,
    pub warnings: Vec<String>,
    pub verification: Option<AgentHostImportVerification>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct CatalogHash {
    runtime: String,
    storage: String,
}

impl CatalogHash {
    fn parse(text: &str) -> Option<Self> {
        let values: Vec<String> = serde_json::from_str(text).ok()?;
        if values.len() == 2 {
            Some(Self {
                runtime: values[0].clone(),
                storage: values[1].clone(),
            })
        } else {
            None
        }
    }

    fn to_json(&self) -> String {
        serde_json::to_string(&[&self.runtime, &self.storage])
            .unwrap_or_else(|_| "[]".to_string())
    }
}

#[derive(Debug, Default)]
struct CatalogMapping {
    catalogs: HashMap<CatalogHash, CatalogHash>,
    storage_hashes: HashMap<String, String>,
}

#[derive(Debug, Clone)]
struct PathMapping {
    pairs: Vec<(String, String)>,
}

impl PathMapping {
    fn new(
        source_path: &Path,
        target_path: &Path,
        source_uri_hint: Option<&str>,
    ) -> Result<Self, AgentHostError> {
        let source_path = absolute_normalized(source_path)?;
        let target_path = absolute_normalized(target_path)?;
        let source_uri = Url::from_file_path(&source_path)
            .map_err(|_| AgentHostError::Import("source project path is not a local file path".into()))?
            .to_string();
        let target_uri = Url::from_file_path(&target_path)
            .map_err(|_| AgentHostError::Import("target project path is not a local file path".into()))?
            .to_string();

        let source_native = native_path_string(&source_path);
        let target_native = native_path_string(&target_path);
        let source_forward = forward_path_string(&source_path);
        let target_forward = forward_path_string(&target_path);

        let mut base = Vec::new();
        add_pair(&mut base, &source_native, &target_native);
        add_pair(&mut base, &source_forward, &target_forward);
        add_pair(&mut base, &source_uri, &target_uri);
        if let Some(hint) = source_uri_hint {
            add_pair(&mut base, hint.trim_end_matches('/'), target_uri.trim_end_matches('/'));
        }
        for (source, target) in [
            (flip_drive_case(&source_native), &target_native),
            (flip_drive_case(&source_forward), &target_forward),
        ] {
            if let Some(source) = source {
                add_pair(&mut base, &source, target);
            }
        }
        let lower_source_native = source_native.to_lowercase();
        let lower_source_forward = source_forward.to_lowercase();
        add_pair(&mut base, &lower_source_native, &target_native);
        add_pair(&mut base, &lower_source_forward, &target_forward);
        if let Ok(lower_source_uri) = Url::from_file_path(PathBuf::from(&lower_source_native)) {
            add_pair(&mut base, lower_source_uri.as_str(), &target_uri);
        }
        if let Some(flipped_source_uri) = flip_uri_drive(&source_uri) {
            add_pair(&mut base, &flipped_source_uri, &target_uri);
        }

        let mut pairs = Vec::new();
        for (source, target) in base {
            add_pair(&mut pairs, &source, &target);
            for level in 2..=4 {
                let escaped_source = escape_backslashes(&source, level);
                let escaped_target = escape_backslashes(&target, level);
                add_pair(&mut pairs, &escaped_source, &escaped_target);
            }
        }
        pairs.sort_by(|left, right| {
            right
                .0
                .len()
                .cmp(&left.0.len())
                .then_with(|| left.0.cmp(&right.0))
        });
        Ok(Self { pairs })
    }

    fn rewrite(&self, input: &str) -> String {
        replace_variants(input, &self.pairs)
    }

    fn rewrite_json(&self, value: &mut JsonValue) {
        match value {
            JsonValue::String(text) => {
                let replaced = self.rewrite(text);
                if replaced != *text {
                    *text = replaced;
                }
            }
            JsonValue::Array(items) => {
                for item in items {
                    self.rewrite_json(item);
                }
            }
            JsonValue::Object(map) => {
                let old = std::mem::take(map);
                let mut new_map = JsonMap::new();
                for (key, mut value) in old {
                    self.rewrite_json(&mut value);
                    new_map.insert(self.rewrite(&key), value);
                }
                *map = new_map;
            }
            _ => {}
        }
    }

}

fn add_pair(pairs: &mut Vec<(String, String)>, source: &str, target: &str) {
    if source.is_empty() || source == target {
        return;
    }
    if pairs.iter().any(|(existing, _)| existing == source) {
        return;
    }
    pairs.push((source.to_string(), target.to_string()));
}

fn replace_variants(input: &str, pairs: &[(String, String)]) -> String {
    if pairs.is_empty() || !pairs.iter().any(|(source, _)| input.contains(source.as_str())) {
        return input.to_string();
    }
    let mut output = String::with_capacity(input.len());
    let mut index = 0usize;
    while index < input.len() {
        if let Some((source, target)) = pairs
            .iter()
            .find(|(source, _)| input[index..].starts_with(source.as_str()))
        {
            output.push_str(target);
            index += source.len();
        } else {
            let character = input[index..]
                .chars()
                .next()
                .expect("index is always a character boundary");
            output.push(character);
            index += character.len_utf8();
        }
    }
    output
}

fn escape_backslashes(text: &str, count: usize) -> String {
    text.replace('\\', &"\\".repeat(count))
}

fn flip_drive_case(value: &str) -> Option<String> {
    let first = value.chars().next()?;
    if !first.is_ascii_alphabetic() {
        return None;
    }
    let after = &value[first.len_utf8()..];
    if !after.starts_with(':') {
        return None;
    }
    let mut output = String::with_capacity(value.len());
    output.push(if first.is_ascii_lowercase() {
        first.to_ascii_uppercase()
    } else {
        first.to_ascii_lowercase()
    });
    output.push_str(after);
    Some(output)
}

fn flip_uri_drive(uri: &str) -> Option<String> {
    let percent = uri.find("%3A/").or_else(|| uri.find("%3a/"))?;
    let letter_index = percent.checked_sub(1)?;
    let byte = *uri.as_bytes().get(letter_index)?;
    if !byte.is_ascii_alphabetic() {
        return None;
    }
    let replacement = if byte.is_ascii_lowercase() {
        byte.to_ascii_uppercase()
    } else {
        byte.to_ascii_lowercase()
    };
    let mut output = String::with_capacity(uri.len());
    output.push_str(&uri[..letter_index]);
    output.push(replacement as char);
    output.push_str(&uri[letter_index + 1..]);
    Some(output)
}

fn absolute_normalized(path: &Path) -> Result<PathBuf, AgentHostError> {
    let absolute = std::path::absolute(path)?;
    let text = absolute.to_string_lossy();
    let trimmed = text.trim_end_matches(['\\', '/']);
    let normalized = if trimmed.is_empty() {
        text.to_string()
    } else if trimmed.len() < text.len() {
        trimmed.to_string()
    } else {
        text.to_string()
    };
    Ok(PathBuf::from(normalized))
}

fn native_path_string(path: &Path) -> String {
    path.to_string_lossy().replace('/', "\\")
}

fn forward_path_string(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn sha256_hex_text(text: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(text.as_bytes());
    hex::encode(hasher.finalize())
}

fn sha1_hex_text(text: &str) -> String {
    let mut hasher = Sha1::new();
    hasher.update(text.as_bytes());
    hex::encode(hasher.finalize())
}

fn comparison_key_of_uri(uri: &str) -> String {
    if uri
        .get(..8)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("file:///"))
    {
        let decoded = percent_decode_str(&uri[8..]).decode_utf8_lossy();
        let lower = decoded.to_lowercase();
        let encoded = utf8_percent_encode(&lower, URI_QUOTE_SET);
        format!("file:///{}", encoded)
    } else {
        uri.to_lowercase()
    }
}

fn scope_id_for_comparison_keys(keys: &[String]) -> (String, String) {
    let mut unique = keys.to_vec();
    unique.sort();
    unique.dedup();
    let array_json = serde_json::to_string(&unique).unwrap_or_else(|_| "[]".to_string());
    let scope_id = sha1_hex_text(&array_json);
    (array_json, scope_id)
}

fn is_text_affinity(declared_type: &str) -> bool {
    let upper = declared_type.to_ascii_uppercase();
    upper.contains("TEXT") || upper.contains("CHAR") || upper.contains("CLOB") || upper.is_empty()
}

fn quote_identifier(value: &str) -> String {
    format!("\"{}\"", value.replace('"', "\"\""))
}

#[derive(Debug, Clone)]
struct TableColumn {
    name: String,
    declared_type: String,
    primary_key_position: i64,
}

fn table_columns(
    connection: &Connection,
    table: &str,
) -> Result<Vec<TableColumn>, AgentHostError> {
    let mut statement = connection.prepare(&format!(
        "PRAGMA table_info({})",
        quote_identifier(table)
    ))?;
    let rows = statement.query_map([], |row| {
        Ok(TableColumn {
            name: row.get(1)?,
            declared_type: row.get::<_, Option<String>>(2)?.unwrap_or_default(),
            primary_key_position: row.get::<_, i64>(5)?,
        })
    })?;
    let mut columns = Vec::new();
    for row in rows {
        columns.push(row?);
    }
    Ok(columns)
}

fn table_names(connection: &Connection) -> Result<Vec<String>, AgentHostError> {
    let mut statement = connection.prepare(
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
    )?;
    let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
    let mut tables = Vec::new();
    for row in rows {
        tables.push(row?);
    }
    Ok(tables)
}

/// Rewrite all selected text columns in a SQLite database. Only columns for which
/// `should_rewrite` returns true are read and updated. The updater uses a
/// single-pass variant scanner, so a target path that contains the source path
/// as a prefix is not rewritten twice.
fn rewrite_database_text(
    connection: &Connection,
    mapping: &PathMapping,
    should_rewrite: &dyn Fn(&str, &str) -> bool,
) -> Result<usize, AgentHostError> {
    let transaction = connection.unchecked_transaction()?;
    let mut changed_rows = 0usize;
    for table in table_names(&transaction)? {
        let columns = table_columns(&transaction, &table)?;
        let text_columns: Vec<&TableColumn> = columns
            .iter()
            .filter(|column| {
                is_text_affinity(&column.declared_type)
                    && should_rewrite(&table, &column.name)
            })
            .collect();
        if text_columns.is_empty() {
            continue;
        }
        let mut primary_keys: Vec<&TableColumn> = columns
            .iter()
            .filter(|column| column.primary_key_position > 0)
            .collect();
        primary_keys.sort_by_key(|column| column.primary_key_position);
        let has_primary_key = !primary_keys.is_empty();

        let mut selected_names: Vec<String> = Vec::new();
        let mut selected_sources: Vec<SelectSource> = Vec::new();
        if has_primary_key {
            for key in &primary_keys {
                selected_names.push(key.name.clone());
                selected_sources.push(SelectSource::Column(key.name.clone()));
            }
        } else {
            selected_names.push("rowid".to_string());
            selected_sources.push(SelectSource::RowId);
        }
        for column in &text_columns {
            if !selected_names.iter().any(|name| name == &column.name) {
                selected_names.push(column.name.clone());
                selected_sources.push(SelectSource::Column(column.name.clone()));
            }
        }

        let select_sql = format!(
            "SELECT {} FROM {}",
            selected_sources
                .iter()
                .map(SelectSource::sql)
                .collect::<Vec<_>>()
                .join(", "),
            quote_identifier(&table)
        );
        let mut statement = transaction.prepare(&select_sql)?;
        let mut rows: Vec<Vec<SqlValue>> = Vec::new();
        {
            let mapped = statement.query_map([], |row| {
                let mut values = Vec::new();
                for index in 0..selected_names.len() {
                    values.push(row.get::<_, SqlValue>(index)?);
                }
                Ok(values)
            })?;
            for row in mapped {
                rows.push(row?);
            }
        }
        drop(statement);

        let name_to_index: HashMap<&str, usize> = selected_names
            .iter()
            .enumerate()
            .map(|(index, name)| (name.as_str(), index))
            .collect();
        let locator_count = if has_primary_key {
            primary_keys.len()
        } else {
            1
        };
        let mut updates: Vec<(String, Vec<SqlValue>)> = Vec::new();
        for row in rows {
            let mut set_parts = Vec::new();
            let mut parameters: Vec<SqlValue> = Vec::new();
            for column in &text_columns {
                let Some(index) = name_to_index.get(column.name.as_str()) else {
                    continue;
                };
                let Some(SqlValue::Text(old_value)) = row.get(*index) else {
                    continue;
                };
                let new_value = mapping.rewrite(old_value);
                if new_value.as_str() != old_value.as_str() {
                    set_parts.push(format!("{} = ?", quote_identifier(&column.name)));
                    parameters.push(SqlValue::Text(new_value));
                }
            }
            if set_parts.is_empty() {
                continue;
            }
            let mut where_parts = Vec::new();
            for (offset, source) in primary_keys.iter().enumerate().take(locator_count) {
                where_parts.push(format!("{} IS ?", quote_identifier(&source.name)));
                parameters.push(row[offset].clone());
            }
            if !has_primary_key {
                where_parts.push("rowid = ?".to_string());
                parameters.push(row[0].clone());
            }
            let sql = format!(
                "UPDATE {} SET {} WHERE {}",
                quote_identifier(&table),
                set_parts.join(", "),
                where_parts.join(" AND ")
            );
            updates.push((sql, parameters));
            changed_rows += 1;
        }
        for (sql, parameters) in updates {
            transaction.execute(&sql, params_from_iter(parameters))?;
        }
    }
    transaction.commit()?;
    Ok(changed_rows)
}

enum SelectSource {
    Column(String),
    RowId,
}

impl SelectSource {
    fn sql(&self) -> String {
        match self {
            Self::Column(name) => quote_identifier(name),
            Self::RowId => "rowid".to_string(),
        }
    }
}

fn rewrite_cache_entry(
    entry: &mut JsonValue,
    mapping: &PathMapping,
) -> Result<Vec<String>, AgentHostError> {
    let mut warnings = Vec::new();
    let old_keys = entry.get("workingDirectoryKeys").and_then(JsonValue::as_object).cloned();
    let old_scopes = entry
        .get("workingDirectoryScopeIds")
        .and_then(JsonValue::as_object)
        .cloned();
    mapping.rewrite_json(entry);

    let mut old_comparison_to_new: HashMap<String, String> = HashMap::new();
    if let Some(old_keys) = old_keys {
        let mut new_keys = JsonMap::new();
        for (old_uri, old_key) in old_keys {
            let target_uri = mapping.rewrite(&old_uri);
            let new_comparison = comparison_key_of_uri(&target_uri);
            if let Some(old_comparison) = old_key.as_str() {
                old_comparison_to_new.insert(old_comparison.to_string(), new_comparison.clone());
            }
            new_keys.insert(target_uri, JsonValue::String(new_comparison));
        }
        if let Some(object) = entry.as_object_mut() {
            object.insert("workingDirectoryKeys".to_string(), JsonValue::Object(new_keys));
        }
    }

    if let Some(old_scopes) = old_scopes {
        let mut new_scopes = JsonMap::new();
        for (old_scope_key, _) in old_scopes {
            let Ok(old_comparisons) = serde_json::from_str::<Vec<String>>(&old_scope_key) else {
                warnings.push(format!(
                    "跳过无法解析的 workingDirectoryScopeIds 键：{old_scope_key}"
                ));
                continue;
            };
            let mut new_comparisons = Vec::new();
            let mut unresolved = false;
            for old_comparison in old_comparisons {
                if let Some(new_comparison) = old_comparison_to_new.get(&old_comparison) {
                    new_comparisons.push(new_comparison.clone());
                } else {
                    let rewritten = mapping.rewrite(&old_comparison);
                    let new_comparison = comparison_key_of_uri(&rewritten);
                    if new_comparison == old_comparison {
                        unresolved = true;
                        break;
                    }
                    new_comparisons.push(new_comparison);
                }
            }
            if unresolved {
                warnings.push(format!(
                    "workingDirectoryScopeIds 中的 workingDirectory 无法映射：{old_scope_key}"
                ));
                continue;
            }
            let (new_scope_key, new_scope_id) = scope_id_for_comparison_keys(&new_comparisons);
            new_scopes.insert(new_scope_key, JsonValue::String(new_scope_id));
        }
        if let Some(object) = entry.as_object_mut() {
            object.insert("workingDirectoryScopeIds".to_string(), JsonValue::Object(new_scopes));
        }
    }
    Ok(warnings)
}

fn transform_central_database(
    connection: &Connection,
    mapping: &PathMapping,
) -> Result<CatalogMapping, AgentHostError> {
    let old_payloads = read_session_payloads(connection)?;
    let old_chat_map = read_chat_storage_map(connection)?;

    rewrite_database_text(connection, mapping, &|table, column| {
        !((table == "sessions_v2" && column == "payload")
            || (table == "chats_v2" && column == "metadata"))
    })?;

    let transaction = connection.unchecked_transaction()?;
    let payload_rows = {
        let mut statement = transaction.prepare("SELECT session_uri, payload FROM sessions_v2")?;
        let rows = statement.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut result = Vec::new();
        for row in rows {
            result.push(row?);
        }
        result
    };
    for (session_uri, payload) in &payload_rows {
        let mut value: JsonValue = serde_json::from_str(payload)?;
        mapping.rewrite_json(&mut value);
        let new_payload = serde_json::to_string(&value)?;
        if new_payload != *payload {
            transaction.execute(
                "UPDATE sessions_v2 SET payload = ?1 WHERE session_uri = ?2",
                rusqlite::params![new_payload, session_uri],
            )?;
        }
    }

    let metadata_rows = {
        let mut statement =
            transaction.prepare("SELECT chat_uri, metadata FROM chats_v2")?;
        let rows = statement.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
        })?;
        let mut result = Vec::new();
        for row in rows {
            result.push(row?);
        }
        result
    };
    for (chat_uri, metadata) in &metadata_rows {
        let Some(metadata) = metadata else {
            continue;
        };
        let new_metadata = if let Ok(mut value) = serde_json::from_str::<JsonValue>(metadata) {
            mapping.rewrite_json(&mut value);
            serde_json::to_string(&value)?
        } else {
            mapping.rewrite(metadata)
        };
        if new_metadata != *metadata {
            transaction.execute(
                "UPDATE chats_v2 SET metadata = ?1, metadata_hash = ?2 WHERE chat_uri = ?3",
                rusqlite::params![
                    new_metadata,
                    sha256_hex_text(&new_metadata),
                    chat_uri,
                ],
            )?;
        }
    }

    let new_payloads = read_session_payloads(&transaction)?;
    let new_chat_map = read_chat_storage_map(&transaction)?;
    let mut catalog_mapping = CatalogMapping::default();
    for (session_uri, old_payload) in &old_payloads {
        let Some(new_payload) = new_payloads.get(session_uri) else {
            return Err(AgentHostError::Import(format!(
                "session payload disappeared during transform: {session_uri}"
            )));
        };
        let old_catalog = compute_catalog_hash(old_payload, &old_chat_map);
        let new_catalog = compute_catalog_hash(new_payload, &new_chat_map);
        transaction.execute(
            "UPDATE sessions_v2 SET payload_hash = ?1 WHERE session_uri = ?2",
            rusqlite::params![new_catalog.storage, session_uri],
        )?;
        let metadata_key = format!("sessionStorageCatalogHash:{session_uri}");
        let updated = transaction.execute(
            "UPDATE metadata SET value = ?1 WHERE key = ?2",
            rusqlite::params![new_catalog.to_json(), metadata_key],
        )?;
        if updated == 0 {
            transaction.execute(
                "INSERT INTO metadata (key, value) VALUES (?1, ?2)",
                rusqlite::params![metadata_key, new_catalog.to_json()],
            )?;
        }
        catalog_mapping
            .catalogs
            .insert(old_catalog.clone(), new_catalog.clone());
        catalog_mapping
            .storage_hashes
            .insert(old_catalog.storage.clone(), new_catalog.storage.clone());
    }
    transaction.commit()?;
    Ok(catalog_mapping)
}

fn read_session_payloads(
    connection: &Connection,
) -> Result<HashMap<String, String>, AgentHostError> {
    let mut statement = connection.prepare("SELECT session_uri, payload FROM sessions_v2")?;
    let rows = statement.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    let mut result = HashMap::new();
    for row in rows {
        let (session_uri, payload) = row?;
        result.insert(session_uri, payload);
    }
    Ok(result)
}

fn read_chat_storage_map(
    connection: &Connection,
) -> Result<HashMap<String, String>, AgentHostError> {
    let mut statement = connection.prepare(
        "SELECT key, value FROM metadata WHERE key LIKE 'chatStorageIdentity:%'",
    )?;
    let rows = statement.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
    })?;
    let mut result = HashMap::new();
    for row in rows {
        let (_, value) = row?;
        let Some(value) = value else {
            continue;
        };
        let Ok(json) = serde_json::from_str::<JsonValue>(&value) else {
            continue;
        };
        if let (Some(runtime), Some(storage)) = (
            json.get("runtime").and_then(JsonValue::as_str),
            json.get("storage").and_then(JsonValue::as_str),
        ) {
            if runtime != storage {
                result.insert(storage.to_string(), runtime.to_string());
            }
        }
    }
    Ok(result)
}

fn compute_catalog_hash(payload: &str, chat_map: &HashMap<String, String>) -> CatalogHash {
    let mut replacements: Vec<(String, String)> = chat_map
        .iter()
        .map(|(storage, runtime)| (storage.clone(), runtime.clone()))
        .collect();
    replacements.sort_by(|left, right| {
        right
            .0
            .len()
            .cmp(&left.0.len())
            .then_with(|| left.0.cmp(&right.0))
    });
    let runtime_payload = replace_variants(payload, &replacements);
    CatalogHash {
        runtime: sha256_hex_text(&runtime_payload),
        storage: sha256_hex_text(payload),
    }
}

fn transform_session_database(
    path: &Path,
    mapping: &PathMapping,
    catalogs: &CatalogMapping,
) -> Result<(), AgentHostError> {
    let connection = Connection::open(path)?;
    rewrite_database_text(&connection, mapping, &session_db_path_columns)?;

    let transaction = connection.unchecked_transaction()?;
    if table_exists(&transaction, "session_metadata")? {
        let value: Option<String> = transaction
            .query_row(
                "SELECT value FROM session_metadata WHERE key = 'sessionStorageCatalogHash'",
                [],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(value) = value {
            if let Some(old) = CatalogHash::parse(&value) {
                if let Some(new) = catalogs.catalogs.get(&old) {
                    transaction.execute(
                        "UPDATE session_metadata SET value = ?1 WHERE key = 'sessionStorageCatalogHash'",
                        rusqlite::params![new.to_json()],
                    )?;
                }
            }
        }
    }
    if table_exists(&transaction, "catalog_sync_snapshot")? {
        let rows = {
            let mut statement = transaction.prepare(
                "SELECT singleton_id, acknowledged_hash, pending_hash FROM catalog_sync_snapshot",
            )?;
            let mapped = statement.query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                ))
            })?;
            let mut result = Vec::new();
            for row in mapped {
                result.push(row?);
            }
            result
        };
        for (singleton_id, acknowledged_hash, pending_hash) in rows {
            if pending_hash.is_some() {
                continue;
            }
            if let Some(new_hash) = catalogs.storage_hashes.get(&acknowledged_hash) {
                transaction.execute(
                    "UPDATE catalog_sync_snapshot SET acknowledged_hash = ?1 WHERE singleton_id = ?2",
                    rusqlite::params![new_hash, singleton_id],
                )?;
            }
        }
    }
    transaction.commit()?;
    let integrity: String =
        connection.query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
    if integrity != "ok" {
        return Err(AgentHostError::Import(format!(
            "session database failed integrity_check after transform: {} ({}); {}",
            path.display(),
            integrity,
            path.file_name().and_then(|name| name.to_str()).unwrap_or("session.db")
        )));
    }
    Ok(())
}

fn session_db_path_columns(table: &str, column: &str) -> bool {
    matches!(
        (table, column),
        ("session_metadata", "value")
            | ("file_edits", "file_path")
            | ("file_edits", "original_path")
            | ("assistant_response_parts", "parts")
            | ("local_turns", "payload")
            | ("chat_drafts", "draft")
            | ("reviewed_files", "uri")
            | ("tool_result_resources", "uri")
            | ("terminal_outputs", "output")
            | ("turn_workspace_transition", "transition")
    )
}

pub fn running_agent_host_processes() -> Vec<String> {
    #[cfg(target_os = "windows")]
    {
        let Ok(output) = Command::new("tasklist").args(["/FO", "CSV", "/NH"]).output() else {
            return Vec::new();
        };
        let text = String::from_utf8_lossy(&output.stdout).to_ascii_lowercase();
        ["code.exe", "code - insiders.exe", "copilot-runtime.exe"]
            .into_iter()
            .filter(|name| text.contains(name))
            .map(str::to_string)
            .collect()
    }
    #[cfg(not(target_os = "windows"))]
    {
        Vec::new()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PlannedFileKind {
    SessionDataDb,
    SessionData,
    ClaudeTranscript,
}

#[derive(Debug, Clone)]
struct PlannedFile {
    pack_path: String,
    target_path: PathBuf,
    kind: PlannedFileKind,
    sha256: String,
    size_bytes: u64,
}

#[derive(Debug, Clone)]
struct TargetDigest {
    sha256: String,
    size_bytes: u64,
}

struct TranscriptDigests {
    source_sha256: String,
    source_size_bytes: u64,
    target_sha256: String,
    target_size_bytes: u64,
}

#[derive(Debug, Clone)]
struct TargetPaths {
    agent_host_db: PathBuf,
    state_db: PathBuf,
    agent_session_data_dir: PathBuf,
    claude_home: PathBuf,
}

struct PreparedImport {
    report: AgentHostImportReport,
    pack_path: PathBuf,
    manifest: AgentHostPackManifest,
    central_dir: TempDir,
    central_db: PathBuf,
    mapping: PathMapping,
    source_project_path: PathBuf,
    target_project_path: PathBuf,
    target_paths: TargetPaths,
    backup_root: PathBuf,
    planned_files: Vec<PlannedFile>,
    pack_cache_entries: Vec<JsonValue>,
    cache_key: Option<String>,
}

#[derive(Debug)]
struct BackupRecord {
    original: PathBuf,
    backup: Option<PathBuf>,
}

#[derive(Debug)]
struct TargetBackup {
    dir: PathBuf,
    records: Vec<BackupRecord>,
}

impl AgentHostStore {
    pub fn import_project(
        &self,
        pack: &Path,
        options: &AgentHostImportOptions,
    ) -> Result<AgentHostImportReport, AgentHostError> {
        let prepared = self.prepare_import(pack, options)?;
        let mut report = prepared.report.clone();
        if !options.apply || !report.ready {
            return Ok(report);
        }
        let backup = self.create_backup(&prepared)?;
        report.backup_dir = Some(backup.dir.clone());
        match self.apply_prepared(prepared) {
            Ok(verification) => {
                report.applied = true;
                report.verification = Some(verification);
                Ok(report)
            }
            Err(error) => {
                let _ = self.restore_backup(&backup);
                Err(error)
            }
        }
    }

    fn prepare_import(
        &self,
        pack: &Path,
        options: &AgentHostImportOptions,
    ) -> Result<PreparedImport, AgentHostError> {
        let manifest = read_agent_host_manifest(pack)?;
        verify_agent_host_pack(pack)?;
        if manifest.source.agent_host_user_version != AGENT_HOST_SCHEMA_VERSION {
            return Err(AgentHostError::Unsupported(format!(
                "pack Agent Host schema version is {}; this build supports {}",
                manifest.source.agent_host_user_version, AGENT_HOST_SCHEMA_VERSION
            )));
        }

        let central_dir = tempfile::Builder::new()
            .prefix("sessionrelay-import-")
            .tempdir()?;
        let central_db = central_dir.path().join("central.db");
        let central_entry = manifest
            .files
            .iter()
            .find(|file| file.kind == "central_db")
            .ok_or_else(|| AgentHostError::Pack("central.db entry is missing".into()))?;
        extract_zip_entry(pack, &central_entry.path, &central_db)?;
        let source_connection = Connection::open_with_flags(
            &central_db,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
        )?;
        let source_version: i64 =
            source_connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if source_version != AGENT_HOST_SCHEMA_VERSION {
            return Err(AgentHostError::Unsupported(format!(
                "pack central database user_version={source_version}; expected {AGENT_HOST_SCHEMA_VERSION}"
            )));
        }

        let source_project_path = absolute_normalized(&manifest.source.project_path)?;
        let target_project_path = absolute_normalized(&options.target_project_path)?;
        let mapping = PathMapping::new(
            &source_project_path,
            &target_project_path,
            manifest.source.project_uri.as_deref(),
        )?;

        let target_paths = TargetPaths {
            agent_host_db: self.paths().agent_host_db(),
            state_db: self.paths().global_state_db(),
            agent_session_data_dir: self.paths().agent_session_data_dir.clone(),
            claude_home: self.paths().claude_home.clone(),
        };
        let backup_root = options.backup_root.clone().unwrap_or_else(|| {
            self.paths()
                .code_root
                .join("SessionRelay")
                .join("backups")
        });

        let mut central_rows = BTreeMap::new();
        let mut source_sessions = HashSet::new();
        for table in table_names(&source_connection)? {
            let count: i64 = source_connection.query_row(
                &format!("SELECT COUNT(*) FROM {}", quote_identifier(&table)),
                [],
                |row| row.get(0),
            )?;
            central_rows.insert(table, count as usize);
        }
        for table in ["sessions", "sessions_v2"] {
            if table_exists(&source_connection, table)? {
                let mut statement = source_connection.prepare(&format!(
                    "SELECT session_uri FROM {}",
                    quote_identifier(table)
                ))?;
                let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
                for row in rows {
                    source_sessions.insert(session_identity(&row?));
                }
            }
        }

        let mut report = AgentHostImportReport {
            pack: pack.to_path_buf(),
            format: manifest.format.clone(),
            applied: false,
            ready: false,
            source_project_path: source_project_path.clone(),
            target_project_path: target_project_path.clone(),
            target_agent_host_db: target_paths.agent_host_db.clone(),
            target_state_db: target_paths.state_db.clone(),
            backup_dir: None,
            sessions: manifest.project.sessions.len(),
            visible_chats: manifest.project.project.visible_chat_count,
            all_chats: manifest.project.project.all_chat_count,
            central_rows,
            session_data_dirs: 0,
            session_data_files: 0,
            session_data_dbs: 0,
            transcript_files: 0,
            cache_entries: 0,
            target_session_data_dirs: Vec::new(),
            target_claude_project_dirs: Vec::new(),
            conflicts: Vec::new(),
            warnings: Vec::new(),
            verification: None,
        };
        for warning in &manifest.warnings {
            report.warnings.push(format!("包警告：{warning}"));
        }
        report.warnings.push(
            "写回期间必须完全关闭 VS Code（含 Insiders）和 copilot-runtime 进程。".into(),
        );
        report.warnings.push(
            "Claude 原生转录会移动到目标项目的编码目录；导入时会重写每行顶层的 cwd 字段，消息正文、附件和历史工具输出中的路径文本保持原样。"
                .into(),
        );
        report.warnings.push(
            "工作区级 chat.ChatSessionStore.index / agentSessions.model.cache 不在项目包内；Agents 窗口依赖导入的全局缓存，目标机其他 Chat/Sessions 视图可能由 VS Code 重新建立索引。"
                .into(),
        );

        let (planned_files, session_data_dirs, target_claude_dirs, cache_file, fallback_transcripts) =
            plan_project_files(&manifest, &mapping, &target_paths, &target_project_path)?;
        report.session_data_dirs = session_data_dirs.len();
        report.session_data_files = planned_files
            .iter()
            .filter(|file| {
                matches!(
                    file.kind,
                    PlannedFileKind::SessionData | PlannedFileKind::SessionDataDb
                )
            })
            .count();
        report.session_data_dbs = planned_files
            .iter()
            .filter(|file| file.kind == PlannedFileKind::SessionDataDb)
            .count();
        report.transcript_files = planned_files
            .iter()
            .filter(|file| file.kind == PlannedFileKind::ClaudeTranscript)
            .count();
        report.target_session_data_dirs = session_data_dirs.iter().cloned().collect();
        report.target_claude_project_dirs = target_claude_dirs.iter().cloned().collect();
        if fallback_transcripts > 0 {
            report.warnings.push(format!(
                "{fallback_transcripts} 个 Claude 转录文件没有明确的 chat 映射，已按目标项目目录处理。"
            ));
        }
        let mut packaged_sdks = HashSet::new();
        for file in &manifest.files {
            if file.kind != "claude_transcript" {
                continue;
            }
            for component in Path::new(&file.path).components() {
                if let Component::Normal(value) = component {
                    if let Some(text) = value.to_str() {
                        let lower = text.to_ascii_lowercase();
                        let stem = lower.strip_suffix(".jsonl").unwrap_or(&lower);
                        packaged_sdks.insert(stem.to_string());
                    }
                }
            }
        }
        let mut missing_chat_count = 0usize;
        let mut missing_sdks = HashSet::new();
        for session in &manifest.project.sessions {
            for chat in &session.chats {
                let Some(sdk) = chat
                    .provider_session_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|sdk| !sdk.is_empty())
                else {
                    continue;
                };
                let sdk = sdk.to_ascii_lowercase();
                if !packaged_sdks.contains(&sdk) {
                    missing_chat_count += 1;
                    missing_sdks.insert(sdk);
                }
            }
        }
        if missing_chat_count > 0 {
            if report.transcript_files == 0 {
                report.conflicts.push(format!(
                    "导入包不含任何 Claude 原生转录文件，{missing_chat_count} 个 chat（{} 个 sdkSessionId）的对话正文无法恢复；导入后会是空的。请从包含完整 Claude 数据的源环境重新导出项目包。",
                    missing_sdks.len()
                ));
            } else {
                report.warnings.push(format!(
                    "导入包缺少 {} 个 Claude 原生转录，涉及 {} 个 chat；这些 chat 导入后可能没有对话正文。",
                    missing_sdks.len(),
                    missing_chat_count
                ));
            }
        }

        let pack_cache = read_pack_cache(pack, &manifest, &cache_file)?;
        let cache_key = pack_cache.as_ref().map(|cache| cache.0.clone());
        let mut pack_cache_entries = pack_cache
            .as_ref()
            .map(|cache| cache.1.clone())
            .unwrap_or_default();
        for entry in &mut pack_cache_entries {
            report
                .warnings
                .extend(rewrite_cache_entry(entry, &mapping)?);
        }
        report.cache_entries = pack_cache_entries.len();
        let target_cache_entries = if pack_cache.is_some() {
            match read_target_cache(&target_paths.state_db, cache_key.as_deref()) {
                Ok(entries) => entries,
                Err(message) => {
                    report.conflicts.push(message);
                    Vec::new()
                }
            }
        } else {
            Vec::new()
        };

        if !target_project_path.is_dir() {
            report.conflicts.push(format!(
                "目标项目目录不存在：{}",
                target_project_path.display()
            ));
        }
        let target_connection = if target_paths.agent_host_db.is_file() {
            match Connection::open_with_flags(
                &target_paths.agent_host_db,
                OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
            ) {
                Ok(connection) => {
                    let version: i64 = match connection.pragma_query_value(
                        None,
                        "user_version",
                        |row| row.get(0),
                    ) {
                        Ok(version) => version,
                        Err(error) => {
                            report
                                .conflicts
                                .push(format!("无法读取目标 agent-host.db 版本：{error}"));
                            -1
                        }
                    };
                    if version != AGENT_HOST_SCHEMA_VERSION {
                        report.conflicts.push(format!(
                            "目标 agent-host.db user_version={version}，需要 {AGENT_HOST_SCHEMA_VERSION}；请先让目标 VS Code 完成 Agent Host 初始化/升级。"
                        ));
                    } else if !schema_contains(&source_connection, &connection)? {
                        report.conflicts.push(
                            "目标 agent-host.db 的 Agent Host 表/列与包内 schema 不兼容。".into(),
                        );
                    } else {
                        collect_central_conflicts(
                            &source_connection,
                            &connection,
                            &source_sessions,
                            &pack_cache_entries,
                            &target_cache_entries,
                            &mut report.conflicts,
                        )?;
                    }
                    Some(connection)
                }
                Err(error) => {
                    report
                        .conflicts
                        .push(format!("无法打开目标 agent-host.db：{error}"));
                    None
                }
            }
        } else {
            report.conflicts.push(format!(
                "目标 agent-host.db 不存在：{}；请先启动一次目标 VS Code 以初始化 Agent Host。",
                target_paths.agent_host_db.display()
            ));
            None
        };

        collect_file_conflicts(
            &planned_files,
            &session_data_dirs,
            target_claude_dirs.len(),
            &target_paths,
            &mut report.conflicts,
        );

        report.ready = report.conflicts.is_empty();
        drop(target_connection);
        drop(source_connection);

        Ok(PreparedImport {
            report,
            pack_path: pack.to_path_buf(),
            manifest,
            central_dir,
            central_db,
            mapping,
            source_project_path,
            target_project_path,
            target_paths,
            backup_root,
            planned_files,
            pack_cache_entries,
            cache_key,
        })
    }

    fn create_backup(&self, prepared: &PreparedImport) -> Result<TargetBackup, AgentHostError> {
        fs::create_dir_all(&prepared.backup_root)?;
        let timestamp = Utc::now().format("%Y%m%d-%H%M%S");
        let mut directory = prepared
            .backup_root
            .join(format!("agent-host-import-{timestamp}"));
        let mut suffix = 1usize;
        while directory.exists() {
            directory = prepared
                .backup_root
                .join(format!("agent-host-import-{timestamp}-{suffix}"));
            suffix += 1;
        }
        fs::create_dir_all(&directory)?;
        let mut records = Vec::new();
        for base in [
            prepared.target_paths.agent_host_db.clone(),
            prepared.target_paths.state_db.clone(),
        ] {
            for suffix in ["", "-wal", "-shm", "-journal"] {
                let original = with_sidecar(&base, suffix);
                if !original.is_file() {
                    records.push(BackupRecord {
                        original,
                        backup: None,
                    });
                    continue;
                }
                let name = original
                    .file_name()
                    .and_then(|name| name.to_str())
                    .ok_or_else(|| {
                        AgentHostError::Import(format!(
                            "backup source has no file name: {}",
                            original.display()
                        ))
                    })?;
                let backup = directory.join(name);
                fs::copy(&original, &backup)?;
                records.push(BackupRecord {
                    original,
                    backup: Some(backup),
                });
            }
        }
        let manifest = serde_json::json!({
            "format": "sessionrelay.agent-host/import-backup/1",
            "created_at": Utc::now(),
            "pack": prepared.pack_path,
            "source_project_path": prepared.source_project_path,
            "target_project_path": prepared.target_project_path,
            "files": records.iter().map(|record| {
                serde_json::json!({
                    "original": record.original,
                    "backup": record.backup,
                })
            }).collect::<Vec<_>>(),
        });
        fs::write(
            directory.join("backup-manifest.json"),
            serde_json::to_vec_pretty(&manifest)?,
        )?;
        Ok(TargetBackup {
            dir: directory,
            records,
        })
    }

    fn restore_backup(&self, backup: &TargetBackup) -> Result<(), AgentHostError> {
        for record in &backup.records {
            if record.original.exists() {
                let _ = fs::remove_file(&record.original);
            }
            if let Some(backup_file) = &record.backup {
                if let Some(parent) = record.original.parent() {
                    fs::create_dir_all(parent)?;
                }
                fs::copy(backup_file, &record.original)?;
            }
        }
        Ok(())
    }

    fn apply_prepared(
        &self,
        prepared: PreparedImport,
    ) -> Result<AgentHostImportVerification, AgentHostError> {
        let mut created = CreatedPaths::default();
        let result = self.apply_prepared_inner(&prepared, &mut created);
        if result.is_err() {
            cleanup_created_paths(&created);
        }
        result
    }

    fn apply_prepared_inner(
        &self,
        prepared: &PreparedImport,
        created: &mut CreatedPaths,
    ) -> Result<AgentHostImportVerification, AgentHostError> {
        let central_connection = Connection::open(&prepared.central_db)?;
        let catalog_mapping = transform_central_database(&central_connection, &prepared.mapping)
            .map_err(|error| {
                AgentHostError::Import(format!("transform central database failed: {error}"))
            })?;
        drop(central_connection);

        let stage_dir = prepared.central_dir.path().join("session-db-stage");
        fs::create_dir_all(&stage_dir)?;
        let mut staged_session_dbs: HashMap<String, PathBuf> = HashMap::new();
        for (index, file) in prepared.planned_files.iter().enumerate() {
            if file.kind != PlannedFileKind::SessionDataDb {
                continue;
            }
            let stage_path = stage_dir.join(format!("{index:04}.db"));
            extract_zip_entry(&prepared.pack_path, &file.pack_path, &stage_path)?;
            verify_file(&stage_path, &file.sha256, file.size_bytes)?;
            transform_session_database(
                &stage_path,
                &prepared.mapping,
                &catalog_mapping,
            )
            .map_err(|error| {
                AgentHostError::Import(format!(
                    "transform staged session database {} failed: {error}",
                    file.pack_path
                ))
            })?;
            staged_session_dbs.insert(file.pack_path.clone(), stage_path);
        }

        merge_central_database(&prepared.target_paths.agent_host_db, &prepared.central_db)
            .map_err(|error| {
                AgentHostError::Import(format!("merge central database failed: {error}"))
            })?;
        if prepared.cache_key.is_some() && !prepared.pack_cache_entries.is_empty() {
            merge_target_cache(prepared).map_err(|error| {
                AgentHostError::Import(format!("merge target cache failed: {error}"))
            })?;
        }
        let target_digests = copy_planned_files(prepared, &staged_session_dbs, created)?;

        let verification = verify_imported_targets(prepared, &target_digests)?;
        if !verification.issues.is_empty() {
            return Err(AgentHostError::Import(format!(
                "导入后校验失败：{}",
                verification.issues.join("；")
            )));
        }
        Ok(verification)
    }
}

fn session_identity(uri: &str) -> String {
    uri.split_once(":/")
        .map(|(_, tail)| tail.to_ascii_lowercase())
        .unwrap_or_else(|| uri.to_ascii_lowercase())
}

fn table_exists(connection: &Connection, table: &str) -> Result<bool, AgentHostError> {
    Ok(connection
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1",
            [table],
            |_| Ok(true),
        )
        .optional()?
        .unwrap_or(false))
}

fn schema_contains(source: &Connection, target: &Connection) -> Result<bool, AgentHostError> {
    for table in table_names(source)? {
        if !table_exists(target, &table)? {
            return Ok(false);
        }
        let source_columns = table_columns(source, &table)?;
        let target_columns = table_columns(target, &table)?;
        for column in source_columns {
            if !target_columns.iter().any(|target| target.name == column.name) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

fn extract_zip_entry(pack: &Path, entry_name: &str, destination: &Path) -> Result<(), AgentHostError> {
    let file = File::open(pack)?;
    let mut archive = ZipArchive::new(file)?;
    let mut entry = archive
        .by_name(entry_name)
        .map_err(|_| AgentHostError::Pack(format!("missing pack entry: {entry_name}")))?;
    let mut output = File::create(destination)?;
    std::io::copy(&mut entry, &mut output)?;
    Ok(())
}

fn read_pack_cache(
    pack: &Path,
    manifest: &AgentHostPackManifest,
    cache_entry: &Option<&AgentHostPackFile>,
) -> Result<Option<(String, Vec<JsonValue>)>, AgentHostError> {
    let Some(entry) = cache_entry else {
        return Ok(None);
    };
    let Some(key) = manifest.vscode_cache_key.clone() else {
        return Err(AgentHostError::Pack(
            "vscode/agent-host-cached-sessions.json exists but manifest.vscode_cache_key is missing"
                .into(),
        ));
    };
    let bytes = read_zip_entry_bytes(pack, &entry.path)?;
    let entries: Vec<JsonValue> = serde_json::from_slice(&bytes)?;
    let expected = manifest.vscode_cache_entries;
    if expected != entries.len() {
        return Err(AgentHostError::Pack(format!(
            "cached sessions count mismatch: manifest says {expected}, file has {}",
            entries.len()
        )));
    }
    Ok(Some((key, entries)))
}

fn read_zip_entry_bytes(pack: &Path, entry_name: &str) -> Result<Vec<u8>, AgentHostError> {
    let file = File::open(pack)?;
    let mut archive = ZipArchive::new(file)?;
    let mut entry = archive
        .by_name(entry_name)
        .map_err(|_| AgentHostError::Pack(format!("missing pack entry: {entry_name}")))?;
    let mut bytes = Vec::with_capacity(entry.size() as usize);
    entry.read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn read_target_cache(
    state_db: &Path,
    key: Option<&str>,
) -> Result<Vec<JsonValue>, String> {
    if !state_db.is_file() {
        return Err(format!(
            "目标 state.vscdb 不存在，无法登记 Agents 窗口缓存：{}",
            state_db.display()
        ));
    }
    let connection = Connection::open_with_flags(
        state_db,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )
    .map_err(|error| format!("无法读取目标 state.vscdb：{error}"))?;
    if !table_exists(&connection, "ItemTable")
        .map_err(|error| format!("无法检查目标 state.vscdb：{error}"))?
    {
        return Err("目标 state.vscdb 缺少 ItemTable。".into());
    }
    let Some(key) = key else {
        return Ok(Vec::new());
    };
    let value: Option<String> = connection
        .query_row(
            "SELECT CAST(value AS TEXT) FROM ItemTable WHERE key = ?1",
            [key],
            |row| row.get(0),
        )
        .optional()
        .map_err(|error| format!("无法读取目标 Agents 缓存：{error}"))?;
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let entries: Vec<JsonValue> = serde_json::from_str(&value)
        .map_err(|error| format!("目标 state.vscdb 的缓存值不是 JSON 数组：{error}"))?;
    Ok(entries)
}

fn collect_central_conflicts(
    source: &Connection,
    target: &Connection,
    source_sessions: &HashSet<String>,
    pack_cache_entries: &[JsonValue],
    target_cache_entries: &[JsonValue],
    conflicts: &mut Vec<String>,
) -> Result<(), AgentHostError> {
    let mut target_sessions = HashSet::new();
    for table in ["sessions", "sessions_v2"] {
        if table_exists(target, table)? {
            let mut statement = target.prepare(&format!(
                "SELECT session_uri FROM {}",
                quote_identifier(table)
            ))?;
            let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
            for row in rows {
                target_sessions.insert(session_identity(&row?));
            }
        }
    }
    let mut cache_sessions = source_sessions.clone();
    for entry in pack_cache_entries {
        if let Some(session) = entry.get("session").and_then(JsonValue::as_str) {
            cache_sessions.insert(session_identity(session));
        }
    }
    let target_cache_sessions: HashSet<String> = target_cache_entries
        .iter()
        .filter_map(|entry| entry.get("session").and_then(JsonValue::as_str))
        .map(session_identity)
        .collect();
    for identity in cache_sessions {
        if target_sessions.contains(&identity) {
            conflicts.push(format!("目标设备已有相同 Agent Host 会话身份：{identity}"));
        } else if target_cache_sessions.contains(&identity) {
            conflicts.push(format!("目标 Agents 窗口缓存已有相同会话身份：{identity}"));
        }
    }

    // Chats left behind by a deleted (tombstoned) session are residue, not live data.
    let mut live_target_sessions = HashSet::new();
    for table in ["sessions", "sessions_v2"] {
        if table_exists(target, table)? {
            let mut statement = target.prepare(&format!(
                "SELECT s.session_uri FROM {} s WHERE NOT EXISTS (SELECT 1 FROM metadata m WHERE m.key = 'sessionTombstone:' || s.session_uri AND m.value = 'true')",
                quote_identifier(table)
            ))?;
            let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
            for row in rows {
                live_target_sessions.insert(row?);
            }
        }
    }

    for table in table_names(source)? {
        if table == "sessions" || table == "sessions_v2" {
            continue;
        }
        let source_columns = table_columns(source, &table)?;
        let target_columns = table_columns(target, &table)?;
        let is_metadata = table == "metadata";
        let is_chats = table == "chats_v2"
            && source_columns
                .iter()
                .any(|column| column.name == "tombstoned")
            && target_columns
                .iter()
                .any(|column| column.name == "tombstoned");
        let mut primary_keys: Vec<&TableColumn> = target_columns
            .iter()
            .filter(|column| column.primary_key_position > 0)
            .collect();
        primary_keys.sort_by_key(|column| column.primary_key_position);
        if primary_keys.is_empty() {
            continue;
        }
        if primary_keys
            .iter()
            .any(|key| !source_columns.iter().any(|column| column.name == key.name))
        {
            continue;
        }
        let pk_sql = primary_keys
            .iter()
            .map(|column| quote_identifier(&column.name))
            .collect::<Vec<_>>()
            .join(", ");
        let source_select = if is_metadata {
            format!("{pk_sql}, {}", quote_identifier("value"))
        } else {
            pk_sql.clone()
        };
        let selected_count = primary_keys.len() + usize::from(is_metadata);
        let source_sql = format!(
            "SELECT {source_select} FROM {}",
            quote_identifier(&table)
        );
        let mut source_statement = source.prepare(&source_sql)?;
        let rows = source_statement.query_map([], |row| {
            let mut values = Vec::new();
            for index in 0..selected_count {
                values.push(row.get::<_, SqlValue>(index)?);
            }
            Ok(values)
        })?;
        let mut found = 0usize;
        let mut first: Option<String> = None;
        for row in rows {
            let values = row?;
            let key_values = &values[..primary_keys.len()];
            let where_sql = primary_keys
                .iter()
                .map(|column| format!("{} IS ?", quote_identifier(&column.name)))
                .collect::<Vec<_>>()
                .join(" AND ");
            let exists: bool = target.query_row(
                &format!(
                    "SELECT EXISTS(SELECT 1 FROM {} WHERE {where_sql})",
                    quote_identifier(&table)
                ),
                params_from_iter(key_values.iter()),
                |row| row.get(0),
            )?;
            if exists {
                if is_metadata && values.len() > primary_keys.len() {
                    let mut same_params = vec![values[primary_keys.len()].clone()];
                    same_params.extend(key_values.iter().cloned());
                    let same: Option<bool> = target
                        .query_row(
                            &format!("SELECT value IS ? FROM metadata WHERE {where_sql}"),
                            params_from_iter(same_params.iter()),
                            |row| row.get(0),
                        )
                        .optional()?;
                    if same == Some(true) {
                        continue;
                    }
                }
                if is_chats {
                    let existing: Option<(Option<String>, Option<i64>)> = target
                        .query_row(
                            &format!(
                                "SELECT owner_session_uri, tombstoned FROM chats_v2 WHERE {where_sql}"
                            ),
                            params_from_iter(values.iter()),
                            |row| Ok((row.get(0)?, row.get(1)?)),
                        )
                        .optional()?;
                    let replaceable = match existing {
                        Some((owner, Some(1))) => match owner {
                            Some(owner) => !live_target_sessions.contains(&owner),
                            None => true,
                        },
                        _ => false,
                    };
                    if replaceable {
                        continue;
                    }
                }
                found += 1;
                if first.is_none() {
                    first = Some(
                        key_values
                            .iter()
                            .map(value_preview)
                            .collect::<Vec<_>>()
                            .join(", "),
                    );
                }
            }
        }
        if found > 0 {
            let example = first.unwrap_or_default();
            conflicts.push(format!(
                "目标 agent-host.db 的 {table} 表已有 {found} 行主键冲突（示例：{example}）。"
            ));
        }
    }
    Ok(())
}

fn value_preview(value: &SqlValue) -> String {
    let text = match value {
        SqlValue::Null => "NULL".to_string(),
        SqlValue::Integer(value) => value.to_string(),
        SqlValue::Real(value) => value.to_string(),
        SqlValue::Text(value) => value.clone(),
        SqlValue::Blob(value) => format!("<blob {} bytes>", value.len()),
    };
    if text.chars().count() > 80 {
        format!("{}...", text.chars().take(80).collect::<String>())
    } else {
        text
    }
}

fn collect_file_conflicts(
    planned_files: &[PlannedFile],
    session_data_dirs: &BTreeSet<String>,
    _claude_dir_count: usize,
    target_paths: &TargetPaths,
    conflicts: &mut Vec<String>,
) {
    let existing_dirs: Vec<String> = session_data_dirs
        .iter()
        .filter(|name| target_paths.agent_session_data_dir.join(name).exists())
        .cloned()
        .collect();
    if !existing_dirs.is_empty() {
        conflicts.push(format!(
            "目标 agentSessionData 已存在 {} 个同名会话数据目录：{}",
            existing_dirs.len(),
            existing_dirs
                .iter()
                .take(5)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    let existing_files: Vec<&PlannedFile> = planned_files
        .iter()
        .filter(|file| file.target_path.exists())
        .collect();
    if !existing_files.is_empty() {
        conflicts.push(format!(
            "目标位置已存在 {} 个同名会话数据/转录文件（示例：{}）。",
            existing_files.len(),
            existing_files[0].target_path.display()
        ));
    }
}

fn plan_project_files<'a>(
    manifest: &'a AgentHostPackManifest,
    mapping: &PathMapping,
    target_paths: &TargetPaths,
    target_project_path: &Path,
) -> Result<
    (
        Vec<PlannedFile>,
        BTreeSet<String>,
        BTreeSet<PathBuf>,
        Option<&'a AgentHostPackFile>,
        usize,
    ),
    AgentHostError,
> {
    let sdk_target_cwds = build_sdk_target_cwds(manifest, mapping, target_project_path);
    let mut planned = Vec::new();
    let mut session_data_dirs = BTreeSet::new();
    let mut target_claude_dirs = BTreeSet::new();
    let mut cache_file = None;
    let mut fallback_transcripts = 0usize;

    for file in &manifest.files {
        match file.kind.as_str() {
            "central_db" => {}
            "vscode_cached_sessions" => {
                cache_file = Some(file);
            }
            "session_data_db" | "session_data" => {
                let relative = file
                    .path
                    .strip_prefix("agent-session-data/")
                    .ok_or_else(|| {
                        AgentHostError::Pack(format!(
                            "session data entry is outside agent-session-data: {}",
                            file.path
                        ))
                    })?;
                let relative_path = safe_relative_path(relative)?;
                let mut components = relative_path.components();
                let first = components
                    .next()
                    .and_then(|component| match component {
                        Component::Normal(value) => value.to_str(),
                        _ => None,
                    })
                    .ok_or_else(|| {
                        AgentHostError::Pack(format!(
                            "invalid session data entry: {}",
                            file.path
                        ))
                    })?;
                session_data_dirs.insert(first.to_string());
                let target_path = target_paths.agent_session_data_dir.join(&relative_path);
                planned.push(PlannedFile {
                    pack_path: file.path.clone(),
                    target_path,
                    kind: if file.kind == "session_data_db" {
                        PlannedFileKind::SessionDataDb
                    } else {
                        PlannedFileKind::SessionData
                    },
                    sha256: file.sha256.clone(),
                    size_bytes: file.size_bytes,
                });
            }
            "claude_transcript" => {
                let (target_path, target_project_dir, used_fallback) =
                    target_transcript_path(
                        &file.path,
                        target_paths.claude_home.as_path(),
                        &sdk_target_cwds,
                        target_project_path,
                    )?;
                if used_fallback {
                    fallback_transcripts += 1;
                }
                target_claude_dirs.insert(target_project_dir);
                planned.push(PlannedFile {
                    pack_path: file.path.clone(),
                    target_path,
                    kind: PlannedFileKind::ClaudeTranscript,
                    sha256: file.sha256.clone(),
                    size_bytes: file.size_bytes,
                });
            }
            other => {
                return Err(AgentHostError::Pack(format!(
                    "unsupported file kind in Agent Host pack: {other}"
                )));
            }
        }
    }
    Ok((
        planned,
        session_data_dirs,
        target_claude_dirs,
        cache_file,
        fallback_transcripts,
    ))
}

fn build_sdk_target_cwds(
    manifest: &AgentHostPackManifest,
    mapping: &PathMapping,
    target_project_path: &Path,
) -> HashMap<String, PathBuf> {
    let mut result = HashMap::new();
    for session in &manifest.project.sessions {
        if let Some(tail) = uri_tail_import(&session.uri) {
            result.entry(tail).or_insert_with(|| target_project_path.to_path_buf());
        }
        for chat in &session.chats {
            let target_working_directory = chat
                .working_directories
                .iter()
                .find_map(|uri| file_uri_to_path(&mapping.rewrite(uri)))
                .unwrap_or_else(|| target_project_path.to_path_buf());
            if let Some(sdk) = &chat.provider_session_id {
                result
                    .entry(sdk.clone())
                    .or_insert_with(|| target_working_directory.clone());
            }
            if let Some(origin) = &chat.origin_session_uri {
                if origin.starts_with("claude:/") {
                    if let Some(tail) = uri_tail_import(origin) {
                        result
                            .entry(tail)
                            .or_insert_with(|| target_project_path.to_path_buf());
                    }
                }
            }
        }
    }
    result
}

fn target_transcript_path(
    archive_path: &str,
    claude_home: &Path,
    sdk_target_cwds: &HashMap<String, PathBuf>,
    fallback_cwd: &Path,
) -> Result<(PathBuf, PathBuf, bool), AgentHostError> {
    let relative = archive_path.strip_prefix("claude/projects/").ok_or_else(|| {
        AgentHostError::Pack(format!(
            "Claude transcript is outside claude/projects: {archive_path}"
        ))
    })?;
    let relative_path = safe_relative_path(relative)?;
    let mut components = relative_path.components();
    let _source_project_dir = components.next().ok_or_else(|| {
        AgentHostError::Pack(format!("invalid Claude transcript path: {archive_path}"))
    })?;
    let rest: PathBuf = components.collect();
    if rest.as_os_str().is_empty() {
        return Err(AgentHostError::Pack(format!(
            "Claude transcript has no file component: {archive_path}"
        )));
    }
    let first = rest
        .components()
        .next()
        .and_then(|component| match component {
            Component::Normal(value) => value.to_str(),
            _ => None,
        })
        .ok_or_else(|| {
            AgentHostError::Pack(format!("invalid Claude transcript path: {archive_path}"))
        })?;
    let sdk = first
        .strip_suffix(".jsonl")
        .or_else(|| first.strip_suffix(".JSONL"))
        .unwrap_or(first);
    let (target_cwd, used_fallback) = match sdk_target_cwds.get(sdk) {
        Some(cwd) => (cwd.clone(), false),
        None => (fallback_cwd.to_path_buf(), true),
    };
    let project_dir = claude_home
        .join("projects")
        .join(claude_project_dir_name(&target_cwd));
    let target_path = project_dir.join(rest);
    Ok((target_path, project_dir, used_fallback))
}

fn claude_project_dir_name(cwd: &Path) -> String {
    cwd.to_string_lossy()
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

fn uri_tail_import(uri: &str) -> Option<String> {
    let (_, tail) = uri.split_once(":/")?;
    if tail.is_empty() || tail.contains(['/', '\\', ':']) {
        None
    } else {
        Some(tail.to_string())
    }
}

fn file_uri_to_path(uri: &str) -> Option<PathBuf> {
    Url::parse(uri).ok()?.to_file_path().ok()
}

fn safe_relative_path(path: &str) -> Result<PathBuf, AgentHostError> {
    let path = Path::new(path);
    let mut result = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(value) => result.push(value),
            _ => {
                return Err(AgentHostError::Pack(format!(
                    "unsafe relative path in pack: {}",
                    path.display()
                )));
            }
        }
    }
    if result.as_os_str().is_empty() {
        return Err(AgentHostError::Pack("empty relative path in pack".into()));
    }
    Ok(result)
}

fn with_sidecar(base: &Path, suffix: &str) -> PathBuf {
    let mut name = base.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

#[derive(Default)]
struct CreatedPaths {
    files: Vec<PathBuf>,
    directories: BTreeSet<PathBuf>,
}

fn ensure_parent_directories(
    path: &Path,
    created: &mut CreatedPaths,
) -> Result<(), AgentHostError> {
    let Some(parent) = path.parent() else {
        return Ok(());
    };
    if parent.exists() {
        return Ok(());
    }
    let mut missing = Vec::new();
    let mut current = Some(parent);
    while let Some(directory) = current {
        if directory.exists() {
            break;
        }
        missing.push(directory.to_path_buf());
        current = directory.parent();
    }
    for directory in missing.into_iter().rev() {
        match fs::create_dir(&directory) {
            Ok(()) => {
                created.directories.insert(directory);
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

fn cleanup_created_paths(created: &CreatedPaths) {
    for file in created.files.iter().rev() {
        let _ = fs::remove_file(file);
    }
    let mut directories: Vec<PathBuf> = created.directories.iter().cloned().collect();
    directories.sort_by_key(|directory| std::cmp::Reverse(directory.components().count()));
    for directory in directories {
        let _ = fs::remove_dir(&directory);
    }
}

fn open_new_file(path: &Path, created: &mut CreatedPaths) -> Result<File, AgentHostError> {
    ensure_parent_directories(path, created)?;
    let file = OpenOptions::new().write(true).create_new(true).open(path)?;
    created.files.push(path.to_path_buf());
    Ok(file)
}

fn verify_file(path: &Path, expected_hash: &str, expected_size: u64) -> Result<(), AgentHostError> {
    let metadata = fs::metadata(path)?;
    if metadata.len() != expected_size {
        return Err(AgentHostError::Import(format!(
            "file size mismatch: {} (expected {expected_size}, got {})",
            path.display(),
            metadata.len()
        )));
    }
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; CHUNK_SIZE];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    let digest = hex::encode(hasher.finalize());
    if digest != expected_hash {
        return Err(AgentHostError::Import(format!(
            "file checksum mismatch: {}",
            path.display()
        )));
    }
    Ok(())
}

fn copy_planned_files(
    prepared: &PreparedImport,
    staged_session_dbs: &HashMap<String, PathBuf>,
    created: &mut CreatedPaths,
) -> Result<HashMap<String, TargetDigest>, AgentHostError> {
    let mut target_digests = HashMap::new();
    let pack_file = File::open(&prepared.pack_path)?;
    let mut archive = ZipArchive::new(pack_file)?;
    for planned in &prepared.planned_files {
        match planned.kind {
            PlannedFileKind::SessionDataDb => {
                let staged = staged_session_dbs.get(&planned.pack_path).ok_or_else(|| {
                    AgentHostError::Import(format!(
                        "staged session database is missing for {}",
                        planned.pack_path
                    ))
                })?;
                let mut input = File::open(staged)?;
                let mut output = open_new_file(&planned.target_path, created)?;
                std::io::copy(&mut input, &mut output)?;
            }
            PlannedFileKind::SessionData => {
                let mut entry = archive.by_name(&planned.pack_path).map_err(|_| {
                    AgentHostError::Pack(format!(
                        "missing pack entry while importing: {}",
                        planned.pack_path
                    ))
                })?;
                let mut output = open_new_file(&planned.target_path, created)?;
                let mut hasher = Sha256::new();
                let mut buffer = vec![0u8; CHUNK_SIZE];
                let mut total = 0u64;
                loop {
                    let read = entry.read(&mut buffer)?;
                    if read == 0 {
                        break;
                    }
                    hasher.update(&buffer[..read]);
                    output.write_all(&buffer[..read])?;
                    total += read as u64;
                }
                let digest = hex::encode(hasher.finalize());
                if total != planned.size_bytes || digest != planned.sha256 {
                    return Err(AgentHostError::Import(format!(
                        "copied file verification failed: {}",
                        planned.target_path.display()
                    )));
                }
            }
            PlannedFileKind::ClaudeTranscript => {
                let entry = archive.by_name(&planned.pack_path).map_err(|_| {
                    AgentHostError::Pack(format!(
                        "missing pack entry while importing: {}",
                        planned.pack_path
                    ))
                })?;
                let output_file = open_new_file(&planned.target_path, created)?;
                let mut output = BufWriter::new(output_file);
                let digests = copy_transcript_file(entry, &mut output, &prepared.mapping)?;
                if digests.source_sha256 != planned.sha256
                    || digests.source_size_bytes != planned.size_bytes
                {
                    return Err(AgentHostError::Import(format!(
                        "copied transcript source verification failed: {}",
                        planned.target_path.display()
                    )));
                }
                target_digests.insert(
                    planned.pack_path.clone(),
                    TargetDigest {
                        sha256: digests.target_sha256,
                        size_bytes: digests.target_size_bytes,
                    },
                );
            }
        }
    }
    Ok(target_digests)
}

fn copy_transcript_file(
    reader: impl Read,
    output: &mut impl Write,
    mapping: &PathMapping,
) -> Result<TranscriptDigests, AgentHostError> {
    let mut reader = BufReader::new(reader);
    let mut source_hasher = Sha256::new();
    let mut target_hasher = Sha256::new();
    let mut source_size = 0u64;
    let mut target_size = 0u64;
    let mut line = Vec::new();
    loop {
        line.clear();
        let read = reader.read_until(b'\n', &mut line)?;
        if read == 0 {
            break;
        }
        source_hasher.update(&line);
        source_size += read as u64;
        let (content, line_ending) = split_line_ending(&line);
        let mut replacement = None;
        if let Ok(mut value) = serde_json::from_slice::<JsonValue>(content) {
            if let Some(object) = value.as_object_mut() {
                if let Some(cwd) = object.get("cwd").and_then(JsonValue::as_str) {
                    let mapped = mapping.rewrite(cwd);
                    if mapped != cwd {
                        object.insert("cwd".to_string(), JsonValue::String(mapped));
                        replacement = Some(serde_json::to_vec(&value)?);
                    }
                }
            }
        }
        if let Some(bytes) = replacement {
            output.write_all(&bytes)?;
            target_hasher.update(&bytes);
            target_size += bytes.len() as u64;
        } else {
            output.write_all(content)?;
            target_hasher.update(content);
            target_size += content.len() as u64;
        }
        if !line_ending.is_empty() {
            output.write_all(line_ending)?;
            target_hasher.update(line_ending);
            target_size += line_ending.len() as u64;
        }
    }
    output.flush()?;
    Ok(TranscriptDigests {
        source_sha256: hex::encode(source_hasher.finalize()),
        source_size_bytes: source_size,
        target_sha256: hex::encode(target_hasher.finalize()),
        target_size_bytes: target_size,
    })
}

fn split_line_ending(line: &[u8]) -> (&[u8], &[u8]) {
    if let Some(content) = line.strip_suffix(b"\r\n") {
        (content, &line[content.len()..])
    } else if let Some(content) = line.strip_suffix(b"\n") {
        (content, &line[content.len()..])
    } else {
        (line, &[])
    }
}

fn merge_central_database(
    target_path: &Path,
    source_path: &Path,
) -> Result<(), AgentHostError> {
    let source = Connection::open_with_flags(
        source_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )?;
    if !schema_contains(
        &source,
        &Connection::open_with_flags(
            target_path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
        )?,
    )? {
        return Err(AgentHostError::Import(
            "target Agent Host schema is not compatible with the transformed pack".into(),
        ));
    }
    let tables = table_names(&source)?;
    let target = Connection::open(target_path)?;
    target.execute_batch("PRAGMA foreign_keys = OFF;")?;
    let escaped_path = source_path.to_string_lossy().replace('\'', "''");
    target.execute_batch(&format!(
        "ATTACH DATABASE '{escaped_path}' AS import_source;"
    ))?;
    let result = (|| -> Result<(), AgentHostError> {
        let transaction = target.unchecked_transaction()?;
        for table in &tables {
            let source_columns = table_columns(&source, table)?;
            let target_columns = table_columns(&target, table)?;
            for column in &source_columns {
                if !target_columns.iter().any(|target| target.name == column.name) {
                    return Err(AgentHostError::Import(format!(
                        "target table {table} is missing column {}",
                        column.name
                    )));
                }
            }
            let columns = source_columns
                .iter()
                .map(|column| quote_identifier(&column.name))
                .collect::<Vec<_>>()
                .join(", ");
            let table_sql = quote_identifier(table);
            let mut primary_keys: Vec<&TableColumn> = target_columns
                .iter()
                .filter(|column| column.primary_key_position > 0)
                .collect();
            primary_keys.sort_by_key(|column| column.primary_key_position);
            let pk_sql = primary_keys
                .iter()
                .map(|column| quote_identifier(&column.name))
                .collect::<Vec<_>>()
                .join(", ");
            let statement = if table == "chats_v2" && !pk_sql.is_empty() {
                // The preflight only allows replacing chat rows of deleted sessions.
                let assignments = source_columns
                    .iter()
                    .map(|column| {
                        let name = quote_identifier(&column.name);
                        format!("{name} = excluded.{name}")
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                format!(
                    "INSERT INTO main.{table_sql} ({columns}) SELECT {columns} FROM import_source.{table_sql} WHERE 1 = 1 ON CONFLICT({pk_sql}) DO UPDATE SET {assignments};"
                )
            } else if table == "metadata" && !pk_sql.is_empty() {
                format!(
                    "INSERT INTO main.{table_sql} ({columns}) SELECT {columns} FROM import_source.{table_sql} WHERE 1 = 1 ON CONFLICT({pk_sql}) DO NOTHING;"
                )
            } else {
                format!(
                    "INSERT INTO main.{table_sql} ({columns}) SELECT {columns} FROM import_source.{table_sql};"
                )
            };
            transaction
                .execute_batch(&statement)
                .map_err(|error| {
                    AgentHostError::Import(format!(
                        "insert into target table {table} failed: {error}"
                    ))
                })?;
        }
        // The pack's sessions are live; tombstones left in the target would hide them.
        for table in ["sessions", "sessions_v2"] {
            if !table_exists(&source, table)? {
                continue;
            }
            let mut statement = source.prepare(&format!(
                "SELECT session_uri FROM {}",
                quote_identifier(table)
            ))?;
            let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
            let mut uris = Vec::new();
            for row in rows {
                uris.push(row?);
            }
            for uri in uris {
                transaction.execute(
                    "DELETE FROM main.metadata WHERE key = ?1",
                    rusqlite::params![format!("sessionTombstone:{uri}")],
                )?;
            }
        }
        transaction.commit()?;
        Ok(())
    })();
    let _ = target.execute_batch("DETACH DATABASE import_source;");
    if result.is_ok() {
        let _ = target.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
    }
    result
}

fn modified_time(entry: &JsonValue) -> f64 {
    entry
        .get("modifiedTime")
        .and_then(|value| {
            value
                .as_f64()
                .or_else(|| value.as_i64().map(|value| value as f64))
        })
        .unwrap_or(0.0)
}

fn merge_target_cache(prepared: &PreparedImport) -> Result<(), AgentHostError> {
    let key = prepared
        .cache_key
        .as_deref()
        .ok_or_else(|| AgentHostError::Import("cache key is missing".into()))?;
    let mut target_entries = read_target_cache(&prepared.target_paths.state_db, Some(key))
        .map_err(AgentHostError::Import)?;
    let mut known: HashSet<String> = target_entries
        .iter()
        .filter_map(|entry| entry.get("session").and_then(JsonValue::as_str))
        .map(session_identity)
        .collect();
    for entry in &prepared.pack_cache_entries {
        if let Some(session) = entry.get("session").and_then(JsonValue::as_str) {
            let identity = session_identity(session);
            if !known.insert(identity.clone()) {
                return Err(AgentHostError::Import(format!(
                    "target cache already contains session {identity}"
                )));
            }
        }
        target_entries.push(entry.clone());
    }
    target_entries.sort_by(|left, right| {
        modified_time(right)
            .partial_cmp(&modified_time(left))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let serialized = serde_json::to_string(&target_entries)?;
    let connection = Connection::open(&prepared.target_paths.state_db)?;
    let transaction = connection.unchecked_transaction()?;
    let existing: Option<i64> = transaction
        .query_row(
            "SELECT 1 FROM ItemTable WHERE key = ?1",
            [key],
            |row| row.get(0),
        )
        .optional()?;
    if existing.is_some() {
        transaction.execute(
            "UPDATE ItemTable SET value = ?1 WHERE key = ?2",
            rusqlite::params![serialized, key],
        )?;
    } else {
        transaction.execute(
            "INSERT INTO ItemTable (key, value) VALUES (?1, ?2)",
            rusqlite::params![key, serialized],
        )?;
    }
    transaction.commit()?;
    let _ = connection.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
    Ok(())
}

fn verify_imported_targets(
    prepared: &PreparedImport,
    target_digests: &HashMap<String, TargetDigest>,
) -> Result<AgentHostImportVerification, AgentHostError> {
    let mut issues = Vec::new();
    let central = Connection::open_with_flags(
        &prepared.target_paths.agent_host_db,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )?;
    let chat_map = read_chat_storage_map(&central)?;
    let mut sessions_found = 0usize;
    let mut chats_found = 0usize;
    for session in &prepared.manifest.project.sessions {
        let payload: Option<String> = central
            .query_row(
                "SELECT payload FROM sessions_v2 WHERE session_uri = ?1",
                [&session.uri],
                |row| row.get(0),
            )
            .optional()?;
        let Some(payload) = payload else {
            issues.push(format!("导入后找不到会话：{}", session.uri));
            continue;
        };
        sessions_found += 1;
        let expected_hash = sha256_hex_text(&payload);
        let stored_hash: Option<String> = central
            .query_row(
                "SELECT payload_hash FROM sessions_v2 WHERE session_uri = ?1",
                [&session.uri],
                |row| row.get(0),
            )
            .optional()?;
        if stored_hash.as_deref() != Some(expected_hash.as_str()) {
            issues.push(format!("会话 payload_hash 校验失败：{}", session.uri));
        }
        let computed_catalog = compute_catalog_hash(&payload, &chat_map);
        let stored_catalog: Option<String> = central
            .query_row(
                "SELECT value FROM metadata WHERE key = ?1",
                [format!("sessionStorageCatalogHash:{}", session.uri)],
                |row| row.get(0),
            )
            .optional()?;
        if stored_catalog
            .as_deref()
            .and_then(CatalogHash::parse)
            .as_ref()
            != Some(&computed_catalog)
        {
            issues.push(format!("会话 catalog hash 校验失败：{}", session.uri));
        }
        let chat_count: i64 = central.query_row(
            "SELECT COUNT(*) FROM chats_v2 WHERE owner_session_uri = ?1",
            [&session.uri],
            |row| row.get(0),
        )?;
        chats_found += chat_count as usize;
        if chat_count as usize != session.all_chat_count {
            issues.push(format!(
                "会话 chat 数量不一致：{}（期望 {}，实际 {}）",
                session.uri, session.all_chat_count, chat_count
            ));
        }
    }

    let mut cache_entries_found = 0usize;
    if let Some(key) = &prepared.cache_key {
        match read_target_cache(&prepared.target_paths.state_db, Some(key)) {
            Ok(entries) => {
                let target_identities: HashSet<String> = entries
                    .iter()
                    .filter_map(|entry| entry.get("session").and_then(JsonValue::as_str))
                    .map(session_identity)
                    .collect();
                for entry in &prepared.pack_cache_entries {
                    if let Some(session) = entry.get("session").and_then(JsonValue::as_str) {
                        if target_identities.contains(&session_identity(session)) {
                            cache_entries_found += 1;
                        } else {
                            issues.push(format!("导入后 Agents 缓存缺少会话：{session}"));
                        }
                    }
                }
            }
            Err(error) => issues.push(error),
        }
    }

    let mut session_data_files_checked = 0usize;
    let mut session_db_files_checked = 0usize;
    let mut transcript_files_checked = 0usize;
    for planned in &prepared.planned_files {
        if !planned.target_path.is_file() {
            issues.push(format!("导入后文件缺失：{}", planned.target_path.display()));
            continue;
        }
        match planned.kind {
            PlannedFileKind::SessionData => {
                if let Err(error) =
                    verify_file(&planned.target_path, &planned.sha256, planned.size_bytes)
                {
                    issues.push(format!("{error}"));
                } else {
                    session_data_files_checked += 1;
                }
            }
            PlannedFileKind::ClaudeTranscript => {
                let (expected_hash, expected_size) = match target_digests.get(&planned.pack_path) {
                    Some(digest) => (digest.sha256.as_str(), digest.size_bytes),
                    None => (planned.sha256.as_str(), planned.size_bytes),
                };
                if let Err(error) =
                    verify_file(&planned.target_path, expected_hash, expected_size)
                {
                    issues.push(format!("{error}"));
                } else {
                    transcript_files_checked += 1;
                }
            }
            PlannedFileKind::SessionDataDb => {
                let connection = match Connection::open_with_flags(
                    &planned.target_path,
                    OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
                ) {
                    Ok(connection) => connection,
                    Err(error) => {
                        issues.push(format!(
                            "无法打开导入后的 session.db：{}（{error}）",
                            planned.target_path.display()
                        ));
                        continue;
                    }
                };
                let integrity: String =
                    connection.query_row("PRAGMA integrity_check", [], |row| row.get(0))?;
                if integrity == "ok" {
                    session_db_files_checked += 1;
                } else {
                    issues.push(format!(
                        "session.db integrity_check 失败：{}（{integrity}）",
                        planned.target_path.display()
                    ));
                }
            }
        }
    }

    Ok(AgentHostImportVerification {
        sessions_found,
        chats_found,
        cache_entries_found,
        session_data_files_checked,
        session_db_files_checked,
        transcript_files_checked,
        issues,
    })
}
