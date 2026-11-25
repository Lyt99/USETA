//! Durable reminder claims for the same SQLite database as todo-core.
//!
//! A claim is committed as `Unknown` before the caller attempts an OS
//! notification. A crash can therefore leave an unknown outcome; neither that
//! outcome nor a failure is automatically retried. This is not exactly-once
//! delivery. The caller is responsible for scheduling and notification I/O.
//!
//! Each rule considers its most recent scheduled occurrence in the preceding
//! seven elapsed days. Older missed occurrences are coalesced into that one
//! occurrence, even if it has already been claimed. An overdue task has a due
//! instant strictly before `now` and is still incomplete at claim time.
//! During a DST overlap the earlier instant is used. During a gap the first
//! valid local minute after the requested time on the same date is used; if the
//! entire remainder of that date is absent, that date has no occurrence.

use std::{collections::HashSet, path::Path, time::Duration};

use chrono::{DateTime, Datelike, Duration as ChronoDuration, LocalResult, NaiveDate, SecondsFormat, TimeZone, Utc};
use chrono_tz::Tz;
use evolution_store::Reminder;
use rusqlite::{params, Connection, TransactionBehavior};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Notice {
    pub reminder_id: String,
    pub date: NaiveDate,
    pub label: String,
    pub overdue_count: u64,
    pub scheduled_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AttemptStatus { Unknown, Sent, Failed }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Attempt {
    pub reminder_id: String,
    pub date: NaiveDate,
    pub label: String,
    pub scheduled_at: DateTime<Utc>,
    pub attempted_at: DateTime<Utc>,
    pub overdue_count: u64,
    pub status: AttemptStatus,
    pub reason: Option<String>,
}

pub struct Store { conn: Connection }

impl Store {
    /// Open the todo-core database. Initialize todo-core before claiming.
    /// This crate does not modify SQLite's `user_version` or the tasks table.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, String> {
        let conn = Connection::open(path).map_err(|e| e.to_string())?;
        conn.busy_timeout(Duration::from_secs(5)).map_err(|e| e.to_string())?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS reminder_attempts (
                reminder_id TEXT NOT NULL,
                local_date TEXT NOT NULL,
                label TEXT NOT NULL,
                scheduled_at TEXT NOT NULL,
                attempted_at TEXT NOT NULL,
                overdue_count INTEGER NOT NULL CHECK (overdue_count > 0),
                status TEXT NOT NULL CHECK (status IN ('unknown', 'sent', 'failed')),
                reason TEXT,
                PRIMARY KEY (reminder_id, local_date)
            );"
        ).map_err(|e| e.to_string())?;
        Ok(Self { conn })
    }

    /// Atomically claim at most one occurrence per rule and return notifications
    /// to send. All rules are validated before any claim is committed.
    pub fn claim_due(&mut self, reminders: &[Reminder], now: DateTime<Utc>) -> Result<Vec<Notice>, String> {
        let mut ids = HashSet::new();
        let mut candidates = Vec::new();
        for reminder in reminders {
            let tz = validate(reminder, &mut ids)?;
            if reminder.enabled {
                if let Some((date, scheduled_at)) = latest_occurrence(reminder, tz, now)? {
                    candidates.push((reminder, date, scheduled_at));
                }
            }
        }
        if candidates.is_empty() { return Ok(Vec::new()); }

        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|e| e.to_string())?;
        // Parse stored RFC3339 timestamps instead of comparing SQLite TEXT:
        // fractional seconds and offsets make lexicographic ordering incorrect.
        let mut overdue_count = 0_i64;
        {
            let mut stmt = tx.prepare("SELECT id, due_at FROM tasks WHERE completed = 0 AND due_at IS NOT NULL").map_err(|e| e.to_string())?;
            let mut rows = stmt.query([]).map_err(|e| e.to_string())?;
            while let Some(row) = rows.next().map_err(|e| e.to_string())? {
                let id: String = row.get(0).map_err(|e| e.to_string())?;
                let due: String = row.get(1).map_err(|e| e.to_string())?;
                let instant = DateTime::parse_from_rfc3339(&due).map_err(|_| format!("invalid due_at for task {id}: {due}"))?;
                if instant.with_timezone(&Utc) < now {
                    overdue_count = overdue_count.checked_add(1).ok_or("too many overdue tasks")?;
                }
            }
        }
        let mut notices = Vec::new();
        if overdue_count > 0 {
            for (reminder, date, scheduled_at) in candidates {
                let changed = tx.execute(
                    "INSERT INTO reminder_attempts (reminder_id, local_date, label, scheduled_at, attempted_at, overdue_count, status)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'unknown') ON CONFLICT(reminder_id, local_date) DO NOTHING",
                    params![reminder.id, date.to_string(), reminder.label, timestamp(scheduled_at), timestamp(now), overdue_count],
                ).map_err(|e| e.to_string())?;
                if changed == 1 {
                    notices.push(Notice { reminder_id: reminder.id.clone(), date, label: reminder.label.clone(), overdue_count: overdue_count as u64, scheduled_at });
                }
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(notices)
    }

    /// Record a known successful OS notification call, without retrying it.
    pub fn mark_sent(&mut self, id: &str, date: NaiveDate) -> Result<(), String> {
        self.finish(id, date, "sent", None)
    }

    /// Record a known failure. Failed attempts are not automatically retried.
    pub fn mark_failed(&mut self, id: &str, date: NaiveDate, reason: &str) -> Result<(), String> {
        if reason.trim().is_empty() { return Err("failure reason must not be empty".into()); }
        self.finish(id, date, "failed", Some(reason))
    }

    fn finish(&mut self, id: &str, date: NaiveDate, status: &str, reason: Option<&str>) -> Result<(), String> {
        let changed = self.conn.execute(
            "UPDATE reminder_attempts SET status = ?1, reason = ?2 WHERE reminder_id = ?3 AND local_date = ?4 AND status = 'unknown'",
            params![status, reason, id, date.to_string()],
        ).map_err(|e| e.to_string())?;
        if changed != 1 { return Err(format!("unknown reminder attempt not found: {id} on {date}")); }
        Ok(())
    }

    /// Inspect persisted outcomes, including unknown outcomes after a crash.
    pub fn list_attempts(&self) -> Result<Vec<Attempt>, String> {
        let mut stmt = self.conn.prepare("SELECT reminder_id, local_date, label, scheduled_at, attempted_at, overdue_count, status, reason FROM reminder_attempts ORDER BY attempted_at, reminder_id, local_date").map_err(|e| e.to_string())?;
        let mut rows = stmt.query([]).map_err(|e| e.to_string())?;
        let mut attempts = Vec::new();
        while let Some(row) = rows.next().map_err(|e| e.to_string())? {
            let date: String = row.get(1).map_err(|e| e.to_string())?;
            let scheduled: String = row.get(3).map_err(|e| e.to_string())?;
            let attempted: String = row.get(4).map_err(|e| e.to_string())?;
            let count: i64 = row.get(5).map_err(|e| e.to_string())?;
            let status: String = row.get(6).map_err(|e| e.to_string())?;
            attempts.push(Attempt {
                reminder_id: row.get(0).map_err(|e| e.to_string())?,
                date: NaiveDate::parse_from_str(&date, "%Y-%m-%d").map_err(|e| e.to_string())?,
                label: row.get(2).map_err(|e| e.to_string())?,
                scheduled_at: parse_timestamp(&scheduled)?,
                attempted_at: parse_timestamp(&attempted)?,
                overdue_count: u64::try_from(count).map_err(|e| e.to_string())?,
                status: match status.as_str() { "unknown" => AttemptStatus::Unknown, "sent" => AttemptStatus::Sent, "failed" => AttemptStatus::Failed, _ => return Err(format!("invalid reminder attempt status: {status}")) },
                reason: row.get(7).map_err(|e| e.to_string())?,
            });
        }
        Ok(attempts)
    }
}

fn timestamp(value: DateTime<Utc>) -> String { value.to_rfc3339_opts(SecondsFormat::Nanos, true) }
fn parse_timestamp(value: &str) -> Result<DateTime<Utc>, String> {
    DateTime::parse_from_rfc3339(value).map(|v| v.with_timezone(&Utc)).map_err(|e| e.to_string())
}

fn validate(reminder: &Reminder, ids: &mut HashSet<String>) -> Result<Tz, String> {
    let mut days = HashSet::new();
    if reminder.id.trim().is_empty() || !ids.insert(reminder.id.clone()) || reminder.label.trim().is_empty()
        || reminder.hour > 23 || reminder.minute > 59 || reminder.days_of_week.is_empty()
        || reminder.days_of_week.iter().any(|d| !(1..=7).contains(d) || !days.insert(*d)) {
        return Err(format!("invalid reminder rule: {}", reminder.id));
    }
    reminder.timezone.parse().map_err(|_| format!("invalid IANA timezone for reminder {}: {}", reminder.id, reminder.timezone))
}

fn latest_occurrence(reminder: &Reminder, tz: Tz, now: DateTime<Utc>) -> Result<Option<(NaiveDate, DateTime<Utc>)>, String> {
    let cutoff = now.checked_sub_signed(ChronoDuration::days(7)).ok_or("time outside supported range")?;
    // Every chrono timezone offset is strictly within ±24 hours. Enumerating
    // UTC boundary dates with a one-day margin also handles date-line jumps,
    // where local dates need not progress monotonically with elapsed time.
    let first = cutoff.date_naive().pred_opt().ok_or("date outside supported range")?;
    let last = now.date_naive().succ_opt().ok_or("date outside supported range")?;
    let mut date = first;
    let mut latest = None;
    loop {
        if reminder.days_of_week.contains(&(date.weekday().number_from_monday() as u8)) {
            let mut local = date.and_hms_opt(reminder.hour.into(), reminder.minute.into(), 0).ok_or("invalid reminder time")?;
            loop {
                let instant = match tz.from_local_datetime(&local) {
                    LocalResult::Single(dt) => Some(dt.with_timezone(&Utc)),
                    LocalResult::Ambiguous(a, b) => Some(a.min(b).with_timezone(&Utc)),
                    LocalResult::None => None,
                };
                if let Some(instant) = instant {
                    if instant <= now && instant >= cutoff && latest.as_ref().map_or(true, |(_, previous)| instant > *previous) {
                        latest = Some((date, instant));
                    }
                    break;
                }
                local = local.checked_add_signed(ChronoDuration::minutes(1)).ok_or("date outside supported range")?;
                if local.date() != date { break; }
            }
        }
        if date == last { break; }
        date = date.succ_opt().ok_or("date outside supported range")?;
    }
    Ok(latest)
}
