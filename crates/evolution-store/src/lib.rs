//! Durable, reviewable configuration changes and idempotent task workflows.
//! Plugins are inert data: this crate never evaluates their source.

pub mod chat;

use std::{collections::HashSet, path::Path, time::Duration};
use chrono::{SecondsFormat, Utc};
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Error)]
pub enum Error {
    #[error("database error: {0}")]
    Database(#[from] rusqlite::Error),
    #[error("invalid stored JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("active version conflict: expected {expected}, actual {actual}")]
    Conflict { expected: i64, actual: i64 },
    #[error("{0} not found: {1}")]
    NotFound(&'static str, String),
    #[error("invalid draft: {0}")]
    InvalidDraft(String),
}
pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    pub view: View,
    #[serde(default)] pub fields: Vec<Field>,
    #[serde(default)] pub workflows: Vec<Workflow>,
    #[serde(default)] pub plugins: Vec<Plugin>,
    #[serde(default)] pub reminders: Vec<Reminder>,
}
impl Default for Config {
    fn default() -> Self {
        Self { view: View { kind: ViewKind::List, group_by: "project".into(), sort_field: None, sort_ascending: None, sort_after_hour: None }, fields: vec![], workflows: vec![], plugins: vec![], reminders: vec![] }
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    pub kind: ViewKind,
    pub group_by: String,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub sort_field: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub sort_ascending: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub sort_after_hour: Option<u8>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ViewKind { List, Board }
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Field {
    pub key: String,
    pub label: String,
    #[serde(rename = "type")] pub field_type: FieldType,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub default: Option<Value>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FieldType { Text, Number, Boolean }
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Workflow {
    pub id: String,
    pub event: WorkflowEvent,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub title_contains: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub project: Option<String>,
    pub create_title: String,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum WorkflowEvent { #[serde(rename = "task.completed")] TaskCompleted }
/// Permission declarations are reviewable metadata, not executable grants.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Plugin {
    pub id: String,
    pub source: String,
    #[serde(default)] pub permissions: Vec<String>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reminder {
    pub id: String,
    pub label: String,
    pub hour: u8,
    pub minute: u8,
    pub days_of_week: Vec<u8>,
    pub timezone: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Change {
    SetView { view: View },
    UpsertField { field: Field },
    RemoveField { key: String },
    UpsertWorkflow { workflow: Workflow },
    RemoveWorkflow { id: String },
    UpsertPlugin { plugin: Plugin },
    RemovePlugin { id: String },
    UpsertReminder { reminder: Reminder },
    RemoveReminder { id: String },
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Version { pub id: i64, pub config: Config, pub created_at: String }
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Draft {
    pub id: String,
    pub request: String,
    pub expected_active_version: i64,
    pub changes: Vec<Change>,
    pub config: Config,
    pub error: Option<String>,
    pub status: String,
    pub created_at: String,
}
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessReport { pub created: u64, pub skipped: u64, pub already_processed: u64 }

pub struct Store { conn: Connection }
impl Store {
    /// Open the same SQLite file as todo-core. Initialize todo-core first when
    /// task event processing is required. This crate never changes user_version.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let mut conn = Connection::open(path)?;
        conn.busy_timeout(Duration::from_secs(5))?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch("CREATE TABLE IF NOT EXISTS evolution_versions (id INTEGER PRIMARY KEY AUTOINCREMENT, config TEXT NOT NULL, created_at TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS evolution_state (singleton INTEGER PRIMARY KEY CHECK(singleton = 1), active_version INTEGER NOT NULL REFERENCES evolution_versions(id));
            CREATE TABLE IF NOT EXISTS evolution_drafts (id TEXT PRIMARY KEY, request TEXT NOT NULL, expected_active_version INTEGER NOT NULL, changes TEXT NOT NULL, config TEXT NOT NULL, error TEXT, status TEXT NOT NULL, created_at TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS evolution_processed (event_id TEXT NOT NULL, workflow_id TEXT NOT NULL, outcome TEXT NOT NULL, PRIMARY KEY(event_id, workflow_id));
            CREATE TABLE IF NOT EXISTS evolution_workflow_cursors (workflow_id TEXT PRIMARY KEY, last_sequence INTEGER NOT NULL);")?;
        let initialized: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM evolution_state WHERE singleton = 1)", [], |r| r.get(0))?;
        if !initialized {
            tx.execute("INSERT INTO evolution_versions(config, created_at) VALUES (?1, ?2)", params![serde_json::to_string(&Config::default())?, now()])?;
            tx.execute("INSERT INTO evolution_state(singleton, active_version) VALUES (1, ?1)", [tx.last_insert_rowid()])?;
        }
        for workflow in &active_version(&tx)?.config.workflows {
            tx.execute("INSERT OR IGNORE INTO evolution_workflow_cursors(workflow_id,last_sequence) VALUES (?1,0)", [&workflow.id])?;
        }
        tx.commit()?;
        Ok(Self { conn })
    }
    pub fn active(&self) -> Result<Version> { active_version(&self.conn) }
    pub fn list_versions(&self) -> Result<Vec<Version>> {
        let mut stmt = self.conn.prepare("SELECT id, config, created_at FROM evolution_versions ORDER BY id")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get::<_, String>(1)?, r.get(2)?)))?;
        rows.map(|r| { let (id, json, created_at) = r?; Ok(Version { id, config: serde_json::from_str(&json)?, created_at }) }).collect()
    }
    pub fn get_draft(&self, id: &str) -> Result<Draft> { read_draft(&self.conn, id) }
    pub fn list_drafts(&self) -> Result<Vec<Draft>> {
        let mut stmt = self.conn.prepare("SELECT id FROM evolution_drafts ORDER BY created_at, id")?;
        let ids = stmt.query_map([], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        ids.iter().map(|id| read_draft(&self.conn, id)).collect()
    }
    /// Invalid candidate configurations are retained, with their error, for review.
    pub fn draft(&mut self, request: String, expected_active_version: i64, changes: Vec<Change>) -> Result<Draft> {
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let active = active_version(&tx)?;
        check_version(expected_active_version, active.id)?;
        let mut config = active.config;
        for change in &changes { apply(&mut config, change); }
        let error = validate(&config).err();
        let draft = Draft { id: Uuid::new_v4().to_string(), request, expected_active_version, changes, config, error, status: "pending".into(), created_at: now() };
        tx.execute("INSERT INTO evolution_drafts(id, request, expected_active_version, changes, config, error, status, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)", params![draft.id, draft.request, draft.expected_active_version, serde_json::to_string(&draft.changes)?, serde_json::to_string(&draft.config)?, draft.error, draft.status, draft.created_at])?;
        tx.commit()?;
        Ok(draft)
    }
    /// Activating a stale or invalid draft never changes the active snapshot.
    pub fn activate(&mut self, draft_id: &str, expected_active_version: i64) -> Result<Version> {
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let active = active_version(&tx)?;
        let draft = read_draft(&tx, draft_id)?;
        if expected_active_version != active.id || draft.expected_active_version != active.id {
            let expected = if expected_active_version != active.id { expected_active_version } else { draft.expected_active_version };
            let error = Error::Conflict { expected, actual: active.id };
            tx.execute("UPDATE evolution_drafts SET error = ?1 WHERE id = ?2 AND status = 'pending'", params![error.to_string(), draft_id])?;
            tx.commit()?;
            return Err(error);
        }
        if draft.status != "pending" { return Err(Error::InvalidDraft(format!("draft is {}", draft.status))); }
        if let Some(error) = draft.error { return Err(Error::InvalidDraft(error)); }
        if let Err(error) = validate(&draft.config) {
            tx.execute("UPDATE evolution_drafts SET error = ?1 WHERE id = ?2", params![error, draft_id])?;
            tx.commit()?;
            return Err(Error::InvalidDraft(error));
        }
        if let Err(error) = validate_field_data(&tx, &draft.config) {
            tx.execute("UPDATE evolution_drafts SET error = ?1 WHERE id = ?2", params![error.to_string(), draft_id])?;
            tx.commit()?;
            return Err(error);
        }
        process_workflows(&tx, &active.config.workflows)?;
        sync_workflow_cursors(&tx, &active.config.workflows, &draft.config.workflows)?;
        let version = insert_version(&tx, &draft.config)?;
        tx.execute("UPDATE evolution_state SET active_version = ?1 WHERE singleton = 1", [version.id])?;
        tx.execute("UPDATE evolution_drafts SET status = 'activated' WHERE id = ?1", [draft_id])?;
        tx.commit()?;
        Ok(version)
    }
    /// Rollback publishes a new immutable version containing the old snapshot.
    /// The new ID also prevents stale drafts becoming valid again after ABA.
    pub fn rollback(&mut self, version_id: i64, expected_active_version: i64) -> Result<Version> {
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current = active_version(&tx)?;
        check_version(expected_active_version, current.id)?;
        let previous = read_version(&tx, version_id)?;
        validate_field_data(&tx, &previous.config)?;
        process_workflows(&tx, &current.config.workflows)?;
        sync_workflow_cursors(&tx, &current.config.workflows, &previous.config.workflows)?;
        let version = insert_version(&tx, &previous.config)?;
        tx.execute("UPDATE evolution_state SET active_version = ?1 WHERE singleton = 1", [version.id])?;
        tx.commit()?;
        Ok(version)
    }
    /// Process new completion events exactly once per active workflow.
    pub fn process_events(&mut self) -> Result<ProcessReport> {
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let report = process_workflows(&tx, &active_version(&tx)?.config.workflows)?;
        tx.commit()?;
        Ok(report)
    }
}

fn sync_workflow_cursors(tx: &Transaction<'_>, old: &[Workflow], new: &[Workflow]) -> Result<()> {
    for workflow in old {
        if !new.iter().any(|item| item.id == workflow.id) {
            tx.execute("DELETE FROM evolution_workflow_cursors WHERE workflow_id=?1", [&workflow.id])?;
        }
    }
    let latest: i64 = tx.query_row("SELECT COALESCE(MAX(sequence),0) FROM task_events", [], |row| row.get(0))?;
    for workflow in new {
        if !old.iter().any(|item| item.id == workflow.id) {
            tx.execute(
                "INSERT INTO evolution_workflow_cursors(workflow_id,last_sequence) VALUES(?1,?2)
                 ON CONFLICT(workflow_id) DO UPDATE SET last_sequence=excluded.last_sequence",
                params![workflow.id, latest],
            )?;
        }
    }
    Ok(())
}

fn process_workflows(tx: &Transaction<'_>, workflows: &[Workflow]) -> Result<ProcessReport> {
    let mut report = ProcessReport::default();
    for workflow in workflows {
        let mut cursor: i64 = tx.query_row(
            "SELECT last_sequence FROM evolution_workflow_cursors WHERE workflow_id=?1",
            [&workflow.id], |row| row.get(0),
        ).optional()?.unwrap_or(0);
        let mut statement = tx.prepare(
            "SELECT e.sequence,e.id,t.title,t.project,t.list_id FROM task_events e
             LEFT JOIN tasks t ON t.id=e.task_id
             WHERE e.kind='task.completed' AND e.sequence>?1 ORDER BY e.sequence",
        )?;
        let mut rows = statement.query([cursor])?;
        while let Some(row) = rows.next()? {
            let sequence: i64 = row.get(0)?;
            let event_id: String = row.get(1)?;
            let title: Option<String> = row.get(2)?;
            let project: Option<String> = row.get(3)?;
            let list_id: Option<String> = row.get(4)?;
            let inserted = tx.execute(
                "INSERT OR IGNORE INTO evolution_processed(event_id,workflow_id,outcome) VALUES(?1,?2,'pending')",
                params![event_id, workflow.id],
            )?;
            cursor = sequence;
            if inserted == 0 {
                report.already_processed += 1;
                continue;
            }
            let matches = title.as_ref().is_some_and(|t| workflow.title_contains.as_ref().map_or(true, |needle| t.contains(needle)))
                && project.as_ref().is_some_and(|p| workflow.project.as_ref().map_or(true, |filter| p == filter));
            let outcome = if matches {
                let new_title = workflow.create_title.replace("{{title}}", title.as_deref().unwrap());
                if new_title.trim().is_empty() {
                    return Err(Error::InvalidDraft(format!("workflow {} produced an empty title", workflow.id)));
                }
                let timestamp = now();
                tx.execute(
                    "INSERT INTO tasks(id,title,description,project,due_at,completed,created_at,updated_at,custom_fields,list_id)
                     VALUES(?1,?2,'',?3,NULL,0,?4,?4,'{}',?5)",
                    params![Uuid::new_v4().to_string(), new_title, project.as_deref().unwrap(), timestamp, list_id],
                )?;
                report.created += 1;
                "created"
            } else {
                report.skipped += 1;
                "skipped"
            };
            tx.execute(
                "UPDATE evolution_processed SET outcome=?1 WHERE event_id=?2 AND workflow_id=?3",
                params![outcome, event_id, workflow.id],
            )?;
        }
        drop(rows);
        drop(statement);
        tx.execute(
            "INSERT INTO evolution_workflow_cursors(workflow_id,last_sequence) VALUES(?1,?2)
             ON CONFLICT(workflow_id) DO UPDATE SET last_sequence=excluded.last_sequence",
            params![workflow.id, cursor],
        )?;
    }
    Ok(report)
}

fn now() -> String { Utc::now().to_rfc3339_opts(SecondsFormat::Nanos, true) }
fn check_version(expected: i64, actual: i64) -> Result<()> { if expected == actual { Ok(()) } else { Err(Error::Conflict { expected, actual }) } }
fn read_version(conn: &Connection, id: i64) -> Result<Version> {
    let row: Option<(String, String)> = conn.query_row("SELECT config, created_at FROM evolution_versions WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
    let (json, created_at) = row.ok_or_else(|| Error::NotFound("version", id.to_string()))?;
    Ok(Version { id, config: serde_json::from_str(&json)?, created_at })
}
fn active_version(conn: &Connection) -> Result<Version> {
    let id = conn.query_row("SELECT active_version FROM evolution_state WHERE singleton = 1", [], |r| r.get(0))?;
    read_version(conn, id)
}
fn insert_version(conn: &Connection, config: &Config) -> Result<Version> {
    let created_at = now();
    conn.execute("INSERT INTO evolution_versions(config, created_at) VALUES (?1, ?2)", params![serde_json::to_string(config)?, created_at])?;
    Ok(Version { id: conn.last_insert_rowid(), config: config.clone(), created_at })
}
fn read_draft(conn: &Connection, id: &str) -> Result<Draft> {
    let row = conn.query_row("SELECT request, expected_active_version, changes, config, error, status, created_at FROM evolution_drafts WHERE id = ?1", [id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, Option<String>>(4)?, r.get::<_, String>(5)?, r.get::<_, String>(6)?))).optional()?;
    let (request, expected_active_version, changes, config, error, status, created_at) = row.ok_or_else(|| Error::NotFound("draft", id.into()))?;
    Ok(Draft { id: id.into(), request, expected_active_version, changes: serde_json::from_str(&changes)?, config: serde_json::from_str(&config)?, error, status, created_at })
}
fn apply(config: &mut Config, change: &Change) {
    match change {
        Change::SetView { view } => config.view = view.clone(),
        Change::UpsertField { field } => { config.fields.retain(|x| x.key != field.key); config.fields.push(field.clone()); }
        Change::RemoveField { key } => config.fields.retain(|x| x.key != *key),
        Change::UpsertWorkflow { workflow } => { config.workflows.retain(|x| x.id != workflow.id); config.workflows.push(workflow.clone()); }
        Change::RemoveWorkflow { id } => config.workflows.retain(|x| x.id != *id),
        Change::UpsertPlugin { plugin } => {
            if let Some(existing) = config.plugins.iter_mut().find(|x| x.id == plugin.id) {
                *existing = plugin.clone();
            } else {
                config.plugins.push(plugin.clone());
            }
        }
        Change::RemovePlugin { id } => config.plugins.retain(|x| x.id != *id),
        Change::UpsertReminder { reminder } => { config.reminders.retain(|x| x.id != reminder.id); config.reminders.push(reminder.clone()); }
        Change::RemoveReminder { id } => config.reminders.retain(|x| x.id != *id),
    }
}
fn validate_field_data(conn: &Connection, config: &Config) -> Result<()> {
    if config.fields.is_empty() { return Ok(()); }
    let mut stmt = conn.prepare("SELECT id, custom_fields FROM tasks")?;
    let rows = stmt.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?;
    for row in rows {
        let (id, json) = row?;
        let values: Value = serde_json::from_str(&json)?;
        let values = values.as_object().ok_or_else(|| Error::InvalidDraft(format!("任务 {id} 的自定义字段不是对象")))?;
        for field in &config.fields {
            if let Some(value) = values.get(&field.key) {
                let valid = value.is_null() || match field.field_type {
                    FieldType::Text => value.is_string(),
                    FieldType::Number => value.is_number(),
                    FieldType::Boolean => value.is_boolean(),
                };
                if !valid {
                    return Err(Error::InvalidDraft(format!("字段 {} 与任务 {} 的现有数据类型不兼容；数据未更改", field.key, id)));
                }
            }
        }
    }
    Ok(())
}
fn validate(config: &Config) -> std::result::Result<(), String> {
    let mut keys = HashSet::new();
    for field in &config.fields {
        if field.key.trim().is_empty() || field.label.trim().is_empty() || !keys.insert(&field.key) { return Err("field keys and labels must be nonempty and keys unique".into()); }
        if let Some(value) = &field.default {
            let valid = match field.field_type { FieldType::Text => value.is_string(), FieldType::Number => value.is_number(), FieldType::Boolean => value.is_boolean() };
            if !valid { return Err(format!("field {} has a default of the wrong type", field.key)); }
        }
    }
    if config.view.group_by != "project" && !keys.contains(&config.view.group_by) { return Err(format!("unknown groupBy field: {}", config.view.group_by)); }
    if config.view.sort_after_hour.is_some_and(|h| h > 23) { return Err("sortAfterHour must be between 0 and 23".into()); }
    if let Some(sort_field) = &config.view.sort_field {
        if !keys.contains(sort_field) { return Err(format!("unknown sortField: {sort_field}")); }
    }
    let mut ids = HashSet::new();
    for w in &config.workflows {
        if w.id.trim().is_empty() || !ids.insert(&w.id) || w.create_title.trim().is_empty() { return Err("workflow IDs must be nonempty and unique, and createTitle must be nonempty".into()); }
    }
    ids.clear();
    if config.plugins.len() > 8 { return Err("at most eight code plugins may be enabled".into()); }
    for p in &config.plugins {
        if p.id.trim().is_empty() || !ids.insert(&p.id) || p.source.trim().is_empty() || p.permissions.iter().any(|x| x.trim().is_empty()) { return Err("plugin IDs and source must be nonempty, IDs unique, and permissions nonempty".into()); }
    }
    ids.clear();
    for r in &config.reminders {
        let mut days = HashSet::new();
        if r.id.trim().is_empty() || !ids.insert(&r.id) || r.label.trim().is_empty() || r.timezone.parse::<chrono_tz::Tz>().is_err() || r.hour > 23 || r.minute > 59 || r.days_of_week.is_empty() || r.days_of_week.iter().any(|d| !(1..=7).contains(d) || !days.insert(*d)) { return Err("invalid reminder: require unique ID, label, IANA timezone, valid time and unique weekdays 1 through 7".into()); }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn init_tasks(path: &Path) {
        let conn = Connection::open(path).unwrap();
        conn.execute_batch("PRAGMA user_version = 7;
            CREATE TABLE tasks (id TEXT PRIMARY KEY, title TEXT NOT NULL, description TEXT NOT NULL, project TEXT NOT NULL, due_at TEXT, completed INTEGER NOT NULL, created_at TEXT NOT NULL, updated_at TEXT NOT NULL, custom_fields TEXT NOT NULL, list_id TEXT);
            CREATE TABLE task_events (sequence INTEGER PRIMARY KEY AUTOINCREMENT, id TEXT NOT NULL UNIQUE, task_id TEXT NOT NULL, kind TEXT NOT NULL, occurred_at TEXT NOT NULL);").unwrap();
    }
    fn workflow() -> Workflow {
        Workflow { id: "next".into(), event: WorkflowEvent::TaskCompleted, title_contains: None, project: None, create_title: "Next: {{title}}".into() }
    }
    #[test]
    fn plugin_update_preserves_order_and_rollback_restores_source() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db.sqlite");
        init_tasks(&path);
        let mut store = Store::open(&path).unwrap();
        store.conn.execute("INSERT INTO tasks VALUES ('task', 'Read', '', '', NULL, 0, 't', 't', ?1, NULL)", [r#"{"legacy":42}"#]).unwrap();
        let initial = store.active().unwrap();
        let first = Plugin { id: "first".into(), source: "old".into(), permissions: vec!["tasks.read".into()] };
        let second = Plugin { id: "second".into(), source: "second".into(), permissions: vec!["tasks.read".into()] };
        let draft = store.draft("add plugins".into(), initial.id, vec![
            Change::UpsertPlugin { plugin: first.clone() },
            Change::UpsertPlugin { plugin: second.clone() },
        ]).unwrap();
        let before = store.activate(&draft.id, initial.id).unwrap();
        let mut updated = first.clone();
        updated.source = "new".into();
        let draft = store.draft("update first".into(), before.id, vec![Change::UpsertPlugin { plugin: updated.clone() }]).unwrap();
        assert_eq!(draft.config.plugins, vec![updated.clone(), second.clone()]);
        let after = store.activate(&draft.id, before.id).unwrap();
        assert_eq!(after.config.plugins, vec![updated, second.clone()]);
        let rollback = store.rollback(before.id, after.id).unwrap();
        assert_eq!(rollback.config.plugins, vec![first, second]);
        let data: String = store.conn.query_row("SELECT custom_fields FROM tasks WHERE id = 'task'", [], |row| row.get(0)).unwrap();
        assert_eq!(data, r#"{"legacy":42}"#);
    }
    #[test]
    fn versions_conflicts_and_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db.sqlite");
        init_tasks(&path);
        let mut store = Store::open(&path).unwrap();
        let initial = store.active().unwrap();
        let stale = store.draft("stale".into(), initial.id, vec![]).unwrap();
        let change = Change::UpsertField { field: Field { key: "priority".into(), label: "Priority".into(), field_type: FieldType::Number, default: Some(Value::from(1)) } };
        let draft = store.draft("add priority".into(), initial.id, vec![change]).unwrap();
        let added = store.activate(&draft.id, initial.id).unwrap();
        assert!(matches!(store.activate(&stale.id, initial.id), Err(Error::Conflict { .. })));
        assert!(store.get_draft(&stale.id).unwrap().error.is_some());
        let rolled_back = store.rollback(initial.id, added.id).unwrap();
        assert_eq!(rolled_back.config, initial.config);
        assert_ne!(rolled_back.id, initial.id);
        assert!(matches!(store.activate(&stale.id, initial.id), Err(Error::Conflict { .. })));
        let invalid = store.draft("invalid".into(), rolled_back.id, vec![Change::SetView { view: View { kind: ViewKind::Board, group_by: "missing".into(), sort_field: None, sort_ascending: None, sort_after_hour: None } }]).unwrap();
        assert!(invalid.error.is_some());
        assert!(matches!(store.activate(&invalid.id, rolled_back.id), Err(Error::InvalidDraft(_))));
        drop(store);
        let store = Store::open(&path).unwrap();
        assert_eq!(store.active().unwrap(), rolled_back);
        assert_eq!(store.list_versions().unwrap().len(), 3);
        assert_eq!(store.get_draft(&invalid.id).unwrap(), invalid);
        let version: i64 = store.conn.pragma_query_value(None, "user_version", |r| r.get(0)).unwrap();
        assert_eq!(version, 7);
    }
    #[test]
    fn event_processing_is_atomic_and_idempotent_after_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db.sqlite");
        init_tasks(&path);
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch("INSERT INTO tasks VALUES ('task', 'Ship', '', 'work', NULL, 1, 't', 't', '{\"legacy\":42}', 'stable-list-id');
            INSERT INTO tasks VALUES ('inbox-task', 'Inbox', '', 'work', NULL, 1, 't', 't', '{}', NULL);
            INSERT INTO task_events(id, task_id, kind, occurred_at) VALUES ('event-before', 'task', 'task.completed', 't');").unwrap();
        drop(conn);
        let mut store = Store::open(&path).unwrap();
        let id = store.active().unwrap().id;
        let draft = store.draft("follow up".into(), id, vec![Change::UpsertWorkflow { workflow: workflow() }]).unwrap();
        store.activate(&draft.id, id).unwrap();
        assert_eq!(store.process_events().unwrap().created, 0, "new workflows must not replay old completions");
        store.conn.execute_batch("INSERT INTO task_events(id, task_id, kind, occurred_at) VALUES
            ('event-1', 'task', 'task.completed', 't'), ('event-inbox', 'inbox-task', 'task.completed', 't'), ('event-deleted', 'deleted', 'task.completed', 't');").unwrap();
        assert_eq!(store.process_events().unwrap(), ProcessReport { created: 2, skipped: 1, already_processed: 0 });
        drop(store);
        let mut store = Store::open(&path).unwrap();
        assert_eq!(store.process_events().unwrap(), ProcessReport::default());
        let count: i64 = store.conn.query_row("SELECT count(*) FROM tasks WHERE title = 'Next: Ship' AND project = 'work' AND list_id = 'stable-list-id'", [], |r| r.get(0)).unwrap();
        assert_eq!(count, 1);
        let inbox_count: i64 = store.conn.query_row("SELECT count(*) FROM tasks WHERE title = 'Next: Inbox' AND project = 'work' AND list_id IS NULL", [], |r| r.get(0)).unwrap();
        assert_eq!(inbox_count, 1);
        let follow_up_count: i64 = store.conn.query_row("SELECT count(*) FROM tasks WHERE title IN ('Next: Ship', 'Next: Inbox')", [], |r| r.get(0)).unwrap();
        assert_eq!(follow_up_count, 2);
        let json: String = store.conn.query_row("SELECT custom_fields FROM tasks WHERE id = 'task'", [], |r| r.get(0)).unwrap();
        assert_eq!(json, "{\"legacy\":42}");
    }
    #[test]
    fn failure_rolls_back_tasks_and_processed_markers() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db.sqlite");
        init_tasks(&path);
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch("INSERT INTO tasks VALUES ('task', 'Ship', '', 'work', NULL, 1, 't', 't', '{}', 'stable-list-id');").unwrap();
        drop(conn);
        let mut store = Store::open(&path).unwrap();
        let id = store.active().unwrap().id;
        let draft = store.draft("follow up".into(), id, vec![Change::UpsertWorkflow { workflow: workflow() }]).unwrap();
        store.activate(&draft.id, id).unwrap();
        store.conn.execute_batch("INSERT INTO task_events(id, task_id, kind, occurred_at) VALUES ('event-1', 'task', 'task.completed', 't');").unwrap();
        store.conn.execute_batch("CREATE TRIGGER fail_processed BEFORE UPDATE ON evolution_processed BEGIN SELECT RAISE(ABORT, 'injected failure'); END;").unwrap();
        assert!(store.process_events().is_err());
        let tasks: i64 = store.conn.query_row("SELECT count(*) FROM tasks", [], |r| r.get(0)).unwrap();
        let markers: i64 = store.conn.query_row("SELECT count(*) FROM evolution_processed", [], |r| r.get(0)).unwrap();
        assert_eq!((tasks, markers), (1, 0));
        store.conn.execute_batch("DROP TRIGGER fail_processed;").unwrap();
        assert_eq!(store.process_events().unwrap().created, 1);
        let list_id: Option<String> = store.conn.query_row("SELECT list_id FROM tasks WHERE title = 'Next: Ship'", [], |r| r.get(0)).unwrap();
        assert_eq!(list_id.as_deref(), Some("stable-list-id"));
    }
    #[test]
    fn incompatible_field_migration_and_rollback_preserve_data() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db.sqlite");
        init_tasks(&path);
        let mut store = Store::open(&path).unwrap();
        store.conn.execute("INSERT INTO tasks VALUES ('task', 'Read', '', '', NULL, 0, 't', 't', ?1, NULL)", [r#"{"energy":2}"#]).unwrap();
        let initial = store.active().unwrap();
        let field = Field { key: "energy".into(), label: "Energy".into(), field_type: FieldType::Number, default: None };
        let draft = store.draft("add energy".into(), initial.id, vec![Change::UpsertField { field: field.clone() }]).unwrap();
        let numeric = store.activate(&draft.id, initial.id).unwrap();
        let mut text_field = field;
        text_field.field_type = FieldType::Text;
        let incompatible = store.draft("change type".into(), numeric.id, vec![Change::UpsertField { field: text_field }]).unwrap();
        assert!(matches!(store.activate(&incompatible.id, numeric.id), Err(Error::InvalidDraft(_))));
        assert!(store.get_draft(&incompatible.id).unwrap().error.is_some());
        assert_eq!(store.active().unwrap().id, numeric.id);
        let removed = store.draft("hide energy".into(), numeric.id, vec![Change::RemoveField { key: "energy".into() }]).unwrap();
        let without_field = store.activate(&removed.id, numeric.id).unwrap();
        store.conn.execute("UPDATE tasks SET custom_fields = ?1 WHERE id = 'task'", [r#"{"energy":"high"}"#]).unwrap();
        assert!(matches!(store.rollback(numeric.id, without_field.id), Err(Error::InvalidDraft(_))));
        assert_eq!(store.active().unwrap().id, without_field.id);
        let data: String = store.conn.query_row("SELECT custom_fields FROM tasks WHERE id = 'task'", [], |row| row.get(0)).unwrap();
        assert_eq!(data, r#"{"energy":"high"}"#);
    }
}
