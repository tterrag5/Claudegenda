//! Read-only IMAP client (IMAP app-password accounts only).
//!
//! Only sends LOGIN, EXAMINE, UID SEARCH, UID FETCH with BODY.PEEK, and LOGOUT.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use chrono::{Duration as Days, Local, NaiveDate};
use serde_json::{json, Value};

use crate::secrets::{account_key, Secrets};
use crate::store::Store;

/// Network timeout for every IMAP read and write.
const TIMEOUT: Duration = Duration::from_secs(30);
/// Only mail from the last two weeks is looked at.
const LOOKBACK_DAYS: i64 = 14;
/// At most this many of the newest messages per account per check.
const MAX_PER_CHECK: usize = 200;
/// Body text kept per message after decoding.
const TEXT_BYTES: usize = 8000;
/// Raw body bytes fetched per message (before decoding).
const RAW_BYTES: usize = 32000;
/// Fetched mail is deleted from the local inbox table after this many days.
const KEEP_DAYS: i64 = 60;
/// Gmail search filter that skips the Promotions and Social tabs.
const GMAIL_FILTER: &str = "-category:promotions -category:social";

#[derive(Debug, Clone, PartialEq)]
pub enum MailError {
    Auth(String),
    Other(String),
}

impl std::fmt::Display for MailError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MailError::Auth(m) | MailError::Other(m) => f.write_str(m),
        }
    }
}

fn other<E: std::fmt::Display>(e: E) -> MailError {
    MailError::Other(e.to_string())
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Message {
    pub uid: u32,
    pub from: String,
    pub subject: String,
    pub date: String,
    pub message_id: String,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Cursor {
    pub uidvalidity: u32,
    pub last: u32,
}

impl Cursor {
    pub fn from_json(v: &Value) -> Cursor {
        Cursor {
            uidvalidity: v["uidvalidity"].as_u64().unwrap_or(0) as u32,
            last: v["last"].as_u64().unwrap_or(0) as u32,
        }
    }
    pub fn to_json(self) -> Value {
        json!({"uidvalidity": self.uidvalidity, "last": self.last})
    }
}

pub struct Session<S: Read + Write> {
    reader: BufReader<S>,
    tag: u32,
}

#[derive(Debug, Clone)]
struct Line {
    text: String,
    literals: Vec<Vec<u8>>,
}

/// An IMAP quoted string.
fn quote(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

impl<S: Read + Write> Session<S> {
    pub fn new(stream: S) -> Result<Self, MailError> {
        let mut s = Session {
            reader: BufReader::new(stream),
            tag: 0,
        };
        let greeting = s.read_line()?;
        if !greeting.text.starts_with("* OK") && !greeting.text.starts_with("* PREAUTH") {
            return Err(MailError::Other(format!(
                "unexpected greeting: {}",
                greeting.text
            )));
        }
        Ok(s)
    }

    /// One CRLF-terminated line from the server, as text.
    fn read_raw_line(&mut self) -> Result<String, MailError> {
        let mut buf = Vec::new();
        let n = self.reader.read_until(b'\n', &mut buf).map_err(other)?;
        if n == 0 {
            return Err(MailError::Other("the server closed the connection".into()));
        }
        Ok(String::from_utf8_lossy(&buf)
            .trim_end_matches(['\r', '\n'])
            .to_string())
    }

    /// One response line, with any `{n}` literals that follow it read in full.
    fn read_line(&mut self) -> Result<Line, MailError> {
        let mut text = self.read_raw_line()?;
        let mut literals = Vec::new();
        while let Some(n) = literal_len(&text) {
            let mut bytes = vec![0; n];
            self.reader.read_exact(&mut bytes).map_err(other)?;
            literals.push(bytes);
            text.push_str(&format!("\u{0}{}", literals.len() - 1));
            let rest = self.read_raw_line()?;
            text.push_str(&rest);
        }
        Ok(Line { text, literals })
    }

    /// Sends a tagged command and collects the response lines up to its tagged OK.
    fn command(&mut self, cmd: &str) -> Result<Vec<Line>, MailError> {
        self.tag += 1;
        let tag = format!("a{}", self.tag);
        let stream = self.reader.get_mut();
        write!(stream, "{tag} {cmd}\r\n")
            .and_then(|_| stream.flush())
            .map_err(other)?;
        let mut lines = Vec::new();
        loop {
            let line = self.read_line()?;
            if let Some(rest) = line.text.strip_prefix(&format!("{tag} ")) {
                if rest.starts_with("OK") {
                    return Ok(lines);
                }
                let verb = cmd.split_whitespace().next().unwrap_or("");
                return Err(if verb == "LOGIN" {
                    MailError::Auth(format!(
                        "The server refused the sign-in ({}). Check the app password.",
                        rest.trim()
                    ))
                } else {
                    MailError::Other(format!("{verb}: {}", rest.trim()))
                });
            }
            lines.push(line);
        }
    }

    pub fn login(&mut self, user: &str, pass: &str) -> Result<(), MailError> {
        self.command(&format!("LOGIN {} {}", quote(user), quote(pass)))
            .map(|_| ())
    }

    /// Opens INBOX read-only and returns its UIDVALIDITY.
    pub fn examine(&mut self) -> Result<u32, MailError> {
        let lines = self.command("EXAMINE INBOX")?;
        lines
            .iter()
            .find_map(|l| {
                l.text
                    .split("[UIDVALIDITY ")
                    .nth(1)
                    .and_then(|r| r.split(']').next())
                    .and_then(|n| n.trim().parse().ok())
            })
            .ok_or_else(|| MailError::Other("the server didn't report UIDVALIDITY".into()))
    }

    /// UIDs matching `criteria`, oldest first.
    pub fn search(&mut self, criteria: &str) -> Result<Vec<u32>, MailError> {
        let lines = self.command(&format!("UID SEARCH {criteria}"))?;
        let mut uids: Vec<u32> = lines
            .iter()
            .filter_map(|l| l.text.strip_prefix("* SEARCH"))
            .flat_map(|r| {
                r.split_whitespace()
                    .filter_map(|n| n.parse().ok())
                    .collect::<Vec<u32>>()
            })
            .collect();
        uids.sort_unstable();
        uids.dedup();
        Ok(uids)
    }

    /// Headers (and, with `text`, the start of the body) for each UID, without marking anything read.
    pub fn fetch(&mut self, uids: &[u32], text: bool) -> Result<Vec<Message>, MailError> {
        if uids.is_empty() {
            return Ok(vec![]);
        }
        let set = uids
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let items = if text {
            format!("(UID BODY.PEEK[HEADER.FIELDS (FROM SUBJECT DATE MESSAGE-ID CONTENT-TYPE CONTENT-TRANSFER-ENCODING)] BODY.PEEK[TEXT]<0.{RAW_BYTES}>)")
        } else {
            "(UID BODY.PEEK[HEADER.FIELDS (FROM SUBJECT DATE MESSAGE-ID CONTENT-TYPE CONTENT-TRANSFER-ENCODING)])".to_string()
        };
        let lines = self.command(&format!("UID FETCH {set} {items}"))?;
        let mut out: Vec<Message> = lines
            .iter()
            .filter(|l| l.text.contains(" FETCH "))
            .filter_map(parse_fetch)
            .collect();
        out.sort_by_key(|m| m.uid);
        Ok(out)
    }

    pub fn logout(&mut self) {
        let _ = self.command("LOGOUT");
    }
}

/// The `n` of a line ending in an IMAP literal marker `{n}`.
fn literal_len(text: &str) -> Option<usize> {
    let t = text.strip_suffix('}')?;
    let open = t.rfind('{')?;
    t[open + 1..].trim_end_matches('+').parse().ok()
}

/// A FETCH response line as a message, decoding its headers and body.
fn parse_fetch(line: &Line) -> Option<Message> {
    let uid = line
        .text
        .split("UID ")
        .nth(1)?
        .split(|c: char| !c.is_ascii_digit())
        .next()?
        .parse()
        .ok()?;
    let mut header = String::new();
    let mut text = String::new();
    for (i, lit) in line.literals.iter().enumerate() {
        let marker = format!("\u{0}{i}");
        let before = line.text.split(&marker).next().unwrap_or("");
        let body = String::from_utf8_lossy(lit).to_string();
        if before
            .rsplit("BODY[")
            .next()
            .is_some_and(|s| s.starts_with("TEXT"))
        {
            text = body;
        } else {
            header = body;
        }
    }
    let h = parse_headers(&header);
    let get = |k: &str| {
        h.iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(k))
            .map(|(_, v)| decode_words(v))
            .unwrap_or_default()
    };
    let ct = get("Content-Type");
    let cte = get("Content-Transfer-Encoding");
    let decoded = mime_text(&ct, &cte, &text);
    let cleaned = if ct.to_lowercase().starts_with("text/plain") {
        normalize_ws(&decoded)
    } else {
        plain_text(&decoded)
    };
    Some(Message {
        uid,
        from: get("From"),
        subject: get("Subject"),
        date: get("Date"),
        message_id: get("Message-ID"),
        text: cleaned,
    })
}

/// Header fields, with folded continuation lines joined.
fn parse_headers(raw: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for line in raw.lines() {
        if line.starts_with([' ', '\t']) {
            if let Some(last) = out.last_mut() {
                last.1.push(' ');
                last.1.push_str(line.trim());
            }
        } else if let Some((k, v)) = line.split_once(':') {
            out.push((k.trim().to_string(), v.trim().to_string()));
        }
    }
    out
}

/// Safe byte-level hex parsing (never slices into multi-byte UTF-8 boundaries).
fn hex_byte(b: &[u8], idx: usize) -> Option<u8> {
    let pair = b.get(idx..idx + 2)?;
    let s = std::str::from_utf8(pair).ok()?;
    u8::from_str_radix(s, 16).ok()
}

/// Decodes RFC 2047 encoded words (`=?utf-8?Q?...?=`) in a header.
pub fn decode_words(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    let mut last_was_word = false;
    while let Some(start) = rest.find("=?") {
        let (before, after) = rest.split_at(start);
        // The end marker comes after "charset?encoding?"; the text itself may start with "=".
        let Some(text_at) = after[2..].match_indices('?').nth(1).map(|(i, _)| i + 3) else {
            break;
        };
        let Some(end) = after[text_at..].find("?=").map(|e| e + text_at + 2) else {
            break;
        };
        let word = &after[..end];
        let parts: Vec<&str> = word[2..word.len() - 2].splitn(3, '?').collect();
        let decoded = if parts.len() == 3 {
            match parts[1].to_ascii_uppercase().as_str() {
                "B" => base64::engine::general_purpose::STANDARD
                    .decode(parts[2])
                    .ok(),
                "Q" => Some(q_decode(parts[2])),
                _ => None,
            }
        } else {
            None
        };
        if !(last_was_word && before.trim().is_empty()) {
            out.push_str(before);
        }
        match decoded {
            Some(bytes) => {
                let cs = parts[0].to_ascii_lowercase();
                if ["iso-8859-1", "latin1", "windows-1252", "us-ascii"].contains(&cs.as_str()) {
                    out.extend(bytes.iter().map(|b| *b as char));
                } else {
                    out.push_str(&String::from_utf8_lossy(&bytes));
                }
                last_was_word = true;
            }
            None => {
                out.push_str(word);
                last_was_word = false;
            }
        }
        rest = &after[end..];
    }
    out.push_str(rest);
    out
}

/// "Q" encoding from encoded words: `_` is a space, `=XX` a byte.
fn q_decode(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'_' => out.push(b' '),
            b'=' => {
                if let Some(v) = hex_byte(b, i + 1) {
                    out.push(v);
                    i += 2;
                } else {
                    out.push(b'=');
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    out
}

/// Quoted-printable body text.
fn qp_decode(s: &str) -> Vec<u8> {
    let joined = s.replace("=\r\n", "").replace("=\n", "");
    let b = joined.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'=' {
            if let Some(v) = hex_byte(b, i + 1) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    out
}

/// A message body as plain text: decodes the transfer encoding and charset, and strips HTML.
pub fn mime_text(content_type: &str, encoding: &str, body: &str) -> String {
    let ct = content_type.to_lowercase();
    let param = |name: &str| {
        content_type
            .split(';')
            .skip(1)
            .filter_map(|p| p.split_once('='))
            .find(|(k, _)| k.trim().eq_ignore_ascii_case(name))
            .map(|(_, v)| v.trim().trim_matches('"').to_string())
    };
    if ct.starts_with("multipart/") {
        let Some(boundary) = param("boundary") else {
            return body.to_string();
        };
        let mut plain = None;
        let mut html = None;
        for part in body.split(&format!("--{boundary}")).skip(1) {
            if part.starts_with("--") {
                break;
            }
            let part = part.trim_start_matches(['\r', '\n']);
            let (head, content) = part
                .split_once("\r\n\r\n")
                .or_else(|| part.split_once("\n\n"))
                .unwrap_or(("", part));
            let h = parse_headers(head);
            let get = |k: &str| {
                h.iter()
                    .find(|(n, _)| n.eq_ignore_ascii_case(k))
                    .map(|(_, v)| v.clone())
                    .unwrap_or_default()
            };
            let pct = get("Content-Type");
            let text = mime_text(
                if pct.is_empty() { "text/plain" } else { &pct },
                &get("Content-Transfer-Encoding"),
                content,
            );
            let lower = pct.to_lowercase();
            if lower.starts_with("multipart/")
                || lower.is_empty()
                || lower.starts_with("text/plain")
            {
                plain.get_or_insert(text);
            } else if lower.starts_with("text/html") {
                html.get_or_insert(plain_text(&text));
            }
        }
        return plain
            .filter(|t| !t.trim().is_empty())
            .or(html)
            .unwrap_or_default();
    }
    let bytes: Vec<u8> = match encoding.trim().to_lowercase().as_str() {
        "base64" => {
            let clean: String = body.chars().filter(|c| !c.is_whitespace()).collect();
            let usable = &clean[..clean.len() - clean.len() % 4];
            base64::engine::general_purpose::STANDARD
                .decode(usable)
                .unwrap_or_default()
        }
        "quoted-printable" => qp_decode(body),
        _ => body.as_bytes().to_vec(),
    };
    let charset = param("charset").unwrap_or_default().to_lowercase();
    if ["iso-8859-1", "latin1", "windows-1252", "us-ascii"].contains(&charset.as_str()) {
        bytes.iter().map(|b| *b as char).collect()
    } else {
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

/// Joins soft line breaks and collapses runs of whitespace.
fn normalize_ws(s: &str) -> String {
    s.replace("=\r\n", "")
        .replace("=\n", "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(TEXT_BYTES)
        .collect()
}

/// Removes every `<tag ...>...</tag>` block, e.g. `<style>` and `<script>`.
fn strip_block(s: &str, tag: &str) -> String {
    let mut cur = s.to_string();
    let open_pat = format!("<{tag}");
    let close_pat = format!("</{tag}>");
    loop {
        let lower = cur.to_lowercase();
        let Some(start) = lower.find(&open_pat) else {
            break;
        };
        if let Some(rel_end) = lower[start..].find(&close_pat) {
            let end = start + rel_end + close_pat.len();
            cur.replace_range(start..end, " ");
        } else {
            cur.truncate(start);
            break;
        }
    }
    cur
}

/// Strips `<style>`, `<script>`, and genuine HTML tags without swallowing bare `<` in plain text.
pub fn plain_text(body: &str) -> String {
    let joined = body.replace("=\r\n", "").replace("=\n", "");
    let no_blocks = strip_block(&strip_block(&joined, "style"), "script");
    let mut out = String::with_capacity(no_blocks.len());
    let chars: Vec<char> = no_blocks.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '<' {
            let next = chars.get(i + 1).copied().unwrap_or(' ');
            if next.is_ascii_alphabetic() || next == '/' || next == '!' {
                // Only treat as an HTML tag if '>' appears within 240 chars.
                if let Some(rel) = chars[i + 1..].iter().take(240).position(|&c| c == '>') {
                    out.push(' ');
                    i += rel + 2;
                    continue;
                }
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    let decoded = out
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'");
    normalize_ws(&decoded)
}

/// An IMAP SINCE date `days` before `today`.
fn since(today: NaiveDate, days: i64) -> String {
    (today - Days::days(days)).format("%d-%b-%Y").to_string()
}

/// Search for a check: only mail after the cursor when it is still valid, otherwise the last
/// `LOOKBACK_DAYS`. On Gmail, skips the Promotions and Social tabs.
pub fn criteria(cursor: Cursor, uidvalidity: u32, gmail: bool, today: NaiveDate) -> String {
    let base = if cursor.uidvalidity == uidvalidity && cursor.last > 0 {
        format!("UID {}:*", cursor.last + 1)
    } else {
        format!("SINCE {}", since(today, LOOKBACK_DAYS))
    };
    if gmail {
        format!("X-GM-RAW {} {base}", quote(GMAIL_FILTER))
    } else {
        base
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Fetched {
    pub messages: Vec<Message>,
    pub cursor: Cursor,
}

/// One account's check: new messages since the cursor (at most `MAX_PER_CHECK`) and the
/// cursor to save for next time.
pub fn check_session<S: Read + Write>(
    s: &mut Session<S>,
    user: &str,
    pass: &str,
    cursor: Cursor,
    gmail: bool,
    today: NaiveDate,
) -> Result<Fetched, MailError> {
    s.login(user, pass)?;
    let uv = s.examine()?;
    let fresh = cursor.uidvalidity != uv || cursor.last == 0;
    let mut uids = s.search(&criteria(cursor, uv, gmail, today))?;
    if !fresh {
        uids.retain(|u| *u > cursor.last);
    }
    let newest = uids.last().copied();
    if uids.len() > MAX_PER_CHECK {
        uids = uids.split_off(uids.len() - MAX_PER_CHECK);
    }
    let messages = s.fetch(&uids, true)?;
    s.logout();
    let last = newest.unwrap_or(if fresh { 0 } else { cursor.last });
    Ok(Fetched {
        messages,
        cursor: Cursor {
            uidvalidity: uv,
            last,
        },
    })
}

/// The newest `n` messages from the past 30 days, headers only, so the user can see what an
/// account receives.
pub fn recent_session<S: Read + Write>(
    s: &mut Session<S>,
    user: &str,
    pass: &str,
    n: usize,
    gmail: bool,
    today: NaiveDate,
) -> Result<Vec<Message>, MailError> {
    s.login(user, pass)?;
    s.examine()?;
    let base = format!("SINCE {}", since(today, 30));
    let mut uids = s.search(&if gmail {
        format!("X-GM-RAW {} {base}", quote(GMAIL_FILTER))
    } else {
        base
    })?;
    if uids.len() > n {
        uids = uids.split_off(uids.len() - n);
    }
    let mut msgs = s.fetch(&uids, false)?;
    s.logout();
    msgs.reverse();
    Ok(msgs)
}

/// Opens an implicit-TLS IMAP connection, with certificates checked against public CAs.
pub fn connect(
    host: &str,
    port: u16,
) -> Result<Session<rustls::StreamOwned<rustls::ClientConnection, TcpStream>>, MailError> {
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(other)?
    .with_root_certificates(roots)
    .with_no_client_auth();
    let name = rustls::pki_types::ServerName::try_from(host.to_string())
        .map_err(|_| MailError::Other(format!("bad server name {host}")))?;
    let addr = (host, port)
        .to_socket_addrs()
        .map_err(|e| MailError::Other(format!("can't find {host}: {e}")))?
        .next()
        .ok_or_else(|| MailError::Other(format!("can't find {host}")))?;
    let sock = TcpStream::connect_timeout(&addr, TIMEOUT)
        .map_err(|e| MailError::Other(format!("can't reach {host}:{port}: {e}")))?;
    sock.set_read_timeout(Some(TIMEOUT)).map_err(other)?;
    sock.set_write_timeout(Some(TIMEOUT)).map_err(other)?;
    let conn = rustls::ClientConnection::new(Arc::new(config), name).map_err(other)?;
    Session::new(rustls::StreamOwned::new(conn, sock))
}

pub type Results = Vec<(String, Result<Vec<Message>, MailError>)>;
pub type Opener<'a, S> = &'a dyn Fn(&str, u16) -> Result<Session<S>, MailError>;

struct Acct {
    id: String,
    address: String,
    host: String,
    port: u16,
    gmail: bool,
}

fn acct(v: &Value) -> Acct {
    let host = v["host"].as_str().unwrap_or("").to_string();
    Acct {
        id: v["id"].as_str().unwrap_or("").to_string(),
        address: v["address"].as_str().unwrap_or("").to_string(),
        gmail: v["provider"] == "gmail" || host == "imap.gmail.com",
        port: v["port"].as_u64().unwrap_or(993) as u16,
        host,
    }
}

/// The account's app password from the credential store.
fn password(secrets: &Secrets, id: &str) -> Result<String, MailError> {
    secrets
        .0
        .get(&account_key(id))
        .map_err(MailError::Other)?
        .ok_or_else(|| {
            MailError::Auth(
                "No saved password for this account; remove it and add it again.".into(),
            )
        })
}

/// Saves the account's status, error and cursor after a check.
fn record<T>(store: &Store, id: &str, r: &Result<T, MailError>, cursor: Option<&Value>) {
    let _ = match r {
        Ok(_) => store.account_checked(id, "ok", None, cursor),
        Err(MailError::Auth(m)) => store.account_checked(id, "reconnect", Some(m), None),
        Err(MailError::Other(m)) => store.account_checked(id, "error", Some(m), None),
    };
}

fn check_one<S: Read + Write>(
    store: &Store,
    secrets: &Secrets,
    v: &Value,
    open: Opener<S>,
) -> Result<Vec<Message>, MailError> {
    let a = acct(v);
    let r = (|| {
        let pass = password(secrets, &a.id)?;
        let cursor = Cursor::from_json(&store.account_cursor(&a.id).map_err(other)?);
        let mut s = open(&a.host, a.port)?;
        check_session(&mut s, &a.address, &pass, cursor, a.gmail, today())
    })();
    let cursor = r.as_ref().ok().map(|f| f.cursor.to_json());
    record(store, &a.id, &r, cursor.as_ref());
    r.map(|f| f.messages)
}

/// Checks every enabled account, using `open` to connect (a fake server in tests).
pub fn check_all_with<S: Read + Write>(
    store: &Store,
    secrets: &Secrets,
    open: Opener<S>,
) -> Results {
    store
        .accounts_all()
        .unwrap_or_default()
        .iter()
        .filter(|v| v["enabled"] == true)
        .map(|v| {
            (
                v["id"].as_str().unwrap_or("").to_string(),
                check_one(store, secrets, v, open),
            )
        })
        .collect()
}

pub fn check_all(store: &Store, secrets: &Secrets) -> Results {
    check_all_with(store, secrets, &connect)
}

fn find(store: &Store, id: &str) -> Result<Value, String> {
    store
        .accounts_all()
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|v| v["id"] == id)
        .ok_or_else(|| "That account no longer exists.".into())
}

#[tauri::command]
pub async fn account_test(app: tauri::AppHandle, id: String) -> Result<Value, String> {
    use tauri::Manager;
    tauri::async_runtime::spawn_blocking(move || {
        let (store, secrets) = (app.state::<Store>(), app.state::<Secrets>());
        let row = find(&store, &id)?;
        let a = acct(&row);
        let r = (|| {
            let pass = password(&secrets, &a.id)?;
            let mut s = connect(&a.host, a.port)?;
            s.login(&a.address, &pass)?;
            s.examine()?;
            s.logout();
            Ok::<(), MailError>(())
        })();
        record(&store, &a.id, &r, None);
        Ok(match r {
            Ok(()) => json!({"ok": true}),
            Err(e) => json!({"ok": false, "message": e.to_string()}),
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

impl Store {
    /// Stores newly fetched messages in the `inbox` table, skipping ones already there.
    pub fn inbox_add(&self, account_id: &str, msgs: &[Message]) -> rusqlite::Result<usize> {
        let now = crate::store::now_ms();
        self.with_conn(|c| {
            c.execute(
                "DELETE FROM inbox WHERE received_at < ?1",
                rusqlite::params![now - KEEP_DAYS * 86_400_000],
            )?;
            let mut n = 0;
            for m in msgs {
                let uid_key = if m.message_id.is_empty() {
                    format!("uid:{}", m.uid)
                } else {
                    m.message_id.clone()
                };
                let row_id = format!("{account_id}|{uid_key}");
                n += c.execute(
                    "INSERT OR IGNORE INTO inbox (id, account_id, msg_uid, subject, sender, received_at, body, seen)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0)",
                    rusqlite::params![row_id, account_id, uid_key, m.subject, m.from, now, m.text],
                )?;
            }
            Ok(n)
        })
    }
}

/// Labels of accounts that need signing in again, at most once a day each.
pub fn reconnect_notices(store: &Store) -> Vec<String> {
    let day = today().format("%Y-%m-%d").to_string();
    store
        .accounts_all()
        .unwrap_or_default()
        .iter()
        .filter(|a| a["enabled"] == true && a["status"] == "reconnect")
        .filter_map(|a| {
            let key = format!("problem:reconnect:{}:{day}", a["id"].as_str().unwrap_or(""));
            if store.was_fired(&key).unwrap_or(true) {
                return None;
            }
            let _ = store.mark_fired(&key, crate::store::now_ms());
            a["label"].as_str().map(str::to_string)
        })
        .collect()
}

/// The email part of a check: fetches new mail from every account. Returns a one-line summary.
pub fn check_step(store: &Store, secrets: &Secrets) -> Option<String> {
    let results = check_all(store, secrets);
    if results.is_empty() {
        return None;
    }
    let mut new = 0;
    let mut failed = 0;
    for (id, r) in &results {
        match r {
            Ok(msgs) => new += store.inbox_add(id, msgs).unwrap_or(0),
            Err(_) => failed += 1,
        }
    }
    Some(format!(
        "mail: {new} new{}",
        if failed > 0 {
            format!(", {failed} account(s) failed")
        } else {
            String::new()
        }
    ))
}

#[tauri::command]
pub async fn account_recent(app: tauri::AppHandle, id: String) -> Result<Vec<Message>, String> {
    use tauri::Manager;
    tauri::async_runtime::spawn_blocking(move || {
        let (store, secrets) = (app.state::<Store>(), app.state::<Secrets>());
        let row = find(&store, &id)?;
        let a = acct(&row);
        let r = (|| {
            let pass = password(&secrets, &a.id)?;
            let mut s = connect(&a.host, a.port)?;
            recent_session(&mut s, &a.address, &pass, 10, a.gmail, today())
        })();
        record(&store, &a.id, &r, None);
        r.map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// How many new messages have arrived since the cursor, without fetching them.
pub fn count_new<S: Read + Write>(
    s: &mut Session<S>,
    user: &str,
    pass: &str,
    cursor: Cursor,
    seen: u32,
    gmail: bool,
    today: NaiveDate,
) -> Result<(u32, u32), MailError> {
    s.login(user, pass)?;
    let uv = s.examine()?;
    if cursor.uidvalidity != uv || cursor.last == 0 {
        s.logout();
        return Ok((0, seen));
    }
    let from = cursor.last.max(seen);
    let uids = s.search(&criteria(
        Cursor {
            uidvalidity: uv,
            last: from,
        },
        uv,
        gmail,
        today,
    ))?;
    s.logout();
    let newer: Vec<u32> = uids.into_iter().filter(|u| *u > from).collect();
    Ok((newer.len() as u32, newer.last().copied().unwrap_or(from)))
}

static COUNTED: std::sync::Mutex<Option<std::collections::HashMap<String, u32>>> =
    std::sync::Mutex::new(None);
/// How often the watcher counts new mail between checks.
const WATCH_EVERY: Duration = Duration::from_secs(10 * 60);

/// Background thread that counts new mail every `WATCH_EVERY`, so a burst of mail can trigger
/// an extra check.
pub fn watch(app: &tauri::AppHandle) {
    use tauri::Manager;
    let app = app.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(WATCH_EVERY);
        let (store, secrets) = (app.state::<Store>(), app.state::<Secrets>());
        for v in store
            .accounts_all()
            .unwrap_or_default()
            .iter()
            .filter(|v| v["enabled"] == true)
        {
            let a = acct(v);
            let seen = COUNTED
                .lock()
                .ok()
                .and_then(|m| m.as_ref().and_then(|m| m.get(&a.id).copied()))
                .unwrap_or(0);
            let r = (|| {
                let pass = password(&secrets, &a.id)?;
                let cursor = Cursor::from_json(&store.account_cursor(&a.id).map_err(other)?);
                let mut s = connect(&a.host, a.port)?;
                count_new(&mut s, &a.address, &pass, cursor, seen, a.gmail, today())
            })();
            if let Ok((n, newest)) = r {
                if n > 0 {
                    crate::scheduler::note_incoming(n);
                }
                if let Ok(mut m) = COUNTED.lock() {
                    m.get_or_insert_with(Default::default)
                        .insert(a.id.clone(), newest);
                }
            }
        }
    });
}

pub fn today() -> NaiveDate {
    Local::now().date_naive()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::Mutex;

    fn fake_server(
        uidvalidity: u32,
        mailbox: Vec<(u32, &'static str, &'static str)>,
        password: &'static str,
    ) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let log = Arc::new(Mutex::new(Vec::new()));
        let log2 = log.clone();
        std::thread::spawn(move || {
            let (sock, _) = listener.accept().unwrap();
            let mut w = sock.try_clone().unwrap();
            let mut r = BufReader::new(sock);
            write!(w, "* OK fake ready\r\n").unwrap();
            let mut line = String::new();
            while r.read_line(&mut line).unwrap() > 0 {
                let l = line.trim_end().to_string();
                line.clear();
                let (tag, cmd) = l.split_once(' ').unwrap();
                log2.lock().unwrap().push(cmd.to_string());
                let verb = cmd.split_whitespace().take(2).collect::<Vec<_>>().join(" ");
                match verb.as_str() {
                    v if v.starts_with("LOGIN") => {
                        if cmd.ends_with(&format!("\"{password}\"")) {
                            write!(w, "{tag} OK logged in\r\n").unwrap();
                        } else {
                            write!(w, "{tag} NO [AUTHENTICATIONFAILED] Invalid credentials\r\n")
                                .unwrap();
                        }
                    }
                    "EXAMINE INBOX" => write!(
                        w,
                        "* {} EXISTS\r\n* OK [UIDVALIDITY {uidvalidity}] ok\r\n{tag} OK [READ-ONLY] done\r\n",
                        mailbox.len()
                    )
                    .unwrap(),
                    "UID SEARCH" => {
                        let min = cmd
                            .split("UID ")
                            .nth(2)
                            .and_then(|r| r.split(':').next())
                            .and_then(|n| n.parse::<u32>().ok());
                        let max = mailbox.iter().map(|m| m.0).max().unwrap_or(0);
                        let hits: Vec<String> = match min {
                            Some(n) => {
                                let mut v: Vec<u32> =
                                    mailbox.iter().map(|m| m.0).filter(|u| *u >= n).collect();
                                if v.is_empty() && max > 0 {
                                    v.push(max);
                                }
                                v.iter().map(u32::to_string).collect()
                            }
                            None => mailbox.iter().map(|m| m.0.to_string()).collect(),
                        };
                        write!(w, "* SEARCH {}\r\n{tag} OK done\r\n", hits.join(" ")).unwrap();
                    }
                    "UID FETCH" => {
                        assert!(
                            cmd.contains("BODY.PEEK") && !cmd.contains("BODY["),
                            "fetch must peek: {cmd}"
                        );
                        let set: Vec<u32> = cmd
                            .split_whitespace()
                            .nth(2)
                            .unwrap()
                            .split(',')
                            .map(|n| n.parse().unwrap())
                            .collect();
                        for (i, (uid, subject, body)) in
                            mailbox.iter().enumerate().filter(|(_, m)| set.contains(&m.0))
                        {
                            let header = format!(
                                "From: Library <desk@library.org>\r\nSubject: {subject}\r\nDate: Mon, 9 Nov 2026 08:00:00 -0600\r\nMessage-ID: <m{uid}@x>\r\n\r\n"
                            );
                            if cmd.contains("TEXT") {
                                write!(
                                    w,
                                    "* {} FETCH (UID {uid} BODY[HEADER.FIELDS (FROM SUBJECT DATE MESSAGE-ID)] {{{}}}\r\n{header} BODY[TEXT]<0> {{{}}}\r\n{body})\r\n",
                                    i + 1,
                                    header.len(),
                                    body.len()
                                )
                                .unwrap();
                            } else {
                                write!(
                                    w,
                                    "* {} FETCH (UID {uid} BODY[HEADER.FIELDS (FROM SUBJECT DATE MESSAGE-ID)] {{{}}}\r\n{header})\r\n",
                                    i + 1,
                                    header.len()
                                )
                                .unwrap();
                            }
                        }
                        write!(w, "{tag} OK done\r\n").unwrap();
                    }
                    "LOGOUT" => {
                        write!(w, "* BYE\r\n{tag} OK bye\r\n").unwrap();
                        break;
                    }
                    other => {
                        write!(w, "{tag} BAD not allowed\r\n").unwrap();
                        panic!("client sent a forbidden command: {other}");
                    }
                }
            }
        });
        (addr, log)
    }

    fn session(addr: &str) -> Session<TcpStream> {
        Session::new(TcpStream::connect(addr).unwrap()).unwrap()
    }

    fn day() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 11, 9).unwrap()
    }

    const BOX: [(u32, &str, &str); 3] = [
        (
            101,
            "Your book is due Friday",
            "Return <b>The Hobbit</b> by Nov 13.",
        ),
        (
            102,
            "=?UTF-8?B?UXVpeiDinIUgdG9tb3Jyb3c=?=",
            "Chapter 14 quiz tomorrow.",
        ),
        (103, "Lab report reminder", "Due Monday=\r\n at noon."),
    ];

    #[test]
    fn first_check_reads_14_days_read_only() {
        let (addr, log) = fake_server(7, BOX.to_vec(), "app pass");
        let got = check_session(
            &mut session(&addr),
            "me@x.org",
            "app pass",
            Cursor::default(),
            false,
            day(),
        )
        .unwrap();
        assert_eq!(
            got.messages.iter().map(|m| m.uid).collect::<Vec<_>>(),
            vec![101, 102, 103]
        );
        assert_eq!(got.messages[1].subject, "Quiz ✅ tomorrow");
        assert_eq!(got.messages[0].text, "Return The Hobbit by Nov 13.");
        assert_eq!(got.messages[2].text, "Due Monday at noon.");
        let cmds = log.lock().unwrap().clone();
        assert!(cmds.iter().any(|c| c == "UID SEARCH SINCE 26-Oct-2026"));
        assert!(cmds.iter().all(|c| !c.starts_with("SELECT")));
    }

    #[test]
    fn utf8_and_plain_text_less_than_never_panic_or_truncate() {
        // Multi-byte UTF-8 immediately after '=' must never panic.
        let qp = qp_decode("Hi =é and café =E2=80=94 ok");
        let qp_str = String::from_utf8_lossy(&qp);
        assert!(qp_str.contains("=é"));
        assert!(qp_str.contains("café"));
        let q = q_decode("Hi_=é");
        assert!(String::from_utf8_lossy(&q).contains("é"));

        // Bare '<' in plain text must not swallow the rest of the email.
        assert_eq!(
            plain_text("Score < 85 means retake by Friday."),
            "Score < 85 means retake by Friday."
        );
        // HTML <style> and <script> blocks are stripped cleanly.
        assert_eq!(
            plain_text("<style>.a{color:red}</style><p>Exam Friday</p><script>x=1</script>"),
            "Exam Friday"
        );
    }

    #[test]
    fn every_account_is_checked_and_one_failure_is_isolated() {
        use crate::accounts::{add, NewAccount};
        use crate::secrets::MemStore;
        let store = Store::open_in_memory().unwrap();
        let secrets = Secrets(Box::new(MemStore::default()));
        let (good, _) = fake_server(7, BOX.to_vec(), "good pass");
        let (bad, _) = fake_server(7, BOX.to_vec(), "other");
        let mk = |addr: &str, host: &str| NewAccount {
            label: None,
            address: addr.into(),
            provider: "other".into(),
            host: Some(host.into()),
            port: Some(1),
            password: "good pass".into(),
        };
        let a = add(&store, &secrets, &mk("a@school.edu", "good.test")).unwrap();
        let b = add(&store, &secrets, &mk("b@school.edu", "bad.test")).unwrap();
        let c = add(&store, &secrets, &mk("c@school.edu", "down.test")).unwrap();
        crate::accounts::update(
            &store,
            &secrets,
            c["id"].as_str().unwrap(),
            &json!({"enabled": false}),
        )
        .unwrap();
        let open = |host: &str, _port: u16| -> Result<Session<TcpStream>, MailError> {
            let addr = if host == "good.test" {
                good.clone()
            } else {
                bad.clone()
            };
            Session::new(TcpStream::connect(addr).map_err(other)?)
        };
        let results = check_all_with(&store, &secrets, &open);
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].1.as_ref().unwrap().len(), 3);
        assert!(matches!(results[1].1, Err(MailError::Auth(_))));
        let rows = store.accounts_all().unwrap();
        let by = |id: &Value| rows.iter().find(|r| r["id"] == *id).unwrap().clone();
        assert_eq!(by(&a["id"])["status"], "ok");
        assert_eq!(by(&b["id"])["status"], "reconnect");
        assert_eq!(by(&c["id"])["status"], "added");
    }

    #[test]
    fn messages_are_kept_once() {
        let store = Store::open_in_memory().unwrap();
        let m = |uid: u32, id: &str| Message {
            uid,
            from: "a".into(),
            subject: "s".into(),
            date: "d".into(),
            message_id: id.into(),
            text: "t".into(),
        };
        assert_eq!(
            store.inbox_add("a1", &[m(1, "<x@y>"), m(2, "")]).unwrap(),
            2
        );
        assert_eq!(
            store
                .inbox_add("a1", &[m(1, "<x@y>"), m(2, ""), m(3, "<z@y>")])
                .unwrap(),
            1
        );
        assert_eq!(store.inbox_add("a2", &[m(1, "<x@y>")]).unwrap(), 1);
    }

    #[test]
    fn a_reconnect_problem_is_named_once_a_day() {
        use crate::accounts::{add, NewAccount};
        use crate::secrets::MemStore;
        let store = Store::open_in_memory().unwrap();
        let secrets = Secrets(Box::new(MemStore::default()));
        let a = add(
            &store,
            &secrets,
            &NewAccount {
                label: None,
                address: "me@gmail.com".into(),
                provider: "gmail".into(),
                host: None,
                port: None,
                password: "pass".into(),
            },
        )
        .unwrap();
        let id = a["id"].as_str().unwrap();
        store
            .account_checked(id, "reconnect", Some("revoked"), None)
            .unwrap();
        assert_eq!(reconnect_notices(&store), vec!["me@gmail.com".to_string()]);
        assert!(reconnect_notices(&store).is_empty());
    }

    #[test]
    fn encoded_subjects_are_decoded() {
        assert_eq!(
            decode_words("=?utf-8?q?=E2=9C=A8_NEW_Pok=C3=A9mon_suits_on_Duolingo!!!!?="),
            "✨ NEW Pokémon suits on Duolingo!!!!"
        );
        assert_eq!(decode_words("=?UTF-8?B?SGVsbG8=?= world"), "Hello world");
        assert_eq!(decode_words("Plain subject"), "Plain subject");
        assert_eq!(
            decode_words("Broken =?utf-8?q?no end"),
            "Broken =?utf-8?q?no end"
        );
    }

    #[test]
    fn mime_bodies_are_decoded() {
        let ct = "multipart/alternative; boundary=\"xyz\"";
        let body = "--xyz\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\nQuiz moved to Nov=\r\n 20 =E2=80=94 room 214\r\n--xyz\r\nContent-Type: text/html\r\n\r\n<p>Quiz moved</p>\r\n--xyz--\r\n";
        assert_eq!(
            plain_text(&mime_text(ct, "", body)),
            "Quiz moved to Nov 20 — room 214"
        );
        let html_only = "--b\r\nContent-Type: text/html; charset=utf-8\r\nContent-Transfer-Encoding: base64\r\n\r\nPHA+Qm9vayBkdWUgRnJpZGF5PC9wPg==\r\n--b--";
        assert_eq!(
            plain_text(&mime_text("multipart/mixed; boundary=b", "", html_only)),
            "Book due Friday"
        );
    }
}
