//! Agenda: a desktop planner for students. Tasks, a calendar and daily schedule, calendar feeds,
//! read-only email checks, and an AI chat that proposes changes for the user to approve.
//!
//! Everything is stored locally: data in SQLite (`store`), passwords and keys in the OS
//! credential store (`secrets`).

mod accounts;
mod ai;
mod assistant;
mod assistant_mcp;
mod assistant_run;
mod autostart;
mod feeds;
mod host;
mod ics;
mod mail;
mod notify;
mod pipeline;
mod planner;
mod scheduler;
mod secrets;
mod store;
mod updates;

use tauri::menu::{Menu, MenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{Manager, WindowEvent};

/// Launched at login with `--background`: stay in the tray until the user opens the window.
fn starts_hidden(args: &[String]) -> bool {
    args.iter().any(|a| a == "--background")
}

/// `--fake-ai` swaps every AI call for canned replies, for trying the UI without a provider.
fn args_fake() -> bool {
    std::env::args().any(|a| a == "--fake-ai")
}

/// When GTK reports no font DPI the webview renders text at the wrong size; fall back to 96.
#[cfg(target_os = "linux")]
fn fix_font_dpi() {
    use gtk::prelude::*;
    fn fix(s: &gtk::Settings) {
        if s.gtk_xft_dpi() <= 0 {
            s.set_gtk_xft_dpi(96 * 1024);
        }
    }
    if let Some(s) = gtk::Settings::default() {
        fix(&s);
        s.connect_gtk_xft_dpi_notify(fix);
    }
}

/// Brings the main window to the front, restoring it from the tray or a minimised state.
pub(crate) fn show_main(app: &tauri::AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

/// Tray icon with Open, Check now and Quit. Closing the window only hides it to the tray.
fn add_tray(app: &tauri::AppHandle) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "Open Agenda", true, None::<&str>)?;
    let check = MenuItem::with_id(app, "check", "Check now", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &check, &quit])?;
    let mut tray = TrayIconBuilder::with_id("main")
        .tooltip("Agenda")
        .menu(&menu)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open" => show_main(app),
            "check" => {
                scheduler::check_now(app);
            }
            "quit" => app.exit(0),
            _ => {}
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    Ok(())
}

/// `agenda --assistant-tools <dir>`: the assistant's MCP server for the Claude and Gemini CLIs.
pub fn assistant_tools_main(dir: &str) -> i32 {
    assistant_mcp::serve(std::path::Path::new(dir))
}

/// Builds and runs the app: plugins, state (database and credential store), background
/// checks and reminders, the tray, and every command the UI can call.
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_main(app)
        }))
        .plugin(
            tauri_plugin_autostart::Builder::new()
                .arg("--background")
                .build(),
        )
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            #[cfg(target_os = "linux")]
            fix_font_dpi();
            let file = app.path().app_data_dir()?.join("agenda.db");
            app.manage(store::Store::open(&file)?);
            if let Err(e) = add_tray(app.handle()) {
                eprintln!("no tray icon: {e}");
            }
            ai::set_fake(args_fake());
            app.manage(secrets::Secrets(if args_fake() {
                Box::new(secrets::MemStore::default())
            } else {
                Box::new(secrets::OsStore)
            }));
            autostart::apply_default(app.handle());
            scheduler::start(app.handle());
            notify::start(app.handle());
            updates::check_on_start(app.handle());
            mail::watch(app.handle());
            let args: Vec<String> = std::env::args().collect();
            if !starts_hidden(&args) {
                show_main(app.handle());
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![
            store::groups_list,
            store::group_upsert,
            store::group_delete,
            store::tasks_list,
            store::task_upsert,
            store::task_toggle,
            store::task_delete,
            store::schedule_list,
            store::schedule_upsert,
            store::schedule_delete,
            store::suggestions_list,
            store::suggestion_apply,
            store::suggestion_dismiss,
            store::suggestions_apply_all,
            store::settings_get_all,
            store::setting_set,
            store::export_backup,
            store::import_backup,
            host::save_file,
            host::read_pasted_files,
            updates::update_install,
            host::open_external,
            host::win_toggle_fullscreen,
            host::win_hide,
            autostart::autostart_get,
            autostart::autostart_set,
            scheduler::checks_status,
            scheduler::checks_set_times,
            scheduler::checks_set_threshold,
            scheduler::checks_run,
            ai::ai_get_config,
            ai::ai_set_config,
            ai::ai_set_api_key,
            ai::ai_has_api_key,
            ai::ai_detect_clis,
            ai::ai_test,
            secrets::secrets_check,
            accounts::accounts_list,
            accounts::account_add,
            accounts::account_update,
            accounts::account_remove,
            accounts::account_guess,
            mail::account_test,
            mail::account_recent,
            feeds::feeds_list,
            feeds::feed_add,
            feeds::feed_update,
            feeds::feed_remove,
            feeds::feed_set_group,
            feeds::feed_test,
            assistant::assistant_run,
            assistant::assistant_apply,
            assistant::assistant_review_load,
            assistant::chats_list,
            assistant::chat_save,
            assistant::chat_delete,
            assistant::assistant_cancel,
            planner::planner_run
        ])
        .run(tauri::generate_context!())
        .expect("error while running Agenda");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn background_flag_starts_hidden() {
        let args = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(starts_hidden(&args(&["agenda", "--background"])));
        assert!(!starts_hidden(&args(&["agenda"])));
    }
}
