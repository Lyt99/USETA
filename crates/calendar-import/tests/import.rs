use calendar_import::parse_ics;

fn calendar(events: &str) -> String {
    format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Example//Calendar//EN\r\n{events}END:VCALENDAR\r\n")
}

fn parse(events: &str, start: &str, end: &str, zone: &str) -> calendar_import::ImportReport {
    parse_ics(&calendar(events), start, end, zone).unwrap()
}

#[test]
fn single_floating_and_all_day_with_folded_escaped_text() {
    let report = parse("BEGIN:VEVENT\r\nUID:a\r\nDTSTART:20240311T090000\r\nSUMMARY:Hello\\, world and a long\r\n folded line\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:b\r\nDTSTART;VALUE=DATE:20240312\r\nSUMMARY:Holiday\r\nEND:VEVENT\r\n", "2024-03-10T00:00:00Z", "2024-03-13T00:00:00Z", "America/New_York");
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    assert_eq!(report.occurrences.len(), 2);
    let a = &report.occurrences[0];
    assert_eq!(a.recurrence_id, "single");
    assert_eq!(a.summary, "Hello, world and a longfolded line");
    assert_eq!(a.start_utc, "2024-03-11T13:00:00Z");
    assert_eq!(a.prepare_at_utc, "2024-03-10T13:00:00Z");
    assert_eq!(report.occurrences[1].start_utc, "2024-03-12T04:00:00Z");
}

#[test]
fn recurrence_exceptions_overrides_and_cancellations() {
    let report = parse("BEGIN:VEVENT\r\nUID:series\r\nDTSTART;TZID=America/New_York:20240308T090000\r\nSUMMARY:Standup\r\nRRULE:FREQ=DAILY;COUNT=5\r\nRDATE;TZID=America/New_York:20240315T090000\r\nEXDATE;TZID=America/New_York:20240309T090000\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:series\r\nRECURRENCE-ID;TZID=America/New_York:20240310T090000\r\nDTSTART;TZID=America/New_York:20240310T110000\r\nSUMMARY:Moved\r\nSEQUENCE:2\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:series\r\nRECURRENCE-ID;TZID=America/New_York:20240311T090000\r\nSTATUS:CANCELLED\r\nSEQUENCE:3\r\nEND:VEVENT\r\n", "2024-03-08T00:00:00Z", "2024-03-16T00:00:00Z", "UTC");
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    assert_eq!(report.occurrences.len(), 5);
    let moved = report.occurrences.iter().find(|o| o.summary == "Moved").unwrap();
    assert_eq!(moved.recurrence_id, "2024-03-10T13:00:00Z");
    assert_eq!(moved.start_utc, "2024-03-10T15:00:00Z");
    assert_eq!(moved.prepare_at_utc, "2024-03-09T16:00:00Z");
    assert_eq!(moved.sequence, 2);
    let cancelled = report.occurrences.iter().find(|o| o.cancelled).unwrap();
    assert_eq!(cancelled.recurrence_id, "2024-03-11T13:00:00Z");
    assert_eq!(cancelled.summary, "Standup");
    assert_eq!(cancelled.sequence, 3);
    assert!(report.occurrences.iter().any(|o| o.start_utc == "2024-03-15T13:00:00Z"));
    assert!(!report.occurrences.iter().any(|o| o.start_utc == "2024-03-09T14:00:00Z"));
}

#[test]
fn moved_instance_crosses_window_boundary() {
    let report = parse("BEGIN:VEVENT\r\nUID:x\r\nDTSTART:20240101T100000Z\r\nRRULE:FREQ=DAILY;COUNT=4\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:x\r\nRECURRENCE-ID:20240101T100000Z\r\nDTSTART:20240103T110000Z\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:x\r\nRECURRENCE-ID:20240103T100000Z\r\nDTSTART:20240104T110000Z\r\nEND:VEVENT\r\n", "2024-01-03T00:00:00Z", "2024-01-04T00:00:00Z", "UTC");
    assert_eq!(report.occurrences.len(), 1);
    assert_eq!(report.occurrences[0].recurrence_id, "2024-01-01T10:00:00Z");
    assert_eq!(report.occurrences[0].start_utc, "2024-01-03T11:00:00Z");
}

#[test]
fn dst_ambiguity_and_nonexistent_preparation_warn() {
    let report = parse("BEGIN:VEVENT\r\nUID:ambiguous\r\nDTSTART;TZID=America/New_York:20241103T013000\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:gap\r\nDTSTART;TZID=America/New_York:20240311T023000\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:invalid\r\nDTSTART;TZID=America/New_York:20240310T023000\r\nEND:VEVENT\r\n", "2024-03-01T00:00:00Z", "2024-12-01T00:00:00Z", "UTC");
    assert_eq!(report.occurrences.len(), 1);
    assert_eq!(report.occurrences[0].start_utc, "2024-11-03T05:30:00Z");
    assert!(report.warnings.iter().any(|w| w.contains("ambiguous")));
    assert!(report.warnings.iter().filter(|w| w.contains("nonexistent")).count() >= 2);
}

#[test]
fn invalid_inputs_and_unsupported_entries_are_reported() {
    assert!(parse_ics("", "2024-01-01T00:00:00Z", "2024-01-02T00:00:00Z", "UTC").is_err());
    assert!(parse_ics(&calendar(""), "bad", "2024-01-02T00:00:00Z", "UTC").is_err());
    assert!(parse_ics(&calendar(""), "2024-01-02T00:00:00Z", "2024-01-01T00:00:00Z", "UTC").is_err());
    assert!(parse_ics(&calendar(""), "2024-01-01T00:00:00Z", "2040-01-01T00:00:00Z", "UTC").is_err());
    assert!(parse_ics(&calendar(""), "2024-01-01T00:00:00Z", "2024-01-02T00:00:00Z", "Not/AZone").is_err());
    let report = parse("BEGIN:VEVENT\r\nUID:x\r\nDTSTART;TZID=Not/AZone:20240101T090000\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:y\r\nDTSTART:20240101T090000Z\r\nRRULE:FREQ=NOTREAL\r\nEND:VEVENT\r\n", "2024-01-01T00:00:00Z", "2024-01-02T00:00:00Z", "UTC");
    assert!(report.occurrences.is_empty());
    assert_eq!(report.warnings.len(), 2);
}

#[test]
fn half_open_window_and_unbounded_recurrence_are_limited() {
    let report = parse("BEGIN:VEVENT\r\nUID:x\r\nDTSTART:20240101T000000Z\r\nRRULE:FREQ=DAILY\r\nEND:VEVENT\r\n", "2024-01-02T00:00:00Z", "2024-01-04T00:00:00Z", "UTC");
    assert_eq!(report.occurrences.len(), 2);
    assert_eq!(report.occurrences[0].start_utc, "2024-01-02T00:00:00Z");
    assert_eq!(report.occurrences[1].start_utc, "2024-01-03T00:00:00Z");
}

#[test]
fn high_frequency_recurrence_is_capped_with_warning() {
    let report = parse("BEGIN:VEVENT\r\nUID:fast\r\nDTSTART:20240101T000000Z\r\nRRULE:FREQ=SECONDLY\r\nEND:VEVENT\r\n", "2024-01-01T00:00:00Z", "2024-01-02T00:00:00Z", "UTC");
    assert!(report.occurrences.len() <= 10_000);
    assert!(report.warnings.iter().any(|w| w.contains("limit")));
}
