use crate::error::{BoardError, Result};
use crate::store::db::{sql_err, Db};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

static LOGIN: Mutex<Value> = Mutex::new(Value::Null);

/// Returns the sign-in in progress or last finished from the page: {connecting, start: the loopback address that opens the consent page while connecting, error: why the last one failed}.
fn login_state() -> Value {
    LOGIN.lock().map(|v| v.clone()).unwrap_or(Value::Null)
}

/// Replaces the sign-in state of `login_state` with `v`.
fn set_login(v: Value) {
    if let Ok(mut l) = LOGIN.lock() {
        *l = v;
    }
}

/// Returns the Cloud of `home` for the page, without any token: {cloud: the address of the login, else of `DEVBOARD_CLOUD_URL`, else the default Cloud; signed: whether this machine is signed in; connecting, start and error of a sign-in started here; failed: when the last sync round failed (epoch seconds, 0 for never); key: the agent key of `DEVBOARD_CLOUD_KEY` masked (see `mask`), "" without one; boards: [{id, title, on: whether it syncs on its own, pending: events still to send, at: when it last synced (epoch seconds, 0 for never)}] for every board of the data root}.
pub fn status(home: &Path) -> Result<(u16, Value)> {
    let login = crate::login::saved(home)?;
    let env = std::env::var("DEVBOARD_CLOUD_URL").ok().map(|v| v.trim().trim_end_matches('/').to_string()).filter(|v| !v.is_empty());
    let cloud = login.as_ref().and_then(|v| v["url"].as_str().map(str::to_string)).or(env).unwrap_or_else(|| crate::login::DEFAULT_CLOUD.into());
    let on = crate::sync::settings(home).map(|s| s.2).unwrap_or_default();
    let mut boards = Vec::new();
    let mut failed = 0;
    if let Some(db) = Db::open_ro(home)? {
        failed = crate::sync::cursor(&db, crate::sync::FAILED)?;
        let mut st = db.conn.prepare("SELECT id, meta_json FROM boards WHERE id != ?1 ORDER BY id").map_err(sql_err)?;
        let rows: Vec<(String, String)> = st.query_map([crate::store::board::USER_BOARD], |r| Ok((r.get(0)?, r.get(1)?))).map_err(sql_err)?.collect::<rusqlite::Result<_>>().map_err(sql_err)?;
        for (id, meta) in rows {
            let meta: Value = serde_json::from_str(&meta).unwrap_or_default();
            let (pending, _, _) = crate::sync::status(&db, &id)?;
            let at = crate::sync::cursor(&db, &format!("sync.{id}.at"))?;
            boards.push(json!({"id": id, "title": meta["title"].as_str().unwrap_or(&id), "on": on.contains(&id), "pending": pending, "at": at}));
        }
    }
    let l = login_state();
    Ok((200, json!({
        "cloud": cloud, "signed": login.is_some(), "connecting": l["connecting"] == true, "start": l["start"], "error": l["error"],
        "failed": failed, "key": std::env::var("DEVBOARD_CLOUD_KEY").map(|k| mask(k.trim())).unwrap_or_default(), "boards": boards,
    })))
}

/// Returns key `k` with only its first three and last four characters showing and twenty dots between them, so the page can tell which key is in use without ever holding it; a key shorter than 16 characters shows as dots alone, "" stays "".
fn mask(k: &str) -> String {
    let c: Vec<char> = k.chars().collect();
    let dots = "\u{2022}".repeat(20);
    match c.len() {
        0 => String::new(),
        n if n < 16 => "\u{2022}".repeat(n),
        n => format!("{}{dots}{}", c[..3].iter().collect::<String>(), c[n - 4..].iter().collect::<String>()),
    }
}

/// Starts signing in to the Cloud of `status` from a thread of its own, with the same OAuth flow as `devboard login` (see `login::login`): the browser opens on the consent page and the page follows the sign-in through `status`; once signed in, the boards sync at once. A sign-in already waiting for the browser is not started again. Answers 202 with `status`.
fn connect(home: PathBuf) -> Result<(u16, Value)> {
    let busy = login_state()["connecting"] == true;
    if !busy {
        let url = status(&home)?.1["cloud"].as_str().unwrap_or(crate::login::DEFAULT_CLOUD).to_string();
        set_login(json!({"connecting": true}));
        let h = home.clone();
        std::thread::spawn(move || {
            let r = crate::login::login(&h, &url, &|start| {
                set_login(json!({"connecting": true, "start": start}));
                super::open_browser(start);
            });
            set_login(json!({"error": r.as_ref().err().map(|e| e.message())}));
            if r.is_ok() {
                crate::sync::round(&h, true);
            }
        });
    }
    status(&home).map(|(_, v)| (202, v))
}

/// Serves the POST routes under `/api/cloud` for the page of this machine (never behind AnyBoard Cloud): `login` starts the sign-in (see `connect`), `logout` forgets the login (see `login::logout`), `sync` runs a round that sends and asks (see `sync::round`), and `boards/<id>` with {on} syncs a board now and keeps it in the automatic sync (on), or takes it out (off). Each answers with `status`; a board that cannot sync fails with `cloud: …` (500) or a usage error (400) when not signed in.
pub fn post(home: PathBuf, rest: &[String], body: Map<String, Value>) -> Result<(u16, Value)> {
    let r: Vec<&str> = rest.iter().map(String::as_str).collect();
    match r.as_slice() {
        ["login"] => return connect(home),
        ["logout"] => {
            crate::login::logout(&home)?;
            set_login(Value::Null);
        }
        ["sync"] => {
            crate::sync::round(&home, true);
        }
        ["boards", bid] => match body.get("on").and_then(Value::as_bool) {
            Some(true) => {
                let url = status(&home)?.1["cloud"].as_str().unwrap_or_default().to_string();
                let key = std::env::var("DEVBOARD_CLOUD_KEY").ok().filter(|k| !k.trim().is_empty());
                crate::sync::run(&home, bid, &url, key.as_deref())?;
            }
            Some(false) => crate::sync::forget(&home, bid)?,
            None => return Err(BoardError::Usage("on must be true/false".into())),
        },
        _ => return Err(BoardError::NotFound("not found".into())),
    }
    status(&home)
}

#[cfg(test)]
mod tests {
    use super::mask;

    #[test]
    fn a_key_shows_only_its_ends() {
        assert_eq!(mask("ab_0123456789abcdef7f3c"), format!("ab_{}7f3c", "\u{2022}".repeat(20)));
        assert_eq!(mask("short_key"), "\u{2022}".repeat(9));
        assert_eq!(mask(""), "");
        assert!(!mask("ab_secretsecretsecret7f3c").contains("secret"));
    }
}
