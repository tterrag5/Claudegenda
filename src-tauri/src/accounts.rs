//! Email accounts (IMAP app passwords only).
//!
//! Passwords live only in the OS credential store (`secrets.rs`).

use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};

use crate::secrets::{account_key, Secrets};
use crate::store::{now_ms, Store};

/// IMAP server, app-password page and a note for a provider.
#[derive(Debug, Clone, PartialEq)]
pub struct Preset {
    pub provider: &'static str,
    pub host: &'static str,
    pub port: u16,
    pub app_password_url: &'static str,
    pub note: &'static str,
}

pub const PRESETS: [Preset; 3] = [
    Preset {
        provider: "gmail",
        host: "imap.gmail.com",
        port: 993,
        app_password_url: "https://myaccount.google.com/apppasswords",
        note: "Gmail needs 2-Step Verification turned on before it offers app passwords.",
    },
    Preset {
        provider: "yahoo",
        host: "imap.mail.yahoo.com",
        port: 993,
        app_password_url: "https://login.yahoo.com/account/security/app-passwords",
        note: "Generate an app password in Yahoo Account Security.",
    },
    Preset {
        provider: "icloud",
        host: "imap.mail.me.com",
        port: 993,
        app_password_url: "https://account.apple.com/account/manage",
        note: "Use an app-specific password from your Apple Account.",
    },
];

/// Consumer Microsoft mail domains; these need OAuth, which Agenda does not support.
const MICROSOFT: [&str; 6] = [
    "outlook.com",
    "hotmail.com",
    "live.com",
    "msn.com",
    "outlook.office365.com",
    "office365.com",
];

/// IMAP server settings for a known provider.
pub fn preset(provider: &str) -> Option<&'static Preset> {
    PRESETS.iter().find(|p| p.provider == provider)
}

fn domain(address: &str) -> String {
    address
        .rsplit('@')
        .next()
        .unwrap_or("")
        .trim()
        .to_lowercase()
}

/// Outlook/Hotmail/Live/MSN under any country domain, e.g. `hotmail.co.uk`.
fn microsoft_brand(d: &str) -> bool {
    let mut labels = d.split('.');
    let first = labels.next().unwrap_or("");
    let rest: Vec<&str> = labels.collect();
    ["outlook", "hotmail", "live", "msn"].contains(&first)
        && !rest.is_empty()
        && rest.len() <= 2
        && rest.iter().all(|l| (2..=3).contains(&l.len()))
}

/// The provider preset for an address, if its domain is a known one. Microsoft addresses are an
/// error, since they cannot sign in with an app password.
pub fn guess_provider(address: &str) -> Result<Option<&'static str>, String> {
    let d = domain(address);
    if MICROSOFT.contains(&d.as_str()) || microsoft_brand(&d) {
        return Err("Microsoft addresses (Outlook, Hotmail, Live, Microsoft 365) disable standard IMAP app passwords. Forward mail to a Gmail account and add that instead.".into());
    }
    Ok(match d.as_str() {
        "gmail.com" | "googlemail.com" => Some("gmail"),
        x if x.starts_with("yahoo.") || x == "ymail.com" || x == "rocketmail.com" => Some("yahoo"),
        "icloud.com" | "me.com" | "mac.com" => Some("icloud"),
        _ => None,
    })
}

/// A loose shape check: something@domain.tld, no spaces.
fn valid_address(a: &str) -> bool {
    let a = a.trim();
    let mut parts = a.splitn(2, '@');
    let (u, d) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    !u.is_empty()
        && d.contains('.')
        && !d.starts_with('.')
        && !d.ends_with('.')
        && !a.contains(char::is_whitespace)
}

#[derive(Debug, Clone, serde::Deserialize)]
pub struct NewAccount {
    pub label: Option<String>,
    pub address: String,
    pub provider: String,
    pub host: Option<String>,
    pub port: Option<u16>,
    pub password: String,
}

/// Validates a new account and works out its provider, IMAP host and port.
pub fn check_new(a: &NewAccount) -> Result<(String, String, u16), String> {
    if !valid_address(&a.address) {
        return Err("That doesn't look like an email address.".into());
    }
    guess_provider(&a.address)?;
    if a.password.trim().is_empty() {
        return Err("Enter the app password.".into());
    }
    if let Some(p) = preset(&a.provider) {
        return Ok((p.provider.into(), p.host.into(), p.port));
    }
    if a.provider != "other" {
        return Err(format!("Unknown provider {}.", a.provider));
    }
    let host = a
        .host
        .as_deref()
        .map(str::trim)
        .filter(|h| !h.is_empty() && !h.contains(char::is_whitespace))
        .ok_or("Enter the IMAP server, like imap.example.com.")?;
    Ok(("other".into(), host.to_lowercase(), a.port.unwrap_or(993)))
}

impl Store {
    pub fn accounts_all(&self) -> rusqlite::Result<Vec<Value>> {
        self.with_conn(|c| {
            let mut st = c.prepare(
                "SELECT id, label, address, provider, method, host, port, enabled, watched, last_check, last_error, status
                 FROM accounts ORDER BY created_at",
            )?;
            let rows = st.query_map([], |r| {
                Ok(json!({
                    "id": r.get::<_, String>(0)?,
                    "label": r.get::<_, String>(1)?,
                    "address": r.get::<_, String>(2)?,
                    "provider": r.get::<_, String>(3)?,
                    "method": r.get::<_, String>(4)?,
                    "host": r.get::<_, String>(5)?,
                    "port": r.get::<_, i64>(6)?,
                    "enabled": r.get::<_, i64>(7)? != 0,
                    "watched": serde_json::from_str::<Value>(&r.get::<_, String>(8)?).unwrap_or(json!([])),
                    "lastCheck": r.get::<_, Option<i64>>(9)?,
                    "lastError": r.get::<_, Option<String>>(10)?,
                    "status": r.get::<_, String>(11)?,
                }))
            })?;
            rows.collect()
        })
    }

    /// Where the last check of this account stopped (per-folder UIDs), so the next one only reads new mail.
    pub fn account_cursor(&self, id: &str) -> rusqlite::Result<Value> {
        self.with_conn(|c| {
            let s: Option<String> = c
                .query_row(
                    "SELECT cursor FROM accounts WHERE id = ?1",
                    params![id],
                    |r| r.get(0),
                )
                .optional()?;
            Ok(s.and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or(json!({})))
        })
    }

    /// Records the outcome of checking an account.
    pub fn account_checked(
        &self,
        id: &str,
        status: &str,
        error: Option<&str>,
        cursor: Option<&Value>,
    ) -> rusqlite::Result<()> {
        self.with_conn(|c| {
            c.execute(
                "UPDATE accounts SET status = ?2, last_error = ?3, last_check = ?4, cursor = COALESCE(?5, cursor) WHERE id = ?1",
                params![id, status, error, now_ms(), cursor.map(|v| v.to_string())],
            )?;
            Ok(())
        })
    }
}

fn err<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

/// Adds an account: its settings go in the database, its app password in the credential store.
pub fn add(store: &Store, secrets: &Secrets, a: &NewAccount) -> Result<Value, String> {
    let (provider, host, port) = check_new(a)?;
    let address = a.address.trim().to_lowercase();
    let exists = store
        .accounts_all()
        .map_err(err)?
        .iter()
        .any(|x| x["address"] == address.as_str());
    if exists {
        return Err("That account is already added.".into());
    }
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let id = format!(
        "a{}-{}",
        now_ms(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    );
    secrets.0.set(&account_key(&id), a.password.trim())?;
    let label = a
        .label
        .as_deref()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| address.clone());
    let res = store.with_conn(|c| {
        c.execute(
            "INSERT INTO accounts (id, label, address, provider, method, host, port, created_at)
             VALUES (?1, ?2, ?3, ?4, 'imap', ?5, ?6, ?7)",
            params![id, label, address, provider, host, port, now_ms()],
        )
    });
    if let Err(e) = res {
        let _ = secrets.0.delete(&account_key(&id));
        return Err(err(e));
    }
    store
        .accounts_all()
        .map_err(err)?
        .into_iter()
        .find(|x| x["id"] == id.as_str())
        .ok_or_else(|| "not saved".into())
}

/// Changes an account's settings or password.
pub fn update(store: &Store, secrets: &Secrets, id: &str, changes: &Value) -> Result<(), String> {
    let next_address = if let Some(raw) = changes["address"].as_str() {
        let addr = raw.trim().to_lowercase();
        if !valid_address(&addr) {
            return Err("That doesn't look like an email address.".into());
        }
        guess_provider(&addr)?;
        let dup = store
            .accounts_all()
            .map_err(err)?
            .iter()
            .any(|x| x["id"] != id && x["address"] == addr.as_str());
        if dup {
            return Err("That account is already added.".into());
        }
        Some(addr)
    } else {
        None
    };

    let next_conn = if let Some(prov) = changes["provider"].as_str() {
        if let Some(p) = preset(prov) {
            Some((p.provider.to_string(), p.host.to_string(), p.port))
        } else if prov == "other" {
            let host = changes["host"]
                .as_str()
                .map(str::trim)
                .filter(|h| !h.is_empty() && !h.contains(char::is_whitespace))
                .ok_or("Enter the IMAP server, like imap.example.com.")?;
            let port = changes["port"]
                .as_u64()
                .filter(|&n| (1..=65535).contains(&n))
                .unwrap_or(993) as u16;
            Some(("other".into(), host.to_lowercase(), port))
        } else {
            return Err(format!("Unknown provider {prov}."));
        }
    } else {
        None
    };

    let next_password = changes["password"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    if let Some(pw) = next_password {
        secrets.0.set(&account_key(id), pw)?;
    }

    let creds_changed = next_address.is_some() || next_conn.is_some() || next_password.is_some();

    store
        .with_conn(|c| {
            if let Some(on) = changes["enabled"].as_bool() {
                c.execute(
                    "UPDATE accounts SET enabled = ?2 WHERE id = ?1",
                    params![id, on as i64],
                )?;
            }
            if let Some(label) = changes["label"]
                .as_str()
                .map(str::trim)
                .filter(|l| !l.is_empty())
            {
                c.execute(
                    "UPDATE accounts SET label = ?2 WHERE id = ?1",
                    params![id, label],
                )?;
            }
            if let Some(ref addr) = next_address {
                c.execute(
                    "UPDATE accounts SET address = ?2 WHERE id = ?1",
                    params![id, addr],
                )?;
            }
            if let Some((ref prov, ref host, port)) = next_conn {
                c.execute(
                    "UPDATE accounts SET provider = ?2, host = ?3, port = ?4 WHERE id = ?1",
                    params![id, prov, host, port],
                )?;
            }
            if let Some(w) = changes["watched"].as_array() {
                let clean: Vec<String> = w
                    .iter()
                    .filter_map(Value::as_str)
                    .map(|x| x.trim().to_lowercase())
                    .filter(|x| !x.is_empty())
                    .take(100)
                    .collect();
                c.execute(
                    "UPDATE accounts SET watched = ?2 WHERE id = ?1",
                    params![id, json!(clean).to_string()],
                )?;
            }
            if creds_changed {
                c.execute(
                    "UPDATE accounts SET last_error = NULL, status = 'added' WHERE id = ?1",
                    params![id],
                )?;
            }
            Ok(())
        })
        .map_err(err)
}

/// Deletes an account, its password and its fetched mail.
pub fn remove(store: &Store, secrets: &Secrets, id: &str) -> Result<(), String> {
    secrets.0.delete(&account_key(id))?;
    store
        .with_conn(|c| {
            c.execute("DELETE FROM accounts WHERE id = ?1", params![id])?;
            let _ = c.execute("DELETE FROM inbox WHERE account_id = ?1", params![id]);
            Ok(())
        })
        .map_err(err)
}

#[tauri::command]
pub fn accounts_list(store: tauri::State<'_, Store>) -> Result<Value, String> {
    let presets: Vec<Value> = PRESETS
        .iter()
        .map(|p| json!({"provider": p.provider, "url": p.app_password_url, "note": p.note}))
        .collect();
    Ok(json!({ "accounts": store.accounts_all().map_err(err)?, "presets": presets }))
}

#[tauri::command]
pub fn account_add(
    store: tauri::State<'_, Store>,
    secrets: tauri::State<'_, Secrets>,
    account: NewAccount,
) -> Result<Value, String> {
    add(&store, &secrets, &account)
}

#[tauri::command]
pub fn account_update(
    store: tauri::State<'_, Store>,
    secrets: tauri::State<'_, Secrets>,
    id: String,
    changes: Value,
) -> Result<(), String> {
    update(&store, &secrets, &id, &changes)
}

#[tauri::command]
pub fn account_remove(
    store: tauri::State<'_, Store>,
    secrets: tauri::State<'_, Secrets>,
    id: String,
) -> Result<(), String> {
    remove(&store, &secrets, &id)
}

#[tauri::command]
pub fn account_guess(address: String) -> Value {
    match guess_provider(&address) {
        Ok(p) => json!({ "provider": p }),
        Err(message) => json!({ "blocked": true, "message": message }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::MemStore;

    fn new(address: &str, provider: &str) -> NewAccount {
        NewAccount {
            label: None,
            address: address.into(),
            provider: provider.into(),
            host: None,
            port: None,
            password: "abcd efgh ijkl mnop".into(),
        }
    }

    #[test]
    fn providers_are_recognised() {
        assert_eq!(guess_provider("Me@Gmail.com").unwrap(), Some("gmail"));
        assert_eq!(guess_provider("x@yahoo.co.uk").unwrap(), Some("yahoo"));
        assert_eq!(guess_provider("x@icloud.com").unwrap(), Some("icloud"));
        assert_eq!(guess_provider("x@school.edu").unwrap(), None);
        assert!(guess_provider("x@outlook.com")
            .unwrap_err()
            .contains("Microsoft"));
        assert!(guess_provider("x@hotmail.co.uk").is_err());
        assert!(guess_provider("x@live.com.au").is_err());
        assert_eq!(guess_provider("x@live.university.edu").unwrap(), None);
        assert_eq!(guess_provider("x@outlookschool.org").unwrap(), None);
    }

    #[test]
    fn new_accounts_are_checked() {
        assert_eq!(
            check_new(&new("a@gmail.com", "gmail")).unwrap(),
            ("gmail".into(), "imap.gmail.com".into(), 993)
        );
        assert!(check_new(&new("not an address", "gmail")).is_err());
        assert!(check_new(&new("a@live.com", "other"))
            .unwrap_err()
            .contains("Microsoft"));
        let mut o = new("a@school.edu", "other");
        assert!(check_new(&o).unwrap_err().contains("IMAP server"));
        o.host = Some("Mail.School.edu".into());
        o.port = Some(143);
        assert_eq!(
            check_new(&o).unwrap(),
            ("other".into(), "mail.school.edu".into(), 143)
        );
        let mut p = new("a@gmail.com", "gmail");
        p.password = "  ".into();
        assert!(check_new(&p).is_err());
    }

    #[test]
    fn passwords_never_reach_the_database() {
        let store = Store::open_in_memory().unwrap();
        let secrets = Secrets(Box::new(MemStore::default()));
        let a = add(&store, &secrets, &new("Me@gmail.com", "gmail")).unwrap();
        let id = a["id"].as_str().unwrap().to_string();
        assert_eq!(a["address"], "me@gmail.com");
        assert_eq!(a["status"], "added");
        assert_eq!(
            secrets.0.get(&account_key(&id)).unwrap().as_deref(),
            Some("abcd efgh ijkl mnop")
        );
        let dump = store
            .with_conn(|c| {
                c.query_row(
                    "SELECT group_concat(id || label || address || host || watched || cursor) FROM accounts",
                    [],
                    |r| r.get::<_, String>(0),
                )
            })
            .unwrap();
        assert!(!dump.contains("abcd"));
        assert!(add(&store, &secrets, &new("me@gmail.com", "gmail"))
            .unwrap_err()
            .contains("already"));
        update(
            &store,
            &secrets,
            &id,
            &json!({"enabled": false, "watched": [" Teacher@School.edu ", "", "library.org"]}),
        )
        .unwrap();
        let a2 = &store.accounts_all().unwrap()[0];
        assert_eq!(
            (a2["enabled"].as_bool(), a2["watched"].clone()),
            (Some(false), json!(["teacher@school.edu", "library.org"]))
        );
        store
            .account_checked(
                &id,
                "reconnect",
                Some("login failed"),
                Some(&json!({"uidvalidity": 7, "last": 42})),
            )
            .unwrap();
        assert_eq!(store.account_cursor(&id).unwrap()["last"], 42);
        remove(&store, &secrets, &id).unwrap();
        assert!(store.accounts_all().unwrap().is_empty());
        assert_eq!(secrets.0.get(&account_key(&id)).unwrap(), None);
    }

    #[test]
    fn account_update_replaces_password_and_details() {
        let store = Store::open_in_memory().unwrap();
        let secrets = Secrets(Box::new(MemStore::default()));
        let a = add(&store, &secrets, &new("me@gmail.com", "gmail")).unwrap();
        let _other = add(&store, &secrets, &new("second@yahoo.com", "yahoo")).unwrap();
        let id = a["id"].as_str().unwrap().to_string();

        store
            .account_checked(&id, "reconnect", Some("login failed"), None)
            .unwrap();

        update(
            &store,
            &secrets,
            &id,
            &json!({
                "label": "Personal Mail",
                "address": "Updated@School.edu",
                "provider": "other",
                "host": "Mail.School.edu",
                "port": 1993,
                "password": " new-secret-pass "
            }),
        )
        .unwrap();

        assert_eq!(
            secrets.0.get(&account_key(&id)).unwrap().as_deref(),
            Some("new-secret-pass")
        );
        let updated = store
            .accounts_all()
            .unwrap()
            .into_iter()
            .find(|x| x["id"] == id.as_str())
            .unwrap();
        assert_eq!(updated["label"], "Personal Mail");
        assert_eq!(updated["address"], "updated@school.edu");
        assert_eq!(updated["provider"], "other");
        assert_eq!(updated["host"], "mail.school.edu");
        assert_eq!(updated["port"], 1993);
        assert_eq!(updated["status"], "added");
        assert!(updated["lastError"].is_null());

        let dump = store
            .with_conn(|c| {
                c.query_row(
                    "SELECT group_concat(id || label || address || host || watched || cursor) FROM accounts",
                    [],
                    |r| r.get::<_, String>(0),
                )
            })
            .unwrap();
        assert!(!dump.contains("new-secret-pass"));

        assert!(update(&store, &secrets, &id, &json!({"address": "bad"})).is_err());
        assert!(update(
            &store,
            &secrets,
            &id,
            &json!({"address": "second@yahoo.com"})
        )
        .unwrap_err()
        .contains("already"));
    }
}
