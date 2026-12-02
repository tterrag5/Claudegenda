// Prevents an extra console window on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

/// Starts the app, or with `--assistant-tools <dir>` runs only the assistant's MCP server
/// (launched by the Claude or Gemini CLI during a chat).
fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("--assistant-tools") {
        let dir = args.get(2).map(String::as_str).unwrap_or("");
        std::process::exit(agenda_lib::assistant_tools_main(dir));
    }
    agenda_lib::run()
}
