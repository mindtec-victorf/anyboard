use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::{Command, Output};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Fake {
    base: String,
    redirect: String,
    challenge: String,
    access: String,
    refresh: String,
    issued: u32,
    refreshes: u32,
    answer: &'static str,
    reject_access: bool,
    drop_answer: bool,
    seen: Vec<String>,
}

/// Returns the pairs of a query string or form body, decoding `+` and `%XX`.
fn pairs(q: &str) -> Vec<(String, String)> {
    let dec = |s: &str| {
        let s = s.replace('+', " ");
        let b = s.as_bytes();
        let (mut out, mut i) = (Vec::new(), 0);
        while i < b.len() {
            if b[i] == b'%' {
                out.push(u8::from_str_radix(&s[i + 1..i + 3], 16).unwrap());
                i += 3;
            } else {
                out.push(b[i]);
                i += 1;
            }
        }
        String::from_utf8(out).unwrap()
    };
    q.split('&').filter(|p| !p.is_empty()).map(|p| p.split_once('=').unwrap_or((p, ""))).map(|(k, v)| (dec(k), dec(v))).collect()
}

/// Returns the value of `k` in `p`, or an empty string.
fn val(p: &[(String, String)], k: &str) -> String {
    p.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone()).unwrap_or_default()
}

/// Reads one HTTP request from `s` and returns (method, target, the Authorization header, body).
fn read_req(s: &mut TcpStream) -> (String, String, String, String) {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let head_end = loop {
        let n = s.read(&mut chunk).unwrap();
        buf.extend_from_slice(&chunk[..n]);
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        assert!(n > 0, "request ended early");
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
    let header = |name: &str| head.lines().find_map(|l| l.split_once(':').filter(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.trim().to_string())).unwrap_or_default();
    let len: usize = header("content-length").parse().unwrap_or(0);
    while buf.len() < head_end + len {
        let n = s.read(&mut chunk).unwrap();
        buf.extend_from_slice(&chunk[..n]);
    }
    let mut first = head.lines().next().unwrap().split_whitespace();
    let (m, t) = (first.next().unwrap().to_string(), first.next().unwrap().to_string());
    (m, t, header("authorization"), String::from_utf8_lossy(&buf[head_end..head_end + len]).to_string())
}

/// Gives a new access and refresh token pair and returns the OAuth token answer.
fn issue(f: &mut Fake) -> Value {
    f.issued += 1;
    f.access = format!("ab_oat_{}", f.issued);
    f.refresh = format!("ab_ort_{}", f.issued);
    json!({"access_token": f.access, "token_type": "Bearer", "expires_in": 3600, "refresh_token": f.refresh})
}

/// Answers one request like the Cloud's OAuth server, `/api/me` (the account of the current access token, with a field the page must not get) and `/api/sync`: discovery, registration (client `c1`), authorize (redirects with code `k1`, the state echoed unless `answer` says otherwise), token (the code with the S256 verifier and the same redirect, or the current refresh token, rotated on use) and sync (200 only with the current access token).
fn answer(f: &mut Fake, m: &str, t: &str, auth: &str, body: &str) -> (u16, String, Value) {
    let (path, q) = t.split_once('?').unwrap_or((t, ""));
    match (m, path) {
        ("GET", "/.well-known/oauth-authorization-server") => {
            let b = &f.base;
            (200, String::new(), json!({"issuer": b, "authorization_endpoint": format!("{b}/oauth/authorize"), "token_endpoint": format!("{b}/oauth/token"), "registration_endpoint": format!("{b}/oauth/register")}))
        }
        ("POST", "/oauth/register") => {
            let v: Value = serde_json::from_str(body).unwrap();
            f.redirect = v["redirect_uris"][0].as_str().unwrap().to_string();
            assert!(f.redirect.starts_with("http://127.0.0.1:") && f.redirect.ends_with("/callback"), "{}", f.redirect);
            assert_eq!(v["token_endpoint_auth_method"], "none");
            (201, String::new(), json!({"client_id": "c1", "redirect_uris": v["redirect_uris"]}))
        }
        ("GET", "/oauth/authorize") => {
            let p = pairs(q);
            assert_eq!((val(&p, "response_type"), val(&p, "client_id"), val(&p, "code_challenge_method")), ("code".into(), "c1".into(), "S256".into()));
            assert_eq!(val(&p, "redirect_uri"), f.redirect);
            f.challenge = val(&p, "code_challenge");
            let state = val(&p, "state");
            assert!(state.len() >= 20, "state too short: {state}");
            let to = match f.answer {
                "bad_state" => format!("{}?code=k1&state=forged", f.redirect),
                "denied" => format!("{}?error=access_denied&error_description=no+thanks&state={state}", f.redirect),
                _ => format!("{}?code=k1&state={state}", f.redirect),
            };
            (302, to, json!({}))
        }
        ("POST", "/oauth/token") => {
            let p = pairs(body);
            if val(&p, "client_id") != "c1" {
                return (401, String::new(), json!({"error": "invalid_client"}));
            }
            match val(&p, "grant_type").as_str() {
                "authorization_code" => {
                    let proof = URL_SAFE_NO_PAD.encode(Sha256::digest(val(&p, "code_verifier").as_bytes()));
                    if val(&p, "code") != "k1" || proof != f.challenge || val(&p, "redirect_uri") != f.redirect {
                        return (400, String::new(), json!({"error": "invalid_grant"}));
                    }
                    (200, String::new(), issue(f))
                }
                "refresh_token" if val(&p, "refresh_token") == f.refresh => {
                    f.refreshes += 1;
                    f.reject_access = false;
                    (200, String::new(), issue(f))
                }
                _ => (400, String::new(), json!({"error": "invalid_grant"})),
            }
        }
        ("POST", "/oauth/revoke") => {
            f.seen.push(path.to_string());
            (200, String::new(), json!({}))
        }
        ("GET", "/api/me") => {
            if auth != format!("Bearer {}", f.access) {
                return (401, String::new(), json!({"error": "invalid_token"}));
            }
            (200, String::new(), json!({"name": "Ana Souza", "email": "ana@x.com", "photo": "data:image/png;base64,iVBORw0KGgo=", "spaces": [{"id": 1}]}))
        }
        ("POST", p) if p.starts_with("/api/sync/") => {
            f.seen.push(auth.to_string());
            if f.reject_access || auth != format!("Bearer {}", f.access) {
                return (401, String::new(), json!({"error": "invalid_token"}));
            }
            (200, String::new(), json!({"seq": 0, "cards": []}))
        }
        _ => (404, String::new(), json!({"error": "not found"})),
    }
}

/// Starts the fake Cloud on a free port of 127.0.0.1 and returns its state, shared with the thread that serves it.
fn fake() -> Arc<Mutex<Fake>> {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let f = Arc::new(Mutex::new(Fake { base: format!("http://127.0.0.1:{}", l.local_addr().unwrap().port()), ..Fake::default() }));
    let g = f.clone();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let mut s = s.unwrap();
            let (m, t, auth, body) = read_req(&mut s);
            let (code, location, v) = answer(&mut g.lock().unwrap(), &m, &t, &auth, &body);
            if t == "/oauth/token" && std::mem::take(&mut g.lock().unwrap().drop_answer) {
                continue;
            }
            let b = v.to_string();
            let loc = if location.is_empty() { String::new() } else { format!("Location: {location}\r\n") };
            let _ = write!(s, "HTTP/1.1 {code} X\r\n{loc}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}", b.len());
        }
    });
    f
}

/// Plays the browser: opens the loopback start address `start` from another thread and follows the redirects through the fake consent page back to the loopback callback.
fn browser(start: &str) {
    let start = start.to_string();
    std::thread::spawn(move || {
        let _ = ureq::get(&start).call();
    });
}

/// Signs in to fake Cloud `f` on data root `home` and returns the result.
fn login(home: &Path, f: &Arc<Mutex<Fake>>) -> devboard::error::Result<()> {
    let base = f.lock().unwrap().base.clone();
    devboard::login::login(home, &base, &browser)
}

/// Returns the saved login file of `home` as JSON.
fn saved(home: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(home.join("cloud.json")).unwrap()).unwrap()
}

/// Runs the devboard CLI on data root `home` with `DEVBOARD_CLOUD_URL` set to `url` and no agent key.
fn dev(home: &Path, url: &str, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_devboard"))
        .args(args)
        .env_remove("DEVBOARD_ROLLOUTS")
        .env_remove("DEVBOARD_CLOUD_BOARDS")
        .env_remove("DEVBOARD_CLOUD_KEY")
        .env("DEVBOARD_HOME", home)
        .env("DEVBOARD_NOTIFY", "0")
        .env("DEVBOARD_CLOUD_URL", url)
        .output()
        .unwrap()
}

/// Returns stdout and stderr of a CLI run as one string.
fn text(o: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

/// Sets the saved access token of `home` to expire now.
fn expire(home: &Path) {
    let mut v = saved(home);
    v["expires_at"] = json!(0);
    std::fs::write(home.join("cloud.json"), v.to_string()).unwrap();
}

#[test]
fn pkce_challenge_is_the_s256_of_the_verifier() {
    assert_eq!(devboard::login::challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
    let (a, b) = (devboard::login::verifier().unwrap(), devboard::login::verifier().unwrap());
    assert_ne!(a, b);
    assert_eq!(a.len(), 43);
    assert!(a.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_'), "{a}");
}

#[test]
fn login_trades_the_code_with_the_verifier_and_keeps_the_tokens_private() {
    let t = tempfile::tempdir().unwrap();
    let f = fake();
    login(t.path(), &f).unwrap();
    let v = saved(t.path());
    assert_eq!((v["access_token"].as_str(), v["refresh_token"].as_str(), v["client_id"].as_str()), (Some("ab_oat_1"), Some("ab_ort_1"), Some("c1")));
    assert!(v["expires_at"].as_i64().unwrap() > chrono::Utc::now().timestamp() + 3000);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(t.path().join("cloud.json")).unwrap().permissions().mode() & 0o777, 0o600);
    }
    #[cfg(windows)]
    {
        let sddl = t.path().join("acl.txt");
        assert!(Command::new("icacls").arg(t.path().join("cloud.json")).arg("/save").arg(&sddl).output().unwrap().status.success());
        let raw = std::fs::read(&sddl).unwrap();
        let text = String::from_utf16_lossy(&raw.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>());
        let dacl = text.split("D:").nth(1).unwrap().trim().to_string();
        let who = String::from_utf8_lossy(&Command::new("whoami").args(["/user", "/fo", "csv", "/nh"]).output().unwrap().stdout).to_string();
        let me = who.trim().rsplit(',').next().unwrap().trim_matches('"').to_string();
        assert!(dacl.starts_with('P'), "inherited access left on: {dacl}");
        let is_me = |sid: &str| sid == me || (sid == "LA" && me.ends_with("-500"));
        let aces: Vec<Vec<&str>> = dacl.split('(').skip(1).map(|a| a.trim_end_matches(')').split(';').collect()).collect();
        assert!(aces.iter().all(|a| a[0] == "A" && !a[1].contains("ID") && (is_me(a[5]) || ["SY", "BA"].contains(&a[5]))), "only this user, SYSTEM and Administrators may open it: {dacl}");
        assert!(aces.iter().any(|a| is_me(a[5]) && a[2] == "FA"), "this user lacks full access: {dacl}");
    }
    let url = f.lock().unwrap().base.clone();
    let status = text(&dev(t.path(), &url, &["login", "--status"]));
    assert!(status.contains(&format!("signed in to {url}")) && status.contains("valid until"), "{status}");
    assert!(text(&dev(t.path(), &url, &["logout"])).contains(&format!("signed out of {url}")));
    assert!(!t.path().join("cloud.json").exists());
    assert!(f.lock().unwrap().seen.iter().any(|s| s == "/oauth/revoke"));
    assert!(text(&dev(t.path(), &url, &["login", "--status"])).contains("not signed in"));
}

#[test]
fn login_refuses_an_answer_with_another_state() {
    let t = tempfile::tempdir().unwrap();
    let f = fake();
    f.lock().unwrap().answer = "bad_state";
    let e = login(t.path(), &f).unwrap_err().message();
    assert!(e.contains("state differs"), "{e}");
    assert!(!t.path().join("cloud.json").exists());
    assert_eq!(f.lock().unwrap().issued, 0);
}

#[test]
fn login_reports_a_refused_consent() {
    let t = tempfile::tempdir().unwrap();
    let f = fake();
    f.lock().unwrap().answer = "denied";
    let e = login(t.path(), &f).unwrap_err().message();
    assert!(e.contains("access_denied no thanks"), "{e}");
    assert!(!t.path().join("cloud.json").exists());
}

#[test]
fn login_refuses_a_cloud_without_https() {
    let t = tempfile::tempdir().unwrap();
    let e = devboard::login::login(t.path(), "http://anyboard.example", &|_| panic!("no browser")).unwrap_err().message();
    assert!(e.contains("must be https"), "{e}");
}

#[test]
fn expired_access_is_renewed_once_and_the_rotated_refresh_is_kept() {
    let t = tempfile::tempdir().unwrap();
    let f = fake();
    login(t.path(), &f).unwrap();
    let url = f.lock().unwrap().base.clone();
    assert_eq!(devboard::login::access(t.path(), &url, false).unwrap(), "ab_oat_1");
    assert_eq!(f.lock().unwrap().refreshes, 0);
    expire(t.path());
    assert_eq!(devboard::login::access(t.path(), &url, false).unwrap(), "ab_oat_2");
    assert_eq!(saved(t.path())["refresh_token"], "ab_ort_2");
    assert_eq!(devboard::login::access(t.path(), &url, false).unwrap(), "ab_oat_2");
    assert_eq!(f.lock().unwrap().refreshes, 1);
}

#[test]
fn an_answer_lost_on_the_way_keeps_the_login_for_the_next_try() {
    let t = tempfile::tempdir().unwrap();
    let f = fake();
    login(t.path(), &f).unwrap();
    let url = f.lock().unwrap().base.clone();
    expire(t.path());
    f.lock().unwrap().drop_answer = true;
    let e = devboard::login::access(t.path(), &url, false).unwrap_err().message();
    assert!(e.starts_with("cloud: ") && !e.contains("devboard login"), "{e}");
    assert_eq!(saved(t.path())["refresh_token"], "ab_ort_1");
    f.lock().unwrap().refresh = "ab_ort_1".into();
    assert_eq!(devboard::login::access(t.path(), &url, false).unwrap(), "ab_oat_3");
}

#[test]
fn two_processes_renew_the_login_once() {
    let t = tempfile::tempdir().unwrap();
    let f = fake();
    login(t.path(), &f).unwrap();
    let url = f.lock().unwrap().base.clone();
    assert!(dev(t.path(), &url, &["init", "s", "--title", "Site"]).status.success());
    expire(t.path());
    std::thread::scope(|s| {
        let all: Vec<_> = (0..4).map(|_| s.spawn(|| dev(t.path(), &url, &["sync", "--board", "s"]))).collect();
        for o in all {
            let o = o.join().unwrap();
            assert!(o.status.success(), "{}", text(&o));
        }
    });
    assert_eq!(f.lock().unwrap().refreshes, 1);
}

#[test]
fn a_refused_refresh_asks_to_sign_in_again_and_keeps_the_file() {
    let t = tempfile::tempdir().unwrap();
    let f = fake();
    login(t.path(), &f).unwrap();
    let url = f.lock().unwrap().base.clone();
    f.lock().unwrap().refresh = "ab_ort_revoked".into();
    expire(t.path());
    let e = devboard::login::access(t.path(), &url, false).unwrap_err().message();
    assert!(e.contains("expired or was revoked") && e.contains("devboard login"), "{e}");
    assert_eq!(saved(t.path())["refresh_token"], "ab_ort_1");
    let e = devboard::login::access(t.path(), devboard::login::DEFAULT_CLOUD, false).unwrap_err().message();
    assert!(e.contains(&format!("devboard login --cloud {}", devboard::login::DEFAULT_CLOUD)), "{e}");
    let e = devboard::login::access(t.path(), "https://other.example", false).unwrap_err().message();
    assert!(e.starts_with("https://other.example") && !e.contains("--cloud"), "only the window of the app makes another Cloud trusted: {e}");
}

#[test]
fn sync_signs_with_the_login_and_renews_after_a_401() {
    let t = tempfile::tempdir().unwrap();
    let f = fake();
    login(t.path(), &f).unwrap();
    let url = f.lock().unwrap().base.clone();
    assert!(dev(t.path(), &url, &["init", "s", "--title", "Site"]).status.success());
    f.lock().unwrap().reject_access = true;
    let o = dev(t.path(), &url, &["sync", "--board", "s"]);
    assert!(o.status.success(), "{}", text(&o));
    assert_eq!(f.lock().unwrap().seen, ["Bearer ab_oat_1", "Bearer ab_oat_2"]);
    assert_eq!(saved(t.path())["refresh_token"], "ab_ort_2");
}

#[test]
fn sync_without_key_or_login_asks_to_sign_in() {
    let t = tempfile::tempdir().unwrap();
    let f = fake();
    let url = f.lock().unwrap().base.clone();
    assert!(dev(t.path(), &url, &["init", "s", "--title", "Site"]).status.success());
    let o = dev(t.path(), &url, &["sync", "--board", "s"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(text(&o).contains("not signed in to AnyBoard Cloud: run devboard login"), "{}", text(&o));
    assert!(f.lock().unwrap().seen.is_empty());
}

#[test]
#[ignore = "reaches https://anyboard.ocerne.org"]
fn live_cloud_accepts_the_registration_and_the_consent_request() {
    let t = tempfile::tempdir().unwrap();
    let e = devboard::login::login(t.path(), devboard::login::DEFAULT_CLOUD, &|start| {
        let start = start.to_string();
        std::thread::spawn(move || {
            let agent: ureq::Agent = ureq::Agent::config_builder().max_redirects(0).http_status_as_error(false).build().into();
            let r = agent.get(&start).call().unwrap();
            let consent = r.headers().get("location").unwrap().to_str().unwrap().to_string();
            let r = agent.get(&consent).call().unwrap();
            let to = r.headers().get("location").unwrap().to_str().unwrap().to_string();
            eprintln!("consent {} -> {to}", r.status());
            assert!(to.starts_with("/cloud/#/autorizar/"), "{to}");
            let _ = agent.get(&format!("{}callback?state=forged&code=x", start)).call();
        });
    })
    .unwrap_err()
    .message();
    assert!(e.contains("state differs"), "{e}");
}

struct Page(std::process::Child, u16);

impl Drop for Page {
    /// Stops the page server.
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Starts `devboard serve --port 0` on `home` with the Cloud at `url`, no agent key, curl as the browser and `DEVBOARD_EMBEDDED=1` as the desktop app sets it, so the consent page of the fake Cloud is followed back to the loopback callback.
fn page(home: &Path, url: &str) -> Page {
    page_with(home, url, "curl -s -L", true)
}

/// Starts `devboard serve --port 0` like `page`, with `browser` as `BROWSER` and `DEVBOARD_EMBEDDED=1` only when `embedded`.
fn page_with(home: &Path, url: &str, browser: &str, embedded: bool) -> Page {
    use std::io::BufRead;
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_devboard"));
    cmd.args(["serve", "--port", "0"]).env_remove("DEVBOARD_EMBEDDED");
    if embedded {
        cmd.env("DEVBOARD_EMBEDDED", "1");
    }
    let mut child = cmd
        .env_remove("DEVBOARD_ROLLOUTS")
        .env_remove("DEVBOARD_CLOUD_BOARDS")
        .env_remove("DEVBOARD_CLOUD_KEY")
        .env("DEVBOARD_HOME", home)
        .env("DEVBOARD_NOTIFY", "0")
        .env("DEVBOARD_CLOUD_URL", url)
        .env("BROWSER", browser)
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    std::io::BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();
    let port = line.split("127.0.0.1:").nth(1).unwrap().split('/').next().unwrap().parse().unwrap();
    Page(child, port)
}

/// Sends a request to the page server (POST as the page does, with `X-Board: 1` and the key of the server when `board_header`) and returns (status, raw body).
fn ask(p: &Page, method: &str, path: &str, body: Value, board_header: bool) -> (u16, String) {
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    let url = format!("http://127.0.0.1:{}{path}", p.1);
    let mut r = if method == "GET" {
        agent.get(&url).call()
    } else {
        let mut req = agent.post(&url).header("Content-Type", "application/json");
        if board_header {
            let c: Value = serde_json::from_str(&ask(p, "GET", "/api/config", Value::Null, false).1).unwrap();
            req = req.header("X-Board", "1").header("X-Board-Key", c["key"].as_str().unwrap());
        }
        req.send(body.to_string())
    }
    .unwrap();
    (r.status().as_u16(), r.body_mut().read_to_string().unwrap())
}

/// Returns the Cloud status the page reads.
fn cloud(p: &Page) -> Value {
    let (code, body) = ask(p, "GET", "/api/cloud", Value::Null, false);
    assert_eq!(code, 200, "{body}");
    assert!(!body.contains("ab_oat") && !body.contains("ab_ort"), "a token reached the page: {body}");
    serde_json::from_str(&body).unwrap()
}

#[test]
fn the_page_connects_syncs_a_board_and_disconnects_with_the_login_of_the_cli() {
    let t = tempfile::tempdir().unwrap();
    let f = fake();
    let url = f.lock().unwrap().base.clone();
    assert!(dev(t.path(), &url, &["init", "s", "--title", "Site"]).status.success());
    assert!(dev(t.path(), &url, &["add", "1", "--title", "A", "--board", "s"]).status.success());
    let p = page(t.path(), &url);
    let c = cloud(&p);
    assert_eq!((c["cloud"].as_str(), c["signed"].as_bool(), c["connecting"].as_bool()), (Some(url.as_str()), Some(false), Some(false)));
    assert_eq!(c["boards"], json!([{"id": "s", "title": "Site", "on": false, "pending": 1, "at": 0, "error": null}]));
    assert_eq!(c["account"], Value::Null);
    assert_eq!(ask(&p, "POST", "/api/cloud/login", json!({}), false).0, 403);
    let (code, body) = ask(&p, "POST", "/api/cloud/login", json!({}), true);
    assert_eq!(code, 202, "{body}");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !cloud(&p)["signed"].as_bool().unwrap() {
        assert!(std::time::Instant::now() < deadline, "not signed in: {}", cloud(&p));
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert_eq!(saved(t.path())["access_token"], "ab_oat_1");
    assert_eq!(cloud(&p)["account"], json!({"name": "Ana Souza", "email": "ana@x.com", "photo": "data:image/png;base64,iVBORw0KGgo="}));
    assert!(text(&dev(t.path(), &url, &["login", "--status"])).contains(&format!("signed in to {url}")));
    let (code, body) = ask(&p, "POST", "/api/cloud/boards/s", json!({"on": true}), true);
    assert_eq!(code, 200, "{body}");
    let c: Value = serde_json::from_str(&body).unwrap();
    assert_eq!((c["boards"][0]["on"].as_bool(), c["boards"][0]["pending"].as_i64()), (Some(true), Some(0)));
    assert!(c["boards"][0]["at"].as_i64().unwrap() > 0);
    let seen = f.lock().unwrap().seen.clone();
    assert!(!seen.is_empty() && seen.iter().all(|a| a == "Bearer ab_oat_1"), "{seen:?}");
    assert_eq!(ask(&p, "POST", "/api/cloud/sync", json!({}), true).0, 200);
    assert!(f.lock().unwrap().seen.len() > seen.len());
    assert_eq!(ask(&p, "POST", "/api/cloud/boards/s", json!({"on": "yes"}), true).0, 400);
    assert_eq!(cloud(&ask_off(&p))["boards"][0]["on"], false);
    let (code, body) = ask(&p, "POST", "/api/cloud/logout", json!({}), true);
    assert_eq!(code, 200, "{body}");
    assert_eq!(serde_json::from_str::<Value>(&body).unwrap()["signed"], false);
    assert_eq!(serde_json::from_str::<Value>(&body).unwrap()["account"], Value::Null);
    assert!(!t.path().join("cloud.json").exists());
}

/// Takes board s out of the automatic sync through the page and returns the server.
fn ask_off(p: &Page) -> &Page {
    assert_eq!(ask(p, "POST", "/api/cloud/boards/s", json!({"on": false}), true).0, 200);
    p
}

#[test]
fn a_failed_sign_in_from_the_page_shows_why() {
    let t = tempfile::tempdir().unwrap();
    let f = fake();
    f.lock().unwrap().answer = "denied";
    let url = f.lock().unwrap().base.clone();
    let p = page(t.path(), &url);
    assert_eq!(ask(&p, "POST", "/api/cloud/login", json!({}), true).0, 202);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let c = loop {
        let c = cloud(&p);
        if !c["connecting"].as_bool().unwrap() {
            break c;
        }
        assert!(std::time::Instant::now() < deadline, "still connecting");
        std::thread::sleep(std::time::Duration::from_millis(100));
    };
    assert_eq!(c["signed"], false);
    assert!(c["error"].as_str().unwrap().contains("access_denied"), "{c}");
}

/// Writes an executable script in `dir` that creates `dir/opened` and returns its path, to stand for the browser.
#[cfg(unix)]
fn marker_browser(dir: &Path) -> String {
    use std::os::unix::fs::PermissionsExt;
    let sh = dir.join("browser.sh");
    std::fs::write(&sh, format!("#!/bin/sh\ntouch '{}'\n", dir.join("opened").display())).unwrap();
    std::fs::set_permissions(&sh, std::fs::Permissions::from_mode(0o755)).unwrap();
    sh.display().to_string()
}

/// Starts the sign-in through a page server run with `embedded`, waits for its `start`, and returns the status and whether the marker browser ran.
#[cfg(unix)]
fn start_with(embedded: bool) -> (Value, bool) {
    let t = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    let f = fake();
    let url = f.lock().unwrap().base.clone();
    let p = page_with(t.path(), &url, &marker_browser(b.path()), embedded);
    assert_eq!(ask(&p, "POST", "/api/cloud/login", json!({}), true).0, 202);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let c = loop {
        let c = cloud(&p);
        if c["start"].is_string() {
            break c;
        }
        assert!(std::time::Instant::now() < deadline, "no start: {c}");
        std::thread::sleep(std::time::Duration::from_millis(100));
    };
    std::thread::sleep(std::time::Duration::from_millis(1500));
    (c, b.path().join("opened").exists())
}

#[cfg(unix)]
#[test]
fn the_server_opens_no_browser_for_the_page() {
    let (c, opened) = start_with(false);
    assert_eq!(c["opens"], false, "{c}");
    assert!(!opened, "the server opened a browser");
}

#[cfg(unix)]
#[test]
fn the_app_opens_the_browser_itself() {
    let (c, opened) = start_with(true);
    assert_eq!(c["opens"], true, "{c}");
    assert!(opened, "the app did not open the browser");
}

static LANG: Mutex<()> = Mutex::new(());

/// Signs in to a fake Cloud with `DEVBOARD_LANG` set to `lang` (unset for None) and the browser sending `accept` as Accept-Language, and returns the HTML of the final page the browser got from the loopback `/callback`. Runs one at a time, since the language is process-wide.
fn final_html(lang: Option<&str>, accept: &str) -> String {
    let _one = LANG.lock().unwrap_or_else(|e| e.into_inner());
    match lang {
        Some(l) => std::env::set_var("DEVBOARD_LANG", l),
        None => std::env::remove_var("DEVBOARD_LANG"),
    }
    let t = tempfile::tempdir().unwrap();
    let f = fake();
    let base = f.lock().unwrap().base.clone();
    let html = Arc::new(Mutex::new(String::new()));
    let job: Arc<Mutex<Option<std::thread::JoinHandle<()>>>> = Arc::new(Mutex::new(None));
    let (out, slot, accept) = (html.clone(), job.clone(), accept.to_string());
    let open = move |start: &str| {
        let (start, out, accept) = (start.to_string(), out.clone(), accept.clone());
        *slot.lock().unwrap() = Some(std::thread::spawn(move || {
            let agent: ureq::Agent = ureq::Agent::config_builder().max_redirects(0).max_redirects_will_error(false).http_status_as_error(false).build().into();
            let mut at = start;
            loop {
                let mut r = agent.get(&at).header("Accept-Language", &accept).call().unwrap();
                match r.headers().get("location").and_then(|l| l.to_str().ok()) {
                    Some(next) => at = next.to_string(),
                    None => {
                        *out.lock().unwrap() = r.body_mut().read_to_string().unwrap();
                        return;
                    }
                }
            }
        }));
    };
    devboard::login::login(t.path(), &base, &open).unwrap();
    let handle = job.lock().unwrap().take().unwrap();
    handle.join().unwrap();
    let page = html.lock().unwrap().clone();
    page
}

#[test]
fn the_final_page_speaks_the_language_of_the_person() {
    let pt = final_html(Some("pt-BR"), "en-US");
    assert!(pt.contains("AnyBoard") && pt.contains("Pronto, você entrou") && pt.contains("Voltar ao AnyBoard"), "{pt}");
    assert!(!pt.contains("You can close this tab") && pt.contains("window.close()"), "{pt}");
    assert!(pt.contains("os quadros já podem sincronizar") && pt.contains("prefers-color-scheme:dark"), "{pt}");
    assert!(pt.contains(r#"history.replaceState(null,"",location.pathname)"#), "the code and the state leave the address bar: {pt}");
    let en = final_html(Some("en"), "pt-BR");
    assert!(en.contains("AnyBoard") && en.contains("You are signed in") && en.contains("Back to AnyBoard"), "{en}");
}

#[test]
fn the_final_page_follows_accept_language_without_devboard_lang() {
    let pt = final_html(None, "pt-BR,pt;q=0.9,en;q=0.8");
    assert!(pt.contains("Pronto, você entrou") && !pt.contains("You can close this tab"), "{pt}");
    assert!(final_html(None, "en-US,en;q=0.9").contains("You are signed in"));
}

#[test]
fn the_error_page_has_the_title_failed_to_connect_and_escapes_what_the_cloud_sent() {
    let _one = LANG.lock().unwrap_or_else(|e| e.into_inner());
    std::env::set_var("DEVBOARD_LANG", "pt-BR");
    let t = tempfile::tempdir().unwrap();
    let f = fake();
    f.lock().unwrap().answer = "denied";
    let base = f.lock().unwrap().base.clone();
    let html = Arc::new(Mutex::new(String::new()));
    let out = html.clone();
    let open = move |start: &str| {
        let (start, out) = (start.to_string(), out.clone());
        std::thread::spawn(move || {
            let agent: ureq::Agent = ureq::Agent::config_builder().max_redirects(0).max_redirects_will_error(false).http_status_as_error(false).build().into();
            let mut at = start;
            loop {
                let mut r = agent.get(&at).call().unwrap();
                match r.headers().get("location").and_then(|l| l.to_str().ok()) {
                    Some(next) => at = next.replace("no+thanks", "%3Cb%3Ex%3C%2Fb%3E"),
                    None => {
                        *out.lock().unwrap() = r.body_mut().read_to_string().unwrap();
                        return;
                    }
                }
            }
        });
    };
    assert!(devboard::login::login(t.path(), &base, &open).is_err());
    std::thread::sleep(std::time::Duration::from_millis(300));
    let page = html.lock().unwrap().clone();
    assert!(page.contains("Falha ao conectar") && page.contains("AnyBoard") && !page.contains("<b>x</b>") && page.contains("&lt;b&gt;x&lt;/b&gt;"), "{page}");
    assert!(page.contains("ou rode devboard login") && page.contains("history.replaceState"), "{page}");
}

#[test]
fn canceling_ends_the_wait_without_an_error() {
    let t = tempfile::tempdir().unwrap();
    let f = fake();
    let url = f.lock().unwrap().base.clone();
    let p = page_with(t.path(), &url, "true", false);
    assert_eq!(ask(&p, "POST", "/api/cloud/login", json!({}), true).0, 202);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !cloud(&p)["start"].is_string() {
        assert!(std::time::Instant::now() < deadline, "no start");
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let (code, body) = ask(&p, "POST", "/api/cloud/cancel", json!({}), true);
    assert_eq!(code, 200, "{body}");
    let c: Value = serde_json::from_str(&body).unwrap();
    assert_eq!((c["connecting"].as_bool(), c["signed"].as_bool(), c["error"].is_null()), (Some(false), Some(false), true), "{c}");
    std::thread::sleep(std::time::Duration::from_millis(500));
    let c = cloud(&p);
    assert!(c["connecting"] == false && c["error"].is_null(), "{c}");
}
