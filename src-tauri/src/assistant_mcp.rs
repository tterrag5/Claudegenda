//! The assistant toolbox as an MCP server over stdio, for the Claude and Gemini CLIs.
//!
//! Started by the CLI as `agenda --assistant-tools <session dir>`. It reads the agenda snapshot
//! from the session dir and writes proposals back there; it never opens the database.

use std::io::{BufRead, Write};
use std::path::Path;

use serde_json::{json, Value};

use crate::assistant::{tool_defs, Toolbox};

/// MCP protocol version this server speaks.
const PROTOCOL: &str = "2025-06-18";

fn reply(id: &Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn error(id: &Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

/// Handles one JSON-RPC message; `None` for notifications.
pub fn handle(tb: &mut Toolbox, msg: &Value) -> Option<Value> {
    let id = msg.get("id")?.clone();
    let method = msg["method"].as_str().unwrap_or("");
    Some(match method {
        "initialize" => reply(
            &id,
            json!({
                "protocolVersion": msg["params"]["protocolVersion"].as_str().unwrap_or(PROTOCOL),
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "agenda", "version": env!("CARGO_PKG_VERSION") }
            }),
        ),
        "ping" => reply(&id, json!({})),
        "tools/list" => reply(
            &id,
            json!({
                "tools": tool_defs().into_iter().map(|t| json!({
                    "name": t.name, "description": t.description, "inputSchema": t.schema
                })).collect::<Vec<_>>()
            }),
        ),
        "tools/call" => {
            let name = msg["params"]["name"].as_str().unwrap_or("");
            let args = msg["params"]["arguments"].clone();
            let (text, is_error) = match tb.call(name, &args) {
                Ok(v) => (v.to_string(), false),
                Err(e) => (e, true),
            };
            reply(
                &id,
                json!({ "content": [{ "type": "text", "text": text }], "isError": is_error }),
            )
        }
        _ => error(&id, -32601, &format!("Method not found: {method}")),
    })
}

/// Answers JSON-RPC requests, one per line, until the input closes. Notifications get no reply.
pub fn serve_io<R: BufRead, W: Write>(tb: &mut Toolbox, input: R, mut out: W) {
    for line in input.lines().map_while(Result::ok) {
        if line.trim().is_empty() {
            continue;
        }
        let answer = match serde_json::from_str::<Value>(&line) {
            Ok(msg) => handle(tb, &msg),
            Err(_) => Some(error(&Value::Null, -32700, "Parse error")),
        };
        if let Some(a) = answer {
            if writeln!(out, "{a}").and_then(|_| out.flush()).is_err() {
                return;
            }
        }
    }
}

/// Entry point for `agenda --assistant-tools <dir>`; returns the process exit code.
pub fn serve(dir: &Path) -> i32 {
    match Toolbox::open_dir(dir) {
        Ok(mut tb) => {
            let stdin = std::io::stdin();
            serve_io(&mut tb, stdin.lock(), std::io::stdout());
            0
        }
        Err(e) => {
            eprintln!("agenda assistant tools: {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assistant::Snapshot;

    #[test]
    fn speaks_mcp_and_saves_proposals() {
        let dir = tempfile::tempdir().unwrap();
        let store = crate::store::Store::open_in_memory().unwrap();
        Toolbox::write_dir(dir.path(), &Snapshot::load(&store).unwrap(), &[]).unwrap();
        let mut tb = Toolbox::open_dir(dir.path()).unwrap();
        let input = [
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}),
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"get_agenda","arguments":{}}}),
            json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"propose_add_task","arguments":{"title":"Quiz 3","dueDate":"2026-12-09","group":"School"}}}),
            json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"propose_add_task","arguments":{"title":""}}}),
            json!({"jsonrpc":"2.0","id":6,"method":"resources/list"}),
        ]
        .iter()
        .map(|v| v.to_string())
        .collect::<Vec<_>>()
        .join("\n");
        let mut out = Vec::new();
        serve_io(&mut tb, input.as_bytes(), &mut out);
        let lines: Vec<Value> = String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(lines.len(), 6, "notifications get no answer");
        assert_eq!(lines[0]["result"]["protocolVersion"], "2025-03-26");
        let names: Vec<&str> = lines[1]["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert!(names.contains(&"propose_add_feed") && names.contains(&"get_agenda"));
        let agenda: Value =
            serde_json::from_str(lines[2]["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert_eq!(agenda["groups"].as_array().unwrap().len(), 3);
        assert_eq!(lines[3]["result"]["isError"], false);
        assert_eq!(lines[4]["result"]["isError"], true);
        assert_eq!(lines[5]["error"]["code"], -32601);
        let saved = Toolbox::read_proposals(dir.path()).unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].data["group"], "School");
    }
}
