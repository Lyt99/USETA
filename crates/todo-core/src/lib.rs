//! Local task persistence, independent of any UI or model runtime.
//!
//! Completion events form a durable, ordered log. Each event has its own stable
//! ID and the originating task ID; consumers can use the event ID for
//! idempotency. Events are retained even if the originating task is deleted.

use std::path::Path;
use std::time::Duration;

use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use thiserror::Error;
use uuid::Uuid;

const SCHEMA_VERSION: i64 = 2;
const MAX_LIST_NAME_LENGTH: usize = 100;

#[derive(Debug, Error)]
pub enum Error {
    #[error("database error: {0}")]
    Database(#[from] rusqlite::Error),
    #[error("invalid stored JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("task title must not be empty")]
    EmptyTitle,
    #[error("invalid due date (expected RFC3339): {0}")]
    InvalidDueAt(String),
    #[error("task not found: {0}")]
    NotFound(String),
    #[error("task list not found: {0}")]
    ListNotFound(String),
    #[error("task list name must not be empty or exceed 100 characters")]
    InvalidListName,
    #[error("task list name already exists: {0}")]
    DuplicateListName(String),
    #[error("unsupported database schema version: {0}")]
    UnsupportedSchema(i64),
    #[error("active version changed or is missing (expected {expected}, actual {actual:?})")]
    ActiveVersionMismatch { expected: i64, actual: Option<i64> },
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    pub id: String,
    pub title: String,
    pub description: String,
    pub project: String,
    pub list_id: Option<String>,
    pub due_at: Option<String>,
    pub completed: bool,
    pub created_at: String,
    pub updated_at: String,
    pub custom_fields: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewTask {
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub project: String,
    #[serde(default)]
    pub list_id: Option<String>,
    #[serde(default)]
    pub due_at: Option<String>,
    #[serde(default)]
    pub custom_fields: Map<String, Value>,
}

/// Updates replace all editable fields. Missing optional fields receive the
/// same defaults as for creation; completion is changed separately.
pub type UpdateTask = NewTask;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskList {
    pub id: String,
    pub name: String,
}

/// A persisted completion transition. `kind` is currently `task.completed`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskEvent {
    pub id: String,
    pub task_id: String,
    pub kind: String,
    pub occurred_at: String,
}

pub struct Store {
    conn: Connection,
}

impl Store {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let mut conn = Connection::open(path)?;
        conn.busy_timeout(Duration::from_secs(5))?;
        conn.pragma_update(None, "foreign_keys", true)?;

        // Serialize initialization and version checking across connections.
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let version: i64 = tx.pragma_query_value(None, "user_version", |row| row.get(0))?;
        match version {
            0 => {
                tx.execute_batch(
                    "CREATE TABLE task_lists (
                        id TEXT PRIMARY KEY NOT NULL,
                        name TEXT NOT NULL UNIQUE
                    );
                    CREATE TABLE tasks (
                        id TEXT PRIMARY KEY NOT NULL,
                        title TEXT NOT NULL,
                        description TEXT NOT NULL,
                        project TEXT NOT NULL,
                        list_id TEXT REFERENCES task_lists(id) ON DELETE SET NULL,
                        due_at TEXT,
                        completed INTEGER NOT NULL CHECK (completed IN (0, 1)),
                        created_at TEXT NOT NULL,
                        updated_at TEXT NOT NULL,
                        custom_fields TEXT NOT NULL
                    );
                    CREATE TABLE task_events (
                        sequence INTEGER PRIMARY KEY AUTOINCREMENT,
                        id TEXT NOT NULL UNIQUE,
                        task_id TEXT NOT NULL,
                        kind TEXT NOT NULL,
                        occurred_at TEXT NOT NULL
                    );",
                )?;
                tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
            }
            1 => {
                tx.execute_batch(
                    "CREATE TABLE task_lists (
                        id TEXT PRIMARY KEY NOT NULL,
                        name TEXT NOT NULL UNIQUE
                    );
                    ALTER TABLE tasks ADD COLUMN list_id TEXT REFERENCES task_lists(id) ON DELETE SET NULL;"
                )?;
                let projects = {
                    let mut stmt = tx.prepare("SELECT DISTINCT project FROM tasks WHERE project <> '' ORDER BY project")?;
                    let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
                    rows.collect::<rusqlite::Result<Vec<_>>>()?
                };
                for project in projects {
                    let id = Uuid::new_v4().to_string();
                    tx.execute("INSERT INTO task_lists (id, name) VALUES (?1, ?2)", params![id, project])?;
                    tx.execute("UPDATE tasks SET list_id = ?1 WHERE project = ?2", params![id, project])?;
                }
                tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
            }
            SCHEMA_VERSION => {}
            other => return Err(Error::UnsupportedSchema(other)),
        }
        tx.commit()?;
        Ok(Self { conn })
    }

    pub fn list_tasks(&self) -> Result<Vec<Task>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, title, description, project, due_at, completed, created_at, updated_at, custom_fields, list_id
             FROM tasks ORDER BY created_at, id",
        )?;
        let rows = stmt.query_map([], task_row)?;
        rows.map(|row| decode_task(row?)).collect()
    }

    pub fn create_task(&mut self, input: NewTask) -> Result<Task> {
        let (due_at, custom_fields) = validate_input(&input)?;
        let now = now();
        let id = Uuid::new_v4().to_string();
        let tx = self.conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let task = insert_task(&tx, &input, due_at.as_deref(), &custom_fields, &id, &now)?;
        tx.commit()?;
        Ok(task)
    }

    /// Creates a task only while the given evolution version remains active.
    /// The version check and insertion share an immediate write transaction, so
    /// another connection cannot change the active version between them.
    pub fn create_task_if_version(&mut self, input: NewTask, expected_version: i64) -> Result<Task> {
        let tx = self.conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let active_version: Option<i64> = tx.query_row(
            "SELECT active_version FROM evolution_state WHERE singleton = 1",
            [],
            |row| row.get(0),
        ).optional()?;
        if active_version != Some(expected_version) {
            return Err(Error::ActiveVersionMismatch { expected: expected_version, actual: active_version });
        }
        let (due_at, custom_fields) = validate_input(&input)?;
        let now = now();
        let id = Uuid::new_v4().to_string();
        let task = insert_task(&tx, &input, due_at.as_deref(), &custom_fields, &id, &now)?;
        tx.commit()?;
        Ok(task)
    }

    pub fn update_task(&mut self, id: &str, input: UpdateTask) -> Result<Task> {
        let (due_at, custom_fields) = validate_input(&input)?;
        let tx = self.conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        validate_list_id(&tx, input.list_id.as_deref())?;
        let changed = tx.execute(
            "UPDATE tasks SET title = ?1, description = ?2, project = ?3, due_at = ?4,
             custom_fields = ?5, updated_at = ?6, list_id = ?7 WHERE id = ?8",
            params![input.title, input.description, input.project, due_at, custom_fields, now(), input.list_id, id],
        )?;
        if changed == 0 {
            return Err(Error::NotFound(id.to_owned()));
        }
        let task = get_task(&tx, id)?;
        tx.commit()?;
        Ok(task)
    }

    pub fn set_task_completed(&mut self, id: &str, completed: bool) -> Result<Task> {
        // Immediate prevents two connections from both observing an incomplete
        // task before attempting to record its completion transition.
        let tx = self.conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let previous = get_task(&tx, id)?;
        if previous.completed != completed {
            let timestamp = now();
            tx.execute(
                "UPDATE tasks SET completed = ?1, updated_at = ?2 WHERE id = ?3",
                params![completed, timestamp, id],
            )?;
            if completed {
                tx.execute(
                    "INSERT INTO task_events (id, task_id, kind, occurred_at) VALUES (?1, ?2, 'task.completed', ?3)",
                    params![Uuid::new_v4().to_string(), id, timestamp],
                )?;
            }
        }
        let task = get_task(&tx, id)?;
        tx.commit()?;
        Ok(task)
    }

    pub fn delete_task(&mut self, id: &str) -> Result<()> {
        let tx = self.conn.transaction()?;
        if tx.execute("DELETE FROM tasks WHERE id = ?1", [id])? == 0 {
            return Err(Error::NotFound(id.to_owned()));
        }
        tx.commit()?;
        Ok(())
    }

    pub fn list_task_lists(&self) -> Result<Vec<TaskList>> {
        let mut stmt = self.conn.prepare("SELECT id, name FROM task_lists ORDER BY name, id")?;
        let rows = stmt.query_map([], |row| Ok(TaskList { id: row.get(0)?, name: row.get(1)? }))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn create_task_list(&mut self, name: &str) -> Result<TaskList> {
        let name = validate_list_name(name)?;
        let tx = self.conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        ensure_unique_list_name(&tx, name, None)?;
        let list = TaskList { id: Uuid::new_v4().to_string(), name: name.to_owned() };
        tx.execute("INSERT INTO task_lists (id, name) VALUES (?1, ?2)", params![list.id, list.name])?;
        tx.commit()?;
        Ok(list)
    }

    pub fn rename_task_list(&mut self, id: &str, name: &str) -> Result<TaskList> {
        let name = validate_list_name(name)?;
        let tx = self.conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        validate_list_id(&tx, Some(id))?;
        ensure_unique_list_name(&tx, name, Some(id))?;
        tx.execute("UPDATE task_lists SET name = ?1 WHERE id = ?2", params![name, id])?;
        tx.commit()?;
        Ok(TaskList { id: id.to_owned(), name: name.to_owned() })
    }

    pub fn delete_task_list(&mut self, id: &str) -> Result<()> {
        let tx = self.conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if tx.execute("DELETE FROM task_lists WHERE id = ?1", [id])? == 0 {
            return Err(Error::ListNotFound(id.to_owned()));
        }
        tx.commit()?;
        Ok(())
    }

    /// Returns all completion events in insertion order, including events for
    /// deleted tasks. Each call reads the persisted log, not an in-memory queue.
    pub fn list_task_events(&self) -> Result<Vec<TaskEvent>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, task_id, kind, occurred_at FROM task_events ORDER BY sequence",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(TaskEvent {
                id: row.get(0)?,
                task_id: row.get(1)?,
                kind: row.get(2)?,
                occurred_at: row.get(3)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }
}

fn now() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Nanos, true)
}

fn validate_input(input: &NewTask) -> Result<(Option<String>, String)> {
    if input.title.trim().is_empty() {
        return Err(Error::EmptyTitle);
    }
    let due_at = input.due_at.as_ref().map(|date| {
        DateTime::parse_from_rfc3339(date)
            .map(|parsed| parsed.with_timezone(&Utc).to_rfc3339_opts(SecondsFormat::AutoSi, true))
            .map_err(|_| Error::InvalidDueAt(date.clone()))
    }).transpose()?;
    Ok((due_at, serde_json::to_string(&input.custom_fields)?))
}

fn insert_task(
    tx: &Transaction<'_>,
    input: &NewTask,
    due_at: Option<&str>,
    custom_fields: &str,
    id: &str,
    now: &str,
) -> Result<Task> {
    validate_list_id(tx, input.list_id.as_deref())?;
    tx.execute(
        "INSERT INTO tasks (id, title, description, project, due_at, completed, created_at, updated_at, custom_fields, list_id)
         VALUES (?1, ?2, ?3, ?4, ?5, 0, ?6, ?6, ?7, ?8)",
        params![id, input.title, input.description, input.project, due_at, now, custom_fields, input.list_id],
    )?;
    get_task(tx, id)
}

fn validate_list_name(name: &str) -> Result<&str> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > MAX_LIST_NAME_LENGTH {
        return Err(Error::InvalidListName);
    }
    Ok(name)
}

fn validate_list_id(tx: &Transaction<'_>, id: Option<&str>) -> Result<()> {
    if let Some(id) = id {
        let exists: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM task_lists WHERE id = ?1)", [id], |row| row.get(0))?;
        if !exists {
            return Err(Error::ListNotFound(id.to_owned()));
        }
    }
    Ok(())
}

fn ensure_unique_list_name(tx: &Transaction<'_>, name: &str, except_id: Option<&str>) -> Result<()> {
    let exists: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM task_lists WHERE name = ?1 AND (?2 IS NULL OR id <> ?2))",
        params![name, except_id], |row| row.get(0),
    )?;
    if exists {
        return Err(Error::DuplicateListName(name.to_owned()));
    }
    Ok(())
}

// Keep JSON decoding outside rusqlite's row mapping so corrupt data produces a
// meaningful JSON error rather than being silently replaced with defaults.
type TaskRow = (String, String, String, String, Option<String>, bool, String, String, String, Option<String>);

fn task_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<TaskRow> {
    Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?,
        row.get(5)?, row.get(6)?, row.get(7)?, row.get(8)?, row.get(9)?))
}

fn decode_task(row: TaskRow) -> Result<Task> {
    Ok(Task {
        id: row.0,
        title: row.1,
        description: row.2,
        project: row.3,
        list_id: row.9,
        due_at: row.4,
        completed: row.5,
        created_at: row.6,
        updated_at: row.7,
        custom_fields: serde_json::from_str(&row.8)?,
    })
}

fn get_task(tx: &Transaction<'_>, id: &str) -> Result<Task> {
    let row = tx.query_row(
        "SELECT id, title, description, project, due_at, completed, created_at, updated_at, custom_fields, list_id
         FROM tasks WHERE id = ?1",
        [id],
        task_row,
    ).optional()?.ok_or_else(|| Error::NotFound(id.to_owned()))?;
    decode_task(row)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn input(title: &str) -> NewTask {
        NewTask {
            title: title.to_owned(),
            description: String::new(),
            project: String::new(),
            list_id: None,
            due_at: None,
            custom_fields: Map::new(),
        }
    }

    #[test]
    fn versioned_creation_preserves_fields_and_rejects_invalid_inputs() {
        let mut store = Store::open(":memory:").unwrap();
        store.conn.execute_batch(
            "CREATE TABLE evolution_state (singleton INTEGER PRIMARY KEY CHECK(singleton = 1), active_version INTEGER NOT NULL);
             INSERT INTO evolution_state VALUES (1, 7);"
        ).unwrap();
        let list = store.create_task_list("Work").unwrap();
        let mut task_input = input("Task");
        task_input.description = "details".into();
        task_input.project = "project".into();
        task_input.list_id = Some(list.id.clone());
        task_input.due_at = Some("2026-01-01T12:30:00+02:00".into());
        task_input.custom_fields.insert("kind".into(), json!("temporary"));
        let created = store.create_task_if_version(task_input, 7).unwrap();
        assert_eq!(created.title, "Task");
        assert_eq!(created.description, "details");
        assert_eq!(created.project, "project");
        assert_eq!(created.list_id.as_deref(), Some(list.id.as_str()));
        assert_eq!(created.due_at.as_deref(), Some("2026-01-01T10:30:00Z"));
        assert_eq!(created.custom_fields, serde_json::from_value(json!({"kind": "temporary"})).unwrap());
        assert!(!created.completed);

        let deleted_list = store.create_task_list("Deleted").unwrap();
        store.delete_task_list(&deleted_list.id).unwrap();
        let mut invalid_list = input("Invalid list");
        invalid_list.list_id = Some(deleted_list.id);
        assert!(matches!(store.create_task_if_version(invalid_list, 7), Err(Error::ListNotFound(_))));
        assert!(matches!(store.create_task_if_version(input(" \t "), 7), Err(Error::EmptyTitle)));
        let mut invalid_date = input("Invalid date");
        invalid_date.due_at = Some("invalid".into());
        assert!(matches!(store.create_task_if_version(invalid_date, 7), Err(Error::InvalidDueAt(_))));
        assert_eq!(store.list_tasks().unwrap(), vec![created]);
        assert!(store.list_task_events().unwrap().is_empty());
    }

    #[test]
    fn versioned_creation_rejects_missing_and_changed_active_version() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("versioned.sqlite");
        let mut store = Store::open(&path).unwrap();
        // A database without evolution state must also fail closed.
        assert!(store.create_task_if_version(input("No state table"), 1).is_err());
        store.conn.execute_batch(
            "CREATE TABLE evolution_state (singleton INTEGER PRIMARY KEY CHECK(singleton = 1), active_version INTEGER NOT NULL);"
        ).unwrap();
        assert!(matches!(
            store.create_task_if_version(input("No active version"), 1),
            Err(Error::ActiveVersionMismatch { expected: 1, actual: None })
        ));
        store.conn.execute("INSERT INTO evolution_state VALUES (1, 1)", []).unwrap();
        let other = Connection::open(&path).unwrap();
        other.execute("UPDATE evolution_state SET active_version = 2 WHERE singleton = 1", []).unwrap();
        assert!(matches!(
            store.create_task_if_version(input("Stale version"), 1),
            Err(Error::ActiveVersionMismatch { expected: 1, actual: Some(2) })
        ));
        assert!(store.list_tasks().unwrap().is_empty());
        let created = store.create_task_if_version(input("Current version"), 2).unwrap();
        assert_eq!(store.list_tasks().unwrap(), vec![created]);
        other.execute("DELETE FROM evolution_state WHERE singleton = 1", []).unwrap();
        assert!(matches!(
            store.create_task_if_version(input("Removed version"), 2),
            Err(Error::ActiveVersionMismatch { expected: 2, actual: None })
        ));
        assert_eq!(store.list_tasks().unwrap().len(), 1);
    }

    #[test]
    fn migrates_v1_projects_once_without_changing_other_data() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v1.sqlite");
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE tasks (
                id TEXT PRIMARY KEY NOT NULL, title TEXT NOT NULL, description TEXT NOT NULL,
                project TEXT NOT NULL, due_at TEXT, completed INTEGER NOT NULL CHECK (completed IN (0, 1)),
                created_at TEXT NOT NULL, updated_at TEXT NOT NULL, custom_fields TEXT NOT NULL
            );
            CREATE TABLE task_events (
                sequence INTEGER PRIMARY KEY AUTOINCREMENT, id TEXT NOT NULL UNIQUE,
                task_id TEXT NOT NULL, kind TEXT NOT NULL, occurred_at TEXT NOT NULL
            );
            CREATE TABLE other_data (value TEXT NOT NULL);
            INSERT INTO other_data VALUES ('untouched');
            INSERT INTO tasks VALUES
                ('a', 'First', 'description', ' Work ', NULL, 1, 'created', 'updated', '{\"key\":1}'),
                ('b', 'Second', '', ' Work ', NULL, 0, 'created', 'updated', '{}'),
                ('c', 'Inbox', '', '', NULL, 0, 'created', 'updated', '{}');
            INSERT INTO task_events (id, task_id, kind, occurred_at) VALUES ('event', 'a', 'task.completed', 'time');
            PRAGMA user_version = 1;"
        ).unwrap();
        drop(conn);

        let mut store = Store::open(&path).unwrap();
        let lists = store.list_task_lists().unwrap();
        assert_eq!(lists.len(), 1);
        assert_eq!(lists[0].name, " Work ");
        let tasks = store.list_tasks().unwrap();
        assert_eq!(tasks[0].list_id.as_deref(), Some(lists[0].id.as_str()));
        assert_eq!(tasks[1].list_id, tasks[0].list_id);
        assert_eq!(tasks[2].list_id, None);
        assert_eq!(tasks[0].project, " Work ");
        assert_eq!(tasks[0].description, "description");
        assert_eq!(tasks[0].created_at, "created");
        assert_eq!(tasks[0].updated_at, "updated");
        assert!(tasks[0].completed);
        assert_eq!(tasks[0].custom_fields["key"], json!(1));
        let events = store.list_task_events().unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].id, "event");
        assert_eq!(events[0].occurred_at, "time");
        assert_eq!(store.conn.query_row("SELECT value FROM other_data", [], |r| r.get::<_, String>(0)).unwrap(), "untouched");
        let renamed = store.rename_task_list(&lists[0].id, "Renamed").unwrap();
        assert_eq!(store.list_tasks().unwrap(), tasks);
        drop(store);

        let store = Store::open(&path).unwrap();
        assert_eq!(store.list_task_lists().unwrap(), vec![renamed]);
        assert_eq!(store.list_tasks().unwrap(), tasks);
        assert_eq!(store.list_task_events().unwrap(), events);
        assert_eq!(store.conn.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0)).unwrap(), 2);
    }

    #[test]
    fn lists_and_task_membership_are_persistent_and_invalid_changes_roll_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lists.sqlite");
        let mut store = Store::open(&path).unwrap();
        let list = store.create_task_list("  Work  ").unwrap();
        assert_eq!(list.name, "Work");
        let other = store.create_task_list("Other").unwrap();
        assert_eq!(store.list_task_lists().unwrap().len(), 2);
        assert!(matches!(store.create_task_list("Work"), Err(Error::DuplicateListName(_))));
        assert!(matches!(store.create_task_list(" \t "), Err(Error::InvalidListName)));
        assert!(matches!(store.create_task_list(&"x".repeat(101)), Err(Error::InvalidListName)));
        assert!(matches!(store.rename_task_list(&other.id, " Work "), Err(Error::DuplicateListName(_))));
        assert!(matches!(store.rename_task_list("missing", "Valid"), Err(Error::ListNotFound(_))));
        assert!(matches!(store.delete_task_list("missing"), Err(Error::ListNotFound(_))));

        let mut task_input = input("Task");
        task_input.project = "legacy rule".into();
        task_input.list_id = Some(list.id.clone());
        let created = store.create_task(task_input).unwrap();
        assert_eq!(created.list_id.as_deref(), Some(list.id.as_str()));
        let completed = store.set_task_completed(&created.id, true).unwrap();
        assert_eq!(completed.list_id, created.list_id);
        let mut invalid = input("Must not persist");
        invalid.list_id = Some("missing".into());
        assert!(matches!(store.create_task(invalid.clone()), Err(Error::ListNotFound(_))));
        assert!(matches!(store.update_task(&created.id, invalid), Err(Error::ListNotFound(_))));
        assert_eq!(store.list_tasks().unwrap(), vec![completed.clone()]);

        let mut replacement = input("Moved");
        replacement.project = "legacy rule".into();
        replacement.list_id = Some(other.id.clone());
        let moved = store.update_task(&created.id, replacement).unwrap();
        assert_eq!(moved.list_id.as_deref(), Some(other.id.as_str()));
        let renamed = store.rename_task_list(&other.id, " New name ").unwrap();
        assert_eq!(renamed.name, "New name");
        assert_eq!(store.list_tasks().unwrap(), vec![moved.clone()]);
        drop(store);
        let mut store = Store::open(&path).unwrap();
        assert_eq!(store.list_tasks().unwrap(), vec![moved.clone()]);
        assert!(store.list_task_lists().unwrap().contains(&renamed));
        store.delete_task_list(&other.id).unwrap();
        let mut inbox_task = moved;
        inbox_task.list_id = None;
        assert_eq!(store.list_tasks().unwrap(), vec![inbox_task.clone()]);
        assert_eq!(inbox_task.project, "legacy rule");
        drop(store);
        let store = Store::open(&path).unwrap();
        assert_eq!(store.list_tasks().unwrap(), vec![inbox_task]);
        assert_eq!(store.list_task_lists().unwrap(), vec![list]);
    }

    #[test]
    fn persists_tasks_and_replaces_editable_fields() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tasks.sqlite");
        let mut store = Store::open(&path).unwrap();
        let mut original = input("Plan");
        original.description = "description".into();
        original.project = "work".into();
        original.due_at = Some("2026-01-01T12:30:00+02:00".into());
        original.custom_fields.insert("nested".into(), json!({"items": [1, true, null]}));
        let created = store.create_task(original).unwrap();
        assert_eq!(created.due_at.as_deref(), Some("2026-01-01T10:30:00Z"));
        assert!(!created.completed);
        drop(store);

        let mut store = Store::open(&path).unwrap();
        assert_eq!(store.list_tasks().unwrap(), vec![created.clone()]);
        let mut replacement = input("Updated");
        replacement.custom_fields.insert("priority".into(), json!(3));
        let updated = store.update_task(&created.id, replacement).unwrap();
        assert_eq!(updated.id, created.id);
        assert_eq!(updated.created_at, created.created_at);
        assert_eq!(updated.title, "Updated");
        assert_eq!(updated.description, "");
        assert_eq!(updated.project, "");
        assert_eq!(updated.due_at, None);
        assert_eq!(updated.custom_fields, serde_json::from_value(json!({"priority": 3})).unwrap());
        drop(store);
        let mut store = Store::open(&path).unwrap();
        assert_eq!(store.list_tasks().unwrap(), vec![updated]);
        store.delete_task(&created.id).unwrap();
        assert!(store.list_tasks().unwrap().is_empty());
        assert!(matches!(store.delete_task(&created.id), Err(Error::NotFound(_))));
    }

    #[test]
    fn completion_events_follow_transitions_and_survive_reopen_and_delete() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tasks.sqlite");
        let mut store = Store::open(&path).unwrap();
        let task = store.create_task(input("Complete")).unwrap();
        store.set_task_completed(&task.id, false).unwrap();
        assert!(store.list_task_events().unwrap().is_empty());
        assert!(store.set_task_completed(&task.id, true).unwrap().completed);
        store.set_task_completed(&task.id, true).unwrap();
        let first = store.list_task_events().unwrap();
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].task_id, task.id);
        assert_eq!(first[0].kind, "task.completed");
        drop(store);

        let mut store = Store::open(&path).unwrap();
        assert_eq!(store.list_task_events().unwrap(), first);
        store.set_task_completed(&task.id, true).unwrap();
        store.set_task_completed(&task.id, false).unwrap();
        store.set_task_completed(&task.id, true).unwrap();
        let events = store.list_task_events().unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0], first[0]);
        assert_ne!(events[0].id, events[1].id);
        assert_eq!(events[1].task_id, task.id);
        store.delete_task(&task.id).unwrap();
        drop(store);
        let store = Store::open(&path).unwrap();
        assert_eq!(store.list_task_events().unwrap(), events);
    }

    #[test]
    fn rejects_invalid_input_and_missing_tasks_without_changes() {
        let mut store = Store::open(":memory:").unwrap();
        assert!(matches!(store.create_task(input(" \t ")), Err(Error::EmptyTitle)));
        let mut invalid = input("Valid");
        invalid.due_at = Some("not a date".into());
        assert!(matches!(store.create_task(invalid), Err(Error::InvalidDueAt(_))));
        assert!(matches!(store.update_task("missing", input("Valid")), Err(Error::NotFound(_))));
        assert!(matches!(store.set_task_completed("missing", true), Err(Error::NotFound(_))));
        assert!(store.list_tasks().unwrap().is_empty());
        assert!(store.list_task_events().unwrap().is_empty());
    }

    #[test]
    fn serde_defaults_fields_and_rejects_non_object_custom_fields() {
        let task: NewTask = serde_json::from_value(json!({"title": "Task"})).unwrap();
        assert_eq!(task, input("Task"));
        assert!(serde_json::from_value::<NewTask>(json!({
            "title": "Task", "customFields": [1, 2]
        })).is_err());
        let value = serde_json::to_value(task).unwrap();
        assert_eq!(value["dueAt"], Value::Null);
        assert_eq!(value["customFields"], json!({}));
    }

    #[test]
    fn rejects_unknown_schema_version_without_modifying_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("future.sqlite");
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch("CREATE TABLE future_data (value TEXT); INSERT INTO future_data VALUES ('keep'); PRAGMA user_version = 99;").unwrap();
        drop(conn);
        assert!(matches!(Store::open(&path), Err(Error::UnsupportedSchema(99))));
        let conn = Connection::open(&path).unwrap();
        let value: String = conn.query_row("SELECT value FROM future_data", [], |row| row.get(0)).unwrap();
        assert_eq!(value, "keep");
        let version: i64 = conn.pragma_query_value(None, "user_version", |row| row.get(0)).unwrap();
        assert_eq!(version, 99);
    }
}
