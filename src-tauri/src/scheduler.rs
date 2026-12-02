//! Check scheduler: runs feeds, IMAP email, and AI extraction on schedule or manually.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

use chrono::{DateTime, Local, NaiveDateTime, NaiveTime, TimeZone};
use serde_json::{json, Value};
use tauri::{Emitter, Manager};

use crate::secrets::Secrets;
use crate::store::{now_ms, Store, Suggestion};

static RUNNING: AtomicBool = AtomicBool::new(false);
static INCOMING: AtomicU32 = AtomicU32::new(0);

pub(crate) struct Lock;

impl Lock {
    /// Claims the single check slot; `None` while another check is running.
    pub(crate) fn take() -> Option<Lock> {
        (!RUNNING.swap(true, Ordering::SeqCst)).then_some(Lock)
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        RUNNING.store(false, Ordering::SeqCst);
    }
}

/// Settings key holding `{ times, threshold }`.
const SETTINGS_KEY: &str = "checks";
/// No scheduled checks until the user picks times in Settings.
pub const DEFAULT_TIMES: [&str; 0] = [];
/// Run an extra check once this many new emails have arrived since the last one.
pub const DEFAULT_THRESHOLD: u32 = 10;
const MAX_THRESHOLD: u32 = 500;
/// A missed check (computer asleep or off) still runs if it was due within this window.
const CATCH_UP_MS: i64 = 12 * 60 * 60 * 1000;
/// A check this close to its time counts as on schedule rather than a catch-up.
const ON_TIME_MS: i64 = 2 * 60 * 1000;
/// How often the background thread looks for a due check.
const TICK: Duration = Duration::from_secs(20);
/// Most check times a day the user can set.
const MAX_TIMES: usize = 12;
const LOG_SHOWN: i64 = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Scheduled,
    CatchUp,
    Manual,
    NewItems,
}

impl Kind {
    fn as_str(self) -> &'static str {
        match self {
            Kind::Scheduled => "scheduled",
            Kind::CatchUp => "catch-up",
            Kind::Manual => "manual",
            Kind::NewItems => "new items",
        }
    }
}

fn parse_hm(s: &str) -> Option<NaiveTime> {
    let (h, m) = s.split_once(':')?;
    if h.is_empty() || h.len() > 2 || m.len() != 2 {
        return None;
    }
    NaiveTime::from_hms_opt(h.parse().ok()?, m.parse().ok()?, 0)
}

/// Sorts, de-duplicates and normalises `HH:MM` times. `None` if any is invalid or there are
/// more than `MAX_TIMES`.
pub fn clean_times(times: &[String]) -> Option<Vec<String>> {
    let mut parsed = times
        .iter()
        .map(|t| parse_hm(t.trim()))
        .collect::<Option<Vec<_>>>()?;
    parsed.sort();
    parsed.dedup();
    if parsed.len() > MAX_TIMES {
        return None;
    }
    Some(
        parsed
            .iter()
            .map(|t| t.format("%H:%M").to_string())
            .collect(),
    )
}

/// Local wall time to an instant. A time skipped by a daylight-saving jump moves an hour later.
pub(crate) fn resolve<Tz: TimeZone>(tz: &Tz, naive: NaiveDateTime) -> Option<DateTime<Tz>> {
    tz.from_local_datetime(&naive).earliest().or_else(|| {
        tz.from_local_datetime(&(naive + chrono::Duration::hours(1)))
            .earliest()
    })
}

/// Every check moment from yesterday to two days ahead, in order.
fn moments<Tz: TimeZone>(tz: &Tz, times: &[NaiveTime], now: &DateTime<Tz>) -> Vec<DateTime<Tz>> {
    let today = now.date_naive();
    let mut out: Vec<DateTime<Tz>> = (-1..=2)
        .filter_map(|d| today.checked_add_signed(chrono::Duration::days(d)))
        .flat_map(|day| {
            times
                .iter()
                .filter_map(move |t| resolve(tz, day.and_time(*t)))
        })
        .collect();
    out.sort();
    out
}

/// The most recent check moment at or before `now`.
fn last_due<Tz: TimeZone>(
    tz: &Tz,
    times: &[NaiveTime],
    now: &DateTime<Tz>,
) -> Option<DateTime<Tz>> {
    moments(tz, times, now).into_iter().rfind(|m| m <= now)
}

/// The next check moment after `now`.
pub fn next_run<Tz: TimeZone>(
    tz: &Tz,
    times: &[NaiveTime],
    now: &DateTime<Tz>,
) -> Option<DateTime<Tz>> {
    moments(tz, times, now).into_iter().find(|m| m > now)
}

/// Whether a scheduled check should run now: the latest check time has passed, no check has
/// started since, and it is not older than `CATCH_UP_MS`.
pub fn due<Tz: TimeZone>(
    tz: &Tz,
    times: &[NaiveTime],
    last_start_ms: Option<i64>,
    now: &DateTime<Tz>,
) -> Option<Kind> {
    let at = last_due(tz, times, now)?.timestamp_millis();
    let now_ms = now.timestamp_millis();
    if now_ms - at > CATCH_UP_MS || last_start_ms.is_some_and(|l| l >= at) {
        return None;
    }
    Some(if now_ms - at <= ON_TIME_MS {
        Kind::Scheduled
    } else {
        Kind::CatchUp
    })
}

fn settings(store: &Store) -> Value {
    store
        .setting_get(SETTINGS_KEY)
        .ok()
        .flatten()
        .unwrap_or_else(|| json!({}))
}

/// The new-email threshold from settings, clamped to a sane range.
fn threshold_setting(store: &Store) -> u32 {
    settings(store)["threshold"]
        .as_u64()
        .map(|n| (n as u32).clamp(1, MAX_THRESHOLD))
        .unwrap_or(DEFAULT_THRESHOLD)
}

/// Counts emails that arrived since the last check (reported by the mail watcher).
pub fn note_incoming(n: u32) {
    INCOMING.fetch_add(n, Ordering::SeqCst);
}

/// Whether enough new emails have arrived to justify an extra check.
pub fn extra_due(incoming: u32, threshold: u32) -> bool {
    threshold > 0 && incoming >= threshold
}

/// The user's check times from settings, or the defaults.
fn times_setting(store: &Store) -> Vec<String> {
    Some(settings(store))
        .and_then(|v| serde_json::from_value::<Vec<String>>(v["times"].clone()).ok())
        .and_then(|t| clean_times(&t))
        .unwrap_or_else(|| DEFAULT_TIMES.iter().map(|s| s.to_string()).collect())
}

fn parsed(times: &[String]) -> Vec<NaiveTime> {
    times.iter().filter_map(|t| parse_hm(t)).collect()
}

/// Runs one check (email, AI extraction of new mail, then calendar feeds) and records it. Returns `false` if
/// another check was already running.
fn run_check(app: &tauri::AppHandle, kind: Kind) -> bool {
    let Some(lock) = Lock::take() else {
        return false;
    };
    let store = app.state::<Store>();
    let secrets = app.state::<Secrets>();
    INCOMING.store(0, Ordering::SeqCst);

    let id = store.run_start(kind.as_str(), now_ms()).ok();
    let mut actions: Vec<String> = Vec::new();
    let mut errors: Vec<String> = Vec::new();
    let mut found: Vec<Suggestion> = Vec::new();

    if let Some(line) = crate::mail::check_step(&store, &secrets) {
        actions.push(line);
    }

    if crate::ai::is_ready(&store, &secrets) {
        match crate::pipeline::run(&store, &secrets) {
            Ok((list, _tokens)) => {
                if !list.is_empty() {
                    actions.push(format!(
                        "email: {} suggestion{}",
                        list.len(),
                        if list.len() == 1 { "" } else { "s" }
                    ));
                }
                found.extend(list);
            }
            Err(e) => errors.push(format!("email: {e}")),
        }
    }

    let (feed_found, feed_line) = crate::feeds::check_step(&store, &secrets);
    if let Some(line) = feed_line {
        actions.push(line);
    }
    found.extend(feed_found);

    let reconnect = crate::mail::reconnect_notices(&store);
    if !reconnect.is_empty() {
        crate::notify::show(
            app,
            "Reconnect needed",
            &format!(
                "{} can't be read until you update the app password (Settings → Email).",
                reconnect.join(", ")
            ),
        );
    }

    if let Some((title, body)) = crate::notify::check_summary(&found) {
        crate::notify::check_notice(app, &title, &body, !found.is_empty());
    }

    let summary = (!actions.is_empty()).then(|| actions.join(" · "));
    let err = (!errors.is_empty()).then(|| errors.join("; "));
    if let Some(id) = id {
        let _ = store.run_end(id, now_ms(), summary.as_deref(), err.as_deref());
    }
    drop(lock);
    let _ = app.emit("check-finished", err);
    true
}

/// Starts a manual check on a background thread. `false` if one is already running.
pub fn check_now(app: &tauri::AppHandle) -> bool {
    if RUNNING.load(Ordering::SeqCst) {
        return false;
    }
    let app = app.clone();
    std::thread::spawn(move || run_check(&app, Kind::Manual));
    true
}

/// Background thread that runs scheduled, catch-up and new-email checks.
pub fn start(app: &tauri::AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || loop {
        let kind = {
            let store = app.state::<Store>();
            let times = parsed(&times_setting(&store));
            let last = store.last_run_start().ok().flatten();
            due(&Local, &times, last, &Local::now()).or_else(|| {
                (!times.is_empty()
                    && extra_due(INCOMING.load(Ordering::SeqCst), threshold_setting(&store)))
                .then_some(Kind::NewItems)
            })
        };
        if let Some(kind) = kind {
            run_check(&app, kind);
        }
        std::thread::sleep(TICK);
    });
}

#[tauri::command]
pub fn checks_status(store: tauri::State<'_, Store>) -> Result<Value, String> {
    let times = times_setting(&store);
    let next = next_run(&Local, &parsed(&times), &Local::now()).map(|d| d.timestamp_millis());
    let runs = store.runs_recent(LOG_SHOWN).map_err(|e| e.to_string())?;
    Ok(json!({
        "times": times,
        "next": next,
        "threshold": threshold_setting(&store),
        "incoming": INCOMING.load(Ordering::SeqCst),
        "running": RUNNING.load(Ordering::SeqCst),
        "runs": runs,
    }))
}

/// The saved automatic check times (HH:MM).
pub fn check_times(store: &Store) -> Vec<String> {
    times_setting(store)
}

/// Validates and saves the user's check times.
pub fn set_check_times(store: &Store, times: &[String]) -> Result<Vec<String>, String> {
    let clean = clean_times(times).ok_or("Times must look like 08:00, at most 12.")?;
    let mut v = settings(store);
    v["times"] = json!(clean);
    store
        .setting_set(SETTINGS_KEY, &v)
        .map_err(|e| e.to_string())?;
    Ok(clean)
}

#[tauri::command]
pub fn checks_set_times(
    store: tauri::State<'_, Store>,
    times: Vec<String>,
) -> Result<Vec<String>, String> {
    set_check_times(&store, &times)
}

#[tauri::command]
pub fn checks_set_threshold(store: tauri::State<'_, Store>, threshold: u32) -> Result<u32, String> {
    if !(1..=MAX_THRESHOLD).contains(&threshold) {
        return Err(format!("Pick a number from 1 to {MAX_THRESHOLD}."));
    }
    let mut v = settings(&store);
    v["threshold"] = json!(threshold);
    store
        .setting_set(SETTINGS_KEY, &v)
        .map_err(|e| e.to_string())?;
    Ok(threshold)
}

#[tauri::command]
pub fn checks_run(app: tauri::AppHandle) -> bool {
    check_now(&app)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono_tz::America::Chicago;

    fn t(s: &str) -> NaiveTime {
        parse_hm(s).unwrap()
    }
    fn at(y: i32, mo: u32, d: u32, h: u32, mi: u32) -> DateTime<chrono_tz::Tz> {
        Chicago
            .with_ymd_and_hms(y, mo, d, h, mi, 0)
            .earliest()
            .unwrap()
    }
    fn defaults() -> Vec<NaiveTime> {
        ["07:00", "10:00", "13:00", "16:00", "20:00"]
            .iter()
            .map(|s| t(s))
            .collect()
    }

    #[test]
    fn times_are_validated_and_sorted() {
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            clean_times(&v(&["13:00", "7:05", "13:00"])),
            Some(v(&["07:05", "13:00"]))
        );
        assert_eq!(clean_times(&v(&["25:00"])), None);
        assert_eq!(clean_times(&[]), Some(vec![]));
    }

    #[test]
    fn next_run_keeps_local_time_across_dst() {
        let before = at(2027, 3, 13, 21, 0);
        let next = next_run(&Chicago, &defaults(), &before).unwrap();
        assert_eq!(
            next.format("%Y-%m-%d %H:%M %z").to_string(),
            "2027-03-14 07:00 -0500"
        );
    }

    #[test]
    fn no_automatic_checks_by_default() {
        let store = Store::open_in_memory().unwrap();
        assert!(times_setting(&store).is_empty());
        assert_eq!(threshold_setting(&store), 10);
        assert_eq!(due(&Chicago, &[], None, &at(2026, 11, 10, 10, 0)), None);
    }

    #[test]
    fn many_new_items_call_for_an_extra_check() {
        assert!(!extra_due(9, 10));
        assert!(extra_due(10, 10));
        assert!(!extra_due(25, 0));
    }
}
