#![allow(dead_code)]
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

const TOKEN: &str = "s3cret-token-for-tests-0123456789";

struct Srv {
    child: Child,
    port: u16,
    _home: PathBuf,
    _t: tempfile::TempDir,
}

impl Drop for Srv {
    /// Stops the server process.
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Runs the devboard CLI against a data root and asserts it succeeds.
fn dev(home: &Path, args: &[&str]) {
    let st = Command::new(env!("CARGO_BIN_EXE_devboard")).args(args).env_remove("DEVBOARD_ROLLOUTS").env("DEVBOARD_HOME", home).env("DEVBOARD_NOTIFY", "0").status().unwrap();
    assert!(st.success(), "{args:?}");
}

/// Starts `devboard serve --port 0` (with `--behind` when `behind`) with `DEVBOARD_BEHIND_TOKEN` set to TOKEN on a fresh data root holding boards p and q, each with card 1; returns the server.
fn start(behind: bool) -> Srv {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    for b in ["p", "q"] {
        dev(&home, &["init", b, "--title", &b.to_uppercase()]);
        dev(&home, &["add", "1", "--title", "A", "--board", b]);
    }
    let mut args = vec!["serve", "--port", "0"];
    if behind {
        rusqlite::Connection::open(home.join("devboard.db")).unwrap().execute("DELETE FROM meta WHERE key = 'person'", []).unwrap();
        args.push("--behind");
    }
    let mut child = Command::new(env!("CARGO_BIN_EXE_devboard"))
        .args(args)
        .env_remove("DEVBOARD_ROLLOUTS")
        .env_remove("DEVBOARD_AGENT")
        .env("DEVBOARD_HOME", &home)
        .env("DEVBOARD_NOTIFY", "0")
        .env("DEVBOARD_BEHIND_TOKEN", TOKEN)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();
    let port: u16 = line.split("127.0.0.1:").nth(1).unwrap().split('/').next().unwrap().parse().unwrap();
    Srv { child, port, _home: home, _t: t }
}

/// Sends one HTTP/1.1 request with `Connection: close` and returns (status, body as JSON or Null).
fn raw(port: u16, method: &str, path: &str, headers: &[(&str, String)], body: &[u8]) -> (u16, Value) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let mut head = format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\nContent-Length: {}\r\n", body.len());
    for (k, v) in headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    s.write_all(head.as_bytes()).unwrap();
    s.write_all(body).unwrap();
    let mut buf = Vec::new();
    s.read_to_end(&mut buf).unwrap();
    let split = buf.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let status: u16 = String::from_utf8_lossy(&buf[..split]).split(' ').nth(1).unwrap().parse().unwrap();
    let chunked = String::from_utf8_lossy(&buf[..split]).to_lowercase().contains("transfer-encoding: chunked");
    let mut b = buf[split + 4..].to_vec();
    if chunked {
        b = dechunk(&b);
    }
    (status, serde_json::from_slice(&b).unwrap_or(Value::Null))
}

/// Decodes a chunked HTTP body.
fn dechunk(mut b: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let Some(pos) = b.windows(2).position(|w| w == b"\r\n") else { return out };
        let size = usize::from_str_radix(String::from_utf8_lossy(&b[..pos]).trim(), 16).unwrap_or(0);
        if size == 0 {
            return out;
        }
        out.extend_from_slice(&b[pos + 2..pos + 2 + size]);
        b = &b[pos + 4 + size..];
    }
}

/// Returns the headers the Cloud sends: the token, the user, the role on the board and the boards the user may open.
fn who(user: &str, role: &str, boards: &str) -> Vec<(&'static str, String)> {
    vec![
        ("Authorization", format!("Bearer {TOKEN}")),
        ("X-AnyBoard-User", user.into()),
        ("X-AnyBoard-Role", role.into()),
        ("X-AnyBoard-Boards", boards.into()),
        ("X-Board", "1".into()),
        ("Content-Type", "application/json".into()),
    ]
}

/// Sends a request as `user` with `role` on boards `boards`, with an optional JSON body.
fn call(s: &Srv, method: &str, path: &str, user: &str, role: &str, boards: &str, body: Option<Value>) -> (u16, Value) {
    let data = body.map(|b| b.to_string().into_bytes()).unwrap_or_default();
    raw(s.port, method, path, &who(user, role, boards), &data)
}


#[test]
fn config_tells_the_page_it_runs_behind_the_cloud() {
    let s = start(true);
    let (code, v) = call(&s, "GET", "/api/config", "ana", "editor", "p,q", None);
    assert_eq!(code, 200);
    assert_eq!(v["behind"], json!(true));
}

#[test]
fn config_of_the_local_app_carries_no_behind() {
    let s = start(false);
    let (code, v) = raw(s.port, "GET", "/api/config", &[], b"");
    assert_eq!(code, 200);
    assert!(v.get("behind").is_none());
}

#[test]
fn config_carries_the_people_the_cloud_sends() {
    let s = start(true);
    let mut h = who("ana", "editor", "p,q");
    h.push(("X-AnyBoard-People", "ana, vitu.nff,,bruno".into()));
    let (code, v) = raw(s.port, "GET", "/api/config", &h, b"");
    assert_eq!(code, 200);
    assert_eq!(v["people"], json!(["ana", "vitu.nff", "bruno"]));
    let (_, v) = call(&s, "GET", "/api/config", "ana", "editor", "p,q", None);
    assert!(v.get("people").is_none());
}

#[test]
fn behind_the_cloud_a_comment_sent_again_is_written_once_and_never_as_another_member() {
    let s = start(true);
    let (_, v) = call(&s, "GET", "/api/config", "ana", "editor", "p,q", None);
    let op = json!({"op": "message", "card": "1", "text": "hi", "eid": "page-1", "person": v["me"]});
    let body = json!({"board": "p", "ops": [op]});
    let send = |user: &str| call(&s, "POST", "/api/ops", user, "editor", "p,q", Some(body.clone()));
    let (code, v) = send("bia");
    assert_eq!((code, v["code"].as_str()), (409, Some("person")), "{v}");
    assert_eq!((send("ana").0, send("ana").0), (200, 200));
    let (_, card) = call(&s, "GET", "/api/b/p/cards/1", "ana", "editor", "p,q", None);
    assert_eq!(card["messages"].as_array().unwrap().len(), 1, "{card}");
}
