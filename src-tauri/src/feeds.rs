//! Calendar feeds (.ics links from Canvas, Blackboard, Google Calendar, etc.).
//!
//! Links are stored only in the OS credential store (`secrets::feed_key`).
//! A check turns feed entries into Review suggestions: timed entries and all-day happenings become
//! events, all-day deadlines become tasks, and "A Day"/"B Day" style entries become day tags.

use std::io::Read;
use std::time::Duration;

use chrono::NaiveDate;
use rusqlite::params;
use serde_json::{json, Value};

use crate::ics::Event;
use crate::pipeline::same_task;
use crate::secrets::{feed_key, Secrets};
use crate::store::{gen_id, now_ms, ScheduleItem, Store, Suggestion, Task};

/// Feed entries further ahead than this are ignored.
const WINDOW_DAYS: i64 = 42;
/// Largest feed download accepted.
const MAX_BYTES: u64 = 5_000_000;

/// Accepts `webcal://` (rewritten to https) and http(s) links; rejects anything else.
pub fn normalize_link(link: &str) -> Result<String, String> {
    let l = link.trim();
    let l = l
        .strip_prefix("webcal://")
        .map(|r| format!("https://{r}"))
        .unwrap_or_else(|| l.to_string());
    if !(l.starts_with("https://") || l.starts_with("http://")) || l.contains(char::is_whitespace) {
        return Err("Paste the calendar's link (starting with https:// or webcal://).".into());
    }
    Ok(l)
}

/// Splits a trailing course tag off a title: "Essay 2 [ENGL 1301]" becomes ("Essay 2", "ENGL 1301").
pub fn split_course(summary: &str) -> (String, String) {
    let s = summary.trim();
    if let (Some(open), true) = (s.rfind('['), s.ends_with(']')) {
        let course = s[open + 1..s.len() - 1].trim().to_string();
        let title = s[..open]
            .trim()
            .trim_end_matches(['-', ':'])
            .trim()
            .to_string();
        if !title.is_empty() && !course.is_empty() {
            return (title, course);
        }
    }
    (s.to_string(), String::new())
}

/// End time for an event with no end: an hour later, but never past 23:59.
fn add_60_min(hhmm: &str) -> String {
    let parts: Vec<&str> = hhmm.split(':').collect();
    if parts.len() == 2 {
        if let (Ok(h), Ok(m)) = (parts[0].parse::<u32>(), parts[1].parse::<u32>()) {
            let total = (h * 60 + m + 60).min(23 * 60 + 59);
            return format!("{:02}:{:02}", total / 60, total % 60);
        }
    }
    "10:00".into()
}

impl Store {
    /// Every feed's label and status. The link itself stays in the credential store.
    pub fn feeds_all(&self) -> rusqlite::Result<Vec<Value>> {
        self.with_conn(|c| {
            let mut st = c.prepare(
                "SELECT id, label, enabled, last_check, last_error, first_synced, group_id FROM feeds ORDER BY created_at",
            )?;
            let rows = st.query_map([], |r| {
                Ok(json!({
                    "id": r.get::<_, String>(0)?,
                    "label": r.get::<_, String>(1)?,
                    "enabled": r.get::<_, i64>(2)? != 0,
                    "lastCheck": r.get::<_, Option<i64>>(3)?,
                    "lastError": r.get::<_, Option<String>>(4)?,
                    "syncedOnce": r.get::<_, i64>(5)? != 0,
                    "groupId": r.get::<_, Option<String>>(6)?,
                }))
            })?;
            rows.collect()
        })
    }

    /// Records the outcome of fetching a feed.
    fn feed_checked(&self, id: &str, error: Option<&str>) -> rusqlite::Result<()> {
        self.with_conn(|c| {
            c.execute(
                "UPDATE feeds
                 SET last_check = ?2,
                     last_error = ?3,
                     first_synced = CASE WHEN ?3 IS NULL THEN 1 ELSE first_synced END
                 WHERE id = ?1",
                params![id, now_ms(), error],
            )?;
            Ok(())
        })
    }
}

/// Downloads a feed, with a timeout and a size cap, and a readable message on failure.
pub fn fetch(link: &str) -> Result<String, String> {
    let r = ureq::get(link)
        .timeout(Duration::from_secs(30))
        .call()
        .map_err(|e| match e {
            ureq::Error::Status(code, _) => format!(
                "The calendar link returned HTTP {code}; copy it again from your calendar settings."
            ),
            other => format!("Couldn't reach the calendar: {other}"),
        })?;
    let mut body = String::new();
    r.into_reader()
        .take(MAX_BYTES)
        .read_to_string(&mut body)
        .map_err(|e| e.to_string())?;
    if !body.contains("BEGIN:VCALENDAR") {
        return Err("That link didn't return an .ics calendar.".into());
    }
    Ok(body)
}

#[allow(clippy::too_many_arguments)]
/// "A Day", "B day", "Day 2": a label for the whole day (a tag), not an event.
pub fn is_day_tag(title: &str) -> bool {
    let t = title.trim().to_lowercase();
    let words: Vec<&str> = t.split_whitespace().collect();
    match words.as_slice() {
        [x, "day"] | ["day", x] => x.len() <= 2 && x.chars().all(|c| c.is_ascii_alphanumeric()),
        _ => false,
    }
}

/// All-day feed entries are events ("Winter Break", "Picture Retakes") unless they read like
/// something to hand in, or carry a Canvas-style `[Course]` tag.
pub fn is_deadline(title: &str, course: &str) -> bool {
    if !course.is_empty() {
        return true;
    }
    let t = title.to_lowercase();
    let words: Vec<&str> = t.split(|c: char| !c.is_alphanumeric()).collect();
    [
        "due",
        "deadline",
        "submit",
        "assignment",
        "homework",
        "hw",
        "quiz",
        "essay",
        "worksheet",
        "project",
    ]
    .iter()
    .any(|w| words.contains(w))
        || t.contains("turn in")
}

#[allow(clippy::too_many_arguments)]
pub fn plan_feed(
    feed_id: &str,
    label: &str,
    group: Option<&str>,
    events: &[Event],
    today: NaiveDate,
    tasks: &[Task],
    schedule: &[ScheduleItem],
    earlier: &[Suggestion],
) -> Vec<Suggestion> {
    let last = today + chrono::Duration::days(WINDOW_DAYS);
    let mut out = Vec::new();
    let now = now_ms();

    for (idx, e) in events
        .iter()
        .filter(|e| e.date >= today && e.date <= last)
        .enumerate()
    {
        let key = format!(
            "{feed_id}|{}",
            if e.uid.is_empty() {
                format!("{}|{}", e.title, e.date)
            } else {
                e.uid.clone()
            }
        );
        let (title, course) = split_course(&e.title);
        // A Canvas-style [Course] wins; otherwise everything takes the feed's group.
        let group_name: Value = if !course.is_empty() {
            json!(course)
        } else {
            group.map(|g| json!(g)).unwrap_or(Value::Null)
        };
        let date_str = e.date.format("%Y-%m-%d").to_string();
        let evidence = Some(match &e.start_time {
            Some(st) => format!("{} at {st} on {label}", e.date.format("%a %b %-d")),
            None => format!("{} on {label}", e.date.format("%a %b %-d")),
        });

        if e.start_time.is_some() || !is_deadline(&title, &course) {
            let (st, et) = match &e.start_time {
                Some(st) => (
                    st.clone(),
                    e.end_time.clone().unwrap_or_else(|| add_60_min(st)),
                ),
                None => (String::new(), String::new()),
            };
            let st = &st;
            let kind = if e.start_time.is_none() && is_day_tag(&title) {
                "tag"
            } else {
                "event"
            };
            let payload = json!({
                "title": title,
                "kind": kind,
                "date": date_str,
                "startTime": st,
                "endTime": et,
                "groupName": group_name,
                "notes": e.notes,
                "srcKey": key,
            });
            if let Some(existing) = schedule
                .iter()
                .find(|s| s.source_key.as_deref() == Some(key.as_str()))
            {
                if existing.title == title
                    && existing.date.as_deref() == Some(date_str.as_str())
                    && existing.start_time == *st
                    && existing.end_time == et
                {
                    continue;
                }
                if earlier.iter().any(|s| {
                    s.action == "update_event"
                        && s.payload["srcKey"] == key.as_str()
                        && s.payload["date"] == date_str.as_str()
                        && s.payload["startTime"] == st.as_str()
                        && s.payload["title"] == title.as_str()
                }) {
                    continue;
                }
                out.push(Suggestion {
                    id: format!("fd_{now}_{idx}"),
                    source: "feed".into(),
                    source_label: label.to_string(),
                    source_url: None,
                    action: "update_event".into(),
                    target_id: Some(existing.id.clone()),
                    payload,
                    evidence,
                    confidence: 1.0,
                    state: "pending".into(),
                    created_at: now,
                });
                continue;
            }
            if earlier.iter().any(|s| {
                s.payload["srcKey"] == key.as_str()
                    && s.payload["date"] == date_str.as_str()
                    && s.payload["startTime"] == st.as_str()
                    && s.payload["title"] == title.as_str()
            }) {
                continue;
            }
            if schedule.iter().any(|s| {
                s.date.as_deref() == Some(date_str.as_str())
                    && s.start_time == *st
                    && crate::pipeline::norm_title(&s.title) == crate::pipeline::norm_title(&title)
            }) {
                continue;
            }
            out.push(Suggestion {
                id: format!("fd_{now}_{idx}"),
                source: "feed".into(),
                source_label: label.to_string(),
                source_url: None,
                action: "add_event".into(),
                target_id: None,
                payload,
                evidence,
                confidence: 1.0,
                state: "pending".into(),
                created_at: now,
            });
        } else {
            let payload = json!({
                "title": title,
                "dueDate": date_str,
                "groupName": group_name,
                "notes": e.notes,
                "srcKey": key,
            });
            if let Some(existing) = tasks
                .iter()
                .find(|t| t.source_key.as_deref() == Some(key.as_str()))
            {
                if existing.completed
                    || (existing.title == title
                        && existing.due_date.as_deref() == Some(date_str.as_str()))
                {
                    continue;
                }
                if earlier.iter().any(|s| {
                    s.action == "update_task"
                        && s.payload["srcKey"] == key.as_str()
                        && s.payload["dueDate"] == date_str.as_str()
                        && s.payload["title"] == title.as_str()
                }) {
                    continue;
                }
                out.push(Suggestion {
                    id: format!("fd_{now}_{idx}"),
                    source: "feed".into(),
                    source_label: label.to_string(),
                    source_url: None,
                    action: "update_task".into(),
                    target_id: Some(existing.id.clone()),
                    payload,
                    evidence,
                    confidence: 1.0,
                    state: "pending".into(),
                    created_at: now,
                });
                continue;
            }
            if earlier.iter().any(|s| {
                s.payload["srcKey"] == key.as_str()
                    && s.payload["dueDate"] == date_str.as_str()
                    && s.payload["title"] == title.as_str()
            }) {
                continue;
            }
            if tasks
                .iter()
                .any(|t| same_task(&title, Some(&date_str), &t.title, t.due_date.as_deref()))
            {
                continue;
            }
            out.push(Suggestion {
                id: format!("fd_{now}_{idx}"),
                source: "feed".into(),
                source_label: label.to_string(),
                source_url: None,
                action: "add_task".into(),
                target_id: None,
                payload,
                evidence,
                confidence: 1.0,
                state: "pending".into(),
                created_at: now,
            });
        }
    }
    out
}

/// The feeds part of a check: fetches every enabled feed and turns new or changed entries into
/// suggestions. Returns them with a one-line summary for the check log.
pub fn check_step(store: &Store, secrets: &Secrets) -> (Vec<Suggestion>, Option<String>) {
    let feeds: Vec<Value> = store
        .feeds_all()
        .unwrap_or_default()
        .into_iter()
        .filter(|f| f["enabled"] == true)
        .collect();
    if feeds.is_empty() {
        return (vec![], None);
    }
    let tasks = store.tasks_list().unwrap_or_default();
    let schedule = store.schedule_list().unwrap_or_default();
    let groups = store.groups_list().unwrap_or_default();
    let earlier: Vec<Suggestion> = store
        .suggestions_list(None)
        .unwrap_or_default()
        .into_iter()
        .filter(|s| s.source == "feed" || s.source == "email" || s.source == "import")
        .collect();
    let today = crate::mail::today();
    let mut notify = Vec::new();
    let (mut n, mut failed) = (0usize, 0usize);

    for f in &feeds {
        let id = f["id"].as_str().unwrap_or("");
        let label = f["label"].as_str().unwrap_or("");
        let group = f["groupId"]
            .as_str()
            .and_then(|g| groups.iter().find(|x| x.id == g))
            .map(|g| g.name.as_str());
        let r = (|| {
            let link = secrets
                .0
                .get(&feed_key(id))?
                .ok_or("Calendar link missing; remove the feed and add it again.")?;
            let events = crate::ics::events(&fetch(&link)?);
            Ok::<_, String>(plan_feed(
                id, label, group, &events, today, &tasks, &schedule, &earlier,
            ))
        })();

        match r {
            Ok(list) => {
                let _ = store.feed_checked(id, None);
                let pending = store.suggestions_list(Some("pending")).unwrap_or_default();
                let moved: Vec<String> = pending
                    .into_iter()
                    .filter(|s| {
                        (s.action == "add_task" || s.action == "add_event")
                            && list
                                .iter()
                                .any(|it| it.payload["srcKey"] == s.payload["srcKey"])
                    })
                    .map(|s| s.id)
                    .collect();
                if !moved.is_empty() {
                    let _ = store.suggestions_set_state(&moved, "replaced");
                }
                let _ = store.suggestions_add(&list);
                n += list.len();
                if f["syncedOnce"] == true {
                    notify.extend(list);
                }
            }
            Err(e) => {
                failed += 1;
                let _ = store.feed_checked(id, Some(&e));
            }
        }
    }

    let summary = format!(
        "feeds: {n} suggestion{}{}",
        if n == 1 { "" } else { "s" },
        if failed > 0 {
            format!(", {failed} failed")
        } else {
            String::new()
        }
    );
    (notify, Some(summary))
}

#[tauri::command]
pub fn feeds_list(store: tauri::State<'_, Store>) -> Result<Vec<Value>, String> {
    store.feeds_all().map_err(|e| e.to_string())
}

/// Saves a feed: the link goes to the credential store, the label to the database.
pub fn add_feed(
    store: &Store,
    secrets: &Secrets,
    label: &str,
    link: &str,
    group_id: Option<&str>,
) -> Result<Value, String> {
    let url = normalize_link(link)?;
    let label = label.trim().to_string();
    let label = if label.is_empty() {
        "Calendar feed".into()
    } else {
        label
    };
    let id = gen_id("fd");
    secrets.0.set(&feed_key(&id), &url)?;
    let res = store.with_conn(|c| {
        c.execute(
            "INSERT INTO feeds (id, label, enabled, first_synced, created_at, group_id) VALUES (?1, ?2, 1, 0, ?3, ?4)",
            params![id, label, now_ms(), group_id.filter(|g| !g.is_empty())],
        )
    });
    if let Err(e) = res {
        let _ = secrets.0.delete(&feed_key(&id));
        return Err(e.to_string());
    }
    store
        .feeds_all()
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|f| f["id"] == id.as_str())
        .ok_or_else(|| "Feed not saved.".into())
}

/// Deletes a feed and its stored link. Items it already added stay.
pub fn remove_feed(store: &Store, secrets: &Secrets, id: &str) -> Result<(), String> {
    secrets.0.delete(&feed_key(id))?;
    store
        .with_conn(|c| c.execute("DELETE FROM feeds WHERE id = ?1", params![id]))
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn feed_add(
    store: tauri::State<'_, Store>,
    secrets: tauri::State<'_, Secrets>,
    label: String,
    link: String,
    group_id: Option<String>,
) -> Result<Value, String> {
    add_feed(&store, &secrets, &label, &link, group_id.as_deref())
}

/// Sets a feed's group; items it already brought in that have no group get it too.
pub fn set_feed_group(store: &Store, id: &str, group_id: Option<&str>) -> rusqlite::Result<()> {
    let group = group_id.filter(|g| !g.is_empty());
    let prefix = format!("{id}|%");
    store.with_conn(|c| {
        c.execute("UPDATE feeds SET group_id = ?2 WHERE id = ?1", params![id, group])?;
        if group.is_some() {
            for table in ["tasks", "schedule_items"] {
                c.execute(
                    &format!("UPDATE {table} SET group_id = ?2 WHERE group_id IS NULL AND source_key LIKE ?1"),
                    params![prefix, group],
                )?;
            }
        }
        Ok(())
    })
}

#[tauri::command]
pub fn feed_set_group(
    store: tauri::State<'_, Store>,
    id: String,
    group_id: Option<String>,
) -> Result<(), String> {
    set_feed_group(&store, &id, group_id.as_deref()).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn feed_update(
    store: tauri::State<'_, Store>,
    id: String,
    enabled: bool,
) -> Result<(), String> {
    store
        .with_conn(|c| {
            c.execute(
                "UPDATE feeds SET enabled = ?2 WHERE id = ?1",
                params![id, enabled as i64],
            )
        })
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn feed_remove(
    store: tauri::State<'_, Store>,
    secrets: tauri::State<'_, Secrets>,
    id: String,
) -> Result<(), String> {
    remove_feed(&store, &secrets, &id)
}

#[tauri::command]
pub async fn feed_test(app: tauri::AppHandle, id: String) -> Result<Value, String> {
    use tauri::Manager;
    tauri::async_runtime::spawn_blocking(move || {
        let (store, secrets) = (app.state::<Store>(), app.state::<Secrets>());
        let link = secrets
            .0
            .get(&feed_key(&id))?
            .ok_or("Calendar link missing; remove and re-add the feed.")?;
        match fetch(&link) {
            Ok(text) => {
                let evs = crate::ics::events(&text);
                let _ = store.feed_checked(&id, None);
                Ok(json!({ "ok": true, "events": evs.len() }))
            }
            Err(e) => {
                let _ = store.feed_checked(&id, Some(&e));
                Ok(json!({ "ok": false, "message": e }))
            }
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_and_course_names() {
        assert_eq!(
            normalize_link("webcal://cal.edu/a.ics").unwrap(),
            "https://cal.edu/a.ics"
        );
        assert!(normalize_link("ftp://cal.edu/a.ics").is_err());
        assert_eq!(
            split_course("Quiz 9 [ECON 2301]"),
            ("Quiz 9".into(), "ECON 2301".into())
        );
    }

    #[test]
    fn timed_and_untimed_events_route_to_events_and_tasks() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
        let events = vec![
            Event {
                uid: "u1".into(),
                title: "HW 5 [MATH 2414]".into(),
                date: today + chrono::Duration::days(2),
                start_time: None,
                end_time: None,
                notes: None,
            },
            Event {
                uid: "u2".into(),
                title: "Work Shift".into(),
                date: today + chrono::Duration::days(1),
                start_time: Some("17:00".into()),
                end_time: Some("21:00".into()),
                notes: None,
            },
        ];
        let got = plan_feed("f1", "Canvas", None, &events, today, &[], &[], &[]);
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].action, "add_task");
        assert_eq!(got[1].action, "add_event");
        assert_eq!(got[1].payload["startTime"], "17:00");
        assert_eq!(got[1].payload["endTime"], "21:00");
    }

    #[test]
    fn moved_event_becomes_update() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
        let tasks = vec![Task {
            id: "t1".into(),
            title: "HW 5".into(),
            due_date: Some("2026-12-03".into()),
            start_time: None,
            duration_min: None,
            group_id: None,
            repeat_rule: None,
            notify: false,
            notes: None,
            completed: false,
            completed_at: None,
            source_key: Some("f1|u1".into()),
            created_at: 0,
            updated_at: 0,
        }];
        let events = vec![Event {
            uid: "u1".into(),
            title: "HW 5".into(),
            date: NaiveDate::from_ymd_opt(2026, 12, 5).unwrap(),
            start_time: None,
            end_time: None,
            notes: None,
        }];
        let got = plan_feed("f1", "Canvas", None, &events, today, &tasks, &[], &[]);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].action, "update_task");
        assert_eq!(got[0].target_id.as_deref(), Some("t1"));
    }

    #[test]
    fn all_day_school_events_are_events_and_rotation_days_are_tags() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
        let day = |n: i64, title: &str| Event {
            uid: format!("u{n}"),
            title: title.into(),
            date: today + chrono::Duration::days(n),
            start_time: None,
            end_time: None,
            notes: None,
        };
        let events = vec![
            day(1, "A Day"),
            day(2, "Winter Break"),
            day(3, "All Picture Retakes"),
            day(4, "Scholarship essay due"),
            day(5, "B day"),
        ];
        let got = plan_feed(
            "f1",
            "Campus",
            Some("School"),
            &events,
            today,
            &[],
            &[],
            &[],
        );
        let summary: Vec<(&str, &str)> = got
            .iter()
            .map(|s| (s.action.as_str(), s.payload["kind"].as_str().unwrap_or("-")))
            .collect();
        assert_eq!(
            summary,
            [
                ("add_event", "tag"),
                ("add_event", "event"),
                ("add_event", "event"),
                ("add_task", "-"),
                ("add_event", "tag")
            ]
        );
        assert_eq!(got[1].payload["startTime"], "");
        assert_eq!(got[1].payload["groupName"], "School");
        assert!(!is_day_tag("Field Day") && !is_day_tag("Day of Service") && is_day_tag("Day 2"));
        assert!(!is_deadline("Winter Break", "") && is_deadline("Lab 3", "CHEM 1411"));
    }

    #[test]
    fn a_feed_group_also_fills_items_it_added() {
        let store = Store::open_in_memory().unwrap();
        let secrets = Secrets(Box::new(crate::secrets::MemStore::default()));
        let f = add_feed(
            &store,
            &secrets,
            "Campus",
            "https://example.org/e.ics",
            None,
        )
        .unwrap();
        let id = f["id"].as_str().unwrap().to_string();
        let item = |title: &str, key: &str, group: Option<&str>| ScheduleItem {
            id: String::new(),
            title: title.into(),
            kind: "event".into(),
            group_id: group.map(str::to_string),
            date: Some("2026-12-12".into()),
            weekdays: None,
            start_time: String::new(),
            end_time: String::new(),
            repeat_rule: None,
            notify: false,
            notes: None,
            source_key: Some(key.into()),
            created_at: 0,
            updated_at: 0,
        };
        store
            .schedule_upsert(item("Saturday School", &format!("{id}|u1"), None))
            .unwrap();
        store
            .schedule_upsert(item("Mine", &format!("{id}|u2"), Some("grp_work")))
            .unwrap();
        store
            .schedule_upsert(item("Other feed", "fd_other|u1", None))
            .unwrap();
        set_feed_group(&store, &id, Some("grp_school")).unwrap();
        let by = |t: &str| {
            store
                .schedule_list()
                .unwrap()
                .into_iter()
                .find(|s| s.title == t)
                .unwrap()
                .group_id
        };
        assert_eq!(by("Saturday School").as_deref(), Some("grp_school"));
        assert_eq!(
            by("Mine").as_deref(),
            Some("grp_work"),
            "a group the user chose stays"
        );
        assert_eq!(by("Other feed"), None);
        assert_eq!(store.feeds_all().unwrap()[0]["groupId"], "grp_school");
    }
}
