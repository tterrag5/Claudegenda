//! AI provider settings and one-shot calls (email extraction, day planning, connection test).
//!
//! Supports four backends selectable in Settings:
//! - `claude_cli`: local `claude` CLI in locked-down print mode
//! - `gemini_cli`: local `gemini` CLI in print mode
//! - `gemini_api`: Gemini REST API (`generativelanguage.googleapis.com`) using an API key from keyring
//! - `anthropic_api`: Anthropic Messages API (`api.anthropic.com`) using an API key from keyring

use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::secrets::{ai_key, Secrets};
use crate::store::Store;

static FAKE_AI: AtomicBool = AtomicBool::new(false);

#[cfg(test)]
std::thread_local! {
    static TEST_FAKE_AI: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

pub fn set_fake(on: bool) {
    #[cfg(test)]
    TEST_FAKE_AI.with(|c| c.set(Some(on)));
    #[cfg(not(test))]
    FAKE_AI.store(on, Ordering::SeqCst);
}

pub fn is_fake() -> bool {
    #[cfg(test)]
    if let Some(v) = TEST_FAKE_AI.with(|c| c.get()) {
        return v;
    }
    FAKE_AI.load(Ordering::SeqCst)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AiConfig {
    pub provider: String,
    pub model: Option<String>,
}

impl Default for AiConfig {
    fn default() -> Self {
        Self {
            provider: "claude_cli".into(),
            model: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageData {
    pub media_type: String,
    pub data: String,
}

#[derive(Debug, Clone)]
pub struct AiRequest {
    pub prompt: String,
    pub images: Vec<ImageData>,
    pub json_schema: Option<Value>,
    pub web_search: bool,
    pub timeout_secs: u64,
}

impl Default for AiRequest {
    fn default() -> Self {
        Self {
            prompt: String::new(),
            images: Vec::new(),
            json_schema: None,
            web_search: false,
            timeout_secs: 120,
        }
    }
}

#[derive(Debug, Clone)]
pub struct AiResponse {
    pub text: String,
    pub json: Option<Value>,
    pub tokens: Option<i64>,
}

/// No console window flashes on Windows for subprocess runs.
pub fn quiet(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    #[cfg(not(windows))]
    let _ = cmd;
}

fn find_bin(names: &[&str], extra_dirs: &[&str]) -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
        let home = PathBuf::from(home);
        for sub in extra_dirs {
            dirs.push(home.join(sub));
        }
    }
    if let Some(appdata) = std::env::var_os("APPDATA") {
        dirs.push(PathBuf::from(appdata).join("npm"));
    }
    dirs.into_iter()
        .flat_map(|d| names.iter().map(move |n| d.join(n)))
        .find(|p| p.is_file())
}

pub fn find_claude() -> Option<PathBuf> {
    let names: &[&str] = if cfg!(windows) {
        &["claude.exe", "claude.cmd"]
    } else {
        &["claude"]
    };
    find_bin(names, &[".local/bin", ".claude/local", ".npm-global/bin"])
}

pub fn find_gemini() -> Option<PathBuf> {
    let names: &[&str] = if cfg!(windows) {
        &["gemini.exe", "gemini.cmd"]
    } else {
        &["gemini"]
    };
    find_bin(names, &[".local/bin", ".npm-global/bin"])
}

fn work_dir() -> std::io::Result<PathBuf> {
    static N: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "agenda-ai-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// Extracts the first valid JSON object or array from an AI text reply.
pub fn extract_json(raw: &str) -> Option<Value> {
    let trimmed = raw.trim();
    if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
        if v.is_object() || v.is_array() {
            return Some(v);
        }
    }
    // Strip markdown fences if present.
    let unfenced = if let Some(start) = trimmed.find("```") {
        let after = &trimmed[start + 3..];
        let body = after.split_once('\n').map(|(_, b)| b).unwrap_or(after);
        body.rsplit_once("```")
            .map(|(b, _)| b)
            .unwrap_or(body)
            .trim()
    } else {
        trimmed
    };
    if let Ok(v) = serde_json::from_str::<Value>(unfenced) {
        if v.is_object() || v.is_array() {
            return Some(v);
        }
    }
    // Fallback: locate outermost `{ ... }` or `[ ... ]`.
    for (open, close) in [('{', '}'), ('[', ']')] {
        if let (Some(i), Some(j)) = (unfenced.find(open), unfenced.rfind(close)) {
            if j > i {
                if let Ok(v) = serde_json::from_str::<Value>(&unfenced[i..=j]) {
                    return Some(v);
                }
            }
        }
    }
    None
}

pub fn load_config(store: &Store) -> AiConfig {
    store
        .setting_get("ai")
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default()
}

pub fn is_ready(store: &Store, secrets: &Secrets) -> bool {
    if is_fake() {
        return true;
    }
    let cfg = load_config(store);
    match cfg.provider.as_str() {
        "claude_cli" => find_claude().is_some(),
        "gemini_cli" => find_gemini().is_some(),
        "gemini_api" => secrets
            .0
            .get(&ai_key("gemini_api"))
            .ok()
            .flatten()
            .is_some_and(|k| !k.trim().is_empty()),
        "anthropic_api" => secrets
            .0
            .get(&ai_key("anthropic_api"))
            .ok()
            .flatten()
            .is_some_and(|k| !k.trim().is_empty()),
        _ => false,
    }
}

pub fn complete(store: &Store, secrets: &Secrets, req: &AiRequest) -> Result<AiResponse, String> {
    if is_fake() {
        return Ok(fake_response(&req.prompt));
    }
    let cfg = load_config(store);
    let model = cfg
        .model
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty());

    match cfg.provider.as_str() {
        "claude_cli" => run_claude_cli(req, model),
        "gemini_cli" => run_gemini_cli(req, model),
        "gemini_api" => {
            let key = secrets
                .0
                .get(&ai_key("gemini_api"))?
                .filter(|k| !k.trim().is_empty())
                .ok_or("No Gemini API key saved. Add one in Settings → AI.")?;
            run_gemini_api(req, &key, model)
        }
        "anthropic_api" => {
            let key = secrets
                .0
                .get(&ai_key("anthropic_api"))?
                .filter(|k| !k.trim().is_empty())
                .ok_or("No Anthropic API key saved. Add one in Settings → AI.")?;
            run_anthropic_api(req, &key, model)
        }
        other => Err(format!("Unknown AI provider: {other}")),
    }
}

fn run_claude_cli(req: &AiRequest, model: Option<&str>) -> Result<AiResponse, String> {
    let bin = find_claude().ok_or("Claude Code CLI (`claude`) was not found on this computer.")?;
    let dir = work_dir().map_err(|e| format!("Couldn't prepare temp dir: {e}"))?;

    let mut content_blocks = Vec::new();
    for img in &req.images {
        content_blocks.push(json!({
            "type": "image",
            "source": {
                "type": "base64",
                "media_type": img.media_type,
                "data": img.data
            }
        }));
    }
    content_blocks.push(json!({ "type": "text", "text": req.prompt }));

    let mut args = vec![
        "-p".to_string(),
        "--input-format".into(),
        "stream-json".into(),
        "--output-format".into(),
        "stream-json".into(),
        "--verbose".into(),
        "--permission-prompt-tool".into(),
        "stdio".into(),
        "--strict-mcp-config".into(),
        "--setting-sources".into(),
        "".into(),
        "--no-session-persistence".into(),
        "--model".into(),
        model.unwrap_or("sonnet").to_string(),
        "--tools".into(),
        if req.web_search {
            "WebSearch,WebFetch".into()
        } else {
            "".into()
        },
    ];
    if let Some(schema) = &req.json_schema {
        args.push("--json-schema".into());
        args.push(schema.to_string());
    }

    let mut command = Command::new(&bin);
    quiet(&mut command);
    let mut child = command
        .args(&args)
        .current_dir(&dir)
        .env_remove("ANTHROPIC_API_KEY")
        .env_remove("CLAUDECODE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Couldn't start Claude Code: {e}"))?;

    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take().expect("piped stderr");
    let mut stdin = child.stdin.take().expect("piped stdin");
    let stderr_handle = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = BufReader::new(stderr).take(8192).read_to_string(&mut s);
        s
    });
    let child = Arc::new(Mutex::new(child));

    let timed_out = Arc::new(AtomicBool::new(false));
    let done = Arc::new(AtomicBool::new(false));
    {
        let (child, timed_out, done) = (child.clone(), timed_out.clone(), done.clone());
        let limit = Duration::from_secs(req.timeout_secs.max(10));
        std::thread::spawn(move || {
            let step = Duration::from_millis(100);
            let mut waited = Duration::ZERO;
            while waited < limit {
                if done.load(Ordering::Relaxed) {
                    return;
                }
                std::thread::sleep(step);
                waited += step;
            }
            timed_out.store(true, Ordering::Relaxed);
            let _ = child.lock().map(|mut c| c.kill());
        });
    }

    let first = json!({
        "type": "user",
        "message": { "role": "user", "content": content_blocks }
    });
    if let Err(e) = writeln!(stdin, "{first}").and_then(|_| stdin.flush()) {
        done.store(true, Ordering::Relaxed);
        let _ = std::fs::remove_dir_all(&dir);
        return Err(format!("Failed sending prompt to Claude Code: {e}"));
    }

    let mut result_text = String::new();
    let mut structured: Option<Value> = None;
    let mut tokens: Option<i64> = None;
    let mut is_error = false;
    let mut got_result = false;

    for line in BufReader::new(stdout).lines().map_while(Result::ok) {
        let Ok(msg) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        match msg.get("type").and_then(Value::as_str) {
            Some("control_request") => {
                let r = &msg["request"];
                if r["subtype"] != "can_use_tool" {
                    continue;
                }
                let tool = r["tool_name"].as_str().unwrap_or("");
                let input = r.get("input").cloned().unwrap_or(Value::Null);
                let allow = (req.json_schema.is_some() && tool == "StructuredOutput")
                    || (req.web_search && (tool == "WebSearch" || tool == "WebFetch"));
                let response = if allow {
                    json!({ "behavior": "allow", "updatedInput": input })
                } else {
                    json!({ "behavior": "deny", "message": "Tool not allowed for this task" })
                };
                let reply = json!({
                    "type": "control_response",
                    "response": {
                        "subtype": "success",
                        "request_id": msg["request_id"],
                        "response": response
                    }
                });
                let _ = writeln!(stdin, "{reply}").and_then(|_| stdin.flush());
            }
            Some("result") => {
                got_result = true;
                is_error = msg["is_error"].as_bool().unwrap_or(false);
                result_text = msg["result"].as_str().unwrap_or("").to_string();
                structured = msg
                    .get("structured_output")
                    .cloned()
                    .filter(|v| !v.is_null());
                let u = &msg["usage"];
                let sum: i64 = [
                    "input_tokens",
                    "output_tokens",
                    "cache_creation_input_tokens",
                    "cache_read_input_tokens",
                ]
                .iter()
                .filter_map(|k| u[*k].as_i64())
                .sum();
                if sum > 0 {
                    tokens = Some(sum);
                }
                break;
            }
            _ => {}
        }
    }

    drop(stdin);
    done.store(true, Ordering::Relaxed);
    if let Ok(mut c) = child.lock() {
        let _ = c.kill();
        let _ = c.wait();
    }
    let stderr_text = stderr_handle.join().unwrap_or_default();
    let _ = std::fs::remove_dir_all(&dir);

    if timed_out.load(Ordering::Relaxed) {
        return Err("Claude Code took too long to answer.".into());
    }
    if !got_result {
        let detail = stderr_text.trim();
        return Err(if detail.is_empty() {
            "Claude Code exited without a response.".into()
        } else {
            format!("Claude Code failed: {detail}")
        });
    }
    if is_error {
        return Err(if result_text.is_empty() {
            let detail = stderr_text.trim();
            if detail.is_empty() {
                "Claude Code returned an error.".into()
            } else {
                format!("Claude Code error: {detail}")
            }
        } else {
            result_text
        });
    }
    let parsed = structured.or_else(|| extract_json(&result_text));
    Ok(AiResponse {
        text: result_text,
        json: parsed,
        tokens,
    })
}

fn run_gemini_cli(req: &AiRequest, model: Option<&str>) -> Result<AiResponse, String> {
    let bin = find_gemini().ok_or("Gemini CLI (`gemini`) was not found on this computer.")?;
    let dir = work_dir().map_err(|e| format!("Couldn't prepare temp dir: {e}"))?;

    let mut prompt = req.prompt.clone();
    if req.json_schema.is_some() {
        prompt.push_str("\n\nReturn valid JSON only, with no extra markdown or commentary.");
    }

    let mut args = vec![
        "-p".to_string(),
        prompt,
        "--output-format".into(),
        "json".into(),
    ];
    if let Some(m) = model {
        args.push("--model".into());
        args.push(m.to_string());
    }
    // Same lockdown as Ask AI: no tools (web search/fetch only when asked), no extensions, none of
    // the user's MCP servers, skills, hooks or memory files.
    let policy = dir.join("policy.toml");
    let settings = dir.join("settings.json");
    let locked = std::fs::write(
        &policy,
        crate::assistant_run::gemini_policy(false, req.web_search),
    )
    .and_then(|_| {
        std::fs::write(
            &settings,
            crate::assistant_run::gemini_settings(None).to_string(),
        )
    });
    if let Err(e) = locked {
        let _ = std::fs::remove_dir_all(&dir);
        return Err(format!("Couldn't prepare temp dir: {e}"));
    }
    args.extend(["--skip-trust", "-e", "none", "--approval-mode", "default"].map(String::from));
    args.push("--admin-policy".into());
    args.push(policy.to_string_lossy().into_owned());

    let mut command = Command::new(&bin);
    quiet(&mut command);
    let mut child = command
        .args(&args)
        .env("GEMINI_CLI_SYSTEM_SETTINGS_PATH", &settings)
        .env("GEMINI_CLI_TRUST_WORKSPACE", "true")
        .current_dir(&dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Couldn't start Gemini CLI: {e}"))?;

    let stdout_pipe = child.stdout.take().expect("piped stdout");
    let stderr_pipe = child.stderr.take().expect("piped stderr");
    let out_handle = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = BufReader::new(stdout_pipe).read_to_string(&mut s);
        s
    });
    let err_handle = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = BufReader::new(stderr_pipe)
            .take(8192)
            .read_to_string(&mut s);
        s
    });

    let limit = Duration::from_secs(req.timeout_secs.max(10));
    let start = std::time::Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Ok(st),
            Ok(None) => {
                if start.elapsed() > limit {
                    let _ = child.kill();
                    let _ = child.wait();
                    break Err("Gemini CLI took too long to answer.".to_string());
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(e) => break Err(format!("Gemini CLI error: {e}")),
        }
    };
    let stdout = out_handle.join().unwrap_or_default();
    let stderr = err_handle.join().unwrap_or_default();
    let _ = std::fs::remove_dir_all(&dir);

    let status = status?;
    if !status.success() && stdout.trim().is_empty() {
        return Err(format!("Gemini CLI failed: {}", stderr.trim()));
    }
    let outer = extract_json(&stdout);
    let text = outer
        .as_ref()
        .and_then(|v| v.get("response").and_then(Value::as_str))
        .map(str::to_string)
        .unwrap_or_else(|| stdout.clone());
    let json = extract_json(&text).or(outer);
    Ok(AiResponse {
        text,
        json,
        tokens: None,
    })
}

fn run_gemini_api(
    req: &AiRequest,
    api_key: &str,
    model: Option<&str>,
) -> Result<AiResponse, String> {
    let model_name = model.unwrap_or("gemini-2.5-flash");
    let url = format!(
        "https://generativelanguage.googleapis.com/v1beta/models/{model_name}:generateContent?key={}",
        api_key.trim()
    );

    let mut parts = Vec::new();
    for img in &req.images {
        parts.push(json!({
            "inlineData": {
                "mimeType": img.media_type,
                "data": img.data
            }
        }));
    }
    let mut prompt = req.prompt.clone();
    if req.json_schema.is_some() && req.web_search {
        prompt.push_str("\n\nRespond with valid JSON only.");
    }
    parts.push(json!({ "text": prompt }));

    let mut body = json!({
        "contents": [{ "role": "user", "parts": parts }]
    });
    if req.web_search {
        body["tools"] = json!([{ "google_search": {} }]);
    } else if req.json_schema.is_some() {
        body["generationConfig"] = json!({ "responseMimeType": "application/json" });
    }

    let resp = ureq::post(&url)
        .timeout(Duration::from_secs(req.timeout_secs.max(10)))
        .send_json(body);

    let v: Value = match resp {
        Ok(r) => r.into_json().map_err(|e| e.to_string())?,
        Err(ureq::Error::Status(code, r)) => {
            let err_v: Value = r.into_json().unwrap_or(Value::Null);
            let msg = err_v["error"]["message"]
                .as_str()
                .unwrap_or("API request failed");
            return Err(format!("Gemini API ({code}): {msg}"));
        }
        Err(e) => return Err(format!("Gemini API error: {e}")),
    };

    let text = v["candidates"][0]["content"]["parts"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|p| p["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default();
    let tokens = v["usageMetadata"]["totalTokenCount"].as_i64();
    let json = extract_json(&text);
    Ok(AiResponse { text, json, tokens })
}

fn run_anthropic_api(
    req: &AiRequest,
    api_key: &str,
    model: Option<&str>,
) -> Result<AiResponse, String> {
    let model_name = model.unwrap_or("claude-sonnet-4-20250514");
    let mut content = Vec::new();
    for img in &req.images {
        content.push(json!({
            "type": "image",
            "source": {
                "type": "base64",
                "media_type": img.media_type,
                "data": img.data
            }
        }));
    }
    let mut prompt = req.prompt.clone();
    if req.json_schema.is_some() {
        prompt.push_str("\n\nRespond with valid JSON only.");
    }
    content.push(json!({ "type": "text", "text": prompt }));

    let body = json!({
        "model": model_name,
        "max_tokens": 4096,
        "messages": [{ "role": "user", "content": content }]
    });

    let resp = ureq::post("https://api.anthropic.com/v1/messages")
        .set("x-api-key", api_key.trim())
        .set("anthropic-version", "2023-06-01")
        .timeout(Duration::from_secs(req.timeout_secs.max(10)))
        .send_json(body);

    let v: Value = match resp {
        Ok(r) => r.into_json().map_err(|e| e.to_string())?,
        Err(ureq::Error::Status(code, r)) => {
            let err_v: Value = r.into_json().unwrap_or(Value::Null);
            let msg = err_v["error"]["message"]
                .as_str()
                .unwrap_or("API request failed");
            return Err(format!("Anthropic API ({code}): {msg}"));
        }
        Err(e) => return Err(format!("Anthropic API error: {e}")),
    };

    let text = v["content"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|p| p["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default();
    let tokens = match (
        v["usage"]["input_tokens"].as_i64(),
        v["usage"]["output_tokens"].as_i64(),
    ) {
        (Some(i), Some(o)) => Some(i + o),
        _ => None,
    };
    let json = extract_json(&text);
    Ok(AiResponse { text, json, tokens })
}

fn fake_response(prompt: &str) -> AiResponse {
    let lower = prompt.to_lowercase();
    let val = if lower.contains("plan today") || lower.contains("time blocks") {
        json!({
            "blocks": [
                {
                    "title": "Focused Study Block",
                    "startTime": "16:00",
                    "endTime": "17:00",
                    "notes": "Fake planner block"
                }
            ]
        })
    } else if lower.contains("student's email") {
        json!({ "items": [] })
    } else if lower.contains("smart add refine") {
        json!({
            "summary": "Updated draft based on your follow-up (fake AI mode).",
            "tasks": [
                {
                    "title": "Sample Parsed Task (Updated)",
                    "dueDate": chrono::Local::now().format("%Y-%m-%d").to_string(),
                    "groupName": "School"
                }
            ],
            "events": []
        })
    } else if lower.contains("smart add") || lower.contains("extract tasks") {
        json!({
            "summary": "Parsed 1 sample task (fake AI mode).",
            "tasks": [
                {
                    "title": "Sample Parsed Task",
                    "dueDate": chrono::Local::now().format("%Y-%m-%d").to_string(),
                    "groupName": "School"
                }
            ],
            "events": []
        })
    } else {
        json!({ "ok": true, "reply": "Agenda AI test OK" })
    };
    AiResponse {
        text: val.to_string(),
        json: Some(val),
        tokens: Some(12),
    }
}

// ---------- Tauri commands ----------

#[tauri::command]
pub fn ai_get_config(store: tauri::State<'_, Store>) -> AiConfig {
    load_config(&store)
}

#[tauri::command]
pub fn ai_set_config(store: tauri::State<'_, Store>, config: AiConfig) -> Result<AiConfig, String> {
    let allowed = ["claude_cli", "gemini_cli", "gemini_api", "anthropic_api"];
    if !allowed.contains(&config.provider.as_str()) {
        return Err("Unsupported AI provider.".into());
    }
    store
        .setting_set(
            "ai",
            &serde_json::to_value(&config).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
    Ok(config)
}

#[tauri::command]
pub fn ai_set_api_key(
    secrets: tauri::State<'_, Secrets>,
    provider: String,
    key: String,
) -> Result<(), String> {
    if provider != "gemini_api" && provider != "anthropic_api" {
        return Err("API keys are only stored for gemini_api or anthropic_api.".into());
    }
    let trimmed = key.trim();
    if trimmed.is_empty() {
        secrets.0.delete(&ai_key(&provider))
    } else {
        secrets.0.set(&ai_key(&provider), trimmed)
    }
}

#[tauri::command]
pub fn ai_has_api_key(secrets: tauri::State<'_, Secrets>, provider: String) -> bool {
    secrets
        .0
        .get(&ai_key(&provider))
        .ok()
        .flatten()
        .is_some_and(|k| !k.trim().is_empty())
}

#[tauri::command]
pub fn ai_detect_clis() -> Value {
    json!({
        "claudeCli": find_claude().map(|p| p.to_string_lossy().to_string()),
        "geminiCli": find_gemini().map(|p| p.to_string_lossy().to_string()),
        "fakeMode": is_fake()
    })
}

#[tauri::command]
pub async fn ai_test(app: tauri::AppHandle) -> Result<Value, String> {
    use tauri::Manager;
    tauri::async_runtime::spawn_blocking(move || {
        let (store, secrets) = (app.state::<Store>(), app.state::<Secrets>());
        let start = std::time::Instant::now();
        let resp = complete(
            &store,
            &secrets,
            &AiRequest {
                prompt: "Reply with JSON {\"ok\": true}.".into(),
                images: Vec::new(),
                json_schema: Some(json!({
                    "type": "object",
                    "properties": { "ok": { "type": "boolean" } },
                    "required": ["ok"]
                })),
                web_search: false,
                timeout_secs: 45,
            },
        )?;
        Ok(json!({
            "ok": true,
            "elapsedMs": start.elapsed().as_millis() as u64,
            "tokens": resp.tokens,
            "reply": resp.text.chars().take(160).collect::<String>()
        }))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_json_handles_fences_and_prose() {
        let fenced = "Here you go:\n```json\n{\"tasks\": [1, 2]}\n```\nDone.";
        assert_eq!(extract_json(fenced), Some(json!({"tasks": [1, 2]})));

        let wrapped = "Result: {\"ok\": true} trailing";
        assert_eq!(extract_json(wrapped), Some(json!({"ok": true})));

        assert_eq!(extract_json("plain text only"), None);
    }

    #[test]
    fn fake_mode_never_calls_external_services() {
        set_fake(true);
        let store = Store::open_in_memory().unwrap();
        let secrets = Secrets(Box::new(crate::secrets::MemStore::default()));
        let res = complete(
            &store,
            &secrets,
            &AiRequest {
                prompt: "Smart add: Homework Friday".into(),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(res.json.is_some());
        set_fake(false);
    }
}
