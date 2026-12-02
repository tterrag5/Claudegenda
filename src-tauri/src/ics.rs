//! iCalendar (.ics) reading with proper UTC-to-local date/time conversion.

use chrono::{DateTime, Local, NaiveDate, NaiveDateTime, TimeZone, Utc};

/// One VEVENT: UID, title, local start date, optional local start/end HH:MM, optional notes.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    pub uid: String,
    pub title: String,
    pub date: NaiveDate,
    pub start_time: Option<String>,
    pub end_time: Option<String>,
    pub notes: Option<String>,
}

/// Undoes iCalendar text escaping; escaped line breaks become spaces.
fn unescape(s: &str) -> String {
    s.replace("\\n", " ")
        .replace("\\N", " ")
        .replace("\\,", ",")
        .replace(r"\;", ";")
        .replace("\\\\", "\\")
}

/// Longest event description kept as notes.
const MAX_NOTES: usize = 4000;

/// Decodes an HTML entity name or `#123` / `#x7B` code, for event descriptions written in HTML.
fn entity(name: &str) -> Option<String> {
    let named = match name {
        "nbsp" => " ",
        "amp" => "&",
        "lt" => "<",
        "gt" => ">",
        "quot" => "\"",
        "apos" => "'",
        "rsquo" | "lsquo" => "'",
        "rdquo" | "ldquo" => "\"",
        "ndash" => "–",
        "mdash" => "—",
        "hellip" => "…",
        "bull" => "•",
        "middot" => "·",
        _ => "",
    };
    if !named.is_empty() {
        return Some(named.to_string());
    }
    let n = name.strip_prefix('#')?;
    let code = match n.strip_prefix(['x', 'X']) {
        Some(hex) => u32::from_str_radix(hex, 16).ok()?,
        None => n.parse().ok()?,
    };
    char::from_u32(code).map(|c| if c == '\u{a0}' { ' ' } else { c }.to_string())
}

/// Calendar descriptions as readable plain text: HTML (common in school calendars) becomes lines
/// and "• " bullets, entities are decoded, blank runs collapse.
pub fn notes_text(raw: &str) -> String {
    let s = raw
        .replace("\\,", ",")
        .replace(r"\;", ";")
        .replace("\\\\", "\\")
        .replace("\r\n", "\n");
    let mut out = String::with_capacity(s.len());
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    let mut bullet = false;
    let put = |out: &mut String, text: &str, bullet: &mut bool| {
        if *bullet && !text.trim().is_empty() {
            out.push_str("• ");
            *bullet = false;
        }
        out.push_str(text);
    };
    while i < chars.len() {
        let c = chars[i];
        if c == '<' {
            let next = chars.get(i + 1).copied().unwrap_or(' ');
            if next.is_ascii_alphabetic() || next == '/' || next == '!' {
                if let Some(rel) = chars[i + 1..].iter().take(400).position(|&c| c == '>') {
                    let tag: String = chars[i + 1..i + 1 + rel]
                        .iter()
                        .collect::<String>()
                        .to_lowercase();
                    let closing = tag.starts_with('/');
                    let name: String = tag
                        .trim_start_matches('/')
                        .chars()
                        .take_while(|c| c.is_ascii_alphanumeric())
                        .collect();
                    match (name.as_str(), closing) {
                        ("br", _) => out.push('\n'),
                        ("li", false) => {
                            out.push('\n');
                            bullet = true;
                        }
                        (
                            "p" | "div" | "ul" | "ol" | "tr" | "h1" | "h2" | "h3" | "h4" | "li",
                            _,
                        ) => out.push('\n'),
                        _ => {}
                    }
                    i += rel + 2;
                    continue;
                }
            }
        }
        if c == '&' {
            if let Some(rel) = chars[i + 1..].iter().take(10).position(|&c| c == ';') {
                let name: String = chars[i + 1..i + 1 + rel].iter().collect();
                if let Some(rep) = entity(&name) {
                    put(&mut out, &rep, &mut bullet);
                    i += rel + 2;
                    continue;
                }
            }
        }
        put(&mut out, &c.to_string(), &mut bullet);
        i += 1;
    }
    let mut lines: Vec<String> = Vec::new();
    for line in out.lines() {
        let l = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if l == "•" {
            continue;
        }
        if l.is_empty() && lines.last().is_none_or(|p| p.is_empty()) {
            continue;
        }
        lines.push(l);
    }
    while lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    // A bullet glued to the paragraph line before it reads better without the blank between.
    let text = lines.join("\n").replace("\n\n• ", "\n• ");
    if text.chars().count() > MAX_NOTES {
        format!("{}…", text.chars().take(MAX_NOTES).collect::<String>())
    } else {
        text
    }
}

/// Parses an ICS DTSTART/DTEND value into `(local_date, optional_local_HHMM)` using `tz`.
pub fn parse_dt_in<Tz: TimeZone>(tz: &Tz, raw: &str) -> Option<(NaiveDate, Option<String>)> {
    let val = raw.trim();
    if val.len() == 8 && val.chars().all(|c| c.is_ascii_digit()) {
        let d = NaiveDate::parse_from_str(val, "%Y%m%d").ok()?;
        return Some((d, None));
    }
    if val.ends_with('Z') {
        let clean = val.trim_end_matches('Z');
        if let Ok(ndt) = NaiveDateTime::parse_from_str(clean, "%Y%m%dT%H%M%S") {
            let utc: DateTime<Utc> = Utc.from_utc_datetime(&ndt);
            let local = utc.with_timezone(tz);
            return Some((
                local.date_naive(),
                Some(local.time().format("%H:%M").to_string()),
            ));
        }
    }
    if let Ok(ndt) = NaiveDateTime::parse_from_str(val, "%Y%m%dT%H%M%S") {
        return Some((ndt.date(), Some(ndt.format("%H:%M").to_string())));
    }
    val.get(..8)
        .and_then(|d| NaiveDate::parse_from_str(d, "%Y%m%d").ok())
        .map(|d| (d, None))
}

/// A DTSTART/DTEND value as a local date and, for timed values, an `HH:MM` time.
fn parse_dt(raw: &str) -> Option<(NaiveDate, Option<String>)> {
    parse_dt_in(&Local, raw)
}

/// Reads all VEVENTs in `text` that have a title and a start date.
pub fn events(text: &str) -> Vec<Event> {
    let unfolded = text
        .replace("\r\n ", "")
        .replace("\r\n\t", "")
        .replace("\n ", "")
        .replace("\n\t", "");

    let mut out = Vec::new();
    #[derive(Default)]
    struct Cur {
        uid: String,
        title: String,
        start: Option<(NaiveDate, Option<String>)>,
        end_time: Option<String>,
        notes: Option<String>,
    }
    let mut cur: Option<Cur> = None;

    for line in unfolded.lines() {
        let line = line.trim_end_matches('\r');
        match line {
            "BEGIN:VEVENT" => cur = Some(Cur::default()),
            "END:VEVENT" => {
                if let Some(c) = cur.take() {
                    if let (Some((date, start_time)), false) = (c.start, c.title.is_empty()) {
                        out.push(Event {
                            uid: c.uid,
                            title: c.title,
                            date,
                            start_time,
                            end_time: c.end_time,
                            notes: c.notes,
                        });
                    }
                }
            }
            _ => {
                let Some(c) = cur.as_mut() else { continue };
                let Some((name, value)) = line.split_once(':') else {
                    continue;
                };
                let key = name.split(';').next().unwrap_or("").to_ascii_uppercase();
                match key.as_str() {
                    "SUMMARY" => c.title = unescape(value.trim()).chars().take(140).collect(),
                    "UID" => c.uid = value.trim().to_string(),
                    "DTSTART" => c.start = parse_dt(value),
                    "DTEND" => {
                        c.end_time = parse_dt(value).and_then(|(_, t)| t);
                    }
                    "DESCRIPTION" => {
                        let d = notes_text(&value.trim().replace("\\n", "\n").replace("\\N", "\n"));
                        if !d.is_empty() {
                            c.notes = Some(d);
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono_tz::America::Chicago;

    #[test]
    fn utc_z_converts_to_local_date_and_time() {
        // 2026-11-19 05:59:00Z is 2026-11-18 23:59 in America/Chicago (UTC-6).
        let (d, t) = parse_dt_in(&Chicago, "20261119T055900Z").unwrap();
        assert_eq!(d.to_string(), "2026-11-18");
        assert_eq!(t.as_deref(), Some("23:59"));

        // All-day VALUE=DATE stays date-only.
        let (d2, t2) = parse_dt_in(&Chicago, "20261203").unwrap();
        assert_eq!(d2.to_string(), "2026-12-03");
        assert_eq!(t2, None);
    }

    #[test]
    fn events_are_read_with_times_and_notes() {
        let text = "BEGIN:VCALENDAR\r\n\
            BEGIN:VEVENT\r\nUID:a1\r\nSUMMARY:Unit 4 test\\, part 1\r\nDTSTART;VALUE=DATE:20261203\r\nEND:VEVENT\r\n\
            BEGIN:VEVENT\r\nUID:a2\r\nSUMMARY:Work Shif\r\n t\r\nDTSTART:20261120T140000\r\nDTEND:20261120T183000\r\nDESCRIPTION:Main counter\r\nEND:VEVENT\r\n\
            BEGIN:VEVENT\r\nSUMMARY:No date\r\nEND:VEVENT\r\n\
            END:VCALENDAR\r\n";
        let e = events(text);
        assert_eq!(e.len(), 2);
        assert_eq!(
            (
                e[0].title.as_str(),
                e[0].date.to_string().as_str(),
                e[0].start_time.as_deref()
            ),
            ("Unit 4 test, part 1", "2026-12-03", None)
        );
        assert_eq!(
            (
                e[1].title.as_str(),
                e[1].start_time.as_deref(),
                e[1].end_time.as_deref(),
                e[1].notes.as_deref()
            ),
            (
                "Work Shift",
                Some("14:00"),
                Some("18:30"),
                Some("Main counter")
            )
        );
    }

    #[test]
    fn html_descriptions_become_readable_notes() {
        let raw = r#"<p dir="ltr"><b><u>Expectations:</u></b></p><ul><li dir="ltr"><p dir="ltr">Hours are 8:00 AM - 12:00 PM.&nbsp; </p></li><li dir="ltr"><p dir="ltr">No scholars will be admitted late.</p></li></ul><p>Questions? Email Ms. O&#39;Neil &amp; staff.</p>"#;
        assert_eq!(
            notes_text(raw),
            "Expectations:\n• Hours are 8:00 AM - 12:00 PM.\n• No scholars will be admitted late.\n\nQuestions? Email Ms. O'Neil & staff."
        );
        assert_eq!(
            notes_text("Line one\nLine two\\, with comma"),
            "Line one\nLine two, with comma"
        );
        assert_eq!(notes_text("2 < 3 and a&b"), "2 < 3 and a&b");
    }
}
