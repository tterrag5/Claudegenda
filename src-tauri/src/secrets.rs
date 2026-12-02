//! OS credential store.
//!
//! Account passwords, OAuth tokens, calendar feed links, and AI API keys live only here:
//! Secret Service on Linux (gnome-keyring, KeePassXC, etc.), Credential Manager on Windows,
//! Keychain on macOS. They never go into agenda.db, logs, or backups.

use std::collections::HashMap;
use std::sync::Mutex;

/// Service name under which every Agenda secret is stored.
const SERVICE: &str = "dev.tterrag5.agenda";

/// Shown when the system has nowhere safe to keep a password.
pub const NO_PROVIDER: &str =
    "There's no password store on this computer, so Agenda can't save secrets. On Linux, \
install and run a Secret Service provider (e.g. gnome-keyring or KeePassXC with Secret Service on), \
then sign out and back in.";

pub trait SecretStore: Send + Sync {
    fn set(&self, key: &str, value: &str) -> Result<(), String>;
    /// `Ok(None)` when nothing is stored under `key`.
    fn get(&self, key: &str) -> Result<Option<String>, String>;
    fn delete(&self, key: &str) -> Result<(), String>;
}

/// The OS store through the `keyring` crate.
pub struct OsStore;

/// Turns keyring errors into advice the user can act on, e.g. "no credential store is running".
fn explain(e: keyring::Error) -> String {
    match e {
        keyring::Error::NoStorageAccess(_) | keyring::Error::PlatformFailure(_) => {
            NO_PROVIDER.to_string()
        }
        other => format!("Password store: {other}"),
    }
}

impl SecretStore for OsStore {
    fn set(&self, key: &str, value: &str) -> Result<(), String> {
        keyring::Entry::new(SERVICE, key)
            .and_then(|e| e.set_password(value))
            .map_err(explain)
    }

    fn get(&self, key: &str) -> Result<Option<String>, String> {
        match keyring::Entry::new(SERVICE, key).and_then(|e| e.get_password()) {
            Ok(v) => Ok(Some(v)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(explain(e)),
        }
    }

    fn delete(&self, key: &str) -> Result<(), String> {
        match keyring::Entry::new(SERVICE, key).and_then(|e| e.delete_credential()) {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(explain(e)),
        }
    }
}

/// An in-memory store for tests and `--fake-ai` runs.
#[derive(Default)]
pub struct MemStore(Mutex<HashMap<String, String>>);

impl SecretStore for MemStore {
    fn set(&self, key: &str, value: &str) -> Result<(), String> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key.into(), value.into());
        Ok(())
    }

    fn get(&self, key: &str) -> Result<Option<String>, String> {
        Ok(self
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(key)
            .cloned())
    }

    fn delete(&self, key: &str) -> Result<(), String> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).remove(key);
        Ok(())
    }
}

/// The app's store: the OS one, or memory under `--fake-ai`.
pub struct Secrets(pub Box<dyn SecretStore>);

/// Whether secrets can be saved here; `{ok, message}` for Settings.
#[tauri::command]
pub fn secrets_check(secrets: tauri::State<'_, Secrets>) -> serde_json::Value {
    match secrets.0.get("probe") {
        Ok(_) => serde_json::json!({ "ok": true }),
        Err(message) => serde_json::json!({ "ok": false, "message": message }),
    }
}

/// The key an email account's secret is stored under.
pub fn account_key(account_id: &str) -> String {
    format!("account:{account_id}")
}

/// The key a calendar feed URL is stored under.
pub fn feed_key(feed_id: &str) -> String {
    format!("feed:{feed_id}")
}

/// The key an AI provider's API key is stored under (`gemini_api` / `anthropic_api`).
pub fn ai_key(provider: &str) -> String {
    format!("ai:{provider}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_delete() {
        let s = MemStore::default();
        for k in [account_key("a1"), feed_key("f1"), ai_key("gemini_api")] {
            assert_eq!(s.get(&k).unwrap(), None);
            s.set(&k, "secret-val").unwrap();
            assert_eq!(s.get(&k).unwrap().as_deref(), Some("secret-val"));
            s.delete(&k).unwrap();
            s.delete(&k).unwrap();
            assert_eq!(s.get(&k).unwrap(), None);
        }
    }

    #[test]
    fn a_missing_provider_explains_what_to_install() {
        let e = explain(keyring::Error::NoStorageAccess(
            "org.freedesktop.secrets was not provided".into(),
        ));
        assert!(e.contains("gnome-keyring") && e.contains("password store"));
        let other = explain(keyring::Error::NoEntry);
        assert!(other.starts_with("Password store:"));
    }
}
