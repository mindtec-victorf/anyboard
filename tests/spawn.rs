use std::io::{Read, Write};
use std::net::TcpStream;
use std::process::Command;

/// Sends one GET to 127.0.0.1:`port` with the matching Host header and returns the raw HTTP answer.
fn get(port: u16, path: &str) -> String {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    write!(s, "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n").unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    out
}

#[test]
fn spawn_serves_on_a_free_port_and_returns() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    let made = Command::new(env!("CARGO_BIN_EXE_devboard")).args(["init", "p", "--title", "Project", "--repo", "."]).current_dir(t.path()).env("DEVBOARD_HOME", &home).env("DEVBOARD_NOTIFY", "0").status().unwrap();
    assert!(made.success());
    let (port, _) = devboard::server::spawn(home).unwrap();
    assert_ne!(port, 0);
    let boards = get(port, "/api/boards");
    assert!(boards.starts_with("HTTP/1.1 200"), "{boards}");
    assert!(boards.contains("\"id\":\"p\""), "{boards}");
    assert!(get(port, "/").contains("<title>AnyBoard</title>"));
}

/// Sends `body` to `path` of the server on `port` with the extra headers `own`; returns the HTTP status and the answer.
fn post(port: u16, path: &str, own: &[(&str, &str)], body: &serde_json::Value) -> (u16, serde_json::Value) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let (body, own) = (body.to_string(), own.iter().map(|(k, v)| format!("{k}: {v}\r\n")).collect::<String>());
    write!(s, "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nX-Board: 1\r\n{own}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    let (head, body) = out.split_once("\r\n\r\n").unwrap();
    (head.split(' ').nth(1).unwrap().parse().unwrap(), serde_json::from_str(body).unwrap_or_default())
}

#[test]
fn only_the_window_of_the_app_gives_the_yes_a_card_waits_for() {
    use serde_json::{json, Value};
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    let dev = |args: &[&str]| Command::new(env!("CARGO_BIN_EXE_devboard")).args(args).args(["--board", "p"]).current_dir(t.path()).env("DEVBOARD_HOME", &home).env("DEVBOARD_NOTIFY", "0").env("DEVBOARD_AGENT", "claude-t").output().unwrap();
    assert!(Command::new(env!("CARGO_BIN_EXE_devboard")).args(["init", "p", "--title", "P", "--repo", "."]).current_dir(t.path()).env("DEVBOARD_HOME", &home).status().unwrap().success());
    for id in ["1", "2"] {
        assert!(dev(&["add", id, "--title", id]).status.success() && dev(&["set", id, "--item", "a"]).status.success());
    }
    assert!(dev(&["column", "todo", "--approval"]).status.success());
    assert!(dev(&["approve", "2", "--quote", "go", "--covers", "all"]).status.success());
    let (port, window) = devboard::server::spawn(home.clone()).unwrap();
    let read = |path: &str| -> Value { serde_json::from_str(get(port, path).split_once("\r\n\r\n").unwrap().1).unwrap() };
    let config = read("/api/config");
    assert!(!config.to_string().contains(&window) && !get(port, "/").contains(&window), "no route gives the key of the window");
    let key = config["key"].as_str().unwrap().to_string();
    let send = |own: &str, op: Value| post(port, "/api/ops", &[("X-Board-Key", &key), ("X-Board-Window", own)], &json!({"board": "p", "ops": [op]}));
    let etag = read("/api/b/p/cards/1")["approval_request"]["etag"].clone();
    let ops = [
        json!({"op": "approve", "card": "1", "yes": true, "etag": etag}),
        json!({"op": "reply", "card": "2", "n": 1, "text": "Yes"}),
        json!({"op": "set", "card": "1", "changes": {"started": true}}),
        json!({"op": "move", "card": "1", "status": "doing"}),
        json!({"op": "column", "key": "todo", "approval": false}),
    ];
    for op in &ops {
        for own in ["", key.as_str()] {
            let (code, r) = send(own, op.clone());
            assert_eq!((code, &r["code"]), (400, &json!("window")), "{op}: {r}");
        }
    }
    for id in ["1", "2"] {
        assert!(!dev(&["claim", id]).status.success());
    }
    for op in &ops[..2] {
        assert_eq!(send(&window, op.clone()).0, 200, "{op}");
    }
    assert!(!dev(&["claim", "2"]).status.success(), "an answer opens nothing");
    let etag = read("/api/b/p/cards/2")["approval_request"]["etag"].clone();
    assert_eq!(send(&window, json!({"op": "approve", "card": "2", "yes": true, "etag": etag})).0, 200);
    for id in ["1", "2"] {
        assert!(dev(&["claim", id]).status.success(), "{id}");
    }
    assert_eq!(send(&window, ops[4].clone()).0, 200);
}
