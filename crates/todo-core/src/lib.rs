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

const SCHEMA_VERSION: i64 = 1;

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
    #[error("unsupported database schema version: {0}")]
    UnsupportedSchema(i64),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    pub id: String,
    pub title: String,
    pub description: String,
    pub project: String,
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
    pub due_at: Option<String>,
    #[serde(default)]
    pub custom_fields: Map<String, Value>,
}

/// Updates replace all editable fields. Missing optional fields receive the
/// same defaults as for creation; completion is changed separately.
pub type UpdateTask = NewTask;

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
                    "CREATE TABLE tasks (
                        id TEXT PRIMARY KEY NOT NULL,
                        title TEXT NOT NULL,
                        description TEXT NOT NULL,
                        project TEXT NOT NULL,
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
            SCHEMA_VERSION => {}
            other => return Err(Error::UnsupportedSchema(other)),
        }
        tx.commit()?;
        Ok(Self { conn })
    }

    pub fn list_tasks(&self) -> Result<Vec<Task>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, title, description, project, due_at, completed, created_at, updated_at, custom_fields
             FROM tasks ORDER BY created_at, id",
        )?;
        let rows = stmt.query_map([], task_row)?;
        rows.map(|row| decode_task(row?)).collect()
    }

    pub fn create_task(&mut self, input: NewTask) -> Result<Task> {
        let (due_at, custom_fields) = validate_input(&input)?;
        let now = now();
        let id = Uuid::new_v4().to_string();
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO tasks (id, title, description, project, due_at, completed, created_at, updated_at, custom_fields)
             VALUES (?1, ?2, ?3, ?4, ?5, 0, ?6, ?6, ?7)",
            params![id, input.title, input.description, input.project, due_at, now, custom_fields],
        )?;
        let task = get_task(&tx, &id)?;
        tx.commit()?;
        Ok(task)
    }

    pub fn update_task(&mut self, id: &str, input: UpdateTask) -> Result<Task> {
        let (due_at, custom_fields) = validate_input(&input)?;
        let tx = self.conn.transaction()?;
        let changed = tx.execute(
            "UPDATE tasks SET title = ?1, description = ?2, project = ?3, due_at = ?4,
             custom_fields = ?5, updated_at = ?6 WHERE id = ?7",
            params![input.title, input.description, input.project, due_at, custom_fields, now(), id],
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

// Keep JSON decoding outside rusqlite's row mapping so corrupt data produces a
// meaningful JSON error rather than being silently replaced with defaults.
type TaskRow = (String, String, String, String, Option<String>, bool, String, String, String);

fn task_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<TaskRow> {
    Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?,
        row.get(5)?, row.get(6)?, row.get(7)?, row.get(8)?))
}

fn decode_task(row: TaskRow) -> Result<Task> {
    Ok(Task {
        id: row.0,
        title: row.1,
        description: row.2,
        project: row.3,
        due_at: row.4,
        completed: row.5,
        created_at: row.6,
        updated_at: row.7,
        custom_fields: serde_json::from_str(&row.8)?,
    })
}

fn get_task(tx: &Transaction<'_>, id: &str) -> Result<Task> {
    let row = tx.query_row(
        "SELECT id, title, description, project, due_at, completed, created_at, updated_at, custom_fields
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
            due_at: None,
            custom_fields: Map::new(),
        }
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
