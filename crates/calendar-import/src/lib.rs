//! Side-effect-free iCalendar import. Windows are UTC RFC3339 half-open intervals.
//! Recurrence identities are the original instance's UTC RFC3339 start, or `single`.
//! Ambiguous local times use the earlier instant with a warning; nonexistent local
//! times are rejected with a warning rather than shifted to a guessed time.

use chrono::{DateTime, Duration, LocalResult, NaiveDate, NaiveDateTime, SecondsFormat, TimeZone, Utc};
use chrono_tz::Tz;
use ical::property::Property;
use rrule::{RRule, RRuleSet, Unvalidated};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;

const MAX_INPUT_BYTES: usize = 10 * 1024 * 1024;
const MAX_WINDOW_DAYS: i64 = 3660;
const MAX_OCCURRENCES: usize = 10_000;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CalendarOccurrence {
    pub uid: String,
    pub recurrence_id: String,
    pub summary: String,
    pub start_utc: String,
    pub prepare_at_utc: String,
    pub cancelled: bool,
    pub sequence: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ImportReport {
    pub occurrences: Vec<CalendarOccurrence>,
    pub warnings: Vec<String>,
}

#[derive(Clone)]
struct Moment {
    utc: DateTime<Utc>,
    zone: Tz,
    date_only: bool,
}

#[derive(Clone)]
struct Event {
    uid: String,
    summary: Option<String>,
    start: Option<Moment>,
    identity: Option<Moment>,
    rules: Vec<String>,
    rdates: Vec<Moment>,
    exdates: Vec<Moment>,
    cancelled: bool,
    sequence: u32,
}

fn utc_string(value: DateTime<Utc>) -> String {
    value.to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn property<'a>(props: &'a [Property], name: &str) -> Result<Option<&'a Property>, String> {
    let mut matching = props.iter().filter(|p| p.name.eq_ignore_ascii_case(name));
    let first = matching.next();
    if matching.next().is_some() {
        return Err(format!("duplicate {name}"));
    }
    Ok(first)
}

fn value<'a>(prop: &'a Property) -> Result<&'a str, String> {
    prop.value.as_deref().filter(|v| !v.is_empty()).ok_or_else(|| format!("empty {}", prop.name))
}

fn parameter<'a>(prop: &'a Property, name: &str) -> Result<Option<&'a str>, String> {
    let mut found = prop.params.iter().flatten().filter(|(key, _)| key.eq_ignore_ascii_case(name));
    let result = match found.next() {
        Some((_, values)) if values.len() == 1 => Some(values[0].trim_matches('"')),
        Some(_) => return Err(format!("invalid {name} parameter on {}", prop.name)),
        None => None,
    };
    if found.next().is_some() { return Err(format!("duplicate {name} parameter on {}", prop.name)); }
    Ok(result)
}

fn resolve(zone: Tz, local: NaiveDateTime, context: &str, warnings: &mut Vec<String>) -> Result<DateTime<Utc>, String> {
    match zone.from_local_datetime(&local) {
        LocalResult::Single(dt) => Ok(dt.with_timezone(&Utc)),
        LocalResult::Ambiguous(a, b) => {
            warnings.push(format!("{context}: ambiguous local time {local} in {zone}; using the earlier instant"));
            Ok(a.min(b).with_timezone(&Utc))
        }
        LocalResult::None => Err(format!("{context}: nonexistent local time {local} in {zone}")),
    }
}

fn moment(prop: &Property, raw: &str, default_zone: Tz, warnings: &mut Vec<String>) -> Result<Moment, String> {
    let kind = parameter(prop, "VALUE")?;
    let is_date = match kind {
        Some(k) if k.eq_ignore_ascii_case("DATE") => true,
        Some(k) if k.eq_ignore_ascii_case("DATE-TIME") => false,
        Some(k) => return Err(format!("unsupported {} VALUE={k}", prop.name)),
        None => false,
    };
    let tzid = parameter(prop, "TZID")?;
    if is_date && tzid.is_some() { return Err(format!("TZID is not valid on DATE {}", prop.name)); }
    let is_utc = raw.ends_with('Z');
    if is_utc && tzid.is_some() { return Err(format!("UTC {} must not have TZID", prop.name)); }
    let zone = if is_utc { chrono_tz::UTC } else if let Some(tzid) = tzid {
        tzid.parse::<Tz>().map_err(|_| format!("unknown IANA time zone {tzid}"))?
    } else { default_zone };
    let local = if is_date {
        NaiveDate::parse_from_str(raw, "%Y%m%d").map_err(|e| format!("invalid DATE {raw}: {e}"))?
            .and_hms_opt(0, 0, 0).ok_or_else(|| format!("invalid DATE {raw}"))?
    } else {
        NaiveDateTime::parse_from_str(raw.strip_suffix('Z').unwrap_or(raw), "%Y%m%dT%H%M%S")
            .map_err(|e| format!("invalid DATE-TIME {raw}: {e}"))?
    };
    Ok(Moment { utc: resolve(zone, local, &prop.name, warnings)?, zone, date_only: is_date })
}

fn unescape_text(raw: &str) -> Result<String, String> {
    let mut result = String::new();
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        if c != '\\' { result.push(c); continue; }
        match chars.next() {
            Some('n' | 'N') => result.push('\n'),
            Some(c @ ('\\' | ';' | ',')) => result.push(c),
            _ => return Err("invalid iCalendar TEXT escape".into()),
        }
    }
    Ok(result)
}

fn parse_event(props: &[Property], default_zone: Tz, warnings: &mut Vec<String>) -> Result<Event, String> {
    let uid = unescape_text(value(property(props, "UID")?.ok_or("missing UID")?)?)?;
    let summary = property(props, "SUMMARY")?.map(|p| unescape_text(value(p)?)).transpose()?;
    let start = property(props, "DTSTART")?.map(|p| moment(p, value(p)?, default_zone, warnings)).transpose()?;
    let identity = property(props, "RECURRENCE-ID")?.map(|p| {
        if parameter(p, "RANGE")?.is_some() { return Err("RECURRENCE-ID RANGE is unsupported".into()); }
        moment(p, value(p)?, default_zone, warnings)
    }).transpose()?;
    let status = property(props, "STATUS")?.map(value).transpose()?;
    if let Some(s) = status {
        if !["CONFIRMED", "TENTATIVE", "CANCELLED"].iter().any(|v| s.eq_ignore_ascii_case(v)) {
            return Err(format!("unsupported STATUS {s}"));
        }
    }
    let cancelled = status.is_some_and(|s| s.eq_ignore_ascii_case("CANCELLED"));
    let sequence = property(props, "SEQUENCE")?.map(|p| value(p)?.parse::<u32>().map_err(|_| "invalid SEQUENCE".to_string())).transpose()?.unwrap_or(0);
    let mut rules = Vec::new();
    let mut rdates = Vec::new();
    let mut exdates = Vec::new();
    for p in props {
        if p.name.eq_ignore_ascii_case("RRULE") { rules.push(value(p)?.to_owned()); }
        else if p.name.eq_ignore_ascii_case("EXRULE") { return Err("EXRULE is unsupported".into()); }
        else if p.name.eq_ignore_ascii_case("RDATE") || p.name.eq_ignore_ascii_case("EXDATE") {
            let target = if p.name.eq_ignore_ascii_case("RDATE") { &mut rdates } else { &mut exdates };
            for raw in value(p)?.split(',') { target.push(moment(p, raw, default_zone, warnings)?); }
        }
    }
    if rules.len() > 1 { return Err("multiple RRULE properties have undefined recurrence semantics".into()); }
    if identity.is_some() && (!rules.is_empty() || !rdates.is_empty() || !exdates.is_empty()) {
        return Err("recurrence override contains recurrence set properties".into());
    }
    if start.is_none() && !(identity.is_some() && cancelled) { return Err("missing DTSTART".into()); }
    if let Some(start) = &start {
        if rdates.iter().chain(exdates.iter()).any(|m| m.date_only != start.date_only) {
            return Err("recurrence date VALUE type differs from DTSTART".into());
        }
    }
    Ok(Event { uid, summary, start, identity, rules, rdates, exdates, cancelled, sequence })
}

fn output(event: &Event, start: &Moment, identity: String, fallback_summary: Option<&str>, warnings: &mut Vec<String>) -> Option<CalendarOccurrence> {
    let local = start.utc.with_timezone(&start.zone).naive_local();
    let previous = match local.checked_sub_signed(Duration::days(1)) {
        Some(value) => value,
        None => { warnings.push(format!("{}: preparation date out of range", event.uid)); return None; }
    };
    let prepare = match resolve(start.zone, previous, &format!("{} preparation", event.uid), warnings) {
        Ok(value) => value,
        Err(error) => { warnings.push(error); return None; }
    };
    Some(CalendarOccurrence {
        uid: event.uid.clone(), recurrence_id: identity,
        summary: event.summary.as_deref().or(fallback_summary).unwrap_or("").to_owned(),
        start_utc: utc_string(start.utc), prepare_at_utc: utc_string(prepare),
        cancelled: event.cancelled, sequence: event.sequence,
    })
}

/// Parse VCALENDAR text. `window_start` is inclusive; `window_end` is exclusive.
/// The maximum window is 3660 days and at most 10,000 occurrences are returned.
/// Unsupported or invalid events are skipped and described in `warnings`.
pub fn parse_ics(content: &str, window_start: &str, window_end: &str, default_timezone: &str) -> Result<ImportReport, String> {
    if content.len() > MAX_INPUT_BYTES { return Err("calendar exceeds 10 MiB input limit".into()); }
    let start = DateTime::parse_from_rfc3339(window_start).map_err(|e| format!("invalid window_start: {e}"))?.with_timezone(&Utc);
    let end = DateTime::parse_from_rfc3339(window_end).map_err(|e| format!("invalid window_end: {e}"))?.with_timezone(&Utc);
    if end <= start || end - start > Duration::days(MAX_WINDOW_DAYS) { return Err("window must be positive and no longer than 3660 days".into()); }
    let zone = default_timezone.parse::<Tz>().map_err(|_| format!("unknown default IANA time zone {default_timezone}"))?;
    let mut warnings = Vec::new();
    let mut groups: BTreeMap<String, Vec<Event>> = BTreeMap::new();
    let mut calendars = 0;
    for calendar in ical::IcalParser::new(Cursor::new(content.as_bytes())) {
        let calendar = calendar.map_err(|e| format!("invalid iCalendar: {e}"))?;
        calendars += 1;
        for raw in calendar.events {
            match parse_event(&raw.properties, zone, &mut warnings) {
                Ok(event) => groups.entry(event.uid.clone()).or_default().push(event),
                Err(error) => warnings.push(format!("skipped VEVENT: {error}")),
            }
        }
    }
    if calendars == 0 { return Err("no VCALENDAR found".into()); }
    let mut occurrences = Vec::new();
    for (uid, events) in groups {
        let mut master: Option<Event> = None;
        let mut overrides: BTreeMap<DateTime<Utc>, Event> = BTreeMap::new();
        for event in events {
            if let Some(id) = &event.identity {
                let key = id.utc;
                if let Some(old) = overrides.get(&key) {
                    warnings.push(format!("{uid}: duplicate override for {}; retaining highest SEQUENCE", utc_string(key)));
                    if old.sequence >= event.sequence { continue; }
                }
                overrides.insert(key, event);
            } else {
                if let Some(old) = &master {
                    warnings.push(format!("{uid}: duplicate master; retaining highest SEQUENCE"));
                    if old.sequence >= event.sequence { continue; }
                }
                master = Some(event);
            }
        }
        let Some(master) = master else { warnings.push(format!("{uid}: detached overrides without a master were skipped")); continue; };
        let base = master.start.as_ref().expect("master DTSTART validated");
        let recurring = !master.rules.is_empty() || !master.rdates.is_empty() || !master.exdates.is_empty() || !overrides.is_empty();
        let mut instances = BTreeSet::new();
        if !master.rules.is_empty() {
            let rule: RRule<Unvalidated> = match master.rules[0].parse() {
                Ok(rule) => rule,
                Err(e) => { warnings.push(format!("{uid}: invalid RRULE: {e}")); continue; }
            };
            let dt = base.utc.with_timezone(&rrule::Tz::from(base.zone));
            let rule = match rule.validate(dt) {
                Ok(rule) => rule,
                Err(e) => { warnings.push(format!("{uid}: invalid RRULE: {e}")); continue; }
            };
            let lower_bound = start.checked_sub_signed(Duration::seconds(1)).unwrap_or(start);
            let result = RRuleSet::new(dt).rrule(rule)
                .after(lower_bound.with_timezone(&rrule::Tz::UTC))
                .before(end.with_timezone(&rrule::Tz::UTC)).all(MAX_OCCURRENCES as u16);
            if result.limited { warnings.push(format!("{uid}: recurrence expansion limit reached; results may be incomplete")); }
            instances.extend(result.dates.into_iter().map(|d| d.with_timezone(&Utc)));
        }
        if base.utc >= start && base.utc < end { instances.insert(base.utc); }
        for date in &master.rdates { if date.utc >= start && date.utc < end { instances.insert(date.utc); } }
        for date in &master.exdates { instances.remove(&date.utc); }
        // Overrides moved into the window must be considered even when their original
        // identity is outside it; overrides moved out suppress their original slot.
        instances.extend(overrides.keys().copied());
        for original in instances {
            if occurrences.len() >= MAX_OCCURRENCES { break; }
            let (event, actual) = if let Some(override_event) = overrides.get(&original) {
                if override_event.identity.as_ref().is_some_and(|id| id.date_only != base.date_only) {
                    warnings.push(format!("{uid}: override RECURRENCE-ID VALUE type differs from DTSTART"));
                    continue;
                }
                let fallback = Moment { utc: original, zone: base.zone, date_only: base.date_only };
                (override_event, override_event.start.clone().unwrap_or(fallback))
            } else {
                (&master, Moment { utc: original, zone: base.zone, date_only: base.date_only })
            };
            if actual.utc < start || actual.utc >= end { continue; }
            let identity = if recurring { utc_string(original) } else { "single".to_owned() };
            if let Some(item) = output(event, &actual, identity, master.summary.as_deref(), &mut warnings) { occurrences.push(item); }
        }
        if occurrences.len() >= MAX_OCCURRENCES { warnings.push("overall occurrence limit reached; results may be incomplete".into()); break; }
    }
    occurrences.sort_by(|a, b| (&a.start_utc, &a.uid, &a.recurrence_id).cmp(&(&b.start_utc, &b.uid, &b.recurrence_id)));
    Ok(ImportReport { occurrences, warnings })
}
