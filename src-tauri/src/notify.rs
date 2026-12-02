//! Desktop notifications: reminders for timed tasks and schedule items with `notify: true`,
//! and check summaries.

use std::time::Duration;

use chrono::{DateTime, Datelike, Local, NaiveDate, NaiveTime, TimeZone};
use tauri::{Emitter, Manager};
use tauri_plugin_notification::NotificationExt;

use crate::scheduler;
use crate::store::{now_ms, ScheduleItem, Store, Suggestion, Task};

/// A reminder missed while the computer was off still shows if it is at most this late.
const LATE_MS: i64 = 12 * 60 * 60 * 1000;
/// Reminders later than this say they are late.
const ON_TIME_MS: i64 = 90 * 1000;
/// How long to remember which reminders were already shown.
const KEEP_MS: i64 = 45 * 24 * 60 * 60 * 1000;
/// Most items listed in a check-summary notification.
const CHECK_NOTICE_LINES: usize = 6;

/// A plain desktop notification.
pub fn show(app: &tauri::AppHandle, title: &str, body: &str) {
    let _ = app.notification().builder().title(title).body(body).show();
}

/// Title and body summarising what a check found, or `None` if it found nothing.
pub fn check_summary(items: &[Suggestion]) -> Option<(String, String)> {
    if items.is_empty() {
        return None;
    }
    let adds = items
        .iter()
        .filter(|s| s.action == "add_task" || s.action == "add_event")
        .count();
    let updates = items
        .iter()
        .filter(|s| s.action == "update_task" || s.action == "update_event")
        .count();
    let other = items.len().saturating_sub(adds + updates);

    let mut parts = Vec::new();
    if adds > 0 {
        parts.push(format!("{adds} new"));
    }
    if updates > 0 {
        parts.push(format!("{updates} updated"));
    }
    if other > 0 {
        parts.push(format!("{other} other"));
    }
    let title = format!("Agenda: {}", parts.join(", "));

    let mut lines: Vec<String> = items
        .iter()
        .take(CHECK_NOTICE_LINES)
        .map(|s| {
            let t = s.payload["title"].as_str().unwrap_or("Item");
            format!("• {t} ({})", s.source_label)
        })
        .collect();
    if items.len() > CHECK_NOTICE_LINES {
        lines.push(format!("+{} more", items.len() - CHECK_NOTICE_LINES));
    }
    Some((title, lines.join("\n")))
}

/// Check-summary notification. On Linux it has Review and (when everything can be applied)
/// Approve all buttons; elsewhere it is a plain notification.
pub fn check_notice(app: &tauri::AppHandle, title: &str, body: &str, can_apply: bool) {
    #[cfg(target_os = "linux")]
    {
        let app = app.clone();
        let (title, body) = (title.to_string(), body.to_string());
        std::thread::spawn(move || {
            let mut n = notify_rust::Notification::new();
            n.summary(&title).body(&body);
            n.action("review", "Review");
            if can_apply {
                n.action("apply", "Approve all");
            }
            match n.show() {
                Ok(handle) => handle.wait_for_action(|a| match a {
                    "review" => {
                        crate::show_main(&app);
                        let _ = app.emit("open-review", ());
                    }
                    "apply" => {
                        let _ = app.emit("review-apply-all", ());
                    }
                    _ => {}
                }),
                Err(_) => show(&app, &title, &body),
            }
        });
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = can_apply;
        show(app, title, body);
    }
}

fn weekday_short(d: NaiveDate) -> &'static str {
    match d.weekday() {
        chrono::Weekday::Mon => "Mon",
        chrono::Weekday::Tue => "Tue",
        chrono::Weekday::Wed => "Wed",
        chrono::Weekday::Thu => "Thu",
        chrono::Weekday::Fri => "Fri",
        chrono::Weekday::Sat => "Sat",
        chrono::Weekday::Sun => "Sun",
    }
}

/// When a reminder at `hm` on `date` was due, and whether it is late, if it is due now and
/// not more than `LATE_MS` ago.
fn due_item_ms<Tz: TimeZone>(
    tz: &Tz,
    date: NaiveDate,
    hm: &str,
    now_ms: i64,
) -> Option<(i64, bool)> {
    let t = NaiveTime::parse_from_str(hm.trim(), "%H:%M").ok()?;
    let at = scheduler::resolve(tz, date.and_time(t))?.timestamp_millis();
    if at <= now_ms && now_ms - at <= LATE_MS {
        Some((at, now_ms - at > ON_TIME_MS))
    } else {
        None
    }
}

/// Reminders due now that have not been shown: `(key, title, body)` for each.
pub fn collect_due<Tz: TimeZone>(
    tz: &Tz,
    tasks: &[Task],
    schedule: &[ScheduleItem],
    now: &DateTime<Tz>,
    was_fired: &dyn Fn(&str) -> bool,
) -> Vec<(String, String, String)> {
    let today = now.date_naive();
    let yesterday = today - chrono::Duration::days(1);
    let now_ms = now.timestamp_millis();
    let mut out = Vec::new();

    for t in tasks {
        if t.completed || !t.notify {
            continue;
        }
        let (Some(d_str), Some(hm)) = (&t.due_date, &t.start_time) else {
            continue;
        };
        if hm.trim().is_empty() {
            continue;
        }
        for d in [yesterday, today] {
            if !crate::store::date_matches_repeat(d_str, t.repeat_rule.as_deref(), d) {
                continue;
            }
            if let Some((_at, missed)) = due_item_ms(tz, d, hm, now_ms) {
                let key = format!("task:{}:{}:{hm}", t.id, d.format("%Y-%m-%d"));
                if !was_fired(&key) {
                    let title = if missed {
                        format!("Missed: {}", t.title)
                    } else {
                        t.title.clone()
                    };
                    out.push((key, title, format!("Scheduled for {hm}")));
                }
            }
        }
    }

    for s in schedule {
        if !s.notify || s.start_time.trim().is_empty() {
            continue;
        }
        let dates_to_check: Vec<NaiveDate> = if let Some(d_str) = &s.date {
            [yesterday, today]
                .into_iter()
                .filter(|d| crate::store::date_matches_repeat(d_str, s.repeat_rule.as_deref(), *d))
                .collect()
        } else if let Some(wds) = &s.weekdays {
            [yesterday, today]
                .into_iter()
                .filter(|d| {
                    wds.iter()
                        .any(|w| w.eq_ignore_ascii_case(weekday_short(*d)))
                })
                .collect()
        } else {
            vec![]
        };

        for d in dates_to_check {
            if let Some((_at, missed)) = due_item_ms(tz, d, &s.start_time, now_ms) {
                let key = format!("sch:{}:{}:{}", s.id, d.format("%Y-%m-%d"), s.start_time);
                if !was_fired(&key) {
                    let title = if missed {
                        format!("Missed: {}", s.title)
                    } else {
                        s.title.clone()
                    };
                    out.push((key, title, format!("{} – {}", s.start_time, s.end_time)));
                }
            }
        }
    }
    out
}

/// Shows due reminders, remembers them, and forgets old ones.
pub fn tick(app: &tauri::AppHandle) {
    let store = app.state::<Store>();
    let now = Local::now();
    let tasks = store.tasks_list().unwrap_or_default();
    let schedule = store.schedule_list().unwrap_or_default();
    let due = collect_due(&Local, &tasks, &schedule, &now, &|k| {
        store.was_fired(k).unwrap_or(true)
    });
    if due.is_empty() {
        return;
    }
    let ts = now_ms();
    for (key, title, body) in &due {
        let _ = store.mark_fired(key, ts);
        show(app, title, body);
    }
    let _ = store.prune_fired(ts - KEEP_MS);
    let _ = app.emit("notifications-fired", due.len());
}

/// Background thread that checks for reminders every minute.
pub fn start(app: &tauri::AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || loop {
        tick(&app);
        std::thread::sleep(Duration::from_secs(60));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono_tz::America::Chicago;

    #[test]
    fn timed_notify_task_and_schedule_fire_once() {
        let now = Chicago
            .with_ymd_and_hms(2026, 12, 1, 9, 0, 30)
            .earliest()
            .unwrap();
        let tasks = vec![Task {
            id: "t1".into(),
            title: "Turn in lab".into(),
            due_date: Some("2026-12-01".into()),
            start_time: Some("09:00".into()),
            duration_min: None,
            group_id: None,
            repeat_rule: None,
            notify: true,
            notes: None,
            completed: false,
            completed_at: None,
            source_key: None,
            created_at: 0,
            updated_at: 0,
        }];
        let sch = vec![ScheduleItem {
            id: "s1".into(),
            title: "Calc II".into(),
            kind: "class".into(),
            group_id: None,
            date: None,
            weekdays: Some(vec!["Tue".into()]),
            start_time: "08:50".into(),
            end_time: "10:05".into(),
            repeat_rule: None,
            notify: true,
            notes: None,
            source_key: None,
            created_at: 0,
            updated_at: 0,
        }];
        let due = collect_due(&Chicago, &tasks, &sch, &now, &|_| false);
        assert_eq!(due.len(), 2);
        assert_eq!(due[0].1, "Turn in lab");
        assert!(due[1].1.starts_with("Missed: Calc II"));
    }
}
