use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const TOKEN: &str = "ab_oat_panel1";

#[derive(Default)]
struct Cloud {
    base: String,
    name: String,
    creators: String,
    fail: bool,
    slow: bool,
    old: bool,
    seen: Vec<(String, String, String, usize)>,
}

impl Cloud {
    /// Returns how many requests with method and path `what` (as "GET /cloud/api/me") the fake Cloud got.
    fn count(&self, what: &str) -> usize {
        self.seen.iter().filter(|(w, ..)| w == what).count()
    }

    /// Returns the method and path of every request the fake Cloud got on its panel API (`/cloud/api/...`), in order.
    fn panel(&self) -> Vec<String> {
        self.seen.iter().map(|(w, ..)| w.clone()).filter(|w| w.contains(" /cloud/api/")).collect()
    }
}

/// Answers one request like the panel API of the Cloud (`/cloud/api/...`) signed with `TOKEN`: GET `me` and `space`, POST `space` with {creators}, POST `me/photo` with an image and DELETE `me/photo`; 401 without the token, 500 for everything while `fail` is set, 403 {error, scope: "account"} for everything while `old` is set (a login made before the `account` scope), 404 for anything else.
fn answer(c: &mut Cloud, m: &str, path: &str, auth: &str, ctype: &str, body: &[u8]) -> (u16, Value) {
    c.seen.push((format!("{m} {path}"), auth.to_string(), ctype.to_string(), body.len()));
    if c.fail {
        return (500, json!({"error": "down"}));
    }
    if auth != format!("Bearer {TOKEN}") {
        return (401, json!({"error": "sign in first"}));
    }
    if c.old {
        return (403, json!({"error": "this token reaches the boards only", "scope": "account"}));
    }
    match (m, path) {
        ("GET", "/cloud/api/me") => (200, json!({"user": {"id": 1, "name": c.name, "email": "ana@example.test"}, "space": 1})),
        ("GET", "/cloud/api/space") => (200, json!({"creators": c.creators})),
        ("POST", "/cloud/api/space") => {
            let v: Value = serde_json::from_slice(body).unwrap_or_default();
            c.creators = v["creators"].as_str().unwrap_or_default().to_string();
            (200, json!({"creators": c.creators}))
        }
        ("POST", "/cloud/api/me/photo") if ctype.starts_with("image/") => (200, json!({"photo": "/cloud/api/photo/1?v=2"})),
        ("DELETE", "/cloud/api/me/photo") => (204, Value::Null),
        _ => (404, json!({"error": "not found"})),
    }
}

/// Starts the fake Cloud on a free port of 127.0.0.1 and returns its state, shared with the thread that serves it; while `slow` is set it waits 3 s before each answer.
fn cloud() -> Arc<Mutex<Cloud>> {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let c = Arc::new(Mutex::new(Cloud { base: format!("http://127.0.0.1:{}", l.local_addr().unwrap().port()), name: "Ana".into(), creators: "members".into(), ..Cloud::default() }));
    let g = c.clone();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let mut s = s.unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut first = String::new();
            r.read_line(&mut first).unwrap();
            let (mut auth, mut ctype, mut len) = (String::new(), String::new(), 0usize);
            loop {
                let mut h = String::new();
                r.read_line(&mut h).unwrap();
                let h = h.trim_end();
                if h.is_empty() {
                    break;
                }
                let (k, v) = h.split_once(':').unwrap();
                match k.trim().to_lowercase().as_str() {
                    "authorization" => auth = v.trim().to_string(),
                    "content-type" => ctype = v.trim().to_string(),
                    "content-length" => len = v.trim().parse().unwrap(),
                    _ => {}
                }
            }
            let mut body = vec![0; len];
            r.read_exact(&mut body).unwrap();
            let mut parts = first.split(' ');
            let (m, path) = (parts.next().unwrap().to_string(), parts.next().unwrap().to_string());
            if g.lock().unwrap().slow {
                std::thread::sleep(Duration::from_secs(3));
            }
            let (code, v) = answer(&mut g.lock().unwrap(), &m, &path, &auth, &ctype, &body);
            let b = if code == 204 { String::new() } else { v.to_string() };
            let _ = write!(s, "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}", b.len());
        }
    });
    c
}

/// Saves on data root `home` a login of this machine to the Cloud at `url` whose access token is `TOKEN` and does not expire.
fn sign_in(home: &Path, url: &str) {
    std::fs::create_dir_all(home).unwrap();
    let v = json!({"url": url, "client_id": "c1", "token_endpoint": format!("{url}/oauth/token"), "access_token": TOKEN, "refresh_token": "ab_ort_panel1", "expires_at": 4_102_444_800i64});
    std::fs::write(home.join("cloud.json"), v.to_string()).unwrap();
}

struct Page(Child, String);

impl Drop for Page {
    /// Stops the page server.
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Starts `devboard serve --port 0` on data root `home` with the Cloud at `url` and no agent key, and returns it with its address.
fn page(home: &Path, url: &str) -> Page {
    let mut child = Command::new(env!("CARGO_BIN_EXE_devboard"))
        .args(["serve", "--port", "0"])
        .env_remove("DEVBOARD_ROLLOUTS")
        .env_remove("DEVBOARD_CLOUD_BOARDS")
        .env_remove("DEVBOARD_CLOUD_KEY")
        .env_remove("DEVBOARD_EMBEDDED")
        .env("DEVBOARD_HOME", home)
        .env("DEVBOARD_NOTIFY", "0")
        .env("DEVBOARD_CLOUD_URL", url)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();
    let port = line.split("127.0.0.1:").nth(1).unwrap().split('/').next().unwrap().to_string();
    Page(child, format!("http://127.0.0.1:{port}"))
}

/// Sends `method` to `path` of page server `p` as the page does (with `X-Board: 1` unless `board` is false, and `body` with Content-Type `ctype`), and returns (status, raw body), failing the test when a token of the login reaches the page.
fn ask(p: &Page, method: &str, path: &str, ctype: &str, body: &[u8], board: bool) -> (u16, String) {
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    let url = format!("{}{path}", p.1);
    let x = if board { "1" } else { "0" };
    let mut r = match method {
        "GET" => agent.get(&url).call(),
        "DELETE" => agent.delete(&url).header("X-Board", x).call(),
        "PUT" => agent.put(&url).header("X-Board", x).header("Content-Type", ctype).send(body),
        _ => agent.post(&url).header("X-Board", x).header("Content-Type", ctype).send(body),
    }
    .unwrap();
    let text = r.body_mut().read_to_string().unwrap_or_default();
    assert!(!text.contains("ab_oat") && !text.contains("ab_ort"), "a token reached the page: {text}");
    (r.status().as_u16(), text)
}

/// Returns the status and JSON answer of `GET path` on page server `p`.
fn read(p: &Page, path: &str) -> (u16, Value) {
    let (code, text) = ask(p, "GET", path, "", b"", true);
    (code, serde_json::from_str(&text).unwrap_or(Value::Null))
}

/// Returns whether `check` turns true within `secs` seconds, checking every 50 ms.
fn until(secs: f64, mut check: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs_f64(secs);
    while Instant::now() < end {
        if check() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    check()
}

#[test]
fn a_panel_read_answers_at_once_from_the_local_copy() {
    let t = tempfile::tempdir().unwrap();
    let c = cloud();
    let url = c.lock().unwrap().base.clone();
    sign_in(t.path(), &url);
    let p = page(t.path(), &url);
    let (code, first) = read(&p, "/api/cloud/api/me");
    assert!(code == 200 || (code == 503 && first["signed"] == true && first["pending"] == true), "{code} {first}");
    assert!(until(3.0, || read(&p, "/api/cloud/api/me").1["user"]["name"] == "Ana"));
    let seen = c.lock().unwrap().seen.iter().find(|(w, ..)| w == "GET /cloud/api/me").map(|(_, a, ..)| a.clone());
    assert_eq!(seen.as_deref(), Some(format!("Bearer {TOKEN}").as_str()), "the copy is read with the login of the machine");
    c.lock().unwrap().slow = true;
    let at = Instant::now();
    let (code, me) = read(&p, "/api/cloud/api/me");
    assert_eq!((code, me["user"]["email"].as_str()), (200, Some("ana@example.test")));
    assert!(at.elapsed() < Duration::from_millis(800), "a read never waits for the Cloud: {:?}", at.elapsed());
}

#[test]
fn the_copy_follows_the_cloud_every_five_seconds() {
    let t = tempfile::tempdir().unwrap();
    let c = cloud();
    let url = c.lock().unwrap().base.clone();
    sign_in(t.path(), &url);
    let p = page(t.path(), &url);
    read(&p, "/api/cloud/api/me");
    assert!(until(3.0, || read(&p, "/api/cloud/api/me").1["user"]["name"] == "Ana"));
    c.lock().unwrap().name = "Ana Souza".into();
    assert!(until(7.0, || read(&p, "/api/cloud/api/me").1["user"]["name"] == "Ana Souza"), "a change on the Cloud reaches the copy within one period");
    let before = c.lock().unwrap().count("GET /cloud/api/me");
    std::thread::sleep(Duration::from_secs(11));
    let n = c.lock().unwrap().count("GET /cloud/api/me") - before;
    assert!((1..=3).contains(&n), "about one read every 5 s, got {n} in 11 s");
    assert_eq!(c.lock().unwrap().count("GET /cloud/api/space"), 0, "only what the page asked for is kept up to date");
}

#[test]
fn a_failing_cloud_is_asked_less_often_and_the_last_copy_stays() {
    let t = tempfile::tempdir().unwrap();
    let c = cloud();
    let url = c.lock().unwrap().base.clone();
    sign_in(t.path(), &url);
    let p = page(t.path(), &url);
    read(&p, "/api/cloud/api/me");
    assert!(until(3.0, || read(&p, "/api/cloud/api/me").1["user"]["name"] == "Ana"));
    c.lock().unwrap().fail = true;
    let before = c.lock().unwrap().panel().len();
    std::thread::sleep(Duration::from_secs(20));
    let n = c.lock().unwrap().panel().len() - before;
    assert!(n <= 3, "a failing Cloud waits 10, 20, 40 s, up to 60 s, between tries; got {n} requests in 20 s");
    let (code, me) = read(&p, "/api/cloud/api/me");
    assert_eq!((code, me["user"]["name"].as_str()), (200, Some("Ana")), "the last copy is still served");
}

#[test]
fn without_a_login_the_panel_invites_to_connect() {
    let t = tempfile::tempdir().unwrap();
    let c = cloud();
    let url = c.lock().unwrap().base.clone();
    let p = page(t.path(), &url);
    for (m, path) in [("GET", "/api/cloud/api/me"), ("GET", "/api/cloud/api/space"), ("POST", "/api/cloud/api/space")] {
        let (code, text) = ask(&p, m, path, "application/json", br#"{"creators":"admins"}"#, true);
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!((code, &v["signed"]), (401, &json!(false)), "{m} {path}: {text}");
        assert!(v["error"].is_string(), "{text}");
    }
    std::thread::sleep(Duration::from_secs(6));
    assert_eq!(c.lock().unwrap().panel(), Vec::<String>::new(), "nothing reaches the Cloud without a login");
}

#[test]
fn a_panel_write_goes_to_the_cloud_and_refreshes_the_copy() {
    let t = tempfile::tempdir().unwrap();
    let c = cloud();
    let url = c.lock().unwrap().base.clone();
    sign_in(t.path(), &url);
    let p = page(t.path(), &url);
    read(&p, "/api/cloud/api/space");
    assert!(until(3.0, || read(&p, "/api/cloud/api/space").1["creators"] == "members"));
    std::thread::sleep(Duration::from_millis(300));
    let (code, text) = ask(&p, "POST", "/api/cloud/api/space", "application/json", br#"{"creators":"admins"}"#, true);
    assert_eq!(code, 200, "{text}");
    assert_eq!(serde_json::from_str::<Value>(&text).unwrap()["creators"], "admins", "the answer of the Cloud comes back");
    assert!(until(2.0, || read(&p, "/api/cloud/api/space").1["creators"] == "admins"), "the copy is read again right after a write");
    let (code, text) = ask(&p, "POST", "/api/cloud/api/me/photo", "image/png", b"\x89PNG\r\n\x1a\n0000", true);
    assert_eq!(code, 200, "{text}");
    let photo = c.lock().unwrap().seen.iter().rev().find(|(w, ..)| w == "POST /cloud/api/me/photo").cloned().unwrap();
    assert_eq!((photo.1.as_str(), photo.2.as_str(), photo.3), (format!("Bearer {TOKEN}").as_str(), "image/png", 12), "the body and its type go through unchanged");
    assert_eq!(ask(&p, "DELETE", "/api/cloud/api/me/photo", "", b"", true).0, 204);
    assert!(c.lock().unwrap().count("DELETE /cloud/api/me/photo") == 1);
}

#[test]
fn only_the_routes_of_the_panel_go_through() {
    let t = tempfile::tempdir().unwrap();
    let c = cloud();
    let url = c.lock().unwrap().base.clone();
    sign_in(t.path(), &url);
    let p = page(t.path(), &url);
    for (m, path) in [
        ("POST", "/api/cloud/api/login/code"),
        ("POST", "/api/cloud/api/logout"),
        ("POST", "/api/cloud/api/oauth/approve"),
        ("GET", "/api/cloud/api/oauth/client"),
        ("GET", "/api/cloud/api/photo/1"),
        ("PUT", "/api/cloud/api/space"),
        ("DELETE", "/api/cloud/api/space"),
        ("POST", "/api/cloud/api/boards/%2E%2E/invites"),
        ("POST", "/api/cloud/api/keys/1%2F..%2F..%2Flogout/revoke"),
    ] {
        assert_eq!(ask(&p, m, path, "application/json", b"{}", true).0, 404, "{m} {path}");
    }
    assert_eq!(ask(&p, "POST", "/api/cloud/api/space", "application/json", b"{}", false).0, 403, "a write needs X-Board");
    assert_eq!(ask(&p, "DELETE", "/api/cloud/api/me/photo", "", b"", false).0, 403, "a write needs X-Board");
    assert_eq!(ask(&p, "DELETE", "/api/cloud/logout", "", b"", true).0, 501, "only the panel routes take DELETE");
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(c.lock().unwrap().panel(), Vec::<String>::new());
}

#[test]
fn a_board_id_goes_to_the_cloud_encoded() {
    let t = tempfile::tempdir().unwrap();
    let c = cloud();
    let url = c.lock().unwrap().base.clone();
    sign_in(t.path(), &url);
    let p = page(t.path(), &url);
    ask(&p, "POST", "/api/cloud/api/boards/a%3Fb%23c/invites", "application/json", br#"{"role":"editor"}"#, true);
    assert_eq!(c.lock().unwrap().panel(), ["POST /cloud/api/boards/a%3Fb%23c/invites"]);
}

#[test]
fn logging_out_forgets_the_copy() {
    let t = tempfile::tempdir().unwrap();
    let c = cloud();
    let url = c.lock().unwrap().base.clone();
    sign_in(t.path(), &url);
    let p = page(t.path(), &url);
    read(&p, "/api/cloud/api/me");
    assert!(until(3.0, || read(&p, "/api/cloud/api/me").1["user"]["name"] == "Ana"));
    assert_eq!(ask(&p, "POST", "/api/cloud/logout", "application/json", b"{}", true).0, 200);
    let (code, v) = read(&p, "/api/cloud/api/me");
    assert_eq!((code, &v["signed"]), (401, &json!(false)), "{v}");
    sign_in(t.path(), &url);
    let (code, v) = read(&p, "/api/cloud/api/me");
    assert!(code == 503 || v["user"]["name"] == "Ana", "an old copy is never served after a logout: {code} {v}");
}

#[test]
fn a_login_without_the_account_scope_asks_to_connect_again_and_is_not_kept() {
    let t = tempfile::tempdir().unwrap();
    let c = cloud();
    let url = c.lock().unwrap().base.clone();
    sign_in(t.path(), &url);
    let p = page(t.path(), &url);
    read(&p, "/api/cloud/api/me");
    assert!(until(3.0, || read(&p, "/api/cloud/api/me").1["user"]["name"] == "Ana"));
    c.lock().unwrap().old = true;
    let again = |v: &Value| v["signed"] == true && v["reconnect"] == true && v["error"].is_string();
    assert!(until(7.0, || {
        let (code, v) = read(&p, "/api/cloud/api/me");
        code == 401 && again(&v)
    }), "a read answers 401 {{signed: true, reconnect: true}} instead of the copy");
    let (code, text) = ask(&p, "POST", "/api/cloud/api/space", "application/json", br#"{"creators":"admins"}"#, true);
    let v: Value = serde_json::from_str(&text).unwrap();
    assert!(code == 401 && again(&v), "a write too: {code} {text}");
    assert_ne!(read(&p, "/api/cloud/api/me").0, 403, "the 403 of the Cloud is never served from the copy");
    c.lock().unwrap().old = false;
    assert!(until(7.0, || read(&p, "/api/cloud/api/me").1["user"]["name"] == "Ana"), "a new login with the scope brings the copy back");
}
