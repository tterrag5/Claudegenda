//! Desktop helpers for the UI: save dialogs, opening links in the browser, window controls,
//! and reading files pasted into the chat.

use tauri::AppHandle;
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;

/// Only http and https links are handed to the browser; never `file:`, `javascript:` and the like.
fn is_web_url(url: &str) -> bool {
    let lower = url.trim_start().to_ascii_lowercase();
    lower.starts_with("https://") || lower.starts_with("http://")
}

/// Asks where to save, then writes `data`. Returns the page's `{status}` value.
#[tauri::command]
pub async fn save_file(app: AppHandle, filename: String, data: String) -> Result<String, String> {
    let picked = app
        .dialog()
        .file()
        .set_file_name(&filename)
        .blocking_save_file();
    let Some(picked) = picked else {
        return Ok("cancelled".into());
    };
    let path = picked.into_path().map_err(|e| e.to_string())?;
    std::fs::write(&path, data).map_err(|e| e.to_string())?;
    Ok("saved".into())
}

#[tauri::command]
pub fn open_external(app: AppHandle, url: String) -> Result<(), String> {
    if !is_web_url(&url) {
        return Err("only http and https links can be opened".into());
    }
    app.opener()
        .open_url(url, None::<&str>)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn win_toggle_fullscreen(window: tauri::WebviewWindow) -> Result<bool, String> {
    let next = !window.is_fullscreen().unwrap_or(false);
    window.set_fullscreen(next).map_err(|e| e.to_string())?;
    Ok(next)
}

#[tauri::command]
pub fn win_hide(window: tauri::WebviewWindow) -> Result<(), String> {
    window.hide().map_err(|e| e.to_string())
}

/// A file the user pasted from a file manager, read so the chat can attach it.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PastedFile {
    /// Path shown in the chat: the file name, or `folder/inner/path` for files inside a pasted folder.
    pub name: String,
    pub data_b64: String,
}

const PASTE_MAX_FILES: usize = 200;
const PASTE_MAX_FILE: u64 = 20_000_000;
const PASTE_MAX_TOTAL: u64 = 60_000_000;
const PASTE_SKIP_DIRS: [&str; 6] = [
    "node_modules",
    "target",
    "dist",
    "build",
    "__pycache__",
    "venv",
];

/// `file:///home/a/My%20File.pdf` (or `file:///C:/Users/...` on Windows) to a path.
/// Anything that is not a local file URI is `None`.
fn file_uri_path(uri: &str) -> Option<std::path::PathBuf> {
    let rest = uri.trim().strip_prefix("file://")?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    if !rest.starts_with('/') {
        return None;
    }
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes
            .get(i + 1..i + 3)
            .and_then(|h| std::str::from_utf8(h).ok());
        match (bytes[i], hex.and_then(|h| u8::from_str_radix(h, 16).ok())) {
            (b'%', Some(b)) => {
                out.push(b);
                i += 3;
            }
            (b, _) => {
                out.push(b);
                i += 1;
            }
        }
    }
    let path = String::from_utf8(out).ok()?;
    // Windows URIs carry a slash before the drive letter: "/C:/Users".
    let is_drive = path.as_bytes().get(2) == Some(&b':');
    Some(std::path::PathBuf::from(if is_drive {
        &path[1..]
    } else {
        &path[..]
    }))
}

/// Collects regular files under `path` (a file or a folder), skipping hidden and build folders.
fn collect_files(
    path: &std::path::Path,
    shown: String,
    out: &mut Vec<(std::path::PathBuf, String)>,
) {
    if out.len() >= PASTE_MAX_FILES {
        return;
    }
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return;
    };
    if meta.is_file() {
        out.push((path.to_path_buf(), shown));
    } else if meta.is_dir() {
        let Ok(entries) = std::fs::read_dir(path) else {
            return;
        };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || PASTE_SKIP_DIRS.contains(&name.as_str()) {
                continue;
            }
            collect_files(&e.path(), format!("{shown}/{name}"), out);
        }
    }
}

/// Reads files (or whole folders) the user copied in a file manager and pasted into the chat.
/// Only `file://` URIs; symlinks are not followed; size limits keep a stray paste harmless.
#[tauri::command]
pub fn read_pasted_files(uris: Vec<String>) -> Result<Vec<PastedFile>, String> {
    use base64::Engine;
    let mut found = Vec::new();
    for uri in &uris {
        let Some(path) = file_uri_path(uri) else {
            continue;
        };
        let shown = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        collect_files(&path, shown, &mut found);
    }
    let mut total = 0u64;
    let mut out = Vec::new();
    for (path, name) in found {
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        if meta.len() > PASTE_MAX_FILE || total + meta.len() > PASTE_MAX_TOTAL {
            continue;
        }
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        total += bytes.len() as u64;
        out.push(PastedFile {
            name,
            data_b64: base64::engine::general_purpose::STANDARD.encode(bytes),
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_web_urls_open() {
        assert!(is_web_url("https://news.example.com/a"));
        assert!(is_web_url("HTTP://calendar.google.com/x"));
        for bad in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "mailto:a@b.c",
            "ftp://x",
            "",
            "/relative",
        ] {
            assert!(!is_web_url(bad), "{bad}");
        }
    }

    #[test]
    fn pasted_uris_become_paths() {
        assert_eq!(
            file_uri_path("file:///home/a/My%20File.pdf").unwrap(),
            std::path::PathBuf::from("/home/a/My File.pdf")
        );
        assert!(file_uri_path("https://x.com/a").is_none());
        assert!(file_uri_path("file://server/share").is_none());
    }

    #[test]
    fn pasted_folder_reads_files_and_skips_junk() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.txt"), "hi").unwrap();
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        std::fs::write(dir.path().join(".git/x"), "no").unwrap();
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        std::fs::write(dir.path().join("sub/b.md"), "yo").unwrap();
        let uri = format!("file://{}", dir.path().display());
        let got = read_pasted_files(vec![uri]).unwrap();
        let root = dir
            .path()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let names: Vec<_> = got.iter().map(|f| f.name.clone()).collect();
        assert_eq!(
            names,
            vec![format!("{root}/a.txt"), format!("{root}/sub/b.md")]
        );
    }
}
