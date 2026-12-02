//! The SQLite database: groups, tasks, schedule items, feeds, accounts, Review suggestions,
//! check runs, saved chats and settings. Secrets never go here (see `secrets`).

use std::fmt;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{Datelike, NaiveDate};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug)]
pub enum Error {
    Db(rusqlite::Error),
    Json(serde_json::Error),
    Io(std::io::Error),
    Invalid(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Db(e) => write!(f, "database error: {e}"),
            Error::Json(e) => write!(f, "invalid JSON: {e}"),
            Error::Io(e) => write!(f, "file error: {e}"),
            Error::Invalid(m) => write!(f, "{m}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Error::Db(e)
    }
}

impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        Error::Json(e)
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// Milliseconds since the Unix epoch.
pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// A unique id like `tsk_1733000000000_7`: prefix, time, and a counter for ids made in the same millisecond.
pub fn gen_id(prefix: &str) -> String {
    static SEQ: AtomicU32 = AtomicU32::new(0);
    format!(
        "{prefix}_{}_{}",
        now_ms(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    )
}

/// Checks if a dated item with `base_date` (`YYYY-MM-DD`) and optional `repeat_rule`
/// (`daily` | `weekdays` | `weekly` | `monthly` | `yearly`) occurs on `target`.
pub fn date_matches_repeat(base_date: &str, repeat_rule: Option<&str>, target: NaiveDate) -> bool {
    let Ok(base) = NaiveDate::parse_from_str(base_date.trim(), "%Y-%m-%d") else {
        return false;
    };
    if target == base {
        return true;
    }
    if target < base {
        return false;
    }
    let Some(rule) = repeat_rule
        .map(str::trim)
        .filter(|r| !r.is_empty() && *r != "none")
    else {
        return false;
    };
    match rule {
        "daily" => true,
        "weekdays" => !matches!(
            target.weekday(),
            chrono::Weekday::Sat | chrono::Weekday::Sun
        ),
        "weekly" => target.weekday() == base.weekday(),
        "monthly" => {
            let max_day = NaiveDate::from_ymd_opt(target.year(), target.month(), 1)
                .and_then(|d| d.checked_add_months(chrono::Months::new(1)))
                .and_then(|d| d.pred_opt())
                .map(|d| d.day())
                .unwrap_or(28);
            target.day() == base.day().min(max_day)
        }
        "yearly" => {
            let max_day = NaiveDate::from_ymd_opt(target.year(), base.month(), 1)
                .and_then(|d| d.checked_add_months(chrono::Months::new(1)))
                .and_then(|d| d.pred_opt())
                .map(|d| d.day())
                .unwrap_or(28);
            target.month() == base.month() && target.day() == base.day().min(max_day)
        }
        _ => false,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Group {
    pub id: String,
    pub name: String,
    pub color: String,
    pub sort_order: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    pub id: String,
    pub title: String,
    pub due_date: Option<String>,
    pub start_time: Option<String>,
    pub duration_min: Option<i64>,
    pub group_id: Option<String>,
    pub repeat_rule: Option<String>,
    #[serde(default)]
    pub notify: bool,
    pub notes: Option<String>,
    pub completed: bool,
    pub completed_at: Option<i64>,
    pub source_key: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleItem {
    pub id: String,
    pub title: String,
    /// `'class' | 'event' | 'block' | 'tag'` (a tag labels a whole day, e.g. "A Day")
    pub kind: String,
    pub group_id: Option<String>,
    /// `YYYY-MM-DD` for dated events/blocks, or `None` for recurring classes.
    pub date: Option<String>,
    /// Weekday names (`["Mon","Wed","Fri"]`) for recurring classes/events.
    pub weekdays: Option<Vec<String>>,
    pub start_time: String,
    pub end_time: String,
    #[serde(default)]
    pub repeat_rule: Option<String>,
    #[serde(default)]
    pub notify: bool,
    pub notes: Option<String>,
    pub source_key: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Suggestion {
    pub id: String,
    /// `'email' | 'feed' | 'web' | 'planner' | 'import'`
    pub source: String,
    pub source_label: String,
    pub source_url: Option<String>,
    /// `'add_task' | 'update_task' | 'complete_task' | 'cancel_task' | 'add_event' | 'update_event' | 'add_block'`
    pub action: String,
    pub target_id: Option<String>,
    pub payload: Value,
    pub evidence: Option<String>,
    pub confidence: f64,
    /// `'pending' | 'applied' | 'dismissed' | 'replaced'`
    pub state: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    pub id: i64,
    pub kind: String,
    pub started_at: i64,
    pub ended_at: Option<i64>,
    pub summary: Option<String>,
    pub error: Option<String>,
}

pub struct Store {
    conn: Mutex<Connection>,
}

impl Store {
    /// Opens or creates the database file in WAL mode, readable only by the user on Unix.
    pub fn open(file: &Path) -> Result<Self> {
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let conn = Connection::open(file)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o600))?;
        }
        conn.pragma_update(None, "journal_mode", "WAL")?;
        Self::init(conn)
    }

    #[cfg(test)]
    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    /// Creates missing tables and columns, seeds the default groups, and runs one-time data fixes.
    fn init(conn: Connection) -> Result<Self> {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS groups (
                id TEXT PRIMARY KEY NOT NULL,
                name TEXT NOT NULL,
                color TEXT NOT NULL,
                sort_order INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE IF NOT EXISTS tasks (
                id TEXT PRIMARY KEY NOT NULL,
                title TEXT NOT NULL,
                due_date TEXT,
                start_time TEXT,
                duration_min INTEGER,
                group_id TEXT,
                repeat_rule TEXT,
                notify INTEGER NOT NULL DEFAULT 0,
                notes TEXT,
                completed INTEGER NOT NULL DEFAULT 0,
                completed_at INTEGER,
                source_key TEXT,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS schedule_items (
                id TEXT PRIMARY KEY NOT NULL,
                title TEXT NOT NULL,
                kind TEXT NOT NULL,
                group_id TEXT,
                date TEXT,
                weekdays TEXT,
                start_time TEXT NOT NULL,
                end_time TEXT NOT NULL,
                repeat_rule TEXT,
                notify INTEGER NOT NULL DEFAULT 0,
                notes TEXT,
                source_key TEXT,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS feeds (
                id TEXT PRIMARY KEY NOT NULL,
                label TEXT NOT NULL,
                enabled INTEGER NOT NULL DEFAULT 1,
                last_check INTEGER,
                last_error TEXT,
                first_synced INTEGER NOT NULL DEFAULT 0,
                created_at INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS accounts (
                id TEXT PRIMARY KEY NOT NULL,
                label TEXT NOT NULL,
                address TEXT NOT NULL,
                provider TEXT NOT NULL,
                method TEXT NOT NULL,
                host TEXT NOT NULL,
                port INTEGER NOT NULL,
                enabled INTEGER NOT NULL DEFAULT 1,
                watched TEXT NOT NULL DEFAULT '[]',
                cursor TEXT NOT NULL DEFAULT '{}',
                last_check INTEGER,
                last_error TEXT,
                status TEXT NOT NULL DEFAULT 'added',
                created_at INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS inbox (
                id TEXT PRIMARY KEY NOT NULL,
                account_id TEXT NOT NULL,
                msg_uid TEXT NOT NULL,
                subject TEXT NOT NULL,
                sender TEXT NOT NULL,
                received_at INTEGER NOT NULL,
                body TEXT NOT NULL,
                seen INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE IF NOT EXISTS suggestions (
                id TEXT PRIMARY KEY NOT NULL,
                source TEXT NOT NULL,
                source_label TEXT NOT NULL,
                source_url TEXT,
                action TEXT NOT NULL,
                target_id TEXT,
                payload_json TEXT NOT NULL,
                evidence TEXT,
                confidence REAL NOT NULL DEFAULT 1.0,
                state TEXT NOT NULL DEFAULT 'pending',
                created_at INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS runs (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                kind TEXT NOT NULL,
                started_at INTEGER NOT NULL,
                ended_at INTEGER,
                summary TEXT,
                error TEXT
            );
            CREATE TABLE IF NOT EXISTS settings (
                key TEXT PRIMARY KEY NOT NULL,
                value_json TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS chats (
                id TEXT PRIMARY KEY NOT NULL,
                title TEXT NOT NULL,
                updated_at INTEGER NOT NULL,
                data_json TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS reminders_fired (
                key TEXT PRIMARY KEY NOT NULL,
                fired_at INTEGER NOT NULL
            );",
        )?;

        let has_sch_repeat: bool = conn
            .prepare(
                "SELECT 1 FROM pragma_table_info('schedule_items') WHERE name = 'repeat_rule'",
            )?
            .exists([])?;
        if !has_sch_repeat {
            conn.execute("ALTER TABLE schedule_items ADD COLUMN repeat_rule TEXT", [])?;
        }
        let has_feed_group: bool = conn
            .prepare("SELECT 1 FROM pragma_table_info('feeds') WHERE name = 'group_id'")?
            .exists([])?;
        if !has_feed_group {
            conn.execute("ALTER TABLE feeds ADD COLUMN group_id TEXT", [])?;
        }
        Self::migrate_feed_all_day(&conn)?;
        Self::migrate_html_notes(&conn)?;

        // Seed default groups if empty.
        let count: i64 = conn.query_row("SELECT COUNT(*) FROM groups", [], |r| r.get(0))?;
        if count == 0 {
            let defaults = [
                ("grp_school", "School", "#60a5fa", 0),
                ("grp_work", "Work", "#f59e0b", 1),
                ("grp_personal", "Personal", "#34d399", 2),
            ];
            for (id, name, color, ord) in defaults {
                conn.execute(
                    "INSERT INTO groups (id, name, color, sort_order) VALUES (?1, ?2, ?3, ?4)",
                    params![id, name, color, ord],
                )?;
            }
        }

        Ok(Store {
            conn: Mutex::new(conn),
        })
    }

    /// Once: calendar-feed entries that early versions saved as tasks become all-day events
    /// (or day tags like "A Day"); only deadline-like ones stay tasks.
    fn migrate_feed_all_day(conn: &Connection) -> Result<()> {
        const KEY: &str = "migration.feedAllDay";
        let done: bool = conn
            .prepare("SELECT 1 FROM settings WHERE key = ?1")?
            .exists([KEY])?;
        if done {
            return Ok(());
        }
        let tx = conn.unchecked_transaction()?;
        type Row = (
            String,
            String,
            String,
            Option<String>,
            Option<String>,
            String,
            i64,
        );
        let rows: Vec<Row> = tx
            .prepare(
                "SELECT id, title, due_date, group_id, notes, source_key, created_at FROM tasks
                 WHERE completed = 0 AND start_time IS NULL AND due_date IS NOT NULL
                   AND source_key LIKE 'fd!_%' ESCAPE '!'",
            )?
            .query_map([], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                ))
            })?
            .collect::<rusqlite::Result<_>>()?;
        let now = now_ms();
        for (id, title, date, group, notes, key, created) in rows {
            if crate::feeds::is_deadline(&title, "") {
                continue;
            }
            let kind = if crate::feeds::is_day_tag(&title) {
                "tag"
            } else {
                "event"
            };
            tx.execute(
                "INSERT INTO schedule_items (id, title, kind, group_id, date, weekdays, start_time, end_time, repeat_rule, notify, notes, source_key, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, NULL, '', '', NULL, 0, ?6, ?7, ?8, ?9)",
                params![gen_id("sch"), title, kind, group, date, notes, key, created, now],
            )?;
            tx.execute("DELETE FROM tasks WHERE id = ?1", params![id])?;
        }
        let events: Vec<(String, String)> = tx
            .prepare(
                "SELECT id, title FROM schedule_items WHERE kind = 'event' AND start_time = ''",
            )?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        for (id, title) in events {
            if crate::feeds::is_day_tag(&title) {
                tx.execute(
                    "UPDATE schedule_items SET kind = 'tag' WHERE id = ?1",
                    params![id],
                )?;
            }
        }
        tx.execute(
            "INSERT INTO settings (key, value_json) VALUES (?1, 'true')",
            params![KEY],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Once: notes copied from calendar feeds as raw HTML become readable text.
    fn migrate_html_notes(conn: &Connection) -> Result<()> {
        const KEY: &str = "migration.htmlNotes";
        if conn
            .prepare("SELECT 1 FROM settings WHERE key = ?1")?
            .exists([KEY])?
        {
            return Ok(());
        }
        let looks_html = |n: &str| {
            let l = n.to_lowercase();
            [
                "<p", "<br", "<li", "<div", "<b>", "<span", "&nbsp;", "&amp;", "&#39;",
            ]
            .iter()
            .any(|t| l.contains(t))
        };
        let tx = conn.unchecked_transaction()?;
        for table in ["tasks", "schedule_items"] {
            let rows: Vec<(String, String)> = tx
                .prepare(&format!(
                    "SELECT id, notes FROM {table} WHERE notes IS NOT NULL"
                ))?
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?;
            for (id, notes) in rows.into_iter().filter(|(_, n)| looks_html(n)) {
                tx.execute(
                    &format!("UPDATE {table} SET notes = ?2 WHERE id = ?1"),
                    params![id, crate::ics::notes_text(&notes)],
                )?;
            }
        }
        tx.execute(
            "INSERT INTO settings (key, value_json) VALUES (?1, 'true')",
            params![KEY],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Runs `f` with the connection locked.
    pub(crate) fn with_conn<T>(
        &self,
        f: impl FnOnce(&Connection) -> rusqlite::Result<T>,
    ) -> rusqlite::Result<T> {
        f(&self.conn())
    }

    fn conn(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    // ---------- Settings ----------

    /// A setting's JSON value, if set.
    pub fn setting_get(&self, key: &str) -> Result<Option<Value>> {
        let s: Option<String> = self
            .conn()
            .query_row(
                "SELECT value_json FROM settings WHERE key = ?1",
                params![key],
                |r| r.get(0),
            )
            .optional()?;
        match s {
            Some(raw) => Ok(Some(serde_json::from_str(&raw)?)),
            None => Ok(None),
        }
    }

    pub fn setting_set(&self, key: &str, value: &Value) -> Result<()> {
        let raw = serde_json::to_string(value)?;
        self.conn().execute(
            "INSERT INTO settings (key, value_json) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json",
            params![key, raw],
        )?;
        Ok(())
    }

    pub fn settings_all(&self) -> Result<Value> {
        let conn = self.conn();
        let mut st = conn.prepare("SELECT key, value_json FROM settings")?;
        let mut map = serde_json::Map::new();
        let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        for row in rows {
            let (k, raw) = row?;
            if let Ok(v) = serde_json::from_str::<Value>(&raw) {
                map.insert(k, v);
            }
        }
        Ok(Value::Object(map))
    }

    // ---------- Groups ----------

    pub fn groups_list(&self) -> Result<Vec<Group>> {
        let conn = self.conn();
        let mut st = conn
            .prepare("SELECT id, name, color, sort_order FROM groups ORDER BY sort_order, name")?;
        let rows = st.query_map([], |r| {
            Ok(Group {
                id: r.get(0)?,
                name: r.get(1)?,
                color: r.get(2)?,
                sort_order: r.get(3)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn group_upsert(&self, g: &Group) -> Result<Group> {
        let name = g.name.trim();
        if name.is_empty() {
            return Err(Error::Invalid("Group name is required.".into()));
        }
        let id = if g.id.trim().is_empty() {
            gen_id("grp")
        } else {
            g.id.clone()
        };
        let out = Group {
            id,
            name: name.to_string(),
            color: g.color.clone(),
            sort_order: g.sort_order,
        };
        self.conn().execute(
            "INSERT INTO groups (id, name, color, sort_order) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(id) DO UPDATE SET name=excluded.name, color=excluded.color, sort_order=excluded.sort_order",
            params![out.id, out.name, out.color, out.sort_order],
        )?;
        Ok(out)
    }

    /// Deletes a group. Its tasks and events stay, without a group.
    pub fn group_delete(&self, id: &str) -> Result<()> {
        let conn = self.conn();
        conn.execute(
            "UPDATE tasks SET group_id = NULL WHERE group_id = ?1",
            params![id],
        )?;
        conn.execute(
            "UPDATE schedule_items SET group_id = NULL WHERE group_id = ?1",
            params![id],
        )?;
        conn.execute("DELETE FROM groups WHERE id = ?1", params![id])?;
        Ok(())
    }

    // ---------- Tasks ----------

    pub fn tasks_list(&self) -> Result<Vec<Task>> {
        let conn = self.conn();
        let mut st = conn.prepare(
            "SELECT id, title, due_date, start_time, duration_min, group_id, repeat_rule,
                    notify, notes, completed, completed_at, source_key, created_at, updated_at
             FROM tasks ORDER BY completed ASC, COALESCE(due_date, '9999-12-31') ASC, created_at DESC",
        )?;
        let rows = st.query_map([], |r| {
            Ok(Task {
                id: r.get(0)?,
                title: r.get(1)?,
                due_date: r.get(2)?,
                start_time: r.get(3)?,
                duration_min: r.get(4)?,
                group_id: r.get(5)?,
                repeat_rule: r.get(6)?,
                notify: r.get::<_, i64>(7)? != 0,
                notes: r.get(8)?,
                completed: r.get::<_, i64>(9)? != 0,
                completed_at: r.get(10)?,
                source_key: r.get(11)?,
                created_at: r.get(12)?,
                updated_at: r.get(13)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn task_upsert(&self, mut t: Task) -> Result<Task> {
        t.title = t.title.trim().to_string();
        if t.title.is_empty() {
            return Err(Error::Invalid("Task title is required.".into()));
        }
        let now = now_ms();
        if t.id.trim().is_empty() {
            t.id = gen_id("tsk");
            t.created_at = now;
        } else if t.created_at == 0 {
            t.created_at = now;
        }
        t.updated_at = now;
        if t.completed && t.completed_at.is_none() {
            t.completed_at = Some(now);
        } else if !t.completed {
            t.completed_at = None;
        }
        self.conn().execute(
            "INSERT INTO tasks (id, title, due_date, start_time, duration_min, group_id, repeat_rule, notify, notes, completed, completed_at, source_key, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
             ON CONFLICT(id) DO UPDATE SET
                title=excluded.title, due_date=excluded.due_date, start_time=excluded.start_time,
                duration_min=excluded.duration_min, group_id=excluded.group_id, repeat_rule=excluded.repeat_rule,
                notify=excluded.notify, notes=excluded.notes, completed=excluded.completed, completed_at=excluded.completed_at,
                source_key=COALESCE(excluded.source_key, tasks.source_key), updated_at=excluded.updated_at",
            params![
                t.id,
                t.title,
                t.due_date,
                t.start_time,
                t.duration_min,
                t.group_id,
                t.repeat_rule,
                i64::from(t.notify),
                t.notes,
                i64::from(t.completed),
                t.completed_at,
                t.source_key,
                t.created_at,
                t.updated_at
            ],
        )?;
        Ok(t)
    }

    pub fn task_toggle(&self, id: &str, completed: bool) -> Result<()> {
        let now = now_ms();
        let cat = if completed { Some(now) } else { None };
        self.conn().execute(
            "UPDATE tasks SET completed = ?2, completed_at = ?3, updated_at = ?4 WHERE id = ?1",
            params![id, i64::from(completed), cat, now],
        )?;
        Ok(())
    }

    pub fn task_delete(&self, id: &str) -> Result<()> {
        self.conn()
            .execute("DELETE FROM tasks WHERE id = ?1", params![id])?;
        Ok(())
    }

    // ---------- Schedule Items ----------

    pub fn schedule_list(&self) -> Result<Vec<ScheduleItem>> {
        let conn = self.conn();
        let mut st = conn.prepare(
            "SELECT id, title, kind, group_id, date, weekdays, start_time, end_time, repeat_rule, notify, notes, source_key, created_at, updated_at
             FROM schedule_items ORDER BY start_time ASC, title ASC",
        )?;
        let rows = st.query_map([], |r| {
            let wd_raw: Option<String> = r.get(5)?;
            let weekdays = wd_raw.and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok());
            Ok(ScheduleItem {
                id: r.get(0)?,
                title: r.get(1)?,
                kind: r.get(2)?,
                group_id: r.get(3)?,
                date: r.get(4)?,
                weekdays,
                start_time: r.get(6)?,
                end_time: r.get(7)?,
                repeat_rule: r.get(8)?,
                notify: r.get::<_, i64>(9)? != 0,
                notes: r.get(10)?,
                source_key: r.get(11)?,
                created_at: r.get(12)?,
                updated_at: r.get(13)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn schedule_upsert(&self, mut item: ScheduleItem) -> Result<ScheduleItem> {
        item.title = item.title.trim().to_string();
        if item.title.is_empty() {
            return Err(Error::Invalid("Schedule item title is required.".into()));
        }
        if !["class", "event", "block", "tag"].contains(&item.kind.as_str()) {
            return Err(Error::Invalid("Invalid schedule item kind.".into()));
        }
        let now = now_ms();
        if item.id.trim().is_empty() {
            item.id = gen_id("sch");
            item.created_at = now;
        } else if item.created_at == 0 {
            item.created_at = now;
        }
        item.updated_at = now;
        let wd_json = item
            .weekdays
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?;
        self.conn().execute(
            "INSERT INTO schedule_items (id, title, kind, group_id, date, weekdays, start_time, end_time, repeat_rule, notify, notes, source_key, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
             ON CONFLICT(id) DO UPDATE SET
                title=excluded.title, kind=excluded.kind, group_id=excluded.group_id, date=excluded.date,
                weekdays=excluded.weekdays, start_time=excluded.start_time, end_time=excluded.end_time,
                repeat_rule=excluded.repeat_rule, notify=excluded.notify, notes=excluded.notes,
                source_key=COALESCE(excluded.source_key, schedule_items.source_key),
                updated_at=excluded.updated_at",
            params![
                item.id,
                item.title,
                item.kind,
                item.group_id,
                item.date,
                wd_json,
                item.start_time,
                item.end_time,
                item.repeat_rule,
                i64::from(item.notify),
                item.notes,
                item.source_key,
                item.created_at,
                item.updated_at
            ],
        )?;
        Ok(item)
    }

    pub fn schedule_delete(&self, id: &str) -> Result<()> {
        self.conn()
            .execute("DELETE FROM schedule_items WHERE id = ?1", params![id])?;
        Ok(())
    }

    // ---------- Suggestions ----------

    pub fn suggestions_list(&self, state: Option<&str>) -> Result<Vec<Suggestion>> {
        let conn = self.conn();
        let sql = match state {
            Some(_) => "SELECT id, source, source_label, source_url, action, target_id, payload_json, evidence, confidence, state, created_at FROM suggestions WHERE state = ?1 ORDER BY created_at DESC",
            None => "SELECT id, source, source_label, source_url, action, target_id, payload_json, evidence, confidence, state, created_at FROM suggestions ORDER BY created_at DESC",
        };
        let mut st = conn.prepare(sql)?;
        let map_row = |r: &rusqlite::Row| -> rusqlite::Result<Suggestion> {
            let raw: String = r.get(6)?;
            let payload = serde_json::from_str(&raw).unwrap_or(Value::Null);
            Ok(Suggestion {
                id: r.get(0)?,
                source: r.get(1)?,
                source_label: r.get(2)?,
                source_url: r.get(3)?,
                action: r.get(4)?,
                target_id: r.get(5)?,
                payload,
                evidence: r.get(7)?,
                confidence: r.get(8)?,
                state: r.get(9)?,
                created_at: r.get(10)?,
            })
        };
        let rows = if let Some(st_val) = state {
            st.query_map(params![st_val], map_row)?
                .collect::<rusqlite::Result<Vec<_>>>()?
        } else {
            st.query_map([], map_row)?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        Ok(rows)
    }

    pub fn suggestions_add(&self, list: &[Suggestion]) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        for s in list {
            let raw = serde_json::to_string(&s.payload)?;
            tx.execute(
                "INSERT OR REPLACE INTO suggestions
                 (id, source, source_label, source_url, action, target_id, payload_json, evidence, confidence, state, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![
                    s.id,
                    s.source,
                    s.source_label,
                    s.source_url,
                    s.action,
                    s.target_id,
                    raw,
                    s.evidence,
                    s.confidence,
                    s.state,
                    s.created_at
                ],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Replaces any pending day-plan suggestions with a new plan.
    pub fn suggestions_replace_planner(&self, list: &[Suggestion]) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        tx.execute(
            "UPDATE suggestions SET state = 'replaced' WHERE source = 'planner' AND state = 'pending'",
            [],
        )?;
        for s in list {
            let raw = serde_json::to_string(&s.payload)?;
            tx.execute(
                "INSERT OR REPLACE INTO suggestions
                 (id, source, source_label, source_url, action, target_id, payload_json, evidence, confidence, state, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![
                    s.id,
                    s.source,
                    s.source_label,
                    s.source_url,
                    s.action,
                    s.target_id,
                    raw,
                    s.evidence,
                    s.confidence,
                    s.state,
                    s.created_at
                ],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Marks a suggestion applied or dismissed.
    pub fn suggestions_set_state(&self, ids: &[String], state: &str) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        for id in ids {
            tx.execute(
                "UPDATE suggestions SET state = ?2 WHERE id = ?1",
                params![id, state],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Applies one pending suggestion directly into `tasks` or `schedule_items` and marks it `'applied'`.
    pub fn suggestion_apply(&self, id: &str) -> Result<()> {
        let s = self
            .suggestions_list(None)?
            .into_iter()
            .find(|x| x.id == id)
            .ok_or_else(|| Error::Invalid("Suggestion not found.".into()))?;
        let p = &s.payload;
        let groups = self.groups_list()?;
        let group_id = p["groupId"]
            .as_str()
            .filter(|g| !g.is_empty())
            .map(str::to_string)
            .or_else(|| {
                let gname = p["groupName"]
                    .as_str()
                    .or_else(|| p["class"].as_str())
                    .unwrap_or("")
                    .trim();
                if gname.is_empty() {
                    None
                } else {
                    groups
                        .iter()
                        .find(|g| g.name.eq_ignore_ascii_case(gname))
                        .map(|g| g.id.clone())
                }
            });

        let note_with_src = |base: Option<String>| -> Option<String> {
            let mut parts: Vec<String> = base
                .map(|b| b.trim().to_string())
                .filter(|b| !b.is_empty())
                .into_iter()
                .collect();
            if let Some(url) = &s.source_url {
                if !url.is_empty() {
                    parts.push(format!("Source: {url}"));
                }
            }
            if parts.is_empty() {
                None
            } else {
                Some(parts.join("\n"))
            }
        };

        match s.action.as_str() {
            "add_task" => {
                let title = p["title"].as_str().unwrap_or("Untitled task").to_string();
                self.task_upsert(Task {
                    id: String::new(),
                    title,
                    due_date: p["dueDate"].as_str().map(str::to_string),
                    start_time: p["startTime"].as_str().map(str::to_string),
                    duration_min: p["durationMin"].as_i64(),
                    group_id,
                    repeat_rule: p["repeatRule"].as_str().map(str::to_string),
                    notify: p["notify"].as_bool().unwrap_or(false),
                    notes: note_with_src(p["notes"].as_str().map(str::to_string)),
                    completed: false,
                    completed_at: None,
                    source_key: p["srcKey"].as_str().map(str::to_string),
                    created_at: 0,
                    updated_at: 0,
                })?;
            }
            "update_task" => {
                if let Some(tid) = &s.target_id {
                    if let Some(mut existing) =
                        self.tasks_list()?.into_iter().find(|t| &t.id == tid)
                    {
                        if let Some(t) = p["title"].as_str().filter(|x| !x.is_empty()) {
                            existing.title = t.to_string();
                        }
                        if let Some(d) = p["dueDate"].as_str().filter(|x| !x.is_empty()) {
                            existing.due_date = Some(d.to_string());
                        }
                        if let Some(st) = p["startTime"].as_str().filter(|x| !x.is_empty()) {
                            existing.start_time = Some(st.to_string());
                        }
                        if let Some(n) = p["notes"].as_str().filter(|x| !x.is_empty()) {
                            existing.notes = Some(n.to_string());
                        }
                        self.task_upsert(existing)?;
                    }
                }
            }
            "complete_task" => {
                if let Some(tid) = &s.target_id {
                    self.task_toggle(tid, true)?;
                }
            }
            "cancel_task" => {
                if let Some(tid) = &s.target_id {
                    self.task_delete(tid)?;
                }
            }
            "add_event" | "add_block" => {
                let kind = match (s.action.as_str(), p["kind"].as_str()) {
                    ("add_block", _) => "block",
                    (_, Some("tag")) => "tag",
                    _ => "event",
                };
                let title = p["title"].as_str().unwrap_or("Scheduled item").to_string();
                let date = p["date"]
                    .as_str()
                    .or_else(|| p["dueDate"].as_str())
                    .map(str::to_string);
                let weekdays = p["weekdays"].as_array().map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect::<Vec<_>>()
                });
                let start_time = p["startTime"].as_str().unwrap_or("").to_string();
                let end_time = p["endTime"].as_str().unwrap_or("").to_string();
                self.schedule_upsert(ScheduleItem {
                    id: String::new(),
                    title,
                    kind: kind.to_string(),
                    group_id,
                    date,
                    weekdays,
                    start_time,
                    end_time,
                    repeat_rule: p["repeatRule"].as_str().map(str::to_string),
                    notify: p["notify"].as_bool().unwrap_or(false),
                    notes: note_with_src(p["notes"].as_str().map(str::to_string)),
                    source_key: p["srcKey"].as_str().map(str::to_string),
                    created_at: 0,
                    updated_at: 0,
                })?;
            }
            "update_event" => {
                if let Some(eid) = &s.target_id {
                    if let Some(mut existing) =
                        self.schedule_list()?.into_iter().find(|e| &e.id == eid)
                    {
                        if let Some(t) = p["title"].as_str().filter(|x| !x.is_empty()) {
                            existing.title = t.to_string();
                        }
                        if let Some(d) = p["date"].as_str().filter(|x| !x.is_empty()) {
                            existing.date = Some(d.to_string());
                        }
                        if let Some(st) = p["startTime"].as_str().filter(|x| !x.is_empty()) {
                            existing.start_time = st.to_string();
                        }
                        if let Some(et) = p["endTime"].as_str().filter(|x| !x.is_empty()) {
                            existing.end_time = et.to_string();
                        }
                        self.schedule_upsert(existing)?;
                    }
                }
            }
            other => {
                return Err(Error::Invalid(format!(
                    "Unknown suggestion action: {other}"
                )))
            }
        }

        self.suggestions_set_state(&[id.to_string()], "applied")?;
        Ok(())
    }

    // ---------- Runs log ----------

    /// Records the start of a check and returns its id.
    pub fn run_start(&self, kind: &str, started_at: i64) -> Result<i64> {
        let conn = self.conn();
        conn.execute(
            "INSERT INTO runs (kind, started_at) VALUES (?1, ?2)",
            params![kind, started_at],
        )?;
        Ok(conn.last_insert_rowid())
    }

    /// Records how a check ended: a summary, or the error.
    pub fn run_end(
        &self,
        id: i64,
        ended_at: i64,
        summary: Option<&str>,
        error: Option<&str>,
    ) -> Result<()> {
        let conn = self.conn();
        conn.execute(
            "UPDATE runs SET ended_at = ?2, summary = ?3, error = ?4 WHERE id = ?1",
            params![id, ended_at, summary, error],
        )?;
        conn.execute(
            "DELETE FROM runs WHERE id NOT IN (SELECT id FROM runs ORDER BY id DESC LIMIT 100)",
            [],
        )?;
        Ok(())
    }

    /// When the latest check started, so missed checks can be caught up.
    pub fn last_run_start(&self) -> Result<Option<i64>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT started_at FROM runs ORDER BY id DESC LIMIT 1",
                [],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn runs_recent(&self, limit: i64) -> Result<Vec<Run>> {
        let conn = self.conn();
        let mut st = conn.prepare(
            "SELECT id, kind, started_at, ended_at, summary, error FROM runs ORDER BY id DESC LIMIT ?1",
        )?;
        let rows = st.query_map(params![limit], |r| {
            Ok(Run {
                id: r.get(0)?,
                kind: r.get(1)?,
                started_at: r.get(2)?,
                ended_at: r.get(3)?,
                summary: r.get(4)?,
                error: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    // ---------- Notifications fired ----------

    /// Whether a reminder or one-off notice with this key was already shown.
    pub fn was_fired(&self, key: &str) -> Result<bool> {
        Ok(self
            .conn()
            .prepare("SELECT 1 FROM reminders_fired WHERE key = ?1")?
            .exists(params![key])?)
    }

    pub fn mark_fired(&self, key: &str, at: i64) -> Result<()> {
        self.conn().execute(
            "INSERT OR IGNORE INTO reminders_fired (key, fired_at) VALUES (?1, ?2)",
            params![key, at],
        )?;
        Ok(())
    }

    /// Forgets shown reminders older than `before`.
    pub fn prune_fired(&self, before: i64) -> Result<()> {
        self.conn().execute(
            "DELETE FROM reminders_fired WHERE fired_at < ?1",
            params![before],
        )?;
        Ok(())
    }

    // ---------- Backup & Restore ----------

    /// Groups, tasks, schedule items and settings, as a backup file. Never any secrets.
    pub fn export_backup_json(&self) -> Result<Value> {
        Ok(json!({
            "version": 3,
            "exportedAt": now_ms(),
            "groups": self.groups_list()?,
            "tasks": self.tasks_list()?,
            "scheduleItems": self.schedule_list()?,
            "settings": self.settings_all()?,
        }))
    }

    /// Replaces groups, tasks, schedule items and settings with a backup's contents.
    pub fn import_backup_json(&self, v: &Value) -> Result<()> {
        if v["version"].as_i64() != Some(3) {
            return Err(Error::Invalid("This file is not an Agenda backup.".into()));
        }
        let groups: Vec<Group> = serde_json::from_value(v["groups"].clone())?;
        let tasks: Vec<Task> = serde_json::from_value(v["tasks"].clone())?;
        let schedule: Vec<ScheduleItem> = serde_json::from_value(v["scheduleItems"].clone())?;
        let settings = v["settings"].as_object().cloned().unwrap_or_default();

        {
            let mut conn = self.conn();
            let tx = conn.transaction()?;
            tx.execute("DELETE FROM groups", [])?;
            tx.execute("DELETE FROM tasks", [])?;
            tx.execute("DELETE FROM schedule_items", [])?;
            tx.execute("DELETE FROM settings", [])?;
            tx.commit()?;
        }

        for g in groups {
            self.group_upsert(&g)?;
        }
        for t in tasks {
            self.task_upsert(t)?;
        }
        for s in schedule {
            self.schedule_upsert(s)?;
        }
        for (k, val) in settings {
            self.setting_set(&k, &val)?;
        }
        Ok(())
    }
}

fn err_str(e: Error) -> String {
    e.to_string()
}

// ---------- Tauri commands ----------

#[tauri::command]
pub fn groups_list(store: tauri::State<'_, Store>) -> std::result::Result<Vec<Group>, String> {
    store.groups_list().map_err(err_str)
}

#[tauri::command]
pub fn group_upsert(
    store: tauri::State<'_, Store>,
    group: Group,
) -> std::result::Result<Group, String> {
    store.group_upsert(&group).map_err(err_str)
}

#[tauri::command]
pub fn group_delete(store: tauri::State<'_, Store>, id: String) -> std::result::Result<(), String> {
    store.group_delete(&id).map_err(err_str)
}

#[tauri::command]
pub fn tasks_list(store: tauri::State<'_, Store>) -> std::result::Result<Vec<Task>, String> {
    store.tasks_list().map_err(err_str)
}

#[tauri::command]
pub fn task_upsert(
    store: tauri::State<'_, Store>,
    task: Task,
) -> std::result::Result<Task, String> {
    store.task_upsert(task).map_err(err_str)
}

#[tauri::command]
pub fn task_toggle(
    store: tauri::State<'_, Store>,
    id: String,
    completed: bool,
) -> std::result::Result<(), String> {
    store.task_toggle(&id, completed).map_err(err_str)
}

#[tauri::command]
pub fn task_delete(store: tauri::State<'_, Store>, id: String) -> std::result::Result<(), String> {
    store.task_delete(&id).map_err(err_str)
}

#[tauri::command]
pub fn schedule_list(
    store: tauri::State<'_, Store>,
) -> std::result::Result<Vec<ScheduleItem>, String> {
    store.schedule_list().map_err(err_str)
}

#[tauri::command]
pub fn schedule_upsert(
    store: tauri::State<'_, Store>,
    item: ScheduleItem,
) -> std::result::Result<ScheduleItem, String> {
    store.schedule_upsert(item).map_err(err_str)
}

#[tauri::command]
pub fn schedule_delete(
    store: tauri::State<'_, Store>,
    id: String,
) -> std::result::Result<(), String> {
    store.schedule_delete(&id).map_err(err_str)
}

#[tauri::command]
pub fn suggestions_list(
    store: tauri::State<'_, Store>,
    state: Option<String>,
) -> std::result::Result<Vec<Suggestion>, String> {
    store.suggestions_list(state.as_deref()).map_err(err_str)
}

#[tauri::command]
pub fn suggestion_apply(
    store: tauri::State<'_, Store>,
    id: String,
) -> std::result::Result<(), String> {
    store.suggestion_apply(&id).map_err(err_str)
}

#[tauri::command]
pub fn suggestion_dismiss(
    store: tauri::State<'_, Store>,
    ids: Vec<String>,
) -> std::result::Result<(), String> {
    store
        .suggestions_set_state(&ids, "dismissed")
        .map_err(err_str)
}

#[tauri::command]
pub fn suggestions_apply_all(
    store: tauri::State<'_, Store>,
    ids: Vec<String>,
) -> std::result::Result<usize, String> {
    let mut count = 0;
    for id in ids {
        if store.suggestion_apply(&id).is_ok() {
            count += 1;
        }
    }
    Ok(count)
}

#[tauri::command]
pub fn settings_get_all(store: tauri::State<'_, Store>) -> std::result::Result<Value, String> {
    store.settings_all().map_err(err_str)
}

#[tauri::command]
pub fn setting_set(
    store: tauri::State<'_, Store>,
    key: String,
    value: Value,
) -> std::result::Result<(), String> {
    store.setting_set(&key, &value).map_err(err_str)
}

#[tauri::command]
pub fn export_backup(store: tauri::State<'_, Store>) -> std::result::Result<String, String> {
    let v = store.export_backup_json().map_err(err_str)?;
    serde_json::to_string_pretty(&v).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn import_backup(
    store: tauri::State<'_, Store>,
    raw_json: String,
) -> std::result::Result<(), String> {
    let v: Value = serde_json::from_str(&raw_json).map_err(|e| e.to_string())?;
    store.import_backup_json(&v).map_err(err_str)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tasks_schedule_and_suggestions_round_trip() {
        let store = Store::open_in_memory().unwrap();
        let task = store
            .task_upsert(Task {
                id: String::new(),
                title: "Calc HW".into(),
                due_date: Some("2026-12-03".into()),
                start_time: Some("16:00".into()),
                duration_min: Some(45),
                group_id: Some("grp_school".into()),
                repeat_rule: None,
                notify: true,
                notes: None,
                completed: false,
                completed_at: None,
                source_key: None,
                created_at: 0,
                updated_at: 0,
            })
            .unwrap();
        assert_eq!(store.tasks_list().unwrap().len(), 1);
        assert!(store.tasks_list().unwrap()[0].notify);
        store.task_toggle(&task.id, true).unwrap();
        assert!(store.tasks_list().unwrap()[0].completed);

        let sch = store
            .schedule_upsert(ScheduleItem {
                id: String::new(),
                title: "Calculus II".into(),
                kind: "class".into(),
                group_id: Some("grp_school".into()),
                date: None,
                weekdays: Some(vec!["Mon".into(), "Wed".into(), "Fri".into()]),
                start_time: "09:00".into(),
                end_time: "10:15".into(),
                repeat_rule: None,
                notify: true,
                notes: None,
                source_key: None,
                created_at: 0,
                updated_at: 0,
            })
            .unwrap();
        assert_eq!(store.schedule_list().unwrap().len(), 1);
        store.schedule_delete(&sch.id).unwrap();
        assert!(store.schedule_list().unwrap().is_empty());

        store
            .suggestions_add(&[Suggestion {
                id: "s1".into(),
                source: "email".into(),
                source_label: "Gmail".into(),
                source_url: None,
                action: "add_task".into(),
                target_id: None,
                payload: json!({"title": "Physics Quiz", "dueDate": "2026-12-04", "groupName": "School"}),
                evidence: Some("Quiz on Friday".into()),
                confidence: 0.9,
                state: "pending".into(),
                created_at: 1000,
            }])
            .unwrap();
        store.suggestion_apply("s1").unwrap();
        assert_eq!(store.tasks_list().unwrap().len(), 2);
        assert!(store.suggestions_list(Some("pending")).unwrap().is_empty());
    }

    #[test]
    fn backup_round_trip() {
        let store = Store::open_in_memory().unwrap();
        store
            .task_upsert(Task {
                id: String::new(),
                title: "Read Ch 5".into(),
                due_date: Some("2026-12-05".into()),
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
            })
            .unwrap();
        let bak = store.export_backup_json().unwrap();
        let store2 = Store::open_in_memory().unwrap();
        store2.import_backup_json(&bak).unwrap();
        assert_eq!(store2.tasks_list().unwrap().len(), 1);
        assert_eq!(store2.tasks_list().unwrap()[0].title, "Read Ch 5");
    }

    #[test]
    fn repeat_matching_handles_yearly_and_weekdays() {
        let d = |s| NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap();
        // Birthday yearly
        assert!(date_matches_repeat(
            "2026-05-14",
            Some("yearly"),
            d("2026-05-14")
        ));
        assert!(date_matches_repeat(
            "2026-05-14",
            Some("yearly"),
            d("2027-05-14")
        ));
        assert!(!date_matches_repeat(
            "2026-05-14",
            Some("yearly"),
            d("2025-05-14")
        ));
        assert!(!date_matches_repeat(
            "2026-05-14",
            Some("yearly"),
            d("2027-05-15")
        ));
        // Leap day clamps to Feb 28 in non-leap year
        assert!(date_matches_repeat(
            "2024-02-29",
            Some("yearly"),
            d("2025-02-28")
        ));
        // Weekdays
        assert!(date_matches_repeat(
            "2026-11-30",
            Some("weekdays"),
            d("2026-12-01")
        ));
        assert!(!date_matches_repeat(
            "2026-11-30",
            Some("weekdays"),
            d("2026-12-05")
        ));
    }

    #[test]
    fn feed_all_day_tasks_become_events_once() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("agenda.db");
        let store = Store::open(&file).unwrap();
        let task = |title: &str, key: Option<&str>| Task {
            id: String::new(),
            title: title.into(),
            due_date: Some("2026-12-04".into()),
            start_time: None,
            duration_min: None,
            group_id: None,
            repeat_rule: None,
            notify: false,
            notes: None,
            completed: false,
            completed_at: None,
            source_key: key.map(str::to_string),
            created_at: 0,
            updated_at: 0,
        };
        store.task_upsert(task("A Day", Some("fd_1|u1"))).unwrap();
        store
            .task_upsert(task("Winter Break", Some("fd_1|u2")))
            .unwrap();
        store
            .task_upsert(task("Essay due", Some("fd_1|u3")))
            .unwrap();
        store.task_upsert(task("My own task", None)).unwrap();
        // The migration already ran on this file; reset its marker to run it again.
        store
            .with_conn(|c| {
                c.execute(
                    "DELETE FROM settings WHERE key = 'migration.feedAllDay'",
                    [],
                )
            })
            .unwrap();
        drop(store);

        let store = Store::open(&file).unwrap();
        let mut left: Vec<String> = store
            .tasks_list()
            .unwrap()
            .into_iter()
            .map(|t| t.title)
            .collect();
        left.sort();
        assert_eq!(left, ["Essay due", "My own task"]);
        let mut moved: Vec<(String, String, String)> = store
            .schedule_list()
            .unwrap()
            .into_iter()
            .map(|s| (s.title, s.kind, s.source_key.unwrap_or_default()))
            .collect();
        moved.sort();
        assert_eq!(
            moved,
            [
                ("A Day".into(), "tag".into(), "fd_1|u1".into()),
                ("Winter Break".into(), "event".into(), "fd_1|u2".into())
            ]
        );
        store
            .task_upsert(task("Spring Break", Some("fd_1|u9")))
            .unwrap();
        drop(store);
        let store = Store::open(&file).unwrap();
        assert!(
            store
                .tasks_list()
                .unwrap()
                .iter()
                .any(|t| t.title == "Spring Break"),
            "runs only once"
        );
    }
}
