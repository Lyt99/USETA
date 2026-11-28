use crate::calendar_store::CalendarStore;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use std::{path::Path, sync::Mutex, time::Duration};

const IDS: [&str; 3] = ["tasks", "evolution", "calendar"];

#[derive(Debug, Serialize)]
pub struct BuiltinPluginState {
    pub id: String,
    pub enabled: bool,
}

pub struct BuiltinPlugins {
    conn: Connection,
}

impl BuiltinPlugins {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, String> {
        let conn = Connection::open(path).map_err(|error| error.to_string())?;
        conn.busy_timeout(Duration::from_secs(5)).map_err(|error| error.to_string())?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS builtin_plugins (
                id TEXT PRIMARY KEY,
                enabled INTEGER NOT NULL CHECK(enabled IN (0, 1))
            );",
        ).map_err(|error| error.to_string())?;
        Ok(Self { conn })
    }

    fn enabled(&self, id: &str) -> Result<bool, String> {
        if !IDS.contains(&id) {
            return Err(format!("未知的内置插件：{id}"));
        }
        self.conn.query_row("SELECT enabled FROM builtin_plugins WHERE id = ?1", [id], |row| row.get(0))
            .optional().map(|value| value.unwrap_or(true)).map_err(|error| error.to_string())
    }

    pub fn list(&self) -> Result<Vec<BuiltinPluginState>, String> {
        IDS.iter().map(|id| Ok(BuiltinPluginState { id: (*id).into(), enabled: self.enabled(id)? })).collect()
    }

    pub fn set_enabled(&mut self, id: &str, enabled: bool) -> Result<BuiltinPluginState, String> {
        if !IDS.contains(&id) {
            return Err(format!("未知的内置插件：{id}"));
        }
        self.conn.execute(
            "INSERT INTO builtin_plugins (id, enabled) VALUES (?1, ?2)
             ON CONFLICT(id) DO UPDATE SET enabled = excluded.enabled",
            params![id, enabled],
        ).map_err(|error| error.to_string())?;
        Ok(BuiltinPluginState { id: id.into(), enabled })
    }
}

// Always acquire the plugin state before the calendar. Keep it locked until the
// operation finishes, so a successful disable waits for any in-flight operation.
pub fn with_calendar<T>(
    plugins: &Mutex<BuiltinPlugins>,
    calendar: &Mutex<CalendarStore>,
    action: impl FnOnce(&mut CalendarStore) -> Result<T, String>,
) -> Result<Option<T>, String> {
    let plugins = plugins.lock().map_err(|_| "内置插件状态暂时不可用".to_string())?;
    if !plugins.enabled("calendar")? {
        return Ok(None);
    }
    let mut calendar = calendar.lock().map_err(|_| "日历数据库暂时不可用".to_string())?;
    action(&mut calendar).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;
    use calendar_import::{CalendarOccurrence, ImportReport};
    use chrono::{DateTime, Utc};
    use todo_core::Store;

    fn time(value: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(value).unwrap().with_timezone(&Utc)
    }

    #[test]
    fn defaults_persist_and_reject_unknown_ids() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tasks.sqlite3");
        let mut plugins = BuiltinPlugins::open(&path).unwrap();
        let defaults = plugins.list().unwrap();
        assert_eq!(defaults.iter().map(|state| state.id.as_str()).collect::<Vec<_>>(), IDS);
        assert!(defaults.iter().all(|state| state.enabled));
        assert!(plugins.set_enabled("unknown", false).is_err());
        plugins.set_enabled("calendar", false).unwrap();
        drop(plugins);
        let mut plugins = BuiltinPlugins::open(&path).unwrap();
        assert!(!plugins.enabled("calendar").unwrap());
        assert!(plugins.enabled("tasks").unwrap());
        assert!(plugins.enabled("evolution").unwrap());
        plugins.set_enabled("calendar", true).unwrap();
        drop(plugins);
        assert!(BuiltinPlugins::open(&path).unwrap().enabled("calendar").unwrap());
    }

    #[test]
    fn disabled_calendar_defers_due_tasks_until_reenabled() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tasks.sqlite3");
        let tasks = Store::open(&path).unwrap();
        let plugins = Mutex::new(BuiltinPlugins::open(&path).unwrap());
        let calendar = Mutex::new(CalendarStore::open(&path).unwrap());
        let report = ImportReport { occurrences: vec![CalendarOccurrence {
            uid: "meeting".into(), recurrence_id: "single".into(), summary: "Planning".into(),
            start_utc: "2026-11-26T10:00:00Z".into(), prepare_at_utc: "2026-11-25T10:00:00Z".into(),
            cancelled: false, sequence: 0,
        }], warnings: vec![] };
        with_calendar(&plugins, &calendar, |calendar| {
            assert!(plugins.try_lock().is_err());
            calendar.import("work", report, time("2026-11-24T12:00:00Z"))
        }).unwrap().unwrap();
        plugins.lock().unwrap().set_enabled("calendar", false).unwrap();
        assert!(with_calendar(&plugins, &calendar, |_| -> Result<(), String> {
            panic!("disabled calendar must not execute imports")
        }).unwrap().is_none());
        assert!(with_calendar(&plugins, &calendar, |calendar| calendar.create_due(time("2026-11-25T12:00:00Z"))).unwrap().is_none());
        assert!(tasks.list_tasks().unwrap().is_empty());
        plugins.lock().unwrap().set_enabled("calendar", true).unwrap();
        assert_eq!(with_calendar(&plugins, &calendar, |calendar| calendar.create_due(time("2026-11-25T12:00:00Z"))).unwrap(), Some(1));
        assert_eq!(tasks.list_tasks().unwrap().len(), 1);
        assert_eq!(with_calendar(&plugins, &calendar, |calendar| calendar.create_due(time("2026-11-25T12:00:00Z"))).unwrap(), Some(0));
    }

    #[test]
    fn disabling_waits_for_the_calendar_operation() {
        use std::sync::mpsc;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tasks.sqlite3");
        let plugins = Mutex::new(BuiltinPlugins::open(&path).unwrap());
        let calendar = Mutex::new(CalendarStore::open(&path).unwrap());
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let (attempted_tx, attempted_rx) = mpsc::channel();
        let (events_tx, events_rx) = mpsc::channel();
        std::thread::scope(|scope| {
            let operation_events = events_tx.clone();
            let plugins_ref = &plugins;
            let calendar_ref = &calendar;
            scope.spawn(move || {
                with_calendar(plugins_ref, calendar_ref, |_| {
                    entered_tx.send(()).unwrap();
                    release_rx.recv().unwrap();
                    operation_events.send("operation finished").unwrap();
                    Ok(())
                }).unwrap().unwrap();
            });
            entered_rx.recv().unwrap();
            assert!(plugins.try_lock().is_err());
            let plugins_ref = &plugins;
            scope.spawn(move || {
                attempted_tx.send(()).unwrap();
                plugins_ref.lock().unwrap().set_enabled("calendar", false).unwrap();
                events_tx.send("disabled").unwrap();
            });
            attempted_rx.recv().unwrap();
            release_tx.send(()).unwrap();
            assert_eq!(events_rx.recv().unwrap(), "operation finished");
            assert_eq!(events_rx.recv().unwrap(), "disabled");
        });
        assert!(!plugins.lock().unwrap().enabled("calendar").unwrap());
    }
}
