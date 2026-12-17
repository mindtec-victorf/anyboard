use crate::error::{BoardError, Result};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::thread::Thread;
use std::time::{Duration, Instant};

const EVERY: Duration = Duration::from_secs(5);
const SLOWEST: Duration = Duration::from_secs(60);
const KEEP: Duration = Duration::from_secs(60);
const MAX_ANSWER: u64 = 4 << 20;

const READS: [&str; 3] = ["me", "space", "boards/*/people"];
const WRITES: [(&str, &str); 18] = [
    ("POST", "me/photo"),
    ("DELETE", "me/photo"),
    ("POST", "spaces"),
    ("POST", "spaces/*/use"),
    ("POST", "invites/*/accept"),
    ("POST", "apps/*/revoke"),
    ("POST", "space"),
    ("POST", "members"),
    ("POST", "members/*"),
    ("POST", "teams"),
    ("POST", "teams/*"),
    ("POST", "boards/*"),
    ("POST", "boards/*/access"),
    ("POST", "boards/*/agents"),
    ("POST", "boards/*/people"),
    ("POST", "boards/*/invites"),
    ("POST", "keys"),
    ("POST", "keys/*/revoke"),
];

/// One route of the local copy of the panel: when a page last asked for it, and the Cloud's last status and answer for it (None until the first one).
struct Kept {
    asked: Instant,
    answer: Option<(u16, Value)>,
}

static COPY: Mutex<Option<HashMap<String, Kept>>> = Mutex::new(None);
static LOOP: OnceLock<Thread> = OnceLock::new();
static HTTP: OnceLock<ureq::Agent> = OnceLock::new();
static RECONNECT: AtomicBool = AtomicBool::new(false);

/// Returns the panel route of path segments `rest` (already decoded) when it matches one of `patterns`, where `*` stands for any one segment that is not empty, `.` or `..` and has no `/`; the route is the segments joined with `/`.
fn route(rest: &[String], patterns: &[&str]) -> Option<String> {
    let fits = |p: &&str| {
        let p: Vec<&str> = p.split('/').collect();
        p.len() == rest.len() && p.iter().zip(rest).map(|(p, s)| (*p, s.as_str())).all(|(p, s)| if p == "*" { !s.is_empty() && s != "." && s != ".." && !s.contains('/') } else { p == s })
    };
    patterns.iter().any(fits).then(|| rest.join("/"))
}

/// Returns `route` with every byte of each segment other than ASCII letters, digits, `-`, `_`, `.` and `~` written as `%XX`.
fn encoded(route: &str) -> String {
    route.split('/').map(|s| s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect::<String>()).collect::<Vec<_>>().join("/")
}

/// Returns the Cloud this machine is signed in to (the `url` of its login), None without a login.
fn signed_url(home: &Path) -> Option<String> {
    crate::login::saved(home).ok().flatten().and_then(|v| v["url"].as_str().map(str::to_string))
}

/// Returns the answer for a page while this machine is not signed in to the Cloud: 401 {error, signed: false}, for the page to invite the person to connect.
fn not_signed() -> (u16, Value) {
    (401, json!({"error": "not signed in to the Cloud", "signed": false}))
}

/// Returns whether the Cloud answered `code` and `v` because the login of this machine lacks the `account` scope (a login made before it): 403 with `scope: "account"`, unlike a 403 of role.
fn lacks_scope(code: u16, v: &Value) -> bool {
    code == 403 && v["scope"] == "account"
}

/// Returns the answer for a page while the login of this machine lacks the `account` scope: 401 {error, signed: true, reconnect: true}, for the page to ask the person to connect to the Cloud again.
fn reconnect() -> (u16, Value) {
    (401, json!({"error": "the login of this machine does not manage the account: connect to the Cloud again", "signed": true, "reconnect": true}))
}

/// Calls `method` on `/cloud/api/<route>` of the Cloud at `url` with the login of this machine (see `sync::signed`; renewed and tried once more on a 401), sending `body` with its Content-Type for a POST, through one HTTP client kept for the process (5 s to connect, 10 s for the whole request). Returns the status and the JSON answer (null when empty or not JSON, at most 4 MiB). Fails with `sync::REFUSED` when the Cloud answers 401 to the renewed login too, with a usage error when the login is missing or expired, and with `cloud: …` when the Cloud cannot be reached.
fn call(home: &Path, url: &str, method: &str, route: &str, body: Option<(&str, &[u8])>) -> Result<(u16, Value)> {
    crate::login::tls();
    let http = HTTP.get_or_init(|| ureq::Agent::config_builder().http_status_as_error(false).timeout_connect(Some(Duration::from_secs(5))).timeout_global(Some(Duration::from_secs(10))).build().into());
    let target = format!("{}/cloud/api/{}", url.trim_end_matches('/'), encoded(route));
    crate::sync::signed(home, url, None, |tok| {
        let auth = format!("Bearer {tok}");
        let sent = match method {
            "GET" => http.get(&target).header("Authorization", &auth).call(),
            "DELETE" => http.delete(&target).header("Authorization", &auth).call(),
            _ => {
                let (ctype, bytes) = body.unwrap_or(("application/json", &b"{}"[..]));
                http.post(&target).header("Authorization", &auth).header("Content-Type", ctype).send(bytes)
            }
        };
        let mut r = sent.map_err(|e| BoardError::Io(format!("cloud: {e}")))?;
        let code = r.status().as_u16();
        if code == 401 {
            return Err(BoardError::Io(crate::sync::REFUSED.into()));
        }
        let bytes = r.body_mut().with_config().limit(MAX_ANSWER).read_to_vec().map_err(|e| BoardError::Io(format!("cloud: {e}")))?;
        Ok((code, serde_json::from_slice(&bytes).unwrap_or(Value::Null)))
    })
}

/// Forgets the whole local copy of the panel, and that the login lacked the `account` scope.
pub fn forget() {
    RECONNECT.store(false, Ordering::Relaxed);
    if let Ok(mut c) = COPY.lock() {
        *c = None;
    }
}

/// Starts, once per process, the one thread that keeps the local copy of the panel of data root `home` up to date (see `follow`), and wakes it so it reads the Cloud now.
fn wake(home: &Path) {
    let h = home.to_path_buf();
    LOOP.get_or_init(|| std::thread::spawn(move || follow(h)).thread().clone()).unpark();
}

/// Keeps the local copy of the panel up to date: every 5 s, or at once when woken (see `wake`), reads again from the Cloud, one after the other, each route a page asked for in the last minute, and forgets the others. A route keeps the Cloud's last answer, refusals such as 403 or 409 included, but for a 403 of a login without the `account` scope (see `lacks_scope`), which keeps the copy as it was, marks that the page must ask to connect again (see `read`) and stops the round, to try again in 5 s; the next answer of another kind clears the mark. A 401, a 5xx or a Cloud that cannot be reached keeps the copy as it was, stops the round and doubles the wait, up to 60 s, until a round succeeds. Without a login of this machine it forgets the copy and reaches nothing.
fn follow(home: PathBuf) {
    let mut wait = EVERY;
    loop {
        std::thread::park_timeout(wait);
        let Some(url) = signed_url(&home) else {
            forget();
            wait = EVERY;
            continue;
        };
        let routes: Vec<String> = match COPY.lock() {
            Ok(mut c) => {
                let m = c.get_or_insert_with(HashMap::new);
                m.retain(|_, k| k.asked.elapsed() < KEEP);
                m.keys().cloned().collect()
            }
            Err(_) => Vec::new(),
        };
        let mut ok = true;
        for r in routes {
            match call(&home, &url, "GET", &r, None) {
                Ok((code, v)) if lacks_scope(code, &v) => {
                    RECONNECT.store(true, Ordering::Relaxed);
                    break;
                }
                Ok((code, v)) if code < 500 => {
                    RECONNECT.store(false, Ordering::Relaxed);
                    if let Ok(mut c) = COPY.lock() {
                        if let Some(k) = c.as_mut().and_then(|m| m.get_mut(&r)) {
                            k.answer = Some((code, v));
                        }
                    }
                }
                _ => {
                    ok = false;
                    break;
                }
            }
        }
        wait = if ok { EVERY } else { (wait * 2).min(SLOWEST) };
    }
}

/// Answers `GET /api/cloud/api/<rest>` at once from the local copy of the panel, never waiting for the Cloud. Without a login: `not_signed`. While the login lacks the `account` scope (see `follow`): `reconnect`, 401 {error, signed: true, reconnect: true}, never the copy. A route outside the panel's reads (`me`, `space`, `boards/<board>/people`): 404. A route the copy already holds: the Cloud's last status and answer for it. Otherwise 503 {error, signed: true, pending: true} while the copy reads it from the Cloud (see `follow`, woken now). Each read keeps its route in the copy for another minute.
pub fn read(home: &Path, rest: &[String]) -> Result<(u16, Value)> {
    let Some(r) = route(rest, &READS) else { return Ok((404, json!({"error": "not found"}))) };
    if signed_url(home).is_none() {
        return Ok(not_signed());
    }
    let kept = {
        let mut c = COPY.lock().map_err(|_| BoardError::Io("the panel copy is unavailable".into()))?;
        let k = c.get_or_insert_with(HashMap::new).entry(r).or_insert(Kept { asked: Instant::now(), answer: None });
        k.asked = Instant::now();
        k.answer.clone()
    };
    if RECONNECT.load(Ordering::Relaxed) {
        return Ok(reconnect());
    }
    match kept {
        Some(a) => Ok(a),
        None => {
            wake(home);
            Ok((503, json!({"error": "the copy of the Cloud is not ready yet", "signed": true, "pending": true})))
        }
    }
}

/// Answers `<method> /api/cloud/api/<rest>` by passing the request on to `/cloud/api/<rest>` of the Cloud this machine is signed in to, with its login (never shown to the page), `body` and its Content-Type `ctype` (JSON when empty), and wakes the copy so it reads the Cloud again right after (see `follow`). Only the panel's writes go through (POST `me/photo`, `spaces`, `spaces/<id>/use`, `invites/<code>/accept`, `apps/<id>/revoke`, `space`, `members`, `members/<id>`, `teams`, `teams/<id>`, `boards/<board>`, `boards/<board>/access`, `boards/<board>/agents`, `boards/<board>/people`, `boards/<board>/invites`, `keys`, `keys/<id>/revoke`; DELETE `me/photo`); anything else is 404 and reaches nothing. Answers with the Cloud's status and answer; `not_signed` without a login or when it expired; 401 {error, signed: true} when the Cloud refuses the login; `reconnect`, 401 {error, signed: true, reconnect: true}, when the login lacks the `account` scope (403 with `scope: "account"` from the Cloud); 502 {error} when the Cloud cannot be reached.
pub fn write(home: &Path, method: &str, rest: &[String], ctype: &str, body: &[u8]) -> Result<(u16, Value)> {
    let mine: Vec<&str> = WRITES.iter().filter(|(m, _)| *m == method).map(|(_, p)| *p).collect();
    let Some(r) = route(rest, &mine) else { return Ok((404, json!({"error": "not found"}))) };
    let Some(url) = signed_url(home) else { return Ok(not_signed()) };
    let ctype = if ctype.is_empty() { "application/json" } else { ctype };
    let out = match call(home, &url, method, &r, Some((ctype, body))) {
        Ok((code, v)) if lacks_scope(code, &v) => {
            RECONNECT.store(true, Ordering::Relaxed);
            reconnect()
        }
        Ok(a) => a,
        Err(BoardError::Usage(_)) => return Ok(not_signed()),
        Err(BoardError::Io(m)) if m == crate::sync::REFUSED => (401, json!({"error": "the Cloud refused the login of this machine", "signed": true})),
        Err(e) => (502, json!({"error": e.message()})),
    };
    wake(home);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::{encoded, route, READS, WRITES};

    /// Returns segments `p` as owned strings.
    fn segs(p: &[&str]) -> Vec<String> {
        p.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn only_listed_routes_with_plain_segments_match() {
        assert_eq!(route(&segs(&["boards", "a b", "people"]), &READS).as_deref(), Some("boards/a b/people"));
        assert_eq!(route(&segs(&["me"]), &READS).as_deref(), Some("me"));
        for bad in [&["boards", "..", "people"][..], &["boards", "", "people"], &["boards", "a/b", "people"], &["oauth", "client"], &["me", "x"]] {
            assert_eq!(route(&segs(bad), &READS), None, "{bad:?}");
        }
        let posts: Vec<&str> = WRITES.iter().filter(|(m, _)| *m == "POST").map(|(_, p)| *p).collect();
        assert!(route(&segs(&["login", "code"]), &posts).is_none());
        assert!(route(&segs(&["logout"]), &posts).is_none());
        assert!(route(&segs(&["keys", "7", "revoke"]), &posts).is_some());
    }

    #[test]
    fn segments_are_encoded_for_the_cloud() {
        assert_eq!(encoded("boards/a?b#c d/invites"), "boards/a%3Fb%23c%20d/invites");
        assert_eq!(encoded("boards/ação/people"), "boards/a%C3%A7%C3%A3o/people");
    }
}
