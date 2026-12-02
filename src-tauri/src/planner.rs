//! AI "Plan my day" — proposes non-overlapping study/focus time blocks for today.
//!
//! Never modifies the user's schedule directly: stores pending `planner` suggestions
//! shown dashed on the schedule until the user clicks Accept or Dismiss.

use chrono::{Datelike, Local, NaiveDate, NaiveTime, Timelike};
use serde_json::{json, Value};

use crate::ai::{self, AiRequest};
use crate::secrets::Secrets;
use crate::store::{now_ms, ScheduleItem, Store, Suggestion, Task};

/// Study blocks are only planned between these times (minutes after midnight).
const DAY_START_MIN: u32 = 6 * 60;
const DAY_END_MIN: u32 = 23 * 60;

fn parse_hm(s: &str) -> Option<u32> {
    let t = NaiveTime::parse_from_str(s.trim(), "%H:%M").ok()?;
    Some(t.hour() * 60 + t.minute())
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

/// Schedule items that happen on `date`: one-off items on that day and repeating ones on that weekday.
fn schedule_on_date(items: &[ScheduleItem], date: NaiveDate) -> Vec<&ScheduleItem> {
    let wd = weekday_short(date);
    items
        .iter()
        .filter(|it| {
            if let Some(d) = &it.date {
                crate::store::date_matches_repeat(d, it.repeat_rule.as_deref(), date)
            } else if let Some(wds) = &it.weekdays {
                wds.iter().any(|w| w.eq_ignore_ascii_case(wd))
            } else {
                false
            }
        })
        .collect()
}

/// Busy minute ranges on that day, from timed schedule items and timed tasks.
fn occupied_ranges(schedule: &[&ScheduleItem], tasks: &[Task], ds: &str) -> Vec<(u32, u32)> {
    let mut ranges = Vec::new();
    for s in schedule {
        if s.start_time.trim().is_empty() || s.end_time.trim().is_empty() {
            continue;
        }
        if let (Some(a), Some(b)) = (parse_hm(&s.start_time), parse_hm(&s.end_time)) {
            if b > a {
                ranges.push((a, b));
            }
        }
    }
    for t in tasks {
        if !t.completed && t.due_date.as_deref() == Some(ds) {
            if let Some(st) = &t.start_time {
                if let Some(a) = parse_hm(st) {
                    let dur = t.duration_min.unwrap_or(60).clamp(15, 240) as u32;
                    ranges.push((a, (a + dur).min(24 * 60)));
                }
            }
        }
    }
    ranges
}

/// Keeps at most six of the AI's blocks that are well-formed, inside the planning hours and
/// clear of busy time and of each other, as `planner` suggestions.
pub fn validate_blocks(raw: &[Value], date_str: &str, occupied: &[(u32, u32)]) -> Vec<Suggestion> {
    let mut busy = occupied.to_vec();
    let mut out = Vec::new();
    let now = now_ms();

    for (i, b) in raw.iter().take(6).enumerate() {
        let title = b["title"]
            .as_str()
            .unwrap_or("")
            .trim()
            .chars()
            .take(120)
            .collect::<String>();
        let start = b["startTime"].as_str().unwrap_or("").trim();
        let end = b["endTime"].as_str().unwrap_or("").trim();
        let (Some(a), Some(c)) = (parse_hm(start), parse_hm(end)) else {
            continue;
        };
        if title.is_empty() || c <= a || a < DAY_START_MIN || c > DAY_END_MIN {
            continue;
        }
        let overlaps = busy.iter().any(|&(oa, ob)| a < ob && c > oa);
        if overlaps {
            continue;
        }
        busy.push((a, c));
        out.push(Suggestion {
            id: format!("pl_{now}_{i}"),
            source: "planner".into(),
            source_label: "AI Planner".into(),
            source_url: None,
            action: "add_block".into(),
            target_id: None,
            payload: json!({
                "title": title,
                "date": date_str,
                "startTime": format!("{:02}:{:02}", a / 60, a % 60),
                "endTime": format!("{:02}:{:02}", c / 60, c % 60),
                "notes": b["notes"].as_str().map(|s| s.trim().chars().take(200).collect::<String>()),
            }),
            evidence: Some(b["reason"].as_str().unwrap_or("Suggested for open gap").to_string()),
            confidence: 0.9,
            state: "pending".into(),
            created_at: now,
        });
    }
    out
}

/// Asks the AI to plan study blocks into the free time on `date` and stores them as
/// suggestions, replacing any earlier plan.
pub fn plan_day(store: &Store, secrets: &Secrets, date: NaiveDate) -> Result<Value, String> {
    let ds = date.format("%Y-%m-%d").to_string();
    let tasks = store.tasks_list().map_err(|e| e.to_string())?;
    let open_tasks: Vec<&Task> = tasks.iter().filter(|t| !t.completed).collect();
    if open_tasks.is_empty() {
        return Ok(json!({
            "date": ds,
            "summary": "No open tasks to schedule.",
            "suggestions": []
        }));
    }

    let all_schedule = store.schedule_list().map_err(|e| e.to_string())?;
    let day_schedule = schedule_on_date(&all_schedule, date);
    let occupied = occupied_ranges(&day_schedule, &tasks, &ds);

    let busy_json: Vec<Value> = day_schedule
        .iter()
        .map(|s| json!({ "title": s.title, "startTime": s.start_time, "endTime": s.end_time, "kind": s.kind }))
        .collect();
    let tasks_json: Vec<Value> = open_tasks
        .iter()
        .take(25)
        .map(|t| {
            json!({
                "title": t.title,
                "dueDate": t.due_date,
                "durationMin": t.duration_min.unwrap_or(45),
            })
        })
        .collect();

    let now_time = Local::now().format("%H:%M").to_string();
    let prompt = format!(
        "Plan today ({ds}, current time {now_time}). Suggest up to 4 realistic study or focus time blocks \
         in open gaps between 07:00 and 22:00 that do NOT overlap with existing scheduled items.\n\n\
         Existing schedule on {ds}: {}\n\
         Open tasks: {}\n\n\
         Return JSON: {{\"summary\": \"...\", \"blocks\": [{{\"title\": \"...\", \"startTime\": \"HH:MM\", \"endTime\": \"HH:MM\", \"reason\": \"...\"}}]}}",
        serde_json::to_string(&busy_json).unwrap_or_default(),
        serde_json::to_string(&tasks_json).unwrap_or_default(),
    );

    let schema = json!({
        "type": "object",
        "properties": {
            "summary": { "type": "string" },
            "blocks": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "title": { "type": "string" },
                        "startTime": { "type": "string" },
                        "endTime": { "type": "string" },
                        "reason": { "type": "string" }
                    },
                    "required": ["title", "startTime", "endTime"]
                }
            }
        },
        "required": ["blocks"]
    });

    let resp = ai::complete(
        store,
        secrets,
        &AiRequest {
            prompt,
            images: Vec::new(),
            json_schema: Some(schema),
            web_search: false,
            timeout_secs: 90,
        },
    )?;

    let raw_blocks = resp
        .json
        .as_ref()
        .and_then(|v| v["blocks"].as_array())
        .cloned()
        .unwrap_or_default();
    let summary = resp
        .json
        .as_ref()
        .and_then(|v| v["summary"].as_str())
        .unwrap_or("Suggested blocks for today.")
        .to_string();

    let suggestions = validate_blocks(&raw_blocks, &ds, &occupied);
    store
        .suggestions_replace_planner(&suggestions)
        .map_err(|e| e.to_string())?;

    Ok(json!({
        "date": ds,
        "summary": summary,
        "suggestions": suggestions,
        "tokens": resp.tokens,
    }))
}

#[tauri::command]
pub async fn planner_run(app: tauri::AppHandle, date: Option<String>) -> Result<Value, String> {
    use tauri::Manager;
    tauri::async_runtime::spawn_blocking(move || {
        let (store, secrets) = (app.state::<Store>(), app.state::<Secrets>());
        let d = date
            .as_deref()
            .and_then(|s| NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d").ok())
            .unwrap_or_else(|| Local::now().date_naive());
        plan_day(&store, &secrets, d)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::MemStore;

    #[test]
    fn overlaps_and_bounds_are_rejected() {
        let occupied = vec![(9 * 60, 10 * 60 + 15)]; // 09:00..10:15
        let raw = vec![
            json!({"title": "Overlaps class", "startTime": "10:00", "endTime": "11:00"}),
            json!({"title": "Too late", "startTime": "22:30", "endTime": "23:30"}),
            json!({"title": "Valid study", "startTime": "14:00", "endTime": "15:00"}),
            json!({"title": "Overlaps study", "startTime": "14:30", "endTime": "15:30"}),
        ];
        let got = validate_blocks(&raw, "2026-12-01", &occupied);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].payload["title"], "Valid study");
    }

    #[test]
    fn fake_ai_plan_day_saves_pending_suggestions() {
        ai::set_fake(true);
        let store = Store::open_in_memory().unwrap();
        let secrets = Secrets(Box::new(MemStore::default()));
        store
            .task_upsert(Task {
                id: String::new(),
                title: "Study Physics".into(),
                due_date: Some("2026-12-02".into()),
                start_time: None,
                duration_min: Some(60),
                group_id: None,
                repeat_rule: None,
                notify: false,
                notes: None,
                completed: false,
                completed_at: None,
                source_key: None,
                created_at: 0,
                updated_at: 0,
            })
            .unwrap();
        let res = plan_day(
            &store,
            &secrets,
            NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(),
        )
        .unwrap();
        assert_eq!(res["suggestions"].as_array().unwrap().len(), 1);
        assert_eq!(store.suggestions_list(Some("pending")).unwrap().len(), 1);
        ai::set_fake(false);
    }
}
