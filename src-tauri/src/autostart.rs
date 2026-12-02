//! Start at login. On by default: the first run turns it on once, after
//! that only the Settings toggle changes it. The entry launches `agenda --background`.

use std::path::Path;

use tauri::Manager;
use tauri_plugin_autostart::ManagerExt;

/// Marker in the data folder: present once the first-run default has been applied.
const MARKER: &str = "autostart-default-applied";

/// True when the first-run default still has to be applied.
fn needs_default(data_dir: &Path) -> bool {
    !data_dir.join(MARKER).exists()
}

/// A binary inside a cargo `target/` folder is a development build; it never registers itself.
fn is_dev_build(exe: &Path) -> bool {
    let parts: Vec<_> = exe.components().map(|c| c.as_os_str().to_owned()).collect();
    parts
        .windows(2)
        .any(|w| w[0] == "target" && (w[1] == "debug" || w[1] == "release"))
}

/// Turns start at login on the first time Agenda runs; later runs leave the user's choice alone.
pub fn apply_default(app: &tauri::AppHandle) {
    let Ok(dir) = app.path().app_data_dir() else {
        return;
    };
    let dev = std::env::current_exe().is_ok_and(|e| is_dev_build(&e));
    if (dev && std::env::var_os("AGENDA_TEST_AUTOSTART").is_none()) || !needs_default(&dir) {
        return;
    }
    match app.autolaunch().enable() {
        Ok(()) => {
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::fs::write(dir.join(MARKER), b"");
        }
        Err(e) => eprintln!("start at login: {e}"),
    }
}

#[tauri::command]
pub fn autostart_get(app: tauri::AppHandle) -> Result<bool, String> {
    app.autolaunch().is_enabled().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn autostart_set(app: tauri::AppHandle, on: bool) -> Result<bool, String> {
    let launcher = app.autolaunch();
    let result = if on {
        launcher.enable()
    } else {
        launcher.disable()
    };
    result.map_err(|e| e.to_string())?;
    launcher.is_enabled().map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_applies_once() {
        let dir = std::env::temp_dir().join(format!("agenda-autostart-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(needs_default(&dir));
        std::fs::write(dir.join(MARKER), b"").unwrap();
        assert!(!needs_default(&dir));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn dev_builds_are_recognised() {
        assert!(is_dev_build(Path::new(
            "/home/u/App/src-tauri/target/debug/agenda"
        )));
        assert!(is_dev_build(Path::new(
            "/home/u/App/src-tauri/target/release/agenda"
        )));
        assert!(!is_dev_build(Path::new("/usr/bin/agenda")));
        assert!(!is_dev_build(Path::new(
            "/nix/store/abc-agenda-0.1.0/bin/agenda"
        )));
    }
}
