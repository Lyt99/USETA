use calendar_import::{CalendarOccurrence, ImportReport};
use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde::Serialize;
use std::{path::Path, time::Duration};
use uuid::Uuid;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportSummary {
    pub added: usize,
    pub updated: usize,
    pub unchanged: usize,
    pub prepared: usize,
    pub warnings: Vec<String>,
}

pub struct CalendarStore {
    conn: Connection,
}

struct Existing {
    summary: String,
    start: String,
    prepare: String,
    sequence: u32,
    cancelled: bool,
    task_id: Option<String>,
    generated_title: Option<String>,
    generated_due: Option<String>,
}

impl CalendarStore {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, String> {
        let conn = Connection::open(path).map_err(|e| e.to_string())?;
        conn.busy_timeout(Duration::from_secs(5)).map_err(|e| e.to_string())?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS calendar_occurrences (
                source TEXT NOT NULL,
                uid TEXT NOT NULL,
                recurrence_id TEXT NOT NULL,
                summary TEXT NOT NULL,
                start_utc TEXT NOT NULL,
                prepare_at_utc TEXT NOT NULL,
                sequence INTEGER NOT NULL,
                cancelled INTEGER NOT NULL CHECK(cancelled IN (0, 1)),
                task_id TEXT,
                generated_title TEXT,
                generated_due TEXT,
                PRIMARY KEY(source, uid, recurrence_id)
            );",
        ).map_err(|e| e.to_string())?;
        Ok(Self { conn })
    }

    pub fn import(&mut self, source: &str, report: ImportReport, now: DateTime<Utc>) -> Result<ImportSummary, String> {
        let source = source.trim();
        if source.is_empty() || source.len() > 256 { return Err("日历来源名称不能为空且不能超过 256 字节".into()); }
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|e| e.to_string())?;
        let mut result = ImportSummary { added: 0, updated: 0, unchanged: 0, prepared: 0, warnings: report.warnings };
        for occurrence in &report.occurrences {
            let old = existing(&tx, source, occurrence).map_err(|e| e.to_string())?;
            if let Some(old) = &old {
                if occurrence.sequence < old.sequence {
                    result.warnings.push(format!("{}：忽略较旧的日历版本", occurrence.uid));
                    result.unchanged += 1;
                    continue;
                }
                if old.summary == occurrence.summary && old.start == occurrence.start_utc
                    && old.prepare == occurrence.prepare_at_utc && old.sequence == occurrence.sequence
                    && old.cancelled == occurrence.cancelled {
                    result.unchanged += 1;
                    continue;
                }
                if let Some(task_id) = &old.task_id {
                    if occurrence.cancelled {
                        result.warnings.push(format!("{}：会议已取消，已创建的准备任务保留", occurrence.uid));
                    } else {
                        update_generated_task(&tx, task_id, old, occurrence).map_err(|e| e.to_string())?;
                    }
                }
                result.updated += 1;
            } else {
                result.added += 1;
            }
            tx.execute(
                "INSERT INTO calendar_occurrences(source,uid,recurrence_id,summary,start_utc,prepare_at_utc,sequence,cancelled)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8)
                 ON CONFLICT(source,uid,recurrence_id) DO UPDATE SET
                   summary=excluded.summary,start_utc=excluded.start_utc,prepare_at_utc=excluded.prepare_at_utc,
                   sequence=excluded.sequence,cancelled=excluded.cancelled",
                params![source, occurrence.uid, occurrence.recurrence_id, occurrence.summary, occurrence.start_utc,
                    occurrence.prepare_at_utc, occurrence.sequence, occurrence.cancelled],
            ).map_err(|e| e.to_string())?;
        }
        result.prepared = create_due(&tx, now).map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(result)
    }

    pub fn create_due(&mut self, now: DateTime<Utc>) -> Result<usize, String> {
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|e| e.to_string())?;
        let count = create_due(&tx, now).map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(count)
    }
}

fn existing(tx: &Transaction<'_>, source: &str, item: &CalendarOccurrence) -> rusqlite::Result<Option<Existing>> {
    tx.query_row(
        "SELECT summary,start_utc,prepare_at_utc,sequence,cancelled,task_id,generated_title,generated_due
         FROM calendar_occurrences WHERE source=?1 AND uid=?2 AND recurrence_id=?3",
        params![source, item.uid, item.recurrence_id],
        |row| Ok(Existing { summary: row.get(0)?, start: row.get(1)?, prepare: row.get(2)?, sequence: row.get(3)?,
            cancelled: row.get(4)?, task_id: row.get(5)?, generated_title: row.get(6)?, generated_due: row.get(7)? }),
    ).optional()
}

fn task_title(summary: &str) -> String {
    if summary.trim().is_empty() { "准备会议".into() } else { format!("准备会议：{}", summary.trim()) }
}

fn update_generated_task(tx: &Transaction<'_>, id: &str, old: &Existing, event: &CalendarOccurrence) -> rusqlite::Result<()> {
    let title = task_title(&event.summary);
    let now = Utc::now().to_rfc3339_opts(SecondsFormat::Nanos, true);
    tx.execute(
        "UPDATE tasks SET
            title=CASE WHEN title=?1 THEN ?2 ELSE title END,
            due_at=CASE WHEN due_at=?3 THEN ?4 ELSE due_at END,
            updated_at=?5
         WHERE id=?6 AND (title=?1 OR due_at=?3)",
        params![old.generated_title, title, old.generated_due, event.start_utc, now, id],
    )?;
    tx.execute(
        "UPDATE calendar_occurrences SET generated_title=?1, generated_due=?2 WHERE task_id=?3",
        params![title, event.start_utc, id],
    )?;
    Ok(())
}

fn create_due(tx: &Transaction<'_>, now: DateTime<Utc>) -> rusqlite::Result<usize> {
    let now = now.to_rfc3339_opts(SecondsFormat::Secs, true);
    let mut statement = tx.prepare(
        "SELECT source,uid,recurrence_id,summary,start_utc FROM calendar_occurrences
         WHERE task_id IS NULL AND cancelled=0 AND prepare_at_utc<=?1 AND start_utc>?1")?;
    let rows = statement.query_map([&now], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?,
        row.get::<_, String>(2)?, row.get::<_, String>(3)?, row.get::<_, String>(4)?)))?;
    let pending = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    drop(statement);
    for (source, uid, recurrence_id, summary, start) in &pending {
        let id = Uuid::new_v4().to_string();
        let title = task_title(summary);
        tx.execute(
            "INSERT INTO tasks(id,title,description,project,due_at,completed,created_at,updated_at,custom_fields)
             VALUES(?1,?2,'','会议准备',?3,0,?4,?4,'{}')",
            params![id, title, start, now],
        )?;
        tx.execute(
            "UPDATE calendar_occurrences SET task_id=?1,generated_title=?2,generated_due=?3
             WHERE source=?4 AND uid=?5 AND recurrence_id=?6 AND task_id IS NULL",
            params![id, title, start, source, uid, recurrence_id],
        )?;
    }
    Ok(pending.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use todo_core::{Store, UpdateTask};

    fn event(summary: &str, sequence: u32) -> CalendarOccurrence {
        CalendarOccurrence { uid: "meeting".into(), recurrence_id: "single".into(), summary: summary.into(),
            start_utc: "2026-11-26T10:00:00Z".into(), prepare_at_utc: "2026-11-25T10:00:00Z".into(),
            cancelled: false, sequence }
    }
    fn report(event: CalendarOccurrence) -> ImportReport { ImportReport { occurrences: vec![event], warnings: vec![] } }
    fn time(value: &str) -> DateTime<Utc> { DateTime::parse_from_rfc3339(value).unwrap().with_timezone(&Utc) }

    #[test]
    fn imports_idempotently_and_preserves_user_edits() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("db.sqlite");
        let mut tasks = Store::open(&path).unwrap();
        let mut calendar = CalendarStore::open(&path).unwrap();
        let now = time("2026-11-25T12:00:00Z");
        assert_eq!(calendar.import("work", report(event("计划会", 0)), now).unwrap().prepared, 1);
        assert_eq!(calendar.import("work", report(event("计划会", 0)), now).unwrap().unchanged, 1);
        let task = tasks.list_tasks().unwrap().pop().unwrap();
        let input = UpdateTask { title: "自己的准备内容".into(), description: task.description, project: task.project, list_id: task.list_id,
            due_at: task.due_at, custom_fields: task.custom_fields };
        tasks.update_task(&task.id, input).unwrap();
        calendar.import("work", report(event("更新后的会议", 1)), now).unwrap();
        let all = tasks.list_tasks().unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].title, "自己的准备内容");
    }

    #[test]
    fn future_preparation_is_created_only_when_due() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("db.sqlite");
        let tasks = Store::open(&path).unwrap();
        let mut calendar = CalendarStore::open(&path).unwrap();
        assert_eq!(calendar.import("work", report(event("计划会", 0)), time("2026-11-24T12:00:00Z")).unwrap().prepared, 0);
        assert_eq!(calendar.create_due(time("2026-11-25T10:00:00Z")).unwrap(), 1);
        assert_eq!(calendar.create_due(time("2026-11-25T10:01:00Z")).unwrap(), 0);
        assert_eq!(tasks.list_tasks().unwrap().len(), 1);
    }
    #[test]
    fn imports_icalendar_recurrence_and_survives_reopen() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("db.sqlite");
        let ics = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Todo Test//EN\r\nBEGIN:VEVENT\r\nUID:weekly-meeting@example.test\r\nDTSTART;TZID=Asia/Shanghai:20261126T100000\r\nRRULE:FREQ=DAILY;COUNT=2\r\nSUMMARY:Planning\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        let report = || calendar_import::parse_ics(ics, "2026-11-25T00:00:00Z", "2026-12-01T00:00:00Z", "Asia/Shanghai").unwrap();
        let tasks = Store::open(&path).unwrap();
        let mut calendar = CalendarStore::open(&path).unwrap();
        let first = calendar.import("work", report(), time("2026-11-25T04:00:00Z")).unwrap();
        assert_eq!((first.added, first.prepared), (2, 1));
        let repeated = calendar.import("work", report(), time("2026-11-25T04:00:00Z")).unwrap();
        assert_eq!((repeated.unchanged, repeated.prepared), (2, 0));
        drop(calendar);
        drop(tasks);
        let mut calendar = CalendarStore::open(&path).unwrap();
        assert_eq!(calendar.create_due(time("2026-11-26T02:00:00Z")).unwrap(), 1);
        assert_eq!(Store::open(&path).unwrap().list_tasks().unwrap().len(), 2);
    }
}
