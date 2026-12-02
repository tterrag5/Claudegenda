//! Runs the assistant on the configured AI provider.
//!
//! Every provider gets the same toolbox and the same limits: Agenda's assistant tools plus web
//! search and page reading, nothing else (no files, no shell, none of the user's own MCP servers,
//! settings or memory files).
//! - Claude CLI: `--tools WebSearch,WebFetch`, our MCP server only (`--strict-mcp-config`), no
//!   setting sources, and every tool permission request answered by us.
//! - Gemini CLI: an admin policy that denies every tool except ours and Google search / web fetch,
//!   a system-settings override that loads only our MCP server, no extensions.
//! - Anthropic / Gemini API: Agenda runs the tool loop itself, so the model only sees our tools
//!   plus the provider's own web search.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::ai::{self, ImageData};
use crate::assistant::{
    base_tool_name, instructions, tool_defs, user_prompt, RunInput, RunOutput, Snapshot, Toolbox,
};
use crate::secrets::{ai_key, Secrets};
use crate::store::Store;

/// A whole assistant run is stopped after this long.
const LIMIT: Duration = Duration::from_secs(600);
/// Timeout for one API request.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(300);
/// Most tool-use rounds in one API run.
const MAX_STEPS: usize = 60;
const ANTHROPIC_URL: &str = "https://api.anthropic.com";
const GEMINI_URL: &str = "https://generativelanguage.googleapis.com";
/// Default models when the user has not picked one.
const CLAUDE_API_MODEL: &str = "claude-opus-5-5";
const GEMINI_API_MODEL: &str = "gemini-2.5-flash";

static CANCEL: AtomicBool = AtomicBool::new(false);

/// Asks the running assistant to stop; the runner kills the CLI or ends the API loop.
pub fn cancel() {
    CANCEL.store(true, Ordering::SeqCst);
}

fn cancelled() -> bool {
    CANCEL.load(Ordering::SeqCst)
}

type Progress<'a> = &'a dyn Fn(String);

/// A one-line progress label, cut to 90 characters.
fn short(s: &str) -> String {
    if s.chars().count() > 90 {
        format!("{}…", s.chars().take(90).collect::<String>())
    } else {
        s.to_string()
    }
}

/// A one-line progress message for a tool call, or `None` for tools not worth showing.
pub fn describe_tool(name: &str, input: &Value) -> Option<String> {
    let s = |k: &str| short(input[k].as_str().unwrap_or("").trim());
    Some(match base_tool_name(name) {
        "WebSearch" | "web_search" | "google_web_search" => {
            format!("Searching the web: {}", s("query"))
        }
        "WebFetch" | "web_fetch" => match input["url"].as_str() {
            Some(u) => format!("Reading {}", short(u)),
            None => "Reading a web page".into(),
        },
        "web_research" => format!("Researching: {}", s("question")),
        "get_agenda" => "Looking at your agenda".into(),
        "check_calendar_link" => format!("Checking calendar link {}", s("url")),
        "propose_add_task" | "propose_add_event" => format!("Proposing “{}”", s("title")),
        "propose_add_group" => format!("Proposing group “{}”", s("name")),
        "propose_add_feed" => format!("Proposing calendar “{}”", s("label")),
        "propose_edit" => "Proposing a change".into(),
        "propose_delete" => "Proposing a deletion".into(),
        "propose_check_times" => "Proposing check times".into(),
        "withdraw_proposal" => "Withdrawing a proposal".into(),
        _ => return None,
    })
}

/// Tools the Claude CLI may use: ours and its web tools.
pub fn claude_tool_allowed(tool: &str) -> bool {
    tool.starts_with("mcp__agenda__") || tool == "WebSearch" || tool == "WebFetch"
}

/// A private temp folder for one run, removed afterwards.
struct Session(PathBuf);

impl Session {
    fn new() -> Result<Self, String> {
        static N: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "agenda-assistant-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("Couldn't prepare a temp folder: {e}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
        }
        Ok(Session(dir))
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Runs one chat turn on the configured provider. `progress` gets short status lines
/// ("Searching the web: …") as the AI works.
pub fn run(
    store: &Store,
    secrets: &Secrets,
    input: &RunInput,
    progress: Progress,
) -> Result<RunOutput, String> {
    CANCEL.store(false, Ordering::SeqCst);
    if input.message.trim().is_empty() && input.file_texts.is_empty() && input.images.is_empty() {
        return Err("Type what you want, or attach a file.".into());
    }
    let snap = Snapshot::load(store)?;
    let system = instructions(&snap.today);
    let prompt = user_prompt(input);
    if ai::is_fake() {
        return Ok(fake_run(snap, input, progress));
    }
    let cfg = ai::load_config(store);
    let model = cfg
        .model
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .map(str::to_string);
    let key = |provider: &str, label: &str| -> Result<String, String> {
        secrets
            .0
            .get(&ai_key(provider))?
            .map(|k| k.trim().to_string())
            .filter(|k| !k.is_empty())
            .ok_or(format!(
                "No {label} API key saved. Add one in Settings → AI Provider."
            ))
    };
    match cfg.provider.as_str() {
        "claude_cli" | "gemini_cli" => {
            let session = Session::new()?;
            Toolbox::write_dir(&session.0, &snap, &input.proposals)?;
            let exe = std::env::current_exe()
                .map_err(|e| format!("Can't find Agenda's own program file: {e}"))?;
            let reply = if cfg.provider == "claude_cli" {
                let bin = ai::find_claude()
                    .ok_or("Claude Code (`claude`) was not found on this computer.")?;
                run_claude_cli(
                    &bin,
                    &exe,
                    &session.0,
                    &system,
                    &prompt,
                    &input.images,
                    model.as_deref(),
                    progress,
                )?
            } else {
                let bin = ai::find_gemini()
                    .ok_or("Gemini CLI (`gemini`) was not found on this computer.")?;
                if !input.images.is_empty() {
                    progress("Gemini CLI can't see attached images; only the text is used.".into());
                }
                run_gemini_cli(
                    &bin,
                    &exe,
                    &session.0,
                    &system,
                    &prompt,
                    model.as_deref(),
                    progress,
                )?
            };
            Ok(RunOutput {
                reply,
                proposals: Toolbox::read_proposals(&session.0)?,
            })
        }
        "anthropic_api" => {
            let k = key("anthropic_api", "Anthropic")?;
            let mut tb = Toolbox::new(snap, input.proposals.clone());
            let m = model.as_deref().unwrap_or(CLAUDE_API_MODEL);
            let reply = anthropic_loop(
                ANTHROPIC_URL,
                &k,
                m,
                &system,
                &prompt,
                &input.images,
                &mut tb,
                progress,
            )?;
            Ok(RunOutput {
                reply,
                proposals: tb.proposals,
            })
        }
        "gemini_api" => {
            let k = key("gemini_api", "Gemini")?;
            let mut tb = Toolbox::new(snap, input.proposals.clone());
            let m = model.as_deref().unwrap_or(GEMINI_API_MODEL);
            let reply = gemini_loop(
                GEMINI_URL,
                &k,
                m,
                &system,
                &prompt,
                &input.images,
                &mut tb,
                progress,
            )?;
            Ok(RunOutput {
                reply,
                proposals: tb.proposals,
            })
        }
        other => Err(format!("Unknown AI provider: {other}")),
    }
}

/// `--fake-ai`: proposes one sample task without calling any AI.
fn fake_run(snap: Snapshot, input: &RunInput, progress: Progress) -> RunOutput {
    progress("Looking at your agenda".into());
    let today = snap.today.clone();
    let mut tb = Toolbox::new(snap, input.proposals.clone());
    let reply = match tb.call(
        "propose_add_task",
        &json!({ "title": "Sample task (fake AI)", "dueDate": today }),
    ) {
        Ok(_) => "Fake AI: proposed one sample task.".to_string(),
        Err(e) => format!("Fake AI: {e}"),
    };
    RunOutput {
        reply,
        proposals: tb.proposals,
    }
}

// ---------- Child processes (the CLIs) ----------

enum Flow {
    Go,
    Done,
}

/// Runs a CLI that prints JSON lines, with the 10-minute limit and the Stop button.
/// Returns what it wrote to stderr.
fn drive(
    mut cmd: Command,
    who: &str,
    stdin_text: Option<String>,
    keep_stdin: bool,
    mut on_line: impl FnMut(&Value, &mut Option<ChildStdin>) -> Flow,
) -> Result<String, String> {
    ai::quiet(&mut cmd);
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Couldn't start {who}: {e}"))?;
    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take().expect("piped stderr");
    let mut stdin = child.stdin.take();
    let err_thread = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = BufReader::new(stderr).read_to_string(&mut s);
        let skip = s.chars().count().saturating_sub(4000);
        s.chars().skip(skip).collect::<String>()
    });

    let child = Arc::new(Mutex::new(child));
    let done = Arc::new(AtomicBool::new(false));
    let why: Arc<Mutex<Option<&'static str>>> = Arc::new(Mutex::new(None));
    {
        let (child, done, why) = (child.clone(), done.clone(), why.clone());
        std::thread::spawn(move || {
            let start = Instant::now();
            while !done.load(Ordering::Relaxed) {
                let reason = if cancelled() {
                    Some("cancel")
                } else if start.elapsed() > LIMIT {
                    Some("timeout")
                } else {
                    None
                };
                if let Some(r) = reason {
                    *why.lock().unwrap_or_else(|e| e.into_inner()) = Some(r);
                    let _ = child.lock().map(|mut c| c.kill());
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        });
    }

    let mut wrote = Ok(());
    if let (Some(text), Some(si)) = (stdin_text, stdin.as_mut()) {
        wrote = writeln!(si, "{text}").and_then(|_| si.flush());
    }
    if !keep_stdin {
        stdin = None;
    }
    if wrote.is_ok() {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            let Ok(v) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if let Flow::Done = on_line(&v, &mut stdin) {
                break;
            }
        }
    }
    drop(stdin);
    done.store(true, Ordering::Relaxed);
    if let Ok(mut c) = child.lock() {
        let _ = c.kill();
        let _ = c.wait();
    }
    let err = err_thread.join().unwrap_or_default();
    let reason = *why.lock().unwrap_or_else(|e| e.into_inner());
    match reason {
        Some("cancel") => Err("Stopped.".into()),
        Some(_) => Err(format!(
            "{who} took longer than 10 minutes and was stopped."
        )),
        None => match wrote {
            Err(e) => Err(format!(
                "Couldn't send the request to {who}: {e} {}",
                err.trim()
            )),
            Ok(()) => Ok(err),
        },
    }
}

#[allow(clippy::too_many_arguments)]
fn run_claude_cli(
    bin: &Path,
    exe: &Path,
    dir: &Path,
    system: &str,
    prompt: &str,
    images: &[ImageData],
    model: Option<&str>,
    progress: Progress,
) -> Result<String, String> {
    let mcp_path = dir.join("mcp.json");
    let mcp = json!({
        "mcpServers": { "agenda": { "type": "stdio", "command": exe, "args": ["--assistant-tools", dir] } }
    });
    std::fs::write(&mcp_path, mcp.to_string()).map_err(|e| e.to_string())?;

    let mut cmd = Command::new(bin);
    cmd.args([
        "-p",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
        "--permission-prompt-tool",
        "stdio",
        "--strict-mcp-config",
        "--mcp-config",
    ])
    .arg(&mcp_path)
    .args([
        "--setting-sources",
        "",
        "--no-session-persistence",
        "--tools",
        "WebSearch,WebFetch",
    ])
    .args([
        "--model",
        model.unwrap_or("sonnet"),
        "--system-prompt",
        system,
    ])
    .current_dir(dir)
    .env_remove("ANTHROPIC_API_KEY")
    .env_remove("CLAUDECODE");

    let mut content: Vec<Value> = images
        .iter()
        .map(|i| json!({ "type": "image", "source": { "type": "base64", "media_type": i.media_type, "data": i.data } }))
        .collect();
    content.push(json!({ "type": "text", "text": prompt }));
    let first = json!({ "type": "user", "message": { "role": "user", "content": content } });

    let mut result: Option<(bool, String)> = None;
    let stderr = drive(
        cmd,
        "Claude Code",
        Some(first.to_string()),
        true,
        |msg, stdin| match msg["type"].as_str() {
            Some("control_request") if msg["request"]["subtype"] == "can_use_tool" => {
                let tool = msg["request"]["tool_name"].as_str().unwrap_or("");
                let input = msg["request"].get("input").cloned().unwrap_or(json!({}));
                let response = if claude_tool_allowed(tool) {
                    json!({ "behavior": "allow", "updatedInput": input })
                } else {
                    json!({ "behavior": "deny", "message": "Only Agenda's tools and web search are available." })
                };
                let reply = json!({
                    "type": "control_response",
                    "response": { "subtype": "success", "request_id": msg["request_id"], "response": response }
                });
                if let Some(si) = stdin.as_mut() {
                    let _ = writeln!(si, "{reply}").and_then(|_| si.flush());
                }
                Flow::Go
            }
            Some("assistant") => {
                for c in msg["message"]["content"].as_array().into_iter().flatten() {
                    if c["type"] == "tool_use" {
                        if let Some(t) =
                            describe_tool(c["name"].as_str().unwrap_or(""), &c["input"])
                        {
                            progress(t);
                        }
                    }
                }
                Flow::Go
            }
            Some("result") => {
                result = Some((
                    msg["is_error"].as_bool().unwrap_or(false),
                    msg["result"].as_str().unwrap_or("").trim().to_string(),
                ));
                Flow::Done
            }
            _ => Flow::Go,
        },
    )?;
    match result {
        Some((false, text)) => Ok(if text.is_empty() {
            "Done.".into()
        } else {
            text
        }),
        Some((true, text)) if !text.is_empty() => Err(format!("Claude Code: {text}")),
        _ => Err(match stderr.trim() {
            "" => "Claude Code stopped without an answer.".into(),
            e => format!("Claude Code failed: {e}"),
        }),
    }
}

/// Admin policy for the Gemini CLI: every tool denied except ours (when `agenda`) and Google
/// search / web fetch (when `web`). Admin rules outrank the user's own policies.
pub fn gemini_policy(agenda: bool, web: bool) -> String {
    let mut p = String::from(
        "# Written by Agenda for one AI request.\n[[rule]]\ntoolName = \"*\"\ndecision = \"deny\"\npriority = 100\n",
    );
    if agenda {
        p.push_str("\n[[rule]]\nmcpName = \"agenda\"\ndecision = \"allow\"\npriority = 900\n");
    }
    if web {
        p.push_str("\n[[rule]]\ntoolName = [\"google_web_search\", \"web_fetch\"]\ndecision = \"allow\"\npriority = 900\n");
    }
    p
}

/// System-settings override for the Gemini CLI: only our MCP server (if any) may load, and no
/// skills, hooks or memory files.
pub fn gemini_settings(mcp: Option<(&Path, &Path)>) -> Value {
    let mut v = json!({
        "mcp": { "allowed": ["agenda"] },
        "tools": { "core": ["google_web_search", "web_fetch"] },
        "skills": { "enabled": false },
        "hooksConfig": { "enabled": false },
        "context": { "fileName": ["AGENDA_ASSISTANT_NO_CONTEXT.md"] },
        "security": { "folderTrust": { "enabled": false } }
    });
    if let Some((exe, dir)) = mcp {
        v["mcpServers"] = json!({
            "agenda": { "command": exe, "args": ["--assistant-tools", dir], "trust": true, "timeout": 120000 }
        });
    }
    v
}

/// Gemini CLI, locked down by an admin policy and system settings (see `gemini_policy` and
/// `gemini_settings`) so only Agenda's MCP tools and web search/fetch work.
fn run_gemini_cli(
    bin: &Path,
    exe: &Path,
    dir: &Path,
    system: &str,
    prompt: &str,
    model: Option<&str>,
    progress: Progress,
) -> Result<String, String> {
    let settings = dir.join("settings.json");
    let policy = dir.join("policy.toml");
    let system_md = dir.join("system.md");
    std::fs::write(&settings, gemini_settings(Some((exe, dir))).to_string())
        .map_err(|e| e.to_string())?;
    std::fs::write(&policy, gemini_policy(true, true)).map_err(|e| e.to_string())?;
    std::fs::write(&system_md, system).map_err(|e| e.to_string())?;

    let mut cmd = Command::new(bin);
    // The request goes in on stdin (no length limit); -p is appended to it.
    cmd.args([
        "-p",
        "Do what the request above asks.",
        "-o",
        "stream-json",
        "--skip-trust",
    ])
    .args([
        "-e",
        "none",
        "--allowed-mcp-server-names",
        "agenda",
        "--approval-mode",
        "default",
    ])
    .arg("--admin-policy")
    .arg(&policy);
    if let Some(m) = model {
        cmd.args(["-m", m]);
    }
    cmd.current_dir(dir)
        .env("GEMINI_CLI_SYSTEM_SETTINGS_PATH", &settings)
        .env("GEMINI_SYSTEM_MD", &system_md)
        .env("GEMINI_CLI_TRUST_WORKSPACE", "true");

    let mut reply = String::new();
    let mut outcome: Option<Result<(), String>> = None;
    let stderr = drive(
        cmd,
        "Gemini CLI",
        Some(prompt.to_string()),
        false,
        |msg, _| match msg["type"].as_str() {
            Some("tool_use") => {
                if let Some(t) =
                    describe_tool(msg["tool_name"].as_str().unwrap_or(""), &msg["parameters"])
                {
                    progress(t);
                }
                reply.clear();
                Flow::Go
            }
            Some("message") if msg["role"] == "assistant" => {
                reply.push_str(msg["content"].as_str().unwrap_or(""));
                Flow::Go
            }
            Some("result") => {
                outcome = Some(if msg["status"] == "error" {
                    Err(msg["error"]["message"]
                        .as_str()
                        .unwrap_or("unknown error")
                        .to_string())
                } else {
                    Ok(())
                });
                Flow::Done
            }
            _ => Flow::Go,
        },
    )?;
    match outcome {
        Some(Ok(())) => Ok(match reply.trim() {
            "" => "Done.".into(),
            r => r.to_string(),
        }),
        Some(Err(e)) => Err(format!("Gemini CLI: {e}")),
        None => Err(match stderr.trim() {
            "" => "Gemini CLI stopped without an answer.".into(),
            e => format!("Gemini CLI failed: {e}"),
        }),
    }
}

// ---------- API providers: Agenda runs the tool loop ----------

/// Posts JSON to an AI API and turns HTTP errors into a readable message naming the provider.
fn send(req: ureq::Request, body: Value, who: &str) -> Result<Value, String> {
    match req.timeout(REQUEST_TIMEOUT).send_json(body) {
        Ok(r) => r.into_json().map_err(|e| format!("{who}: {e}")),
        Err(ureq::Error::Status(code, r)) => {
            let v: Value = r.into_json().unwrap_or(Value::Null);
            let msg = v["error"]["message"].as_str().unwrap_or("request failed");
            Err(format!("{who} ({code}): {msg}"))
        }
        Err(e) => Err(format!("{who}: {e}")),
    }
}

/// Models that take the current web tool versions and the effort setting.
fn modern_claude(model: &str) -> bool {
    [
        "claude-fable",
        "claude-mythos",
        "claude-opus-5",
        "claude-opus-4-8",
        "claude-opus-4-7",
        "claude-opus-4-6",
        "claude-sonnet-5",
        "claude-sonnet-4-6",
    ]
    .iter()
    .any(|p| model.starts_with(p))
}

/// Models that support the API's automatic fallback when a request is declined.
fn has_fallback(model: &str) -> bool {
    [
        "claude-fable-5-2",
        "claude-fable-5-1",
        "claude-opus-5-5",
        "claude-opus-5",
        "claude-sonnet-5-5",
    ]
    .contains(&model)
}

/// Agenda's tools in Anthropic's format, plus Anthropic's server-side web search and fetch.
fn anthropic_tools(model: &str) -> Vec<Value> {
    let mut tools: Vec<Value> = tool_defs()
        .into_iter()
        .map(|d| json!({ "name": d.name, "description": d.description, "input_schema": d.schema }))
        .collect();
    let (search, fetch) = if modern_claude(model) {
        ("web_search_20260209", "web_fetch_20260209")
    } else {
        ("web_search_20250305", "web_fetch_20250910")
    };
    tools.push(json!({ "type": search, "name": "web_search", "max_uses": 10 }));
    tools.push(json!({ "type": fetch, "name": "web_fetch", "max_uses": 15 }));
    tools
}

#[allow(clippy::too_many_arguments)]
fn anthropic_loop(
    base: &str,
    key: &str,
    model: &str,
    system: &str,
    prompt: &str,
    images: &[ImageData],
    tb: &mut Toolbox,
    progress: Progress,
) -> Result<String, String> {
    let mut first: Vec<Value> = images
        .iter()
        .map(|i| json!({ "type": "image", "source": { "type": "base64", "media_type": i.media_type, "data": i.data } }))
        .collect();
    first.push(json!({ "type": "text", "text": prompt }));
    let mut messages = vec![json!({ "role": "user", "content": first })];
    let tools = anthropic_tools(model);
    for _ in 0..MAX_STEPS {
        if cancelled() {
            return Err("Stopped.".into());
        }
        let mut body = json!({
            "model": model, "max_tokens": 16000, "system": system, "tools": tools, "messages": messages
        });
        if modern_claude(model) {
            body["output_config"] = json!({ "effort": "high" });
        }
        let mut req = ureq::post(&format!("{base}/v1/messages"))
            .set("x-api-key", key)
            .set("anthropic-version", "2026-10-21");
        if has_fallback(model) {
            body["fallbacks"] = json!("default");
            req = req.set("anthropic-beta", "server-side-fallback-2026-07-01");
        }
        let v = send(req, body, "Anthropic API")?;
        let content = v["content"].clone();
        let blocks = content.as_array().cloned().unwrap_or_default();
        for b in &blocks {
            if b["type"] == "tool_use" || b["type"] == "server_tool_use" {
                if let Some(t) = describe_tool(b["name"].as_str().unwrap_or(""), &b["input"]) {
                    progress(t);
                }
            }
        }
        match v["stop_reason"].as_str() {
            Some("tool_use") => {
                messages.push(json!({ "role": "assistant", "content": content }));
                let results: Vec<Value> = blocks
                    .iter()
                    .filter(|b| b["type"] == "tool_use")
                    .map(|b| {
                        let (text, is_error) = match tb.call(b["name"].as_str().unwrap_or(""), &b["input"]) {
                            Ok(r) => (r.to_string(), false),
                            Err(e) => (e, true),
                        };
                        json!({ "type": "tool_result", "tool_use_id": b["id"], "content": text, "is_error": is_error })
                    })
                    .collect();
                messages.push(json!({ "role": "user", "content": results }));
            }
            Some("pause_turn") => messages.push(json!({ "role": "assistant", "content": content })),
            Some("refusal") => return Err("The AI declined this request.".into()),
            _ => {
                let text = blocks
                    .iter()
                    .filter(|b| b["type"] == "text")
                    .filter_map(|b| b["text"].as_str())
                    .collect::<Vec<_>>()
                    .join("")
                    .trim()
                    .to_string();
                return Ok(if text.is_empty() {
                    "Done.".into()
                } else {
                    text
                });
            }
        }
    }
    Err("The AI took too many steps and was stopped.".into())
}

/// The visible text of a Gemini reply, without thought parts.
fn gemini_text(parts: &[Value]) -> String {
    parts
        .iter()
        .filter(|p| p["thought"] != true)
        .filter_map(|p| p["text"].as_str())
        .collect::<Vec<_>>()
        .join("")
        .trim()
        .to_string()
}

/// Gemini can't mix Google Search with our functions in one request, so web lookups are a
/// separate grounded request behind this tool.
fn gemini_research(
    base: &str,
    key: &str,
    model: &str,
    today: &str,
    question: &str,
) -> Result<Value, String> {
    let body = json!({
        "contents": [{ "role": "user", "parts": [{ "text": format!(
            "Today is {today}. Research this on the web. Answer with the facts you found, exact dates, \
             and the source URLs. Include any calendar subscription links (.ics, webcal, iCal) you find.\n\n{question}"
        ) }] }],
        "tools": [{ "google_search": {} }, { "url_context": {} }]
    });
    let req = ureq::post(&format!("{base}/v1beta/models/{model}:generateContent"))
        .set("x-goog-api-key", key);
    let v = send(req, body, "Gemini API")?;
    let parts = v["candidates"][0]["content"]["parts"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let sources: Vec<Value> = v["candidates"][0]["groundingMetadata"]["groundingChunks"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| c.get("web"))
        .map(|w| json!({ "title": w["title"], "url": w["uri"] }))
        .collect();
    Ok(json!({ "answer": gemini_text(&parts), "sources": sources }))
}

#[allow(clippy::too_many_arguments)]
fn gemini_loop(
    base: &str,
    key: &str,
    model: &str,
    system: &str,
    prompt: &str,
    images: &[ImageData],
    tb: &mut Toolbox,
    progress: Progress,
) -> Result<String, String> {
    let mut decls: Vec<Value> = tool_defs()
        .into_iter()
        .map(|d| json!({ "name": d.name, "description": d.description, "parametersJsonSchema": d.schema }))
        .collect();
    decls.push(json!({
        "name": "web_research",
        "description": "Search the web and read pages to answer a question. Returns an answer with source URLs.",
        "parametersJsonSchema": {
            "type": "object",
            "properties": { "question": { "type": "string" } },
            "required": ["question"]
        }
    }));
    let mut parts: Vec<Value> = images
        .iter()
        .map(|i| json!({ "inlineData": { "mimeType": i.media_type, "data": i.data } }))
        .collect();
    parts.push(json!({ "text": prompt }));
    let mut contents = vec![json!({ "role": "user", "parts": parts })];
    let today = tb.snap.today.clone();
    for _ in 0..MAX_STEPS {
        if cancelled() {
            return Err("Stopped.".into());
        }
        let body = json!({
            "systemInstruction": { "parts": [{ "text": system }] },
            "contents": contents,
            "tools": [{ "functionDeclarations": decls }]
        });
        let req = ureq::post(&format!("{base}/v1beta/models/{model}:generateContent"))
            .set("x-goog-api-key", key);
        let v = send(req, body, "Gemini API")?;
        let cand = &v["candidates"][0];
        if cand.is_null() {
            let why = v["promptFeedback"]["blockReason"]
                .as_str()
                .unwrap_or("no answer");
            return Err(format!("Gemini API: {why}"));
        }
        let mut content = cand["content"].clone();
        let parts = content["parts"].as_array().cloned().unwrap_or_default();
        let calls: Vec<&Value> = parts.iter().filter_map(|p| p.get("functionCall")).collect();
        if calls.is_empty() {
            let text = gemini_text(&parts);
            return Ok(if text.is_empty() {
                "Done.".into()
            } else {
                text
            });
        }
        content["role"] = json!("model");
        contents.push(content.clone());
        let mut answers = Vec::new();
        for call in calls {
            let name = call["name"].as_str().unwrap_or("");
            let args = call.get("args").cloned().unwrap_or(json!({}));
            if let Some(t) = describe_tool(name, &args) {
                progress(t);
            }
            let result = if name == "web_research" {
                gemini_research(
                    base,
                    key,
                    model,
                    &today,
                    args["question"].as_str().unwrap_or(""),
                )
            } else {
                tb.call(name, &args)
            };
            let response = match result {
                Ok(r) => json!({ "result": r }),
                Err(e) => json!({ "error": e }),
            };
            let mut fr = json!({ "name": name, "response": response });
            if let Some(id) = call.get("id") {
                fr["id"] = id.clone();
            }
            answers.push(json!({ "functionResponse": fr }));
        }
        contents.push(json!({ "role": "user", "parts": answers }));
    }
    Err("The AI took too many steps and was stopped.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn snapshot() -> Snapshot {
        let store = Store::open_in_memory().unwrap();
        let mut s = Snapshot::load(&store).unwrap();
        s.today = "2026-12-01".into();
        s
    }

    type Seen = Arc<Mutex<Vec<(String, Value)>>>;

    /// A tiny HTTP server answering each request with the next canned JSON body.
    fn fake_api(responses: Vec<Value>) -> (String, Seen) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let seen: Seen = Arc::default();
        let log = seen.clone();
        std::thread::spawn(move || {
            for resp in responses {
                let (mut sock, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(sock.try_clone().unwrap());
                let (mut head, mut len) = (String::new(), 0usize);
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if line == "\r\n" || line.is_empty() {
                        break;
                    }
                    if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        len = v.trim().parse().unwrap();
                    }
                    head.push_str(&line);
                }
                let mut body = vec![0; len];
                reader.read_exact(&mut body).unwrap();
                log.lock()
                    .unwrap()
                    .push((head, serde_json::from_slice(&body).unwrap()));
                let text = resp.to_string();
                write!(
                    sock,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
                    text.len()
                )
                .unwrap();
            }
        });
        (format!("http://{addr}"), seen)
    }

    fn collect() -> (Arc<Mutex<Vec<String>>>, impl Fn(String)) {
        let lines: Arc<Mutex<Vec<String>>> = Arc::default();
        let l = lines.clone();
        (lines, move |s: String| l.lock().unwrap().push(s))
    }

    #[test]
    fn progress_lines_and_claude_permissions() {
        assert_eq!(
            describe_tool("mcp__agenda__get_agenda", &json!({})).as_deref(),
            Some("Looking at your agenda")
        );
        assert_eq!(
            describe_tool("WebSearch", &json!({ "query": "westfield isd calendar" })).as_deref(),
            Some("Searching the web: westfield isd calendar")
        );
        assert!(claude_tool_allowed("mcp__agenda__propose_add_feed"));
        assert!(claude_tool_allowed("WebFetch"));
        for t in ["Bash", "Read", "Write", "mcp__gmail__send", "Agent"] {
            assert!(!claude_tool_allowed(t), "{t}");
        }
    }

    #[test]
    fn anthropic_api_runs_the_tool_loop() {
        let (base, seen) = fake_api(vec![
            json!({ "stop_reason": "tool_use", "content": [
                { "type": "text", "text": "Let me add that." },
                { "type": "server_tool_use", "id": "s1", "name": "web_search", "input": { "query": "college finals" } },
                { "type": "tool_use", "id": "tu1", "name": "propose_add_task", "input": { "title": "Essay", "dueDate": "2026-12-04" } },
                { "type": "tool_use", "id": "tu2", "name": "propose_add_task", "input": { "title": "" } }
            ] }),
            json!({ "stop_reason": "pause_turn", "content": [{ "type": "text", "text": "…" }] }),
            json!({ "stop_reason": "end_turn", "content": [{ "type": "text", "text": "Proposed the essay." }] }),
        ]);
        let mut tb = Toolbox::new(snapshot(), vec![]);
        let (lines, progress) = collect();
        let reply = anthropic_loop(
            &base,
            "k-123",
            "claude-opus-5-5",
            "SYS",
            "add my essay",
            &[],
            &mut tb,
            &progress,
        )
        .unwrap();
        assert_eq!(reply, "Proposed the essay.");
        assert_eq!(tb.proposals.len(), 1);
        assert!(lines
            .lock()
            .unwrap()
            .contains(&"Searching the web: college finals".to_string()));

        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 3);
        let (head, first) = &seen[0];
        assert!(head.contains("x-api-key: k-123"));
        assert!(head.contains("anthropic-version: 2026-10-21"));
        assert_eq!(first["system"], "SYS");
        assert_eq!(first["fallbacks"], "default");
        let types: Vec<&str> = first["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|t| t["type"].as_str())
            .collect();
        assert_eq!(types, ["web_search_20260209", "web_fetch_20260209"]);
        let results = &seen[1].1["messages"][2]["content"];
        assert_eq!(results[0]["tool_use_id"], "tu1");
        assert_eq!(results[0]["is_error"], false);
        assert_eq!(results[1]["is_error"], true);
        assert_eq!(
            seen[2].1["messages"].as_array().unwrap().len(),
            4,
            "pause_turn resends without a new user turn"
        );
    }

    #[test]
    fn gemini_api_runs_the_tool_loop() {
        let (base, seen) = fake_api(vec![
            json!({ "candidates": [{ "content": { "role": "model", "parts": [
                { "functionCall": { "name": "web_research", "args": { "question": "Westfield ISD calendar link" } }, "thoughtSignature": "sig" }
            ] } }] }),
            json!({ "candidates": [{ "content": { "parts": [{ "text": "It publishes https://example.org/l.ics" }] },
                "groundingMetadata": { "groundingChunks": [{ "web": { "uri": "https://westfieldisd.example", "title": "WISD" } }] } }] }),
            json!({ "candidates": [{ "content": { "role": "model", "parts": [
                { "functionCall": { "name": "propose_add_event", "args": { "title": "Winter break", "date": "2026-12-21" } } }
            ] } }] }),
            json!({ "candidates": [{ "content": { "parts": [{ "text": "Added winter break." }] } }] }),
        ]);
        let mut tb = Toolbox::new(snapshot(), vec![]);
        let (lines, progress) = collect();
        let reply = gemini_loop(
            &base,
            "g-1",
            "gemini-x",
            "SYS",
            "school calendar",
            &[],
            &mut tb,
            &progress,
        )
        .unwrap();
        assert_eq!(reply, "Added winter break.");
        assert_eq!(tb.proposals.len(), 1);
        assert_eq!(
            lines.lock().unwrap()[0],
            "Researching: Westfield ISD calendar link"
        );

        let seen = seen.lock().unwrap();
        assert!(seen[0]
            .0
            .contains("/v1beta/models/gemini-x:generateContent"));
        assert!(seen[0].0.contains("x-goog-api-key: g-1"));
        let names: Vec<&str> = seen[0].1["tools"][0]["functionDeclarations"]
            .as_array()
            .unwrap()
            .iter()
            .map(|d| d["name"].as_str().unwrap())
            .collect();
        assert!(names.contains(&"propose_add_feed") && names.contains(&"web_research"));
        assert_eq!(
            seen[1].1["tools"],
            json!([{ "google_search": {} }, { "url_context": {} }])
        );
        let back = &seen[2].1["contents"];
        assert_eq!(
            back[1]["parts"][0]["thoughtSignature"], "sig",
            "model turns go back unchanged"
        );
        assert_eq!(
            back[2]["parts"][0]["functionResponse"]["response"]["result"]["sources"][0]["url"],
            "https://westfieldisd.example"
        );
    }

    #[cfg(unix)]
    fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let p = dir.join(name);
        std::fs::write(&p, format!("#!/bin/sh\n{body}")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    #[cfg(unix)]
    #[test]
    fn claude_cli_is_locked_down() {
        let bins = tempfile::tempdir().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let bin = script(
            bins.path(),
            "claude",
            r#"printf '%s\n' "$@" > args.txt
IFS= read -r first; printf '%s\n' "$first" > first.txt
echo '{"type":"assistant","message":{"content":[{"type":"tool_use","name":"WebSearch","input":{"query":"westfield isd"}}]}}'
echo '{"type":"control_request","request_id":"r1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"ls"}}}'
IFS= read -r a; printf '%s\n' "$a" > deny.txt
echo '{"type":"control_request","request_id":"r2","request":{"subtype":"can_use_tool","tool_name":"mcp__agenda__get_agenda","input":{}}}'
IFS= read -r b; printf '%s\n' "$b" > allow.txt
echo '{"type":"result","is_error":false,"result":"All set."}'
"#,
        );
        let (lines, progress) = collect();
        let reply = run_claude_cli(
            &bin,
            Path::new("/opt/agenda"),
            dir.path(),
            "SYS",
            "hello",
            &[],
            None,
            &progress,
        )
        .unwrap();
        assert_eq!(reply, "All set.");
        assert_eq!(lines.lock().unwrap()[0], "Searching the web: westfield isd");
        let read = |f: &str| std::fs::read_to_string(dir.path().join(f)).unwrap();
        let args = read("args.txt");
        for want in [
            "--strict-mcp-config",
            "--setting-sources\n\n",
            "--tools\nWebSearch,WebFetch",
            "--permission-prompt-tool\nstdio",
            "--system-prompt\nSYS",
            "--no-session-persistence",
        ] {
            assert!(args.contains(want), "missing {want:?} in {args}");
        }
        let mcp: Value = serde_json::from_str(&read("mcp.json")).unwrap();
        assert_eq!(mcp["mcpServers"].as_object().unwrap().len(), 1);
        assert_eq!(mcp["mcpServers"]["agenda"]["args"][0], "--assistant-tools");
        assert!(read("first.txt").contains("\"text\":\"hello\""));
        assert!(read("deny.txt").contains("\"deny\""));
        assert!(read("allow.txt").contains("\"allow\""));
    }

    #[cfg(unix)]
    #[test]
    fn gemini_cli_is_locked_down() {
        let bins = tempfile::tempdir().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let bin = script(
            bins.path(),
            "gemini",
            r#"printf '%s\n' "$@" > args.txt
cat > stdin.txt
printf '%s|%s' "$GEMINI_CLI_SYSTEM_SETTINGS_PATH" "$GEMINI_SYSTEM_MD" > env.txt
echo '{"type":"init","session_id":"s"}'
echo '{"type":"message","role":"user","content":"ignored"}'
echo '{"type":"message","role":"assistant","content":"Let me check.","delta":true}'
echo '{"type":"tool_use","tool_name":"google_web_search","tool_id":"1","parameters":{"query":"westfield isd ics"}}'
echo '{"type":"message","role":"assistant","content":"Proposed the ","delta":true}'
echo '{"type":"message","role":"assistant","content":"district calendar.","delta":true}'
echo '{"type":"result","status":"success","stats":{}}'
"#,
        );
        let (lines, progress) = collect();
        let reply = run_gemini_cli(
            &bin,
            Path::new("/opt/agenda"),
            dir.path(),
            "SYS",
            "find my calendar",
            Some("gemini-2.5-pro"),
            &progress,
        )
        .unwrap();
        assert_eq!(reply, "Proposed the district calendar.");
        assert_eq!(
            lines.lock().unwrap()[0],
            "Searching the web: westfield isd ics"
        );
        let read = |f: &str| std::fs::read_to_string(dir.path().join(f)).unwrap();
        let args = read("args.txt");
        for want in [
            "-e\nnone",
            "--allowed-mcp-server-names\nagenda",
            "--admin-policy\n",
            "--approval-mode\ndefault",
            "-m\ngemini-2.5-pro",
        ] {
            assert!(args.contains(want), "missing {want:?} in {args}");
        }
        assert!(read("stdin.txt").contains("find my calendar"));
        let env = read("env.txt");
        assert!(env.ends_with("system.md") && env.contains("settings.json|"));
        assert_eq!(read("system.md"), "SYS");
        let settings: Value = serde_json::from_str(&read("settings.json")).unwrap();
        assert_eq!(settings["mcp"]["allowed"], json!(["agenda"]));
        assert_eq!(
            settings["tools"]["core"],
            json!(["google_web_search", "web_fetch"])
        );
        let policy = read("policy.toml");
        assert!(policy.contains("toolName = \"*\"\ndecision = \"deny\""));
        assert!(policy.contains("mcpName = \"agenda\"\ndecision = \"allow\""));
    }

    #[test]
    fn one_shot_gemini_calls_get_no_tools() {
        let p = gemini_policy(false, false);
        assert!(p.contains("toolName = \"*\"\ndecision = \"deny\""));
        assert!(!p.contains("allow"));
        assert!(gemini_policy(false, true).contains("google_web_search"));
        assert!(gemini_settings(None).get("mcpServers").is_none());
    }

    #[cfg(unix)]
    #[test]
    fn a_failing_cli_reports_its_error() {
        let bins = tempfile::tempdir().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let bin = script(
            bins.path(),
            "gemini",
            "cat > /dev/null\necho 'Please sign in first' >&2\nexit 41\n",
        );
        let (_, progress) = collect();
        let err = run_gemini_cli(
            &bin,
            Path::new("/opt/agenda"),
            dir.path(),
            "SYS",
            "x",
            None,
            &progress,
        )
        .unwrap_err();
        assert!(err.contains("Please sign in first"), "{err}");
    }

    #[test]
    fn the_fake_ai_proposes_without_touching_anything() {
        let store = Store::open_in_memory().unwrap();
        let secrets = Secrets(Box::new(crate::secrets::MemStore::default()));
        ai::set_fake(true);
        let (_, progress) = collect();
        let out = run(
            &store,
            &secrets,
            &RunInput {
                message: "hi".into(),
                ..Default::default()
            },
            &progress,
        )
        .unwrap();
        ai::set_fake(false);
        assert_eq!(out.proposals.len(), 1);
        assert!(store.tasks_list().unwrap().is_empty());
    }
}
