use chrono::{DateTime, NaiveDate, Utc};
use evolution_store::Reminder;
use reminder_service::{AttemptStatus, Store};
use rusqlite::{params, Connection};
use tempfile::TempDir;

fn time(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
}
fn date(s: &str) -> NaiveDate { NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap() }
fn rule(tz: &str, hour: u8, minute: u8, days: &[u8]) -> Reminder {
    Reminder { id: "r".into(), label: "Overdue".into(), hour, minute, days_of_week: days.to_vec(), timezone: tz.into(), enabled: true }
}
fn setup() -> (TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tasks.sqlite");
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch("CREATE TABLE tasks (id TEXT PRIMARY KEY, title TEXT NOT NULL, description TEXT NOT NULL, project TEXT NOT NULL, due_at TEXT, completed INTEGER NOT NULL, created_at TEXT NOT NULL, updated_at TEXT NOT NULL, custom_fields TEXT NOT NULL);").unwrap();
    (dir, path)
}
fn task(path: &std::path::Path, id: &str, due: Option<&str>, completed: bool) {
    Connection::open(path).unwrap().execute(
        "INSERT INTO tasks VALUES (?1, 'title', '', '', ?2, ?3, '', '', '{}')",
        params![id, due, completed],
    ).unwrap();
}

#[test]
fn aggregate_only_real_overdue_and_survive_restart() {
    let (_dir, path) = setup();
    let now = time("2025-01-06T10:00:00Z");
    let r = rule("UTC", 9, 0, &[1]);
    task(&path, "past", Some("2025-01-06T10:59:59+01:00"), false);
    task(&path, "equal", Some("2025-01-06T10:00:00Z"), false);
    task(&path, "future", Some("2025-01-06T10:00:00.1Z"), false);
    task(&path, "done", Some("2024-01-01T00:00:00Z"), true);
    task(&path, "no_due", None, false);
    let mut store = Store::open(&path).unwrap();
    let notices = store.claim_due(&[r.clone()], now).unwrap();
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].overdue_count, 1);
    assert_eq!(notices[0].date, date("2025-01-06"));
    drop(store);
    let mut store = Store::open(&path).unwrap();
    assert!(store.claim_due(&[r.clone()], now).unwrap().is_empty());
    assert_eq!(store.list_attempts().unwrap()[0].status, AttemptStatus::Unknown);
    store.mark_failed("r", date("2025-01-06"), "notification unavailable").unwrap();
    let attempt = &store.list_attempts().unwrap()[0];
    assert_eq!(attempt.status, AttemptStatus::Failed);
    assert_eq!(attempt.reason.as_deref(), Some("notification unavailable"));
    assert!(store.mark_sent("r", date("2025-01-06")).is_err());
    drop(store);
    assert!(Store::open(&path).unwrap().claim_due(&[r], now).unwrap().is_empty());
}

#[test]
fn nothing_is_claimed_without_an_overdue_task() {
    let (_dir, path) = setup();
    let now = time("2025-01-06T10:00:00Z");
    task(&path, "equal", Some("2025-01-06T10:00:00Z"), false);
    let mut store = Store::open(&path).unwrap();
    assert!(store.claim_due(&[rule("UTC", 9, 0, &[1])], now).unwrap().is_empty());
    assert!(store.list_attempts().unwrap().is_empty());
}

#[test]
fn recovery_coalesces_to_latest_occurrence_and_never_drains_older_days() {
    let (_dir, path) = setup();
    task(&path, "past", Some("2024-01-01T00:00:00Z"), false);
    let mut store = Store::open(&path).unwrap();
    let r = rule("Asia/Shanghai", 0, 0, &[1, 2, 3, 4, 5, 6, 7]);
    // Monday in Shanghai but still Sunday in UTC.
    let now = time("2025-01-05T16:30:00Z");
    let notices = store.claim_due(&[r.clone()], now).unwrap();
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].date, date("2025-01-06"));
    assert_eq!(notices[0].scheduled_at, time("2025-01-05T16:00:00Z"));
    store.mark_sent("r", notices[0].date).unwrap();
    assert_eq!(store.list_attempts().unwrap()[0].status, AttemptStatus::Sent);
    assert!(store.claim_due(&[r], now).unwrap().is_empty());
}

#[test]
fn daylight_saving_gap_and_overlap_are_deterministic() {
    let (_dir, path) = setup();
    task(&path, "past", Some("2024-01-01T00:00:00Z"), false);
    let mut store = Store::open(&path).unwrap();
    let spring = rule("America/New_York", 2, 30, &[7]);
    let before = store.claim_due(&[spring.clone()], time("2025-03-09T06:59:59Z")).unwrap();
    // A previous Sunday's occurrence may be caught up, but today's does not exist yet.
    assert!(before.iter().all(|n| n.date != date("2025-03-09")));
    let gap = store.claim_due(&[spring], time("2025-03-09T07:00:00Z")).unwrap();
    assert_eq!(gap.len(), 1);
    assert_eq!(gap[0].date, date("2025-03-09"));
    assert_eq!(gap[0].scheduled_at, time("2025-03-09T07:00:00Z"));
    let mut fall = rule("America/New_York", 1, 30, &[7]);
    fall.id = "fall".into();
    let overlap = store.claim_due(&[fall.clone()], time("2025-11-02T05:45:00Z")).unwrap();
    assert_eq!(overlap.len(), 1);
    assert_eq!(overlap[0].scheduled_at, time("2025-11-02T05:30:00Z"));
    assert!(store.claim_due(&[fall], time("2025-11-02T06:45:00Z")).unwrap().is_empty());
}

#[test]
fn recovery_cutoff_is_seven_elapsed_days_including_dst() {
    let (_dir, path) = setup();
    task(&path, "past", Some("2024-01-01T00:00:00Z"), false);
    let mut store = Store::open(&path).unwrap();
    let r = rule("America/New_York", 3, 0, &[7]);
    let notices = store.claim_due(&[r], time("2025-03-16T06:30:00Z")).unwrap();
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].date, date("2025-03-09"));
    assert_eq!(notices[0].scheduled_at, time("2025-03-09T07:00:00Z"));
    let mut old = rule("America/New_York", 1, 30, &[7]);
    old.id = "old".into();
    // The fall-back makes this weekly interval 169 hours long.
    assert!(store.claim_due(&[old], time("2025-11-09T06:00:00Z")).unwrap().is_empty());
}

#[test]
fn invalid_rules_or_corrupt_task_dates_fail_without_claiming() {
    let (_dir, path) = setup();
    task(&path, "bad", Some("not a timestamp"), false);
    let mut store = Store::open(&path).unwrap();
    let valid = rule("UTC", 9, 0, &[1]);
    let now = time("2025-01-06T10:00:00Z");
    assert!(store.claim_due(&[valid.clone()], now).is_err());
    assert!(store.list_attempts().unwrap().is_empty());
    let mut bad = rule("Not/AZone", 9, 0, &[1]);
    bad.id = "bad".into();
    assert!(store.claim_due(&[valid.clone(), bad], now).is_err());
    let mut bad = rule("UTC", 9, 0, &[1, 1]);
    bad.id = "bad".into();
    assert!(store.claim_due(&[valid.clone(), bad], now).is_err());
    assert!(store.claim_due(&[valid.clone(), valid], now).is_err());
    assert!(store.list_attempts().unwrap().is_empty());
}

#[test]
fn skipped_local_date_does_not_create_a_fictitious_occurrence() {
    let (_dir, path) = setup();
    task(&path, "past", Some("2010-01-01T00:00:00Z"), false);
    let mut store = Store::open(&path).unwrap();
    // Apia skipped Friday, 2011-12-30, when it crossed the date line.
    let friday = rule("Pacific/Apia", 9, 0, &[5]);
    assert!(store.claim_due(&[friday], time("2011-12-30T20:00:00Z")).unwrap().is_empty());
    let mut saturday = rule("Pacific/Apia", 9, 0, &[6]);
    saturday.id = "saturday".into();
    let notices = store.claim_due(&[saturday], time("2011-12-30T20:00:00Z")).unwrap();
    assert_eq!(notices[0].date, date("2011-12-31"));
    assert_eq!(notices[0].scheduled_at, time("2011-12-30T19:00:00Z"));
}

#[test]
fn concurrent_connections_only_claim_once() {
    let (_dir, path) = setup();
    task(&path, "past", Some("2024-01-01T00:00:00Z"), false);
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    let handles: Vec<_> = (0..2).map(|_| {
        let path = path.clone();
        let barrier = barrier.clone();
        std::thread::spawn(move || {
            let mut store = Store::open(path).unwrap();
            barrier.wait();
            store.claim_due(&[rule("UTC", 9, 0, &[1])], time("2025-01-06T10:00:00Z")).unwrap().len()
        })
    }).collect();
    assert_eq!(handles.into_iter().map(|h| h.join().unwrap()).sum::<usize>(), 1);
    assert_eq!(Store::open(&path).unwrap().list_attempts().unwrap().len(), 1);
}
