//! "Ask AI": one assistant toolbox shared by every AI provider.
//!
//! The AI reads the agenda and *proposes* changes through the tools below. Proposals never touch
//! the database; `apply` runs only the ones the user ticked. The Claude and Gemini CLIs reach the
//! toolbox as an MCP server (`agenda --assistant-tools <dir>`, see `assistant_mcp`); the API
//! providers call it in-process (see `assistant_run`).

use std::path::Path;

use chrono::{Datelike, NaiveDate, NaiveTime};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::ai::ImageData;
use crate::secrets::Secrets;
use crate::store::{Group, ScheduleItem, Store, Task};

pub const REPEAT_RULES: [&str; 5] = ["daily", "weekdays", "weekly", "monthly", "yearly"];
const WEEKDAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
/// Colors given to groups the AI creates, in turn.
const COLORS: [&str; 6] = [
    "#60a5fa", "#34d399", "#f59e0b", "#f87171", "#a78bfa", "#ec4899",
];
/// Most proposals one chat can hold.
const MAX_PROPOSALS: usize = 300;
/// Most tasks and events `get_agenda` returns at once.
const MAX_LISTED: usize = 400;
/// Longest notes a proposal may set.
const MAX_NOTES: usize = 2000;
/// Text sent to the AI per attached file.
const MAX_FILE_CHARS: usize = 120_000;

pub const SNAPSHOT_FILE: &str = "snapshot.json";
pub const PROPOSALS_FILE: &str = "proposals.json";

/// Fetches a calendar link; `feeds::fetch` outside tests.
pub type Fetcher = fn(&str) -> Result<String, String>;

// ---------- Data passed between the app, the toolbox and the UI ----------

/// The agenda as the AI sees it during one run.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub today: String,
    pub groups: Vec<Group>,
    pub tasks: Vec<Task>,
    pub schedule: Vec<ScheduleItem>,
    /// `{id, label, enabled}`; links stay in the credential store.
    pub feeds: Vec<Value>,
    pub check_times: Vec<String>,
}

impl Snapshot {
    /// Reads everything the assistant may look at from the database. Feed links are left out.
    pub fn load(store: &Store) -> Result<Self, String> {
        let feeds = store
            .feeds_all()
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|f| json!({ "id": f["id"], "label": f["label"], "enabled": f["enabled"] }))
            .collect();
        Ok(Snapshot {
            today: crate::mail::today().format("%Y-%m-%d").to_string(),
            groups: store.groups_list().map_err(|e| e.to_string())?,
            tasks: store.tasks_list().map_err(|e| e.to_string())?,
            schedule: store.schedule_list().map_err(|e| e.to_string())?,
            feeds,
            check_times: crate::scheduler::check_times(store),
        })
    }
}

/// One change the AI wants to make. `data` is already validated and normalized.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Proposal {
    pub id: String,
    /// `add_task | add_event | add_group | add_feed | edit_task | edit_event | edit_group |
    /// delete_task | delete_event | delete_group | delete_feed | set_check_times`
    pub action: String,
    #[serde(default)]
    pub target_id: Option<String>,
    #[serde(default)]
    pub data: Value,
    pub summary: String,
    /// For edits and deletes: the item as it is now.
    #[serde(default)]
    pub before: Option<String>,
    /// The Review suggestion (from Check: email, feeds) this proposal came from.
    #[serde(default)]
    pub suggestion_id: Option<String>,
    /// Where it came from, shown to the user and the AI.
    #[serde(default)]
    pub source: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatTurn {
    pub role: String,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileText {
    pub name: String,
    pub content: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunInput {
    pub message: String,
    #[serde(default)]
    pub images: Vec<ImageData>,
    #[serde(default)]
    pub file_texts: Vec<FileText>,
    #[serde(default)]
    pub history: Vec<ChatTurn>,
    #[serde(default)]
    pub proposals: Vec<Proposal>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunOutput {
    pub reply: String,
    pub proposals: Vec<Proposal>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Applied {
    pub applied: usize,
    pub errors: Vec<String>,
}

// ---------- Tool definitions (the same for every provider) ----------

pub struct ToolDef {
    pub name: &'static str,
    pub description: &'static str,
    pub schema: Value,
}

/// JSON-schema properties shared by the add-task and edit tools.
fn task_props() -> Value {
    json!({
        "title": { "type": "string" },
        "dueDate": { "type": "string", "description": "YYYY-MM-DD" },
        "startTime": { "type": "string", "description": "HH:MM, 24-hour" },
        "durationMin": { "type": "integer" },
        "group": { "type": "string", "description": "Group name" },
        "repeatRule": { "type": "string", "enum": REPEAT_RULES, "description": "Needs dueDate as the first occurrence" },
        "notify": { "type": "boolean", "description": "Notification at startTime" },
        "notes": { "type": "string" }
    })
}

/// JSON-schema properties shared by the add-event and edit tools.
fn event_props() -> Value {
    json!({
        "title": { "type": "string" },
        "kind": { "type": "string", "enum": ["class", "event", "tag"], "description": "class = repeats on weekdays at fixed times; event = dated; tag = a label for the whole day such as \"A Day\" (date only, no times)" },
        "date": { "type": "string", "description": "YYYY-MM-DD; events only" },
        "weekdays": { "type": "array", "items": { "type": "string", "enum": WEEKDAYS }, "description": "Classes only" },
        "startTime": { "type": "string", "description": "HH:MM, 24-hour; leave out with endTime for all-day" },
        "endTime": { "type": "string", "description": "HH:MM, 24-hour" },
        "group": { "type": "string", "description": "Group name" },
        "repeatRule": { "type": "string", "enum": REPEAT_RULES, "description": "Events only, e.g. yearly for birthdays" },
        "notify": { "type": "boolean" },
        "notes": { "type": "string" }
    })
}

/// Every tool the AI gets, with the descriptions it reads. All providers use this list.
pub fn tool_defs() -> Vec<ToolDef> {
    let mut edit_props = task_props();
    if let (Some(e), Some(ev)) = (edit_props.as_object_mut(), event_props().as_object()) {
        for (k, v) in ev {
            e.entry(k.clone()).or_insert(v.clone());
        }
        e.insert(
            "id".into(),
            json!({ "type": "string", "description": "id from get_agenda" }),
        );
        e.insert(
            "completed".into(),
            json!({ "type": "boolean", "description": "Tasks only" }),
        );
        e.insert(
            "name".into(),
            json!({ "type": "string", "description": "Groups only" }),
        );
        e.insert(
            "color".into(),
            json!({ "type": "string", "description": "Groups only, #rrggbb" }),
        );
    }
    vec![
        ToolDef {
            name: "get_agenda",
            description: "Look at the user's agenda: groups, tasks, events, weekly classes, calendar feeds, email check times, and the proposals already in the list. Returns ids for edits and deletes.",
            schema: json!({
                "type": "object",
                "properties": {
                    "search": { "type": "string", "description": "Only items whose title or notes contain this text" },
                    "from": { "type": "string", "description": "YYYY-MM-DD; only dated items on or after this day" },
                    "to": { "type": "string", "description": "YYYY-MM-DD; only dated items on or before this day" },
                    "includeCompleted": { "type": "boolean" }
                }
            }),
        },
        ToolDef {
            name: "check_calendar_link",
            description: "Download a calendar subscription link (.ics, webcal, iCal) and report whether it works, how many events it has and the next few. Use before propose_add_feed.",
            schema: json!({
                "type": "object",
                "properties": { "url": { "type": "string" } },
                "required": ["url"]
            }),
        },
        ToolDef {
            name: "propose_add_task",
            description: "Propose a new task (assignment, exam, bill, to-do).",
            schema: json!({ "type": "object", "properties": task_props(), "required": ["title"] }),
        },
        ToolDef {
            name: "propose_add_event",
            description: "Propose a new event (dated, optionally repeating, all-day or timed) or a weekly class/shift (weekdays + start and end time).",
            schema: json!({ "type": "object", "properties": event_props(), "required": ["title"] }),
        },
        ToolDef {
            name: "propose_add_group",
            description: "Propose a new color-coded group (e.g. a class).",
            schema: json!({
                "type": "object",
                "properties": {
                    "name": { "type": "string" },
                    "color": { "type": "string", "description": "#rrggbb" }
                },
                "required": ["name"]
            }),
        },
        ToolDef {
            name: "propose_add_feed",
            description: "Propose subscribing to an outside calendar link (.ics/webcal). The app keeps it in sync. The link is checked first.",
            schema: json!({
                "type": "object",
                "properties": {
                    "label": { "type": "string", "description": "Short name, e.g. \"Westfield ISD\"" },
                    "url": { "type": "string" },
                    "group": { "type": "string", "description": "Group for everything this calendar brings in, e.g. School" }
                },
                "required": ["label", "url"]
            }),
        },
        ToolDef {
            name: "propose_edit",
            description: "Propose changing an existing task, event, class or group. Give its id and only the fields to change; an empty string clears a field.",
            schema: json!({ "type": "object", "properties": edit_props, "required": ["id"] }),
        },
        ToolDef {
            name: "propose_delete",
            description: "Propose deleting an existing task, event, class, group or calendar feed by id.",
            schema: json!({
                "type": "object",
                "properties": { "id": { "type": "string" } },
                "required": ["id"]
            }),
        },
        ToolDef {
            name: "propose_check_times",
            description: "Propose the times of day the app checks email and calendar feeds (replaces the current list).",
            schema: json!({
                "type": "object",
                "properties": {
                    "times": { "type": "array", "items": { "type": "string" }, "description": "HH:MM, at most 12" }
                },
                "required": ["times"]
            }),
        },
        ToolDef {
            name: "update_proposal",
            description: "Change one of the proposals still in the list (an add or a change), e.g. to fix its date or to put a short explanation of what it is in its notes. Give the proposal id (p1, p2, ...) and only the fields to change; an empty string clears a field.",
            schema: {
                let mut props = edit_props.clone();
                if let Some(o) = props.as_object_mut() {
                    o.remove("id");
                    o.remove("name");
                    o.remove("color");
                    o.insert("proposalId".into(), json!({ "type": "string" }));
                }
                json!({ "type": "object", "properties": props, "required": ["proposalId"] })
            },
        },
        ToolDef {
            name: "withdraw_proposal",
            description: "Take back one of your proposals by its proposal id (p1, p2, ...).",
            schema: json!({
                "type": "object",
                "properties": { "proposalId": { "type": "string" } },
                "required": ["proposalId"]
            }),
        },
    ]
}

/// `mcp__agenda__get_agenda`, `mcp_agenda_get_agenda` → `get_agenda`.
pub fn base_tool_name(name: &str) -> &str {
    name.strip_prefix("mcp__agenda__")
        .or_else(|| name.strip_prefix("mcp_agenda_"))
        .or_else(|| name.strip_prefix("agenda__"))
        .unwrap_or(name)
}

// ---------- Small parsing and display helpers ----------

pub fn valid_date(s: &str) -> Option<String> {
    NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d")
        .ok()
        .map(|d| d.format("%Y-%m-%d").to_string())
}

pub fn valid_time(s: &str) -> Option<String> {
    NaiveTime::parse_from_str(s.trim(), "%H:%M")
        .ok()
        .map(|t| t.format("%H:%M").to_string())
}

fn nice_date(d: &str) -> String {
    NaiveDate::parse_from_str(d, "%Y-%m-%d")
        .map(|x| x.format("%a %b %-d, %Y").to_string())
        .unwrap_or_else(|_| d.to_string())
}

fn nice_time(t: &str) -> String {
    NaiveTime::parse_from_str(t, "%H:%M")
        .map(|x| x.format("%-I:%M %p").to_string())
        .unwrap_or_else(|_| t.to_string())
}

/// A string field: `None` when absent, `Some("")` when given empty (meaning "clear").
fn field(a: &Value, key: &str) -> Option<String> {
    match &a[key] {
        Value::String(s) => Some(s.trim().to_string()),
        Value::Number(n) => Some(n.to_string()),
        Value::Null => None,
        other => Some(other.to_string()),
    }
}

fn nonempty(a: &Value, key: &str) -> Option<String> {
    field(a, key).filter(|s| !s.is_empty())
}

/// A boolean argument; also accepts "true"/"false" strings, which some models send.
fn flag(a: &Value, key: &str) -> bool {
    match &a[key] {
        Value::Bool(b) => *b,
        Value::String(s) => s.eq_ignore_ascii_case("true"),
        _ => false,
    }
}

/// An optional `YYYY-MM-DD` argument; an error the AI can read if it is malformed.
fn date_field(a: &Value, key: &str) -> Result<Option<String>, String> {
    match nonempty(a, key) {
        None => Ok(None),
        Some(s) => valid_date(&s).map(Some).ok_or(format!(
            "{key} must be a real date in YYYY-MM-DD form, not \"{s}\"."
        )),
    }
}

/// An optional `HH:MM` argument; an error the AI can read if it is malformed.
fn time_field(a: &Value, key: &str) -> Result<Option<String>, String> {
    match nonempty(a, key) {
        None => Ok(None),
        Some(s) => valid_time(&s)
            .map(Some)
            .ok_or(format!("{key} must be 24-hour HH:MM, not \"{s}\".")),
    }
}

/// An optional repeat rule, which must be one of `REPEAT_RULES`.
fn repeat_field(a: &Value) -> Result<Option<String>, String> {
    match nonempty(a, "repeatRule").map(|s| s.to_lowercase()) {
        None => Ok(None),
        Some(r) if r == "none" || r == "never" => Ok(None),
        Some(r) => REPEAT_RULES
            .iter()
            .find(|k| **k == r)
            .map(|k| Some(k.to_string()))
            .ok_or(format!(
                "repeatRule must be one of {}.",
                REPEAT_RULES.join(", ")
            )),
    }
}

/// Weekday names for a weekly item, as a list or a comma-separated string, normalised to Mon..Sun.
fn weekdays_field(a: &Value) -> Result<Vec<String>, String> {
    let list: Vec<String> = match &a["weekdays"] {
        Value::Array(v) => v
            .iter()
            .filter_map(|x| x.as_str().map(str::to_string))
            .collect(),
        Value::String(s) => s.split([',', ' ', '/']).map(str::to_string).collect(),
        _ => vec![],
    };
    let mut out = Vec::new();
    for w in list.iter().map(|w| w.trim()).filter(|w| !w.is_empty()) {
        let key: String = w.chars().take(3).collect::<String>().to_lowercase();
        let day = WEEKDAYS
            .iter()
            .find(|d| d.to_lowercase() == key)
            .ok_or(format!(
                "Unknown weekday \"{w}\"; use Mon, Tue, Wed, Thu, Fri, Sat, Sun."
            ))?;
        if !out.iter().any(|d: &String| d == day) {
            out.push(day.to_string());
        }
    }
    out.sort_by_key(|d| WEEKDAYS.iter().position(|w| w == d));
    Ok(out)
}

/// `HH:MM` as minutes after midnight.
fn minutes(t: &str) -> u32 {
    use chrono::Timelike;
    NaiveTime::parse_from_str(t, "%H:%M")
        .map(|x| x.hour() * 60 + x.minute())
        .unwrap_or(0)
}

/// One line describing a normalized task or event value.
fn describe(kind: &str, v: &Value) -> String {
    let mut parts = vec![format!("“{}”", v["title"].as_str().unwrap_or(""))];
    let s = |k: &str| v[k].as_str().filter(|x| !x.is_empty());
    if kind == "task" {
        if let Some(d) = s("dueDate") {
            parts.push(format!("due {}", nice_date(d)));
        }
        if let Some(t) = s("startTime") {
            let dur = v["durationMin"]
                .as_i64()
                .map(|m| format!(" ({m} min)"))
                .unwrap_or_default();
            parts.push(format!("{}{dur}", nice_time(t)));
        }
    } else {
        let days = v["weekdays"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join("/")
            })
            .filter(|d| !d.is_empty());
        match (days, s("date")) {
            (Some(d), _) => parts.push(format!("every {d}")),
            (None, Some(d)) => parts.push(nice_date(d)),
            _ => {}
        }
        match (s("startTime"), s("endTime")) {
            (Some(a), Some(b)) => parts.push(format!("{}–{}", nice_time(a), nice_time(b))),
            (Some(a), None) => parts.push(nice_time(a)),
            _ if v["kind"] == "tag" => {}
            _ => parts.push("all day".into()),
        }
    }
    if let Some(r) = s("repeatRule") {
        parts.push(format!("repeats {r}"));
    }
    if let Some(g) = s("group") {
        parts.push(g.to_string());
    }
    if v["notify"] == true {
        parts.push("notify".into());
    }
    if v["completed"] == true {
        parts.push("done".into());
    }
    parts.join(" · ")
}

/// "class", "day tag" or "event", for proposal summaries.
fn event_kind_word(v: &Value) -> &'static str {
    match v["kind"].as_str() {
        Some("class") => "class",
        Some("block") => "time block",
        Some("tag") => "day tag",
        _ => "event",
    }
}

// ---------- The toolbox ----------

pub struct Toolbox {
    pub snap: Snapshot,
    pub proposals: Vec<Proposal>,
    pub fetcher: Fetcher,
    save_to: Option<std::path::PathBuf>,
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

/// Writes through a temporary file and a rename, so the other process never reads half a file.
fn write_json<T: Serialize>(path: &Path, v: &T) -> Result<(), String> {
    let tmp = path.with_extension("tmp");
    let text = serde_json::to_string(v).map_err(|e| e.to_string())?;
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

impl Toolbox {
    pub fn new(snap: Snapshot, proposals: Vec<Proposal>) -> Self {
        Toolbox {
            snap,
            proposals,
            fetcher: crate::feeds::fetch,
            save_to: None,
        }
    }

    /// Writes what an out-of-process toolbox (the MCP server) needs into `dir`.
    pub fn write_dir(dir: &Path, snap: &Snapshot, proposals: &[Proposal]) -> Result<(), String> {
        write_json(&dir.join(SNAPSHOT_FILE), snap)?;
        write_json(&dir.join(PROPOSALS_FILE), &proposals)
    }

    /// The toolbox for an MCP server process: the snapshot and proposals from the session folder,
    /// saving every change back there.
    pub fn open_dir(dir: &Path) -> Result<Self, String> {
        let snap = read_json(&dir.join(SNAPSHOT_FILE))?;
        let proposals = Self::read_proposals(dir)?;
        let mut tb = Self::new(snap, proposals);
        tb.save_to = Some(dir.join(PROPOSALS_FILE));
        Ok(tb)
    }

    pub fn read_proposals(dir: &Path) -> Result<Vec<Proposal>, String> {
        read_json(&dir.join(PROPOSALS_FILE))
    }

    fn save(&self) -> Result<(), String> {
        match &self.save_to {
            Some(p) => write_json(p, &self.proposals),
            None => Ok(()),
        }
    }

    /// The next free `pN` proposal id.
    fn next_id(&self) -> String {
        let n = self
            .proposals
            .iter()
            .filter_map(|p| p.id.strip_prefix('p').and_then(|n| n.parse::<u32>().ok()))
            .max()
            .unwrap_or(0);
        format!("p{}", n + 1)
    }

    /// Adds a proposal and saves the list.
    fn push(
        &mut self,
        action: &str,
        target_id: Option<String>,
        data: Value,
        summary: String,
        before: Option<String>,
    ) -> Result<Value, String> {
        if self.proposals.len() >= MAX_PROPOSALS {
            return Err(format!("The list is full ({MAX_PROPOSALS} proposals)."));
        }
        let id = self.next_id();
        self.proposals.push(Proposal {
            id: id.clone(),
            action: action.into(),
            target_id,
            data,
            summary: summary.clone(),
            before,
            suggestion_id: None,
            source: None,
        });
        self.save()?;
        Ok(json!({ "proposed": id, "summary": summary }))
    }

    /// Proposals for one action, e.g. every `add_task`.
    fn proposed(&self, action: &str) -> impl Iterator<Item = &Proposal> {
        let action = action.to_string();
        self.proposals.iter().filter(move |p| p.action == action)
    }

    /// A group's name from its id.
    fn group_name(&self, id: Option<&str>) -> Option<String> {
        let id = id?;
        self.snap
            .groups
            .iter()
            .find(|g| g.id == id)
            .map(|g| g.name.clone())
    }

    /// The canonical name of an existing or proposed group.
    fn group_ref(&self, name: &str) -> Result<String, String> {
        if let Some(g) = self
            .snap
            .groups
            .iter()
            .find(|g| g.name.eq_ignore_ascii_case(name))
        {
            return Ok(g.name.clone());
        }
        if let Some(p) = self.proposed("add_group").find(|p| {
            p.data["name"]
                .as_str()
                .is_some_and(|n| n.eq_ignore_ascii_case(name))
        }) {
            return Ok(p.data["name"].as_str().unwrap_or(name).to_string());
        }
        let known: Vec<&str> = self.snap.groups.iter().map(|g| g.name.as_str()).collect();
        Err(format!(
            "There's no group \"{name}\". Use one of [{}], or propose_add_group first.",
            known.join(", ")
        ))
    }

    /// A task as `get_agenda` shows it to the AI.
    fn task_view(&self, t: &Task) -> Value {
        json!({
            "id": t.id, "title": t.title, "dueDate": t.due_date, "startTime": t.start_time,
            "durationMin": t.duration_min, "group": self.group_name(t.group_id.as_deref()),
            "repeatRule": t.repeat_rule, "notify": t.notify, "notes": t.notes,
            "completed": t.completed
        })
    }

    /// A schedule item as `get_agenda` shows it to the AI.
    fn sched_view(&self, s: &ScheduleItem) -> Value {
        json!({
            "id": s.id, "title": s.title, "kind": s.kind, "date": s.date,
            "weekdays": s.weekdays, "startTime": s.start_time, "endTime": s.end_time,
            "group": self.group_name(s.group_id.as_deref()), "repeatRule": s.repeat_rule,
            "notify": s.notify, "notes": s.notes
        })
    }

    /// Validates a full task description into its normalized form.
    fn norm_task(&self, a: &Value) -> Result<Value, String> {
        let title = nonempty(a, "title").ok_or("A task needs a title.")?;
        let due = date_field(a, "dueDate")?;
        let start = time_field(a, "startTime")?;
        let dur = match nonempty(a, "durationMin") {
            None => None,
            Some(s) => Some(
                s.parse::<i64>()
                    .ok()
                    .filter(|m| (1..=1440).contains(m))
                    .ok_or("durationMin must be a whole number of minutes, 1 to 1440.")?,
            ),
        };
        let group = nonempty(a, "group")
            .map(|g| self.group_ref(&g))
            .transpose()?;
        let repeat = repeat_field(a)?;
        if repeat.is_some() && due.is_none() {
            return Err("A repeating task needs a dueDate for its first occurrence.".into());
        }
        let notify = flag(a, "notify");
        if notify && start.is_none() {
            return Err("notify needs a startTime.".into());
        }
        let notes = nonempty(a, "notes").map(|n| n.chars().take(MAX_NOTES).collect::<String>());
        Ok(json!({
            "title": title, "dueDate": due, "startTime": start, "durationMin": dur,
            "group": group, "repeatRule": repeat, "notify": notify, "notes": notes,
            "completed": flag(a, "completed")
        }))
    }

    /// Validates a full event/class description into its normalized form.
    fn norm_event(&self, a: &Value) -> Result<Value, String> {
        let title = nonempty(a, "title").ok_or("An event needs a title.")?;
        let weekdays = weekdays_field(a)?;
        let kind = match nonempty(a, "kind").as_deref() {
            Some("block") => "block",
            Some("class") => "class",
            Some("tag") => "tag",
            Some("event") if weekdays.is_empty() => "event",
            _ if !weekdays.is_empty() => "class",
            _ => "event",
        };
        let (start, end) = if kind == "tag" {
            (None, None)
        } else {
            (time_field(a, "startTime")?, time_field(a, "endTime")?)
        };
        let (date, repeat) = if kind == "class" {
            if weekdays.is_empty() {
                return Err("A class needs weekdays.".into());
            }
            if start.is_none() || end.is_none() {
                return Err("A class needs a startTime and an endTime.".into());
            }
            (None, None)
        } else {
            let date = date_field(a, "date")?.ok_or("An event needs a date (YYYY-MM-DD).")?;
            (Some(date), repeat_field(a)?)
        };
        match (&start, &end) {
            (Some(s), Some(e)) if minutes(e) <= minutes(s) => {
                return Err("endTime must be after startTime.".into())
            }
            (Some(_), None) => {
                return Err("Give an endTime too, or neither time for all day.".into())
            }
            (None, Some(_)) => {
                return Err("Give a startTime too, or neither time for all day.".into())
            }
            _ => {}
        }
        let group = nonempty(a, "group")
            .map(|g| self.group_ref(&g))
            .transpose()?;
        let notify = flag(a, "notify");
        if notify && start.is_none() {
            return Err("notify needs a startTime.".into());
        }
        let notes = nonempty(a, "notes").map(|n| n.chars().take(MAX_NOTES).collect::<String>());
        Ok(json!({
            "title": title, "kind": kind, "date": date,
            "weekdays": if kind == "class" { json!(weekdays) } else { Value::Null },
            "startTime": start, "endTime": end, "group": group, "repeatRule": repeat,
            "notify": notify, "notes": notes
        }))
    }

    fn same_title(a: &Value, b: &str) -> bool {
        a["title"]
            .as_str()
            .is_some_and(|t| t.trim().eq_ignore_ascii_case(b.trim()))
    }

    /// Why a new task is a duplicate (same title and due date as an open task or an earlier
    /// proposal), or `None`.
    fn task_duplicate(&self, v: &Value) -> Option<String> {
        let title = v["title"].as_str().unwrap_or("");
        let due = v["dueDate"].as_str().map(str::to_string);
        if let Some(t) = self.snap.tasks.iter().find(|t| {
            !t.completed && t.title.trim().eq_ignore_ascii_case(title) && t.due_date == due
        }) {
            return Some(format!("That task is already in the agenda (id {}).", t.id));
        }
        self.proposed("add_task")
            .find(|p| {
                Self::same_title(&p.data, title)
                    && p.data["dueDate"].as_str().map(str::to_string) == due
            })
            .map(|p| format!("Already proposed as {}.", p.id))
    }

    /// Why a new event is a duplicate (same title, date and weekdays as an existing item or an
    /// earlier proposal), or `None`.
    fn event_duplicate(&self, v: &Value) -> Option<String> {
        let title = v["title"].as_str().unwrap_or("");
        let date = v["date"].as_str().map(str::to_string);
        let days: Option<Vec<String>> = serde_json::from_value(v["weekdays"].clone()).ok();
        if let Some(s) = self.snap.schedule.iter().find(|s| {
            s.title.trim().eq_ignore_ascii_case(title) && s.date == date && s.weekdays == days
        }) {
            return Some(format!("That is already in the agenda (id {}).", s.id));
        }
        self.proposed("add_event")
            .find(|p| {
                Self::same_title(&p.data, title)
                    && p.data["date"].as_str().map(str::to_string) == date
                    && serde_json::from_value::<Option<Vec<String>>>(p.data["weekdays"].clone())
                        .ok()
                        .flatten()
                        == days
            })
            .map(|p| format!("Already proposed as {}.", p.id))
    }

    /// Runs one tool. `Err` goes back to the AI as a tool error it can correct.
    pub fn call(&mut self, name: &str, args: &Value) -> Result<Value, String> {
        let empty = json!({});
        let a = if args.is_object() { args } else { &empty };
        match base_tool_name(name) {
            "get_agenda" => Ok(self.get_agenda(a)),
            "check_calendar_link" => Ok(self.check_link(a)),
            "propose_add_task" => {
                let v = self.norm_task(a)?;
                if let Some(dup) = self.task_duplicate(&v) {
                    return Err(dup);
                }
                let summary = format!("Add task {}", describe("task", &v));
                self.push("add_task", None, v, summary, None)
            }
            "propose_add_event" => {
                let v = self.norm_event(a)?;
                if let Some(dup) = self.event_duplicate(&v) {
                    return Err(dup);
                }
                let summary = format!("Add {} {}", event_kind_word(&v), describe("event", &v));
                self.push("add_event", None, v, summary, None)
            }
            "propose_add_group" => {
                let name = nonempty(a, "name").ok_or("A group needs a name.")?;
                if self.group_ref(&name).is_ok() {
                    return Err(format!(
                        "A group named \"{name}\" already exists or is proposed."
                    ));
                }
                let color = nonempty(a, "color")
                    .filter(|c| {
                        c.len() == 7
                            && c.starts_with('#')
                            && c[1..].chars().all(|x| x.is_ascii_hexdigit())
                    })
                    .unwrap_or_else(|| {
                        COLORS[(self.snap.groups.len() + self.proposed("add_group").count())
                            % COLORS.len()]
                        .to_string()
                    });
                let summary = format!("Add group “{name}”");
                self.push(
                    "add_group",
                    None,
                    json!({ "name": name, "color": color }),
                    summary,
                    None,
                )
            }
            "propose_add_feed" => {
                let label = nonempty(a, "label").unwrap_or_else(|| "Calendar feed".into());
                let url = crate::feeds::normalize_link(
                    &nonempty(a, "url").ok_or("Give the calendar url.")?,
                )?;
                if self.snap.feeds.iter().any(|f| {
                    f["label"]
                        .as_str()
                        .is_some_and(|l| l.eq_ignore_ascii_case(&label))
                }) || self
                    .proposed("add_feed")
                    .any(|p| p.data["url"] == url.as_str())
                {
                    return Err("That calendar is already subscribed or proposed.".into());
                }
                let text = (self.fetcher)(&url)?;
                let n = crate::ics::events(&text).len();
                if n == 0 {
                    return Err("That calendar link works but has no events.".into());
                }
                let group = nonempty(a, "group")
                    .map(|g| self.group_ref(&g))
                    .transpose()?;
                let into = group
                    .as_ref()
                    .map(|g| format!(", into {g}"))
                    .unwrap_or_default();
                let summary =
                    format!("Subscribe to calendar “{label}” ({n} events, kept in sync{into})");
                self.push(
                    "add_feed",
                    None,
                    json!({ "label": label, "url": url, "events": n, "group": group }),
                    summary,
                    None,
                )
            }
            "propose_edit" => self.propose_edit(a),
            "propose_delete" => self.propose_delete(a),
            "propose_check_times" => {
                let times: Vec<String> = match &a["times"] {
                    Value::Array(v) => v
                        .iter()
                        .filter_map(|t| t.as_str().map(str::to_string))
                        .collect(),
                    Value::String(s) => s.split(',').map(|t| t.trim().to_string()).collect(),
                    _ => vec![],
                };
                let clean = crate::scheduler::clean_times(&times)
                    .ok_or("times must look like 08:00, at most 12.")?;
                self.proposals.retain(|p| p.action != "set_check_times");
                let summary = if clean.is_empty() {
                    "Turn off automatic checks".to_string()
                } else {
                    format!(
                        "Check email and calendars at {}",
                        clean
                            .iter()
                            .map(|t| nice_time(t))
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                };
                let before = Some(if self.snap.check_times.is_empty() {
                    "No automatic checks".to_string()
                } else {
                    self.snap.check_times.join(", ")
                });
                self.push(
                    "set_check_times",
                    None,
                    json!({ "times": clean }),
                    summary,
                    before,
                )
            }
            "update_proposal" => self.update_proposal(a),
            "withdraw_proposal" => {
                let id = nonempty(a, "proposalId").ok_or("Give the proposalId.")?;
                let before = self.proposals.len();
                self.proposals.retain(|p| p.id != id);
                if self.proposals.len() == before {
                    return Err(format!("There's no proposal {id}."));
                }
                self.save()?;
                Ok(json!({ "withdrawn": id }))
            }
            other => Err(format!("Unknown tool {other}.")),
        }
    }

    /// `get_agenda`: groups, feeds, check times, and tasks and events, filtered by search text
    /// and date range.
    fn get_agenda(&self, a: &Value) -> Value {
        let search = nonempty(a, "search").map(|s| s.to_lowercase());
        let from = nonempty(a, "from").and_then(|d| valid_date(&d));
        let to = nonempty(a, "to").and_then(|d| valid_date(&d));
        let with_done = flag(a, "includeCompleted");
        let hit = |title: &str, notes: Option<&String>| {
            search.as_ref().is_none_or(|q| {
                title.to_lowercase().contains(q)
                    || notes.is_some_and(|n| n.to_lowercase().contains(q))
            })
        };
        let in_range = |d: Option<&String>| match d {
            None => from.is_none() && to.is_none(),
            Some(d) => from.as_ref().is_none_or(|f| d >= f) && to.as_ref().is_none_or(|t| d <= t),
        };
        let tasks: Vec<Value> = self
            .snap
            .tasks
            .iter()
            .filter(|t| (with_done || !t.completed) && hit(&t.title, t.notes.as_ref()))
            .filter(|t| t.repeat_rule.is_some() || in_range(t.due_date.as_ref()))
            .map(|t| self.task_view(t))
            .collect();
        let schedule: Vec<Value> = self
            .snap
            .schedule
            .iter()
            .filter(|s| hit(&s.title, s.notes.as_ref()))
            .filter(|s| {
                s.weekdays.is_some() || s.repeat_rule.is_some() || in_range(s.date.as_ref())
            })
            .map(|s| self.sched_view(s))
            .collect();
        let (nt, ns) = (tasks.len(), schedule.len());
        let weekday = NaiveDate::parse_from_str(&self.snap.today, "%Y-%m-%d")
            .map(|d| d.weekday().to_string())
            .unwrap_or_default();
        json!({
            "today": format!("{} ({weekday})", self.snap.today),
            "groups": self.snap.groups.iter().map(|g| json!({ "id": g.id, "name": g.name, "color": g.color })).collect::<Vec<_>>(),
            "tasks": tasks.into_iter().take(MAX_LISTED).collect::<Vec<_>>(),
            "events": schedule.into_iter().take(MAX_LISTED).collect::<Vec<_>>(),
            "truncated": nt > MAX_LISTED || ns > MAX_LISTED,
            "feeds": self.snap.feeds,
            "checkTimes": self.snap.check_times,
            "proposals": self.proposals.iter().map(|p| json!({ "id": p.id, "summary": p.summary, "source": p.source })).collect::<Vec<_>>()
        })
    }

    /// `check_calendar_link`: downloads a calendar link and reports how many entries it has, so the
    /// AI can confirm a link works before proposing it.
    fn check_link(&self, a: &Value) -> Value {
        let r = (|| {
            let url = crate::feeds::normalize_link(&nonempty(a, "url").ok_or("Give the url.")?)?;
            let text = (self.fetcher)(&url)?;
            Ok::<_, String>((url, crate::ics::events(&text)))
        })();
        match r {
            Err(e) => json!({ "ok": false, "message": e }),
            Ok((url, events)) => {
                let today = NaiveDate::parse_from_str(&self.snap.today, "%Y-%m-%d").ok();
                let mut upcoming: Vec<_> = events
                    .iter()
                    .filter(|e| today.is_none_or(|t| e.date >= t))
                    .collect();
                upcoming.sort_by_key(|e| e.date);
                json!({
                    "ok": !events.is_empty(),
                    "url": url,
                    "events": events.len(),
                    "firstDate": events.iter().map(|e| e.date).min().map(|d| d.to_string()),
                    "lastDate": events.iter().map(|e| e.date).max().map(|d| d.to_string()),
                    "upcoming": upcoming.iter().take(10).map(|e| format!("{} {}", e.date, e.title)).collect::<Vec<_>>()
                })
            }
        }
    }

    /// `propose_edit`: changes to an existing task, event or group, merged onto its current values
    /// and validated like a new one.
    fn propose_edit(&mut self, a: &Value) -> Result<Value, String> {
        let id = nonempty(a, "id").ok_or("Give the id from get_agenda.")?;
        let merge = |base: &Value| {
            let mut m = base.as_object().cloned().unwrap_or_default();
            if let Some(changes) = a.as_object() {
                for (k, v) in changes {
                    if k != "id" && m.contains_key(k) {
                        m.insert(k.clone(), v.clone());
                    }
                }
            }
            Value::Object(m)
        };
        if let Some(t) = self.snap.tasks.iter().find(|t| t.id == id) {
            let base = self.task_view(t);
            let v = self.norm_task(&merge(&base))?;
            let before = describe("task", &base);
            let after = describe("task", &v);
            if before == after
                && base["notes"] == v["notes"]
                && base["durationMin"] == v["durationMin"]
            {
                return Err("That changes nothing.".into());
            }
            return self.push(
                "edit_task",
                Some(id),
                v,
                format!("Change task → {after}"),
                Some(before),
            );
        }
        if let Some(s) = self.snap.schedule.iter().find(|s| s.id == id) {
            let base = self.sched_view(s);
            let v = self.norm_event(&merge(&base))?;
            let before = describe("event", &base);
            let after = describe("event", &v);
            if before == after && base["notes"] == v["notes"] {
                return Err("That changes nothing.".into());
            }
            let word = event_kind_word(&v);
            return self.push(
                "edit_event",
                Some(id),
                v,
                format!("Change {word} → {after}"),
                Some(before),
            );
        }
        if let Some(g) = self.snap.groups.iter().find(|g| g.id == id).cloned() {
            let name = nonempty(a, "name").unwrap_or(g.name.clone());
            let color = nonempty(a, "color").unwrap_or(g.color.clone());
            if name != g.name && self.group_ref(&name).is_ok() {
                return Err(format!("A group named \"{name}\" already exists."));
            }
            let before = Some(format!("Group “{}” {}", g.name, g.color));
            let summary = format!("Change group → “{name}” {color}");
            return self.push(
                "edit_group",
                Some(id),
                json!({ "name": name, "color": color }),
                summary,
                before,
            );
        }
        Err(format!(
            "No task, event, class or group has id {id}; check get_agenda."
        ))
    }

    /// `update_proposal`: changes fields of an earlier proposal, e.g. adding notes the user asked for.
    fn update_proposal(&mut self, a: &Value) -> Result<Value, String> {
        let id = nonempty(a, "proposalId").ok_or("Give the proposalId.")?;
        let idx = self
            .proposals
            .iter()
            .position(|p| p.id == id)
            .ok_or(format!("There's no proposal {id}."))?;
        let p = self.proposals[idx].clone();
        let is_task = matches!(p.action.as_str(), "add_task" | "edit_task");
        if !is_task && !matches!(p.action.as_str(), "add_event" | "edit_event") {
            return Err("Only proposed adds and changes of tasks and events can be updated; withdraw and re-propose others.".into());
        }
        let mut merged = p.data.clone();
        if let (Some(m), Some(changes)) = (merged.as_object_mut(), a.as_object()) {
            for (k, v) in changes {
                if k != "proposalId" && k != "srcKey" {
                    m.insert(k.clone(), v.clone());
                }
            }
        }
        let mut v = if is_task {
            self.norm_task(&merged)?
        } else {
            self.norm_event(&merged)?
        };
        if let Some(key) = p.data.get("srcKey").filter(|k| !k.is_null()) {
            v["srcKey"] = key.clone();
        }
        let summary = match p.action.as_str() {
            "add_task" => format!("Add task {}", describe("task", &v)),
            "add_event" => format!("Add {} {}", event_kind_word(&v), describe("event", &v)),
            "edit_task" => format!("Change task → {}", describe("task", &v)),
            _ => format!("Change {} → {}", event_kind_word(&v), describe("event", &v)),
        };
        let slot = &mut self.proposals[idx];
        slot.data = v;
        slot.summary = summary.clone();
        self.save()?;
        Ok(json!({ "updated": id, "summary": summary }))
    }

    /// `propose_delete`: removing a task, event, group or feed.
    fn propose_delete(&mut self, a: &Value) -> Result<Value, String> {
        let id = nonempty(a, "id").ok_or("Give the id from get_agenda.")?;
        if self
            .proposals
            .iter()
            .any(|p| p.action.starts_with("delete_") && p.target_id.as_deref() == Some(&id))
        {
            return Err("Its deletion is already proposed.".into());
        }
        let (action, before) = if let Some(t) = self.snap.tasks.iter().find(|t| t.id == id) {
            (
                "delete_task",
                format!("Task {}", describe("task", &self.task_view(t))),
            )
        } else if let Some(s) = self.snap.schedule.iter().find(|s| s.id == id) {
            let v = self.sched_view(s);
            (
                "delete_event",
                format!(
                    "{} {}",
                    capitalize(event_kind_word(&v)),
                    describe("event", &v)
                ),
            )
        } else if let Some(g) = self.snap.groups.iter().find(|g| g.id == id) {
            (
                "delete_group",
                format!(
                    "Group “{}” (its items keep existing, without a group)",
                    g.name
                ),
            )
        } else if let Some(f) = self.snap.feeds.iter().find(|f| f["id"] == id.as_str()) {
            (
                "delete_feed",
                format!("Calendar feed “{}”", f["label"].as_str().unwrap_or("")),
            )
        } else {
            return Err(format!("Nothing has id {id}; check get_agenda."));
        };
        let summary = format!(
            "Delete {}",
            before.split_once(' ').map(|(_, r)| r).unwrap_or(&before)
        );
        self.push(action, Some(id), Value::Null, summary, Some(before))
    }
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
        .unwrap_or_default()
}

// ---------- Prompt ----------

/// The system prompt: what the assistant is for, its rules, and today's date.
pub fn instructions(today: &str) -> String {
    let weekday = NaiveDate::parse_from_str(today, "%Y-%m-%d")
        .map(|d| d.format("%A").to_string())
        .unwrap_or_default();
    format!(
        "You are the assistant inside Agenda, a desktop planner for a student. Today is {weekday}, {today}.\n\
\n\
The agenda holds tasks (assignments, exams, to-dos with an optional due date and time), events (dated, \
all-day or timed, optionally repeating), weekly classes or shifts (fixed weekdays and times), color-coded \
groups, calendar feeds (subscribed .ics links the app keeps in sync) and the times the app checks email.\n\
\n\
How you work:\n\
- You can change anything in the agenda when the user asks: move items to another group, write or fix \
notes, change titles, dates, times and repeats, mark tasks done, delete, and add. Act on such requests \
directly with the tools instead of describing what the user could do.\n\
- Use get_agenda before proposing edits or deletes, and to avoid duplicates. Use the ids it returns.\n\
- Every change is a proposal made with the propose_* tools. Nothing changes until the user ticks proposals \
and presses Apply, so propose what the request needs without asking for permission. Use withdraw_proposal \
when the user changes their mind about something already proposed.\n\
- Use the web to find real information such as school calendars, holidays and schedules. Never invent \
dates; if you can't find something, say so.\n\
- When the user wants an outside calendar (school district, college, team, holidays) and it publishes a \
subscribe link (.ics, webcal, iCal export, a public Google Calendar's iCal address), check it with \
check_calendar_link and prefer propose_add_feed, because the app then keeps it up to date. Without such a \
link, add the important dates as events.\n\
- Dates are YYYY-MM-DD and times are 24-hour HH:MM, local time. If a tool returns an error, fix the input \
and try again.\n\
- Things that just happen (holidays, breaks, school events) are events, not tasks; tasks are things \
the user must do. Rotation labels such as \"A Day\" / \"B Day\" are events with kind \"tag\".\n\
- When the user asks what a proposal is, look it up (its source, the web) and answer briefly; put a short \
explanation in its notes with update_proposal so it stays with the item.\n\
- Put items in a fitting existing group; propose a new group only when it clearly helps (e.g. a new class).\n\
- Finish with a short plain reply of one to four sentences: what you proposed and anything you couldn't do \
or need from the user. Don't list every item; the user sees the list."
    )
}

/// The chat so far (last 16 turns), attached files, and the current proposals, as one prompt.
pub fn user_prompt(input: &RunInput) -> String {
    let mut out = String::new();
    let history: Vec<&ChatTurn> = input
        .history
        .iter()
        .rev()
        .take(16)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    if !history.is_empty() {
        out.push_str("Conversation so far:\n");
        for t in history {
            let who = if t.role == "assistant" {
                "Assistant"
            } else {
                "User"
            };
            out.push_str(&format!("{who}: {}\n", t.content.trim()));
        }
        out.push('\n');
    }
    if !input.proposals.is_empty() {
        out.push_str("Proposals already in the list (not applied yet):\n");
        for p in &input.proposals {
            match &p.source {
                Some(src) => out.push_str(&format!(
                    "- {}: {} (found by Check: {src})\n",
                    p.id, p.summary
                )),
                None => out.push_str(&format!("- {}: {}\n", p.id, p.summary)),
            }
        }
        out.push('\n');
    }
    for f in &input.file_texts {
        let total = f.content.chars().count();
        let body: String = f.content.chars().take(MAX_FILE_CHARS).collect();
        let cut = if total > MAX_FILE_CHARS {
            format!("\n[Only the first {MAX_FILE_CHARS} of {total} characters are included.]")
        } else {
            String::new()
        };
        out.push_str(&format!(
            "Attached file “{}”:\n{}{cut}\n\n",
            f.name,
            body.trim()
        ));
    }
    if !input.images.is_empty() {
        out.push_str(&format!("({} image(s) attached.)\n\n", input.images.len()));
    }
    out.push_str(&format!("User: {}", input.message.trim()));
    out
}

// ---------- Apply ----------

/// Apply order: groups first (other changes may name them), then items, then feeds and
/// settings, and deletions of feeds and groups last.
fn rank(action: &str) -> u8 {
    match action {
        "add_group" | "edit_group" => 0,
        "add_feed" | "set_check_times" => 2,
        "delete_feed" => 3,
        "delete_group" => 4,
        _ => 1,
    }
}

/// A group's id from its name, ignoring case. An error if it does not exist.
fn group_id(store: &Store, name: Option<&str>) -> Result<Option<String>, String> {
    let Some(name) = name.filter(|n| !n.is_empty()) else {
        return Ok(None);
    };
    let groups = store.groups_list().map_err(|e| e.to_string())?;
    groups
        .iter()
        .find(|g| g.name.eq_ignore_ascii_case(name))
        .map(|g| Some(g.id.clone()))
        .ok_or(format!("group “{name}” doesn't exist"))
}

fn opt_str(v: &Value, k: &str) -> Option<String> {
    v[k].as_str().filter(|s| !s.is_empty()).map(str::to_string)
}

/// Copies a proposal's fields onto a task.
fn fill_task(t: &mut Task, v: &Value, group: Option<String>) {
    t.title = v["title"].as_str().unwrap_or("").to_string();
    t.due_date = opt_str(v, "dueDate");
    t.start_time = opt_str(v, "startTime");
    t.duration_min = v["durationMin"].as_i64();
    t.group_id = group;
    t.repeat_rule = opt_str(v, "repeatRule");
    t.notify = v["notify"] == true;
    t.notes = opt_str(v, "notes");
    t.completed = v["completed"] == true;
}

/// Copies a proposal's fields onto a schedule item.
fn fill_sched(s: &mut ScheduleItem, v: &Value, group: Option<String>) {
    s.title = v["title"].as_str().unwrap_or("").to_string();
    s.kind = v["kind"].as_str().unwrap_or("event").to_string();
    s.date = opt_str(v, "date");
    s.weekdays = serde_json::from_value::<Option<Vec<String>>>(v["weekdays"].clone())
        .ok()
        .flatten()
        .filter(|w| !w.is_empty());
    s.start_time = opt_str(v, "startTime").unwrap_or_default();
    s.end_time = opt_str(v, "endTime").unwrap_or_default();
    s.group_id = group;
    s.repeat_rule = opt_str(v, "repeatRule");
    s.notify = v["notify"] == true;
    s.notes = opt_str(v, "notes");
}

/// Applies one proposal to the database.
fn apply_one(store: &Store, secrets: &Secrets, p: &Proposal) -> Result<(), String> {
    let e = |x: crate::store::Error| x.to_string();
    let target = || p.target_id.clone().ok_or("missing target".to_string());
    let gone = || "it no longer exists".to_string();
    let v = &p.data;
    match p.action.as_str() {
        "add_group" => {
            let name = v["name"].as_str().unwrap_or("").trim().to_string();
            let groups = store.groups_list().map_err(e)?;
            if groups.iter().any(|g| g.name.eq_ignore_ascii_case(&name)) {
                return Ok(());
            }
            store
                .group_upsert(&Group {
                    id: String::new(),
                    name,
                    color: v["color"].as_str().unwrap_or(COLORS[0]).to_string(),
                    sort_order: groups.len() as i64,
                })
                .map_err(e)?;
        }
        "edit_group" => {
            let id = target()?;
            let mut g = store
                .groups_list()
                .map_err(e)?
                .into_iter()
                .find(|g| g.id == id)
                .ok_or_else(gone)?;
            g.name = v["name"].as_str().unwrap_or(&g.name).to_string();
            g.color = v["color"].as_str().unwrap_or(&g.color).to_string();
            store.group_upsert(&g).map_err(e)?;
        }
        "add_task" => {
            let mut t = Task {
                id: String::new(),
                title: String::new(),
                due_date: None,
                start_time: None,
                duration_min: None,
                group_id: None,
                repeat_rule: None,
                notify: false,
                notes: None,
                completed: false,
                completed_at: None,
                source_key: None,
                created_at: 0,
                updated_at: 0,
            };
            fill_task(&mut t, v, group_id(store, v["group"].as_str())?);
            t.source_key = opt_str(v, "srcKey");
            store.task_upsert(t).map_err(e)?;
        }
        "edit_task" => {
            let id = target()?;
            let mut t = store
                .tasks_list()
                .map_err(e)?
                .into_iter()
                .find(|t| t.id == id)
                .ok_or_else(gone)?;
            fill_task(&mut t, v, group_id(store, v["group"].as_str())?);
            store.task_upsert(t).map_err(e)?;
        }
        "add_event" => {
            let mut s = ScheduleItem {
                id: String::new(),
                title: String::new(),
                kind: "event".into(),
                group_id: None,
                date: None,
                weekdays: None,
                start_time: String::new(),
                end_time: String::new(),
                repeat_rule: None,
                notify: false,
                notes: None,
                source_key: None,
                created_at: 0,
                updated_at: 0,
            };
            fill_sched(&mut s, v, group_id(store, v["group"].as_str())?);
            s.source_key = opt_str(v, "srcKey");
            store.schedule_upsert(s).map_err(e)?;
        }
        "edit_event" => {
            let id = target()?;
            let mut s = store
                .schedule_list()
                .map_err(e)?
                .into_iter()
                .find(|s| s.id == id)
                .ok_or_else(gone)?;
            fill_sched(&mut s, v, group_id(store, v["group"].as_str())?);
            store.schedule_upsert(s).map_err(e)?;
        }
        "delete_task" => store.task_delete(&target()?).map_err(e)?,
        "delete_event" => store.schedule_delete(&target()?).map_err(e)?,
        "delete_group" => store.group_delete(&target()?).map_err(e)?,
        "delete_feed" => crate::feeds::remove_feed(store, secrets, &target()?)?,
        "add_feed" => {
            let group = group_id(store, v["group"].as_str())?;
            crate::feeds::add_feed(
                store,
                secrets,
                v["label"].as_str().unwrap_or(""),
                v["url"].as_str().unwrap_or(""),
                group.as_deref(),
            )?;
        }
        "set_check_times" => {
            let times: Vec<String> = serde_json::from_value(v["times"].clone()).unwrap_or_default();
            crate::scheduler::set_check_times(store, &times)?;
        }
        other => return Err(format!("unknown action {other}")),
    }
    Ok(())
}

/// Applies exactly the given proposals, groups first so new items can use new groups. Review
/// suggestions behind applied proposals are marked applied; `dismiss` lists the suggestions the
/// user turned down, so Check doesn't offer them again.
pub fn apply(store: &Store, secrets: &Secrets, list: &[Proposal], dismiss: &[String]) -> Applied {
    let mut sorted: Vec<&Proposal> = list.iter().collect();
    sorted.sort_by_key(|p| rank(&p.action));
    let mut out = Applied::default();
    let mut done = Vec::new();
    let states: std::collections::HashMap<String, String> = store
        .suggestions_list(None)
        .unwrap_or_default()
        .into_iter()
        .map(|s| (s.id, s.state))
        .collect();
    for p in sorted {
        if let Some(sid) = &p.suggestion_id {
            if states.get(sid).is_some_and(|st| st != "pending") {
                out.errors
                    .push(format!("{}: already handled in another chat", p.summary));
                continue;
            }
        }
        match apply_one(store, secrets, p) {
            Ok(()) => {
                out.applied += 1;
                done.extend(p.suggestion_id.clone());
            }
            Err(err) => out.errors.push(format!("{}: {err}", p.summary)),
        }
    }
    let note = |r: crate::store::Result<()>, out: &mut Applied| {
        if let Err(e) = r {
            out.errors.push(format!("Review list: {e}"));
        }
    };
    if !done.is_empty() {
        note(store.suggestions_set_state(&done, "applied"), &mut out);
    }
    let dismiss: Vec<String> = dismiss
        .iter()
        .filter(|d| !done.contains(d))
        .cloned()
        .collect();
    if !dismiss.is_empty() {
        note(store.suggestions_set_state(&dismiss, "dismissed"), &mut out);
    }
    out
}

/// What Check found, as chat proposals.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewLoad {
    pub proposals: Vec<Proposal>,
    /// Suggestions dropped as duplicates or unusable (already dismissed), with the reason.
    pub skipped: Vec<String>,
}

impl Toolbox {
    /// Turns one pending Review suggestion into a proposal, validated like the AI's own.
    pub fn adopt(&mut self, s: &crate::store::Suggestion) -> Result<(), String> {
        let p = &s.payload;
        let text = |k: &str| {
            p[k].as_str()
                .map(str::trim)
                .filter(|x| !x.is_empty())
                .map(str::to_string)
        };
        // Only keep a group the agenda actually has.
        let group = text("groupName")
            .or_else(|| text("class"))
            .filter(|g| self.group_ref(g).is_ok());
        let mut notes = text("notes")
            .map(|n| crate::ics::notes_text(&n))
            .filter(|n| !n.is_empty());
        if let Some(url) = s.source_url.as_deref().filter(|u| !u.is_empty()) {
            notes = Some(match notes {
                Some(n) => format!("{n}\nSource: {url}"),
                None => format!("Source: {url}"),
            });
        }
        let mut args = json!({
            "title": text("title"), "group": group, "notes": notes, "repeatRule": text("repeatRule"),
            "notify": p["notify"].as_bool().unwrap_or(false)
        });
        let target = s.target_id.clone().unwrap_or_default();
        let tool = match s.action.as_str() {
            "add_task" => {
                args["dueDate"] = json!(text("dueDate"));
                args["startTime"] = json!(text("startTime"));
                args["durationMin"] = p["durationMin"].clone();
                "propose_add_task"
            }
            "add_event" | "add_block" => {
                args["kind"] = json!(if s.action == "add_block" {
                    Some("block".to_string())
                } else {
                    text("kind")
                });
                args["date"] = json!(text("date").or_else(|| text("dueDate")));
                args["weekdays"] = p["weekdays"].clone();
                args["startTime"] = json!(text("startTime"));
                args["endTime"] = json!(text("endTime"));
                "propose_add_event"
            }
            "update_task" | "update_event" => {
                let mut edit = json!({ "id": target });
                for k in ["title", "dueDate", "date", "startTime", "endTime"] {
                    if let Some(v) = text(k) {
                        edit[k] = json!(v);
                    }
                }
                args = edit;
                "propose_edit"
            }
            "complete_task" => {
                args = json!({ "id": target, "completed": true });
                "propose_edit"
            }
            "cancel_task" => {
                args = json!({ "id": target });
                "propose_delete"
            }
            other => return Err(format!("unknown kind of suggestion {other}")),
        };
        if let Value::Object(m) = &mut args {
            m.retain(|_, v| !v.is_null());
        }
        self.call(tool, &args)?;
        let src = match &s.evidence {
            Some(ev) if !ev.trim().is_empty() => format!("{} · {}", s.source_label, ev.trim()),
            _ => s.source_label.clone(),
        };
        if let Some(last) = self.proposals.last_mut() {
            last.suggestion_id = Some(s.id.clone());
            last.source = Some(src.chars().take(240).collect());
            if let (Some(key), true) = (text("srcKey"), last.action.starts_with("add_")) {
                last.data["srcKey"] = json!(key);
            }
        }
        self.save()
    }
}

/// Adds Check's pending suggestions (not the planner's) to `existing` proposals. Unusable or
/// duplicate suggestions are dismissed and reported.
pub fn review_load(store: &Store, existing: Vec<Proposal>) -> Result<ReviewLoad, String> {
    let snap = Snapshot::load(store)?;
    let mut tb = Toolbox::new(snap, existing);
    let pending = store
        .suggestions_list(Some("pending"))
        .map_err(|e| e.to_string())?;
    let mut skipped = Vec::new();
    let mut drop = Vec::new();
    for s in pending.iter().filter(|s| s.source != "planner") {
        if tb
            .proposals
            .iter()
            .any(|p| p.suggestion_id.as_deref() == Some(s.id.as_str()))
        {
            continue;
        }
        if let Err(e) = tb.adopt(s) {
            let title = s.payload["title"].as_str().unwrap_or("item");
            skipped.push(format!("“{title}” from {}: {e}", s.source_label));
            drop.push(s.id.clone());
        }
    }
    if !drop.is_empty() {
        store
            .suggestions_set_state(&drop, "dismissed")
            .map_err(|e| e.to_string())?;
    }
    Ok(ReviewLoad {
        proposals: tb.proposals,
        skipped,
    })
}

// ---------- Saved chats ----------

/// Saved chats kept; older ones are deleted.
const MAX_CHATS: i64 = 60;

/// A saved conversation: `data` is the chat as the UI keeps it (messages, proposals, ticks).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedChat {
    pub id: String,
    pub title: String,
    pub updated_at: i64,
    pub data: Value,
}

/// Saved chats, newest first.
pub fn chats_all(store: &Store) -> Result<Vec<SavedChat>, String> {
    store
        .with_conn(|c| {
            c.prepare(
                "SELECT id, title, updated_at, data_json FROM chats ORDER BY updated_at DESC",
            )?
            .query_map([], |r| {
                let data: String = r.get(3)?;
                Ok(SavedChat {
                    id: r.get(0)?,
                    title: r.get(1)?,
                    updated_at: r.get(2)?,
                    data: serde_json::from_str(&data).unwrap_or(Value::Null),
                })
            })?
            .collect()
        })
        .map_err(|e| e.to_string())
}

/// Saves a chat and keeps only the newest `MAX_CHATS`.
pub fn chat_put(store: &Store, chat: &SavedChat) -> Result<(), String> {
    let id = chat.id.trim();
    if id.is_empty() {
        return Err("A chat needs an id.".into());
    }
    let title: String = chat.title.trim().chars().take(120).collect();
    store
        .with_conn(|c| {
            c.execute(
                "INSERT INTO chats (id, title, updated_at, data_json) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(id) DO UPDATE SET title = excluded.title, updated_at = excluded.updated_at,
                    data_json = excluded.data_json",
                rusqlite::params![id, title, chat.updated_at, chat.data.to_string()],
            )?;
            c.execute(
                "DELETE FROM chats WHERE id NOT IN (SELECT id FROM chats ORDER BY updated_at DESC LIMIT ?1)",
                [MAX_CHATS],
            )?;
            Ok(())
        })
        .map_err(|e| e.to_string())
}

pub fn chat_remove(store: &Store, id: &str) -> Result<(), String> {
    store
        .with_conn(|c| c.execute("DELETE FROM chats WHERE id = ?1", [id]))
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn chats_list(store: tauri::State<'_, Store>) -> Result<Vec<SavedChat>, String> {
    chats_all(&store)
}

#[tauri::command]
pub fn chat_save(store: tauri::State<'_, Store>, chat: SavedChat) -> Result<(), String> {
    chat_put(&store, &chat)
}

#[tauri::command]
pub fn chat_delete(store: tauri::State<'_, Store>, id: String) -> Result<(), String> {
    chat_remove(&store, &id)
}

// ---------- Tauri commands ----------

#[tauri::command]
pub async fn assistant_run(app: tauri::AppHandle, input: RunInput) -> Result<RunOutput, String> {
    use tauri::{Emitter, Manager};
    tauri::async_runtime::spawn_blocking(move || {
        let (store, secrets) = (app.state::<Store>(), app.state::<Secrets>());
        let progress = |text: String| {
            let _ = app.emit("assistant-progress", text);
        };
        crate::assistant_run::run(&store, &secrets, &input, &progress)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn assistant_apply(
    store: tauri::State<'_, Store>,
    secrets: tauri::State<'_, Secrets>,
    proposals: Vec<Proposal>,
    dismiss: Vec<String>,
) -> Applied {
    apply(&store, &secrets, &proposals, &dismiss)
}

#[tauri::command]
pub fn assistant_review_load(
    store: tauri::State<'_, Store>,
    existing: Vec<Proposal>,
) -> Result<ReviewLoad, String> {
    review_load(&store, existing)
}

#[tauri::command]
pub fn assistant_cancel() {
    crate::assistant_run::cancel();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::MemStore;

    const ICS: &str = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:1\r\nSUMMARY:Winter Break\r\nDTSTART;VALUE=DATE:20261221\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:2\r\nSUMMARY:Classes Resume\r\nDTSTART;VALUE=DATE:20270105\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

    fn ok_fetch(_: &str) -> Result<String, String> {
        Ok(ICS.into())
    }
    fn bad_fetch(_: &str) -> Result<String, String> {
        Err(
            "The calendar link returned HTTP 404; copy it again from your calendar settings."
                .into(),
        )
    }

    fn setup() -> (Store, Secrets, Task) {
        let store = Store::open_in_memory().unwrap();
        let t = store
            .task_upsert(Task {
                id: String::new(),
                title: "Essay 1".into(),
                due_date: Some("2026-12-04".into()),
                start_time: None,
                duration_min: None,
                group_id: Some("grp_school".into()),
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
        (store, Secrets(Box::new(MemStore::default())), t)
    }

    fn toolbox(store: &Store) -> Toolbox {
        let mut snap = Snapshot::load(store).unwrap();
        snap.today = "2026-12-01".into();
        let mut tb = Toolbox::new(snap, vec![]);
        tb.fetcher = ok_fetch;
        tb
    }

    #[test]
    fn proposals_never_touch_the_database() {
        let (store, _, t) = setup();
        let before = (
            store.tasks_list().unwrap(),
            store.schedule_list().unwrap(),
            store.groups_list().unwrap(),
        );
        let mut tb = toolbox(&store);
        tb.call("propose_add_group", &json!({ "name": "PHYS 2425" }))
            .unwrap();
        tb.call(
            "propose_add_task",
            &json!({ "title": "Lab report", "dueDate": "2026-12-08", "group": "PHYS 2425" }),
        )
        .unwrap();
        tb.call("propose_add_event", &json!({ "title": "Physics", "weekdays": ["mon", "Wednesday"], "startTime": "10:00", "endTime": "11:15" })).unwrap();
        tb.call(
            "mcp__agenda__propose_edit",
            &json!({ "id": t.id, "dueDate": "2026-12-06" }),
        )
        .unwrap();
        tb.call("propose_delete", &json!({ "id": t.id })).unwrap();
        tb.call(
            "propose_add_feed",
            &json!({ "label": "Westfield ISD", "url": "webcal://example.org/cal.ics" }),
        )
        .unwrap();
        tb.call(
            "propose_check_times",
            &json!({ "times": ["15:00", "7:00"] }),
        )
        .unwrap();
        assert_eq!(tb.proposals.len(), 7);
        assert_eq!(
            before,
            (
                store.tasks_list().unwrap(),
                store.schedule_list().unwrap(),
                store.groups_list().unwrap()
            )
        );
        assert!(store.feeds_all().unwrap().is_empty());
        assert_eq!(tb.proposals[2].data["weekdays"], json!(["Mon", "Wed"]));
        assert_eq!(tb.proposals[2].data["kind"], "class");
        assert_eq!(tb.proposals[5].data["url"], "https://example.org/cal.ics");
        assert_eq!(tb.proposals[6].data["times"], json!(["07:00", "15:00"]));
    }

    #[test]
    fn bad_input_comes_back_as_an_error_the_ai_can_fix() {
        let (store, _, t) = setup();
        let mut tb = toolbox(&store);
        assert!(tb
            .call(
                "propose_add_task",
                &json!({ "title": "X", "dueDate": "Dec 4" })
            )
            .unwrap_err()
            .contains("YYYY-MM-DD"));
        assert!(tb
            .call(
                "propose_add_task",
                &json!({ "title": "X", "repeatRule": "weekly" })
            )
            .unwrap_err()
            .contains("dueDate"));
        assert!(tb
            .call(
                "propose_add_task",
                &json!({ "title": "X", "group": "Nope" })
            )
            .unwrap_err()
            .contains("School"));
        assert!(tb.call("propose_add_event", &json!({ "title": "X", "date": "2026-12-05", "startTime": "10:00", "endTime": "09:00" })).unwrap_err().contains("after"));
        assert!(tb
            .call(
                "propose_add_event",
                &json!({ "title": "X", "kind": "class", "startTime": "10:00", "endTime": "11:00" })
            )
            .unwrap_err()
            .contains("weekdays"));
        assert!(tb
            .call(
                "propose_add_task",
                &json!({ "title": "essay 1 ", "dueDate": "2026-12-04" })
            )
            .unwrap_err()
            .contains(&t.id));
        assert!(tb
            .call(
                "propose_edit",
                &json!({ "id": "tsk_missing", "title": "Y" })
            )
            .is_err());
        assert!(tb
            .call("propose_edit", &json!({ "id": t.id, "title": "Essay 1" }))
            .unwrap_err()
            .contains("nothing"));
        assert!(tb.proposals.is_empty());
    }

    #[test]
    fn a_broken_calendar_link_is_flagged() {
        let (store, _, _) = setup();
        let mut tb = toolbox(&store);
        tb.fetcher = bad_fetch;
        let r = tb
            .call(
                "check_calendar_link",
                &json!({ "url": "https://example.org/x.ics" }),
            )
            .unwrap();
        assert_eq!(r["ok"], false);
        assert!(r["message"].as_str().unwrap().contains("404"));
        assert!(tb
            .call(
                "propose_add_feed",
                &json!({ "label": "X", "url": "https://example.org/x.ics" })
            )
            .is_err());
        tb.fetcher = ok_fetch;
        let r = tb
            .call(
                "check_calendar_link",
                &json!({ "url": "https://example.org/x.ics" }),
            )
            .unwrap();
        assert_eq!(
            (r["ok"].clone(), r["events"].clone()),
            (json!(true), json!(2))
        );
        assert_eq!(r["upcoming"][0], "2026-12-21 Winter Break");
    }

    #[test]
    fn apply_runs_exactly_the_chosen_proposals() {
        let (store, secrets, t) = setup();
        let mut tb = toolbox(&store);
        tb.call(
            "propose_add_task",
            &json!({ "title": "Lab report", "dueDate": "2026-12-08", "group": "PHYS 2425" }),
        )
        .unwrap_err();
        tb.call(
            "propose_add_task",
            &json!({ "title": "Lab report", "dueDate": "2026-12-08", "group": "phys 2425" }),
        )
        .ok();
        tb.call(
            "propose_add_group",
            &json!({ "name": "PHYS 2425", "color": "#123456" }),
        )
        .unwrap();
        tb.call(
            "propose_add_task",
            &json!({ "title": "Lab report", "dueDate": "2026-12-08", "group": "phys 2425" }),
        )
        .unwrap();
        tb.call(
            "propose_add_event",
            &json!({ "title": "Mom's birthday", "date": "2027-03-02", "repeatRule": "yearly" }),
        )
        .unwrap();
        tb.call(
            "propose_edit",
            &json!({ "id": t.id, "dueDate": "2026-12-06", "notes": "Draft first" }),
        )
        .unwrap();
        tb.call(
            "propose_add_feed",
            &json!({ "label": "Westfield ISD", "url": "https://example.org/cal.ics" }),
        )
        .unwrap();
        tb.call("propose_delete", &json!({ "id": "grp_work" }))
            .unwrap();
        tb.call("propose_add_task", &json!({ "title": "Changed my mind" }))
            .unwrap();
        tb.call("withdraw_proposal", &json!({ "proposalId": "p7" }))
            .unwrap();
        let ids: Vec<&str> = tb.proposals.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, ["p1", "p2", "p3", "p4", "p5", "p6"]);

        // The user unticks the feed (p5). Reversed order: the task still lands in its new group.
        let chosen: Vec<Proposal> = tb
            .proposals
            .iter()
            .filter(|p| p.id != "p5")
            .cloned()
            .rev()
            .collect();
        let res = apply(&store, &secrets, &chosen, &[]);
        assert_eq!(
            res,
            Applied {
                applied: 5,
                errors: vec![]
            }
        );
        assert!(!store
            .tasks_list()
            .unwrap()
            .iter()
            .any(|x| x.title == "Changed my mind"));

        let groups = store.groups_list().unwrap();
        let phys = groups.iter().find(|g| g.name == "PHYS 2425").unwrap();
        assert!(!groups.iter().any(|g| g.id == "grp_work"));
        let tasks = store.tasks_list().unwrap();
        let lab = tasks.iter().find(|x| x.title == "Lab report").unwrap();
        assert_eq!(lab.group_id.as_deref(), Some(phys.id.as_str()));
        let essay = tasks.iter().find(|x| x.id == t.id).unwrap();
        assert_eq!(
            (essay.due_date.as_deref(), essay.notes.as_deref()),
            (Some("2026-12-06"), Some("Draft first"))
        );
        assert_eq!(essay.group_id.as_deref(), Some("grp_school"));
        let bday = &store.schedule_list().unwrap()[0];
        assert_eq!(
            (bday.repeat_rule.as_deref(), bday.start_time.as_str()),
            (Some("yearly"), "")
        );
        assert!(store.feeds_all().unwrap().is_empty());

        let feed: Vec<Proposal> = tb
            .proposals
            .iter()
            .filter(|p| p.id == "p5")
            .cloned()
            .collect();
        assert_eq!(apply(&store, &secrets, &feed, &[]).applied, 1);
        let feeds = store.feeds_all().unwrap();
        assert_eq!(feeds[0]["label"], "Westfield ISD");
        let link = secrets
            .0
            .get(&crate::secrets::feed_key(feeds[0]["id"].as_str().unwrap()))
            .unwrap();
        assert_eq!(link.as_deref(), Some("https://example.org/cal.ics"));
    }

    #[test]
    fn apply_reports_items_that_vanished() {
        let (store, secrets, t) = setup();
        let mut tb = toolbox(&store);
        tb.call("propose_edit", &json!({ "id": t.id, "title": "Essay one" }))
            .unwrap();
        store.task_delete(&t.id).unwrap();
        let res = apply(&store, &secrets, &tb.proposals, &[]);
        assert_eq!(res.applied, 0);
        assert!(res.errors[0].contains("no longer exists"));
    }

    #[test]
    fn proposals_survive_a_round_trip_through_the_session_dir() {
        let (store, _, _) = setup();
        let dir = tempfile::tempdir().unwrap();
        let snap = Snapshot::load(&store).unwrap();
        Toolbox::write_dir(dir.path(), &snap, &[]).unwrap();
        let mut tb = Toolbox::open_dir(dir.path()).unwrap();
        tb.call("propose_add_task", &json!({ "title": "Read ch. 4" }))
            .unwrap();
        let back = Toolbox::read_proposals(dir.path()).unwrap();
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].summary, "Add task “Read ch. 4”");
    }

    #[test]
    fn the_prompt_carries_history_proposals_and_files() {
        let input = RunInput {
            message: "Add my school calendar".into(),
            history: vec![
                ChatTurn {
                    role: "user".into(),
                    content: "hi".into(),
                },
                ChatTurn {
                    role: "assistant".into(),
                    content: "hello".into(),
                },
            ],
            proposals: vec![Proposal {
                id: "p1".into(),
                action: "add_task".into(),
                target_id: None,
                data: Value::Null,
                summary: "Add task “A”".into(),
                before: None,
                suggestion_id: None,
                source: Some("Email from school".into()),
            }],
            file_texts: vec![FileText {
                name: "syllabus.pdf".into(),
                content: "Exam 1: Oct 3".into(),
            }],
            images: vec![],
        };
        let p = user_prompt(&input);
        assert!(p.contains("User: hi\nAssistant: hello"));
        assert!(p.contains("- p1: Add task “A”"));
        assert!(p.contains("Attached file “syllabus.pdf”:\nExam 1: Oct 3"));
        assert!(p.ends_with("User: Add my school calendar"));
        assert!(instructions("2026-12-01").contains("Tuesday, 2026-12-01"));
    }

    fn suggestion(
        id: &str,
        source: &str,
        action: &str,
        target: Option<&str>,
        payload: Value,
    ) -> crate::store::Suggestion {
        crate::store::Suggestion {
            id: id.into(),
            source: source.into(),
            source_label: if source == "feed" {
                "Westfield ISD".into()
            } else {
                "Email: Bio syllabus".into()
            },
            source_url: None,
            action: action.into(),
            target_id: target.map(str::to_string),
            payload,
            evidence: Some("Fri Dec 4".into()),
            confidence: 1.0,
            state: "pending".into(),
            created_at: 0,
        }
    }

    #[test]
    fn review_loads_check_results_and_settles_them_on_apply() {
        let (store, secrets, t) = setup();
        store
            .suggestions_add(&[
                suggestion("s1", "feed", "add_event", None, json!({ "title": "Winter Break", "kind": "event", "date": "2026-12-21", "startTime": "", "endTime": "", "srcKey": "fd_1|u2" })),
                suggestion("s2", "email", "add_task", None, json!({ "title": "Bio lab report", "dueDate": "2026-12-09", "groupName": "School" })),
                suggestion("s3", "email", "add_task", None, json!({ "title": "Essay 1", "dueDate": "2026-12-04" })),
                suggestion("s4", "email", "cancel_task", Some(&t.id), json!({ "title": "Essay 1" })),
                suggestion("s5", "planner", "add_block", None, json!({ "title": "Study", "date": "2026-12-01", "startTime": "16:00", "endTime": "17:00" })),
            ])
            .unwrap();

        let loaded = review_load(&store, vec![]).unwrap();
        let got: Vec<(&str, &str)> = loaded
            .proposals
            .iter()
            .map(|p| (p.suggestion_id.as_deref().unwrap(), p.action.as_str()))
            .collect();
        assert_eq!(
            got,
            [
                ("s1", "add_event"),
                ("s2", "add_task"),
                ("s4", "delete_task")
            ]
        );
        assert_eq!(
            loaded.skipped.len(),
            1,
            "the duplicate of Essay 1 is dropped"
        );
        assert_eq!(
            loaded.proposals[0].source.as_deref(),
            Some("Westfield ISD · Fri Dec 4")
        );
        assert_eq!(loaded.proposals[1].data["group"], "School");
        // Loading again adds nothing new.
        assert_eq!(
            review_load(&store, loaded.proposals.clone())
                .unwrap()
                .proposals
                .len(),
            3
        );

        // The user keeps the break and the lab report, and turns down deleting the essay.
        let keep: Vec<Proposal> = loaded.proposals[..2].to_vec();
        let res = apply(&store, &secrets, &keep, &["s4".to_string()]);
        assert_eq!(
            res,
            Applied {
                applied: 2,
                errors: vec![]
            }
        );
        let state = |id: &str| {
            store
                .suggestions_list(None)
                .unwrap()
                .into_iter()
                .find(|s| s.id == id)
                .unwrap()
                .state
        };
        assert_eq!(
            (
                state("s1"),
                state("s2"),
                state("s3"),
                state("s4"),
                state("s5")
            ),
            (
                "applied".into(),
                "applied".into(),
                "dismissed".into(),
                "dismissed".into(),
                "pending".into()
            )
        );
        let brk = store
            .schedule_list()
            .unwrap()
            .into_iter()
            .find(|s| s.title == "Winter Break")
            .unwrap();
        assert_eq!(
            brk.source_key.as_deref(),
            Some("fd_1|u2"),
            "feeds recognise it next time"
        );
        assert!(
            store.tasks_list().unwrap().iter().any(|x| x.id == t.id),
            "essay kept"
        );
        let again = apply(&store, &secrets, &keep, &[]);
        assert_eq!(again.applied, 0, "a Review item is applied only once");
        assert!(again.errors[0].contains("already handled"));
    }

    #[test]
    fn a_proposal_can_be_explained_and_keeps_its_links() {
        let (store, _, _) = setup();
        store
            .suggestions_add(&[suggestion("s1", "feed", "add_event", None, json!({ "title": "12 Days of Griffmas: Festive Fantasy", "date": "2026-12-17", "srcKey": "fd_2|u7" }))])
            .unwrap();
        let loaded = review_load(&store, vec![]).unwrap();
        let mut tb = Toolbox::new(Snapshot::load(&store).unwrap(), loaded.proposals);
        tb.call(
            "update_proposal",
            &json!({ "proposalId": "p1", "notes": "Spirit week: dress-up theme day." }),
        )
        .unwrap();
        let p = &tb.proposals[0];
        assert_eq!(p.data["notes"], "Spirit week: dress-up theme day.");
        assert_eq!(p.data["srcKey"], "fd_2|u7");
        assert_eq!(p.suggestion_id.as_deref(), Some("s1"));
        assert!(tb
            .call(
                "update_proposal",
                &json!({ "proposalId": "p1", "date": "soon" })
            )
            .is_err());
        assert!(tb
            .call("update_proposal", &json!({ "proposalId": "p9" }))
            .is_err());
    }

    #[test]
    fn chats_are_saved_updated_and_deleted() {
        let (store, _, _) = setup();
        let chat = |id: &str, at: i64| SavedChat {
            id: id.into(),
            title: format!("Chat {id}"),
            updated_at: at,
            data: json!({ "history": [{ "role": "user", "content": "hi" }] }),
        };
        chat_put(&store, &chat("a", 1)).unwrap();
        chat_put(&store, &chat("b", 2)).unwrap();
        let mut a = chat("a", 3);
        a.title = "Renamed".into();
        chat_put(&store, &a).unwrap();
        let all = chats_all(&store).unwrap();
        assert_eq!(
            all.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(),
            ["a", "b"],
            "newest first"
        );
        assert_eq!(all[0].title, "Renamed");
        assert_eq!(all[0].data["history"][0]["content"], "hi");
        chat_remove(&store, "a").unwrap();
        assert_eq!(chats_all(&store).unwrap().len(), 1);
        for i in 0..70 {
            chat_put(&store, &chat(&format!("c{i}"), 10 + i)).unwrap();
        }
        let all = chats_all(&store).unwrap();
        assert_eq!(all.len(), MAX_CHATS as usize);
        assert_eq!(all[0].id, "c69");
    }
}
