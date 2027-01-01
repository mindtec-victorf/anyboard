use crate::error::{BoardError, Result};
use crate::store::db::{sql_err, Db};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

static LOGIN: Mutex<Value> = Mutex::new(Value::Null);
static ATTEMPT: AtomicU64 = AtomicU64::new(0);
static SEEN: Mutex<BTreeMap<String, (Instant, Value)>> = Mutex::new(BTreeMap::new());
const ACCOUNT_TTL: Duration = Duration::from_secs(60);
const LIST_TTL: Duration = Duration::from_secs(600);

/// Returns whether this server is the one of the desktop app (`DEVBOARD_EMBEDDED=1`), which opens the browser itself on a sign-in; any other server leaves that to the page.
fn embedded() -> bool {
    std::env::var("DEVBOARD_EMBEDDED").is_ok_and(|v| v == "1")
}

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

/// Returns the Cloud of `home` for the page, without any token: {cloud: the address of the login, else of `DEVBOARD_CLOUD_URL`, else the default Cloud; signed: whether this machine is signed in; connecting, start, opens (whether the server opens the browser itself, see `embedded`) and error of a sign-in started here; failed: when the last sync round failed (epoch seconds, 0 for never); key: the agent key of `DEVBOARD_CLOUD_KEY` masked (see `mask`), "" without one; account: who the Cloud sees for this machine, see `account_of`; links: the Cloud addresses of the avatar menu, see `links`; boards: [{id, title, on: whether it syncs on its own, pending: events still to send, at: when it last synced (epoch seconds, 0 for never), error: why its last sync failed in one word (see `sync::error`), null once it syncs; a board that waits because it last synced with another account or another Cloud has `access` and `held`: true}] for every board of the data root but the archived ones that never synced (see `sync::held_back`); remote: [{id, title, cards}] of the boards of the account that are only in the Cloud, read at most every ten minutes and only when the Cloud answered who the account is; conflicts: what `conflicts::open` lists of every board, each with its board id and title}.
pub fn status(home: &Path) -> Result<(u16, Value)> {
    let login = crate::login::saved(home)?;
    let env = std::env::var("DEVBOARD_CLOUD_URL").ok().map(|v| v.trim().trim_end_matches('/').to_string()).filter(|v| !v.is_empty());
    let cloud = login.as_ref().and_then(|v| v["url"].as_str().map(str::to_string)).or(env).unwrap_or_else(|| crate::login::DEFAULT_CLOUD.into());
    let on = crate::sync::settings(home).map(|s| s.2).unwrap_or_default();
    let mut boards = Vec::new();
    let mut failed = 0;
    let (mut here, mut conflicts) = (std::collections::HashSet::new(), Vec::new());
    if let Some(db) = Db::open_ro(home)? {
        failed = crate::sync::cursor(&db, crate::sync::FAILED)?;
        let mut st = db.conn.prepare("SELECT id, meta_json FROM boards WHERE id != ?1 ORDER BY id").map_err(sql_err)?;
        let rows: Vec<(String, String)> = st.query_map([crate::store::board::USER_BOARD], |r| Ok((r.get(0)?, r.get(1)?))).map_err(sql_err)?.collect::<rusqlite::Result<_>>().map_err(sql_err)?;
        let held = crate::sync::held_back(&db)?;
        here.extend(rows.iter().map(|(id, _)| id.clone()));
        for (id, meta) in rows.into_iter().filter(|(id, _)| !held.contains(id)) {
            let meta: Value = serde_json::from_str(&meta).unwrap_or_default();
            for mut c in crate::store::conflicts::open(&db, &id, &meta)? {
                c["board"] = json!(id);
                c["title"] = json!(meta["title"].as_str().unwrap_or(&id));
                conflicts.push(c);
            }
            let (pending, _, _) = crate::sync::status(&db, &id)?;
            let at = crate::sync::cursor(&db, &format!("sync.{id}.at"))?;
            let error = crate::sync::error(&db, &id)?;
            let held = error.as_deref() == Some("account");
            let mut b = json!({"id": id, "title": meta["title"].as_str().unwrap_or(&id), "on": on.contains(&id), "pending": pending, "at": at, "error": if held { Some("access".to_string()) } else { error }});
            if held {
                b["held"] = json!(true);
            }
            boards.push(b);
        }
    }
    let l = login_state();
    let key = std::env::var("DEVBOARD_CLOUD_KEY").ok().map(|k| k.trim().to_string()).filter(|k| !k.is_empty());
    let account = ask(home, &cloud, "/api/me", key.as_deref(), login.is_some(), ACCOUNT_TTL, account_of);
    let there = ask(home, &cloud, "/api/sync", key.as_deref().filter(|_| !account.is_null()), login.is_some() && !account.is_null(), LIST_TTL, listed);
    let remote: Vec<&Value> = there.as_array().into_iter().flatten().filter(|b| b["id"].as_str().is_some_and(|i| !here.contains(i))).collect();
    Ok((200, json!({
        "cloud": cloud, "signed": login.is_some(), "connecting": l["connecting"] == true, "start": l["start"], "opens": embedded(), "error": l["error"],
        "failed": failed, "key": key.as_deref().map(mask).unwrap_or_default(), "links": links(&cloud, &account), "account": account, "boards": boards, "remote": remote, "conflicts": conflicts,
    })))
}

/// Forgets the answers of the Cloud kept in memory (see `ask`), so the next `status` reads them again.
fn forget() {
    if let Ok(mut a) = SEEN.lock() {
        a.clear();
    }
}

/// Returns the answer of the Cloud at `url` to `GET <path>`, asked with agent key `key`, else with the login when `signed` (see `sync::signed`), as `keep` keeps it; null without a key or a login, and when the Cloud cannot be reached or refuses. The answer stays in memory for `ttl` per address and credential, a failure for a minute at most, so the page polling `status` does not reach the Cloud each time; `forget` drops it.
fn ask(home: &Path, url: &str, path: &str, key: Option<&str>, signed: bool, ttl: Duration, keep: impl Fn(&Value) -> Value) -> Value {
    if key.is_none() && !signed {
        return Value::Null;
    }
    let at = format!("{}{path}", url.trim_end_matches('/'));
    let id = format!("{at}\n{}", key.unwrap_or("login"));
    if let Some((_, v)) = SEEN.lock().ok().and_then(|a| a.get(&id).cloned()).filter(|(when, v)| when.elapsed() < if v.is_null() { ttl.min(ACCOUNT_TTL) } else { ttl }) {
        return v;
    }
    let http: ureq::Agent = crate::login::client().timeout_connect(Some(Duration::from_secs(5))).timeout_global(Some(Duration::from_secs(10))).build().into();
    let read = |tok: &str| -> Result<Value> {
        let mut r = http.get(&at).header("Authorization", &format!("Bearer {tok}")).call().map_err(|e| match e {
            ureq::Error::StatusCode(401) => BoardError::Io(crate::sync::REFUSED.into()),
            e => BoardError::Io(format!("cloud: {e}")),
        })?;
        r.body_mut().with_config().limit(4 << 20).read_json().map_err(|e| BoardError::Io(format!("cloud: {e}")))
    };
    let v = crate::sync::signed(home, url, key, read).map(|v| keep(&v)).unwrap_or(Value::Null);
    if let Ok(mut a) = SEEN.lock() {
        a.insert(id, (Instant::now(), v.clone()));
    }
    v
}

/// Returns the boards of a Cloud `GET /api/sync` answer `v` as [{id, title, cards: how many it has, null when the Cloud does not say}], without the archived ones and those whose id is not a board id.
fn listed(v: &Value) -> Value {
    let one = |b: &Value| {
        let id = b["id"].as_str().filter(|i| b["archived"] != true && crate::model::ids::check_id("board", i).is_ok())?;
        Some(json!({"id": id, "title": b["title"].as_str().unwrap_or(id), "cards": b["cards"].as_u64()}))
    };
    v["boards"].as_array().into_iter().flatten().filter_map(one).collect()
}

/// Returns the account of a Cloud `/api/me` answer `v` as the page may show it: {name, email: strings or null, photo: a `data:` URI of a PNG, JPEG, GIF or WebP image in base64, else null, and, only when the Cloud said them, space: the name of the person's space, role: `owner`, `admin`, `member` or `guest` in it, agents: how many agents the person has connected}; anything else of the answer is left out, and an answer without a name or an e-mail gives null.
fn account_of(v: &Value) -> Value {
    let text = |k: &str| v[k].as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    let photo = v["photo"].as_str().filter(|p| ["png", "jpeg", "gif", "webp"].iter().any(|t| p.starts_with(&format!("data:image/{t};base64,")))).filter(|p| p.bytes().skip(p.find(',').unwrap_or(0) + 1).all(|b| b.is_ascii_alphanumeric() || b"+/=".contains(&b)));
    let (name, email) = (text("name"), text("email"));
    if name.is_none() && email.is_none() {
        return Value::Null;
    }
    let mut a = json!({"name": name, "email": email, "photo": photo});
    let space = v["space"]["name"].as_str().map(str::trim).filter(|s| !s.is_empty()).map(Value::from);
    let role = v["role"].as_str().filter(|r| ["owner", "admin", "member", "guest"].contains(r)).map(Value::from);
    let platforms: Vec<Value> = v["platforms"].as_array().into_iter().flatten().filter_map(platform).collect();
    if !platforms.is_empty() {
        a["platforms"] = json!(platforms);
    }
    let offers: Vec<Value> = v["offers"].as_array().into_iter().flatten().filter_map(offer).collect();
    if !offers.is_empty() {
        a["offers"] = json!(offers);
    }
    for (k, x) in [("space", space), ("role", role), ("agents", v["agents"].as_u64().map(Value::from))] {
        if let Some(x) = x {
            a[k] = x;
        }
    }
    a
}

/// Returns a platform of a Cloud `/api/me` answer as the page may show it: {id, name, sync: the http or https page where it syncs now, at: its last exchange in seconds, boards: the ids it receives}; None when one is missing or `sync` is another kind of address.
fn platform(p: &Value) -> Option<Value> {
    let sync = p["sync"].as_str().filter(|u| u.starts_with("https://") || u.starts_with("http://"))?;
    let boards: Vec<&str> = p["boards"].as_array()?.iter().filter_map(Value::as_str).collect();
    Some(json!({"id": p["id"].as_i64()?, "name": p["name"].as_str()?, "sync": sync, "at": p["at"].as_i64()? / 1000, "boards": boards}))
}

/// Returns the origins of the platforms connected to the account of data root `home` (see `platform` and `super::origin`), as `status` knows them; empty when nobody is signed in or the Cloud cannot be reached.
pub(super) fn origins(home: &Path) -> Vec<String> {
    let at = status(home).map(|s| s.1).unwrap_or_default();
    at["account"]["platforms"].as_array().into_iter().flatten().filter_map(|p| super::origin(p["sync"].as_str()?)).collect()
}

/// Returns a platform the account may connect and did not yet, from a Cloud `/api/me` answer, as the page may show it: {name, link: the http or https page where it connects}; None when one is missing or `link` is another kind of address.
fn offer(p: &Value) -> Option<Value> {
    let link = p["link"].as_str().filter(|u| u.starts_with("https://") || u.starts_with("http://"))?;
    Some(json!({"name": p["name"].as_str().map(str::trim).filter(|n| !n.is_empty())?, "link": link}))
}

/// Connects board `bid` to platform `id` of the account at the Cloud of `status`, or disconnects it with `on` false, which deletes nothing on either side; the next `status` reads the account again.
fn choose(home: &Path, id: &str, bid: &str, on: bool) -> Result<()> {
    crate::model::ids::check_id("board", bid)?;
    let id: i64 = id.parse().map_err(|_| BoardError::NotFound("not found".into()))?;
    let url = status(home)?.1["cloud"].as_str().unwrap_or_default().to_string();
    let key = std::env::var("DEVBOARD_CLOUD_KEY").ok().map(|k| k.trim().to_string()).filter(|k| !k.is_empty());
    let at = format!("{}/api/platforms/{id}/boards/{bid}", url.trim_end_matches('/'));
    let http: ureq::Agent = crate::login::client().timeout_global(Some(Duration::from_secs(20))).build().into();
    crate::sync::signed(home, &url, key.as_deref(), |tok| {
        http.post(&at).header("Authorization", &format!("Bearer {tok}")).send_json(json!({"on": on})).map(|_| ()).map_err(|e| match e {
            ureq::Error::StatusCode(401) => BoardError::Io(crate::sync::REFUSED.into()),
            e => BoardError::Io(format!("cloud: {e}")),
        })
    })?;
    forget();
    Ok(())
}

/// Disconnects from every platform of the account the boards that leave the Cloud: `bid`, or all of them without one, since a platform receives a board through the Cloud. Fails at the first one the Cloud does not confirm.
fn leave(home: &Path, bid: Option<&str>) -> Result<()> {
    let at = status(home)?.1;
    for p in at["account"]["platforms"].as_array().into_iter().flatten() {
        for b in p["boards"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|b| bid.is_none_or(|x| x == *b)) {
            choose(home, &p["id"].to_string(), b, false)?;
        }
    }
    Ok(())
}

/// Returns the Cloud addresses the avatar menu opens for `account` (see `account_of`) on the Cloud at `url`: {account: `/cloud/#/conta`, agents: `/cloud/#/agentes`, teams: `/cloud/#/times` for an owner or admin, else `/cloud/#/acesso`, panel: `/cloud/#/pessoas` for an owner or admin, else null}.
fn links(url: &str, account: &Value) -> Value {
    let base = format!("{}/cloud/#/", url.trim_end_matches('/'));
    let manage = matches!(account["role"].as_str(), Some("owner" | "admin"));
    json!({
        "account": format!("{base}conta"), "agents": format!("{base}agentes"),
        "teams": format!("{base}{}", if manage { "times" } else { "acesso" }), "panel": manage.then(|| format!("{base}pessoas")),
    })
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

/// Starts signing in to the Cloud of `status` from a thread of its own, with the same OAuth flow as `devboard login` (see `login::login`): the browser opens on the consent page when the server is the app's (see `embedded`), else the page opens it, and the page follows the sign-in through `status`; once signed in, the boards sync at once. A sign-in already waiting for the browser is not started again. `window` says the person asked for it in the window of the app (see `login::login_until`). Answers 202 with `status`.
fn connect(home: PathBuf, window: bool) -> Result<(u16, Value)> {
    let busy = login_state()["connecting"] == true;
    if !busy {
        let url = status(&home)?.1["cloud"].as_str().unwrap_or(crate::login::DEFAULT_CLOUD).to_string();
        set_login(json!({"connecting": true}));
        let h = home.clone();
        let me = ATTEMPT.fetch_add(1, Ordering::SeqCst) + 1;
        std::thread::spawn(move || {
            let r = crate::login::login_until(
                &h,
                &url,
                &|start| {
                    set_login(json!({"connecting": true, "start": start}));
                    if embedded() {
                        super::open_browser(start);
                    }
                },
                &|| ATTEMPT.load(Ordering::SeqCst) != me,
                window,
            );
            if ATTEMPT.load(Ordering::SeqCst) != me {
                return;
            }
            set_login(json!({"error": r.as_ref().err().map(|e| e.message())}));
            if r.is_ok() {
                forget();
                crate::sync::round(&h, true);
            }
        });
    }
    status(&home).map(|(_, v)| (202, v))
}

/// Serves the POST routes under `/api/cloud` for the page of this machine (never behind AnyBoard Cloud): `login` starts the sign-in (see `connect`), `cancel` stops the one waiting for the browser (nothing is saved and no error is shown), `logout` forgets the login (see `login::logout`), `sync` runs a round that sends and asks (see `sync::round`), `all` with {on} puts every board, the ones created later too, in the automatic sync and sends them now (on; see `sync::set_all`), or takes every board out (off), and `boards/<id>` with {on} syncs a board now and keeps it in the automatic sync (on), or takes it out (off), which with `all` on keeps it out while the others stay in. `conflicts/<board>/<seq>/<field>` with {back} closes a setting two machines changed at once, taking the lost value back when `back` is true (see `conflicts::settle`). Each answers with `status`; a board that cannot sync fails with `cloud: …` (500) or a usage error (400) when not signed in.
pub fn post(home: PathBuf, rest: &[String], body: Map<String, Value>, window: bool) -> Result<(u16, Value)> {
    let r: Vec<&str> = rest.iter().map(String::as_str).collect();
    match r.as_slice() {
        ["login"] => return connect(home, window),
        ["cancel"] => {
            ATTEMPT.fetch_add(1, Ordering::SeqCst);
            set_login(Value::Null);
        }
        ["logout"] => {
            crate::login::logout(&home)?;
            set_login(Value::Null);
            forget();
        }
        ["sync"] => {
            forget();
            crate::sync::round(&home, true);
        }
        ["all"] => {
            let on = body.get("on").and_then(Value::as_bool).ok_or_else(|| BoardError::Usage("on must be true/false".into()))?;
            let c = status(&home)?.1;
            let url = c["cloud"].as_str().unwrap_or_default().to_string();
            if on && c["signed"] != true && c["key"].as_str().unwrap_or_default().is_empty() {
                return Err(BoardError::Usage("sign in to the Cloud first".into()));
            }
            if !on {
                leave(&home, None)?;
            }
            let key = std::env::var("DEVBOARD_CLOUD_KEY").ok().map(|k| k.trim().to_string()).filter(|k| !k.is_empty());
            crate::sync::set_all(&home, &url, key.as_deref(), on)?;
            if on {
                crate::sync::round(&home, true);
            }
        }
        ["boards", bid] => match body.get("on").and_then(Value::as_bool) {
            Some(true) => {
                crate::sync::allow(&home, bid)?;
                let url = status(&home)?.1["cloud"].as_str().unwrap_or_default().to_string();
                let key = std::env::var("DEVBOARD_CLOUD_KEY").ok().map(|k| k.trim().to_string()).filter(|k| !k.is_empty());
                crate::sync::run(&home, bid, &url, key.as_deref(), true)?;
            }
            Some(false) => {
                leave(&home, Some(bid))?;
                crate::sync::forget(&home, bid)?
            }
            None => return Err(BoardError::Usage("on must be true/false".into())),
        },
        ["platforms", id, bid] => {
            let on = body.get("on").and_then(Value::as_bool).ok_or_else(|| BoardError::Usage("on must be true/false".into()))?;
            let synced = |b: &Value| b["id"] == json!(bid) && b["on"] == true;
            if on && !status(&home)?.1["boards"].as_array().is_some_and(|l| l.iter().any(synced)) {
                return Err(BoardError::Usage("turn the Cloud on for this board first".into()));
            }
            choose(&home, id, bid, on)?;
        }
        ["conflicts", bid, seq, field] => {
            let back = body.get("back").and_then(Value::as_bool).ok_or_else(|| BoardError::Usage("back must be true/false".into()))?;
            let seq = seq.parse().map_err(|_| BoardError::NotFound("not found".into()))?;
            let mut db = Db::open_rw(&home)?;
            db.person = true;
            db.window = window;
            crate::store::conflicts::settle(&mut db, bid, seq, field, back, "human")?;
        }
        _ => return Err(BoardError::NotFound("not found".into())),
    }
    status(&home)
}

#[cfg(test)]
mod tests {
    use super::{account_of, links, mask};
    use serde_json::json;

    #[test]
    fn the_account_keeps_name_email_and_an_inline_image_only() {
        let v = json!({"name": " Ana ", "email": "ana@x.com", "photo": "data:image/png;base64,iVBORw0K+/=", "spaces": [1], "key": "ab_live_x"});
        assert_eq!(account_of(&v), json!({"name": "Ana", "email": "ana@x.com", "photo": "data:image/png;base64,iVBORw0K+/="}));
        for bad in ["/cloud/api/photo/1?v=2", "data:image/svg+xml;base64,PHN2Zz4=", "data:image/png;base64,a\"onerror=x", "https://x/a.png"] {
            assert_eq!(account_of(&json!({"name": "Ana", "photo": bad}))["photo"], json!(null), "{bad}");
        }
        assert_eq!(account_of(&json!({"error": "sign in first"})), json!(null));
    }

    #[test]
    fn the_account_keeps_space_and_role() {
        let a = account_of(&json!({"name": "Ana", "email": "ana@example.test", "space": {"name": "Casa"}, "role": "owner", "agents": 2}));
        assert_eq!(a["space"], "Casa");
        assert_eq!(a["role"], "owner");
        assert_eq!(a["agents"], 2);
    }

    #[test]
    fn a_platform_shows_its_boards_and_never_a_script_address() {
        let p = |sync: &str| json!({"id": 3, "name": "CERNE", "sync": sync, "at": 1_798_000_000_500_i64, "boards": ["site"], "token": "x"});
        let a = account_of(&json!({"name": "Ana", "platforms": [p("https://cerne.test/sincronizar"), p("javascript:alert(1)")]}));
        assert_eq!(a["platforms"], json!([{"id": 3, "name": "CERNE", "sync": "https://cerne.test/sincronizar", "at": 1_798_000_000, "boards": ["site"]}]));
    }

    #[test]
    fn the_links_follow_the_role() {
        let owner = links("https://c.example.test", &json!({"role": "owner"}));
        assert_eq!(owner, json!({"account": "https://c.example.test/cloud/#/conta", "agents": "https://c.example.test/cloud/#/agentes", "teams": "https://c.example.test/cloud/#/times", "panel": "https://c.example.test/cloud/#/pessoas"}));
        let member = links("https://c.example.test", &json!({"role": "member"}));
        assert_eq!(member["teams"], "https://c.example.test/cloud/#/acesso");
        assert_eq!(member["panel"], json!(null));
        assert_eq!(links("https://c.example.test", &json!(null))["panel"], json!(null));
    }

    #[test]
    fn a_key_shows_only_its_ends() {
        assert_eq!(mask("ab_0123456789abcdef7f3c"), format!("ab_{}7f3c", "\u{2022}".repeat(20)));
        assert_eq!(mask("short_key"), "\u{2022}".repeat(9));
        assert_eq!(mask(""), "");
        assert!(!mask("ab_secretsecretsecret7f3c").contains("secret"));
    }
}
