use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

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

/// Starts `devboard serve --port 0 --behind` with `DEVBOARD_BEHIND_TOKEN` set to TOKEN on a fresh data root holding boards p and q, each with card 1; returns the server.
fn start() -> Srv {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    for b in ["p", "q"] {
        dev(&home, &["init", b, "--title", &b.to_uppercase()]);
        dev(&home, &["add", "1", "--title", "A", "--board", b]);
    }
    let mut child = Command::new(env!("CARGO_BIN_EXE_devboard"))
        .args(["serve", "--port", "0", "--behind"])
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

/// Returns the etag of card 1 of board `b`, read as an editor.
fn etag(s: &Srv, b: &str) -> String {
    call(s, "GET", &format!("/api/b/{b}/cards/1"), "ana", "editor", "p,q", None).1["etag"].as_str().unwrap().to_string()
}

#[test]
fn refuses_without_the_token() {
    let s = start();
    assert_eq!(raw(s.port, "GET", "/api/b/p", &[], b"").0, 401);
    assert_eq!(raw(s.port, "GET", "/", &[], b"").0, 401);
    let wrong = vec![("Authorization", "Bearer nope".to_string()), ("X-AnyBoard-User", "ana".into()), ("X-AnyBoard-Role", "editor".into()), ("X-AnyBoard-Boards", "p".into())];
    assert_eq!(raw(s.port, "GET", "/api/b/p", &wrong, b"").0, 401);
    assert_eq!(call(&s, "GET", "/api/b/p", "ana", "editor", "p", None).0, 200);
    assert_eq!(call(&s, "GET", "/", "ana", "editor", "p", None).0, 200);
}

#[test]
fn needs_a_user_and_a_known_role() {
    let s = start();
    let mut h = who("ana", "editor", "p");
    h.retain(|(k, _)| *k != "X-AnyBoard-User");
    assert_eq!(raw(s.port, "GET", "/api/b/p", &h, b"").0, 400);
    assert_eq!(call(&s, "GET", "/api/b/p", "ana", "owner", "p", None).0, 400);
}

#[test]
fn shows_only_the_listed_boards() {
    let s = start();
    let (code, boards) = call(&s, "GET", "/api/boards", "ana", "editor", "p", None);
    let ids: Vec<&str> = boards.as_array().unwrap().iter().filter_map(|b| b["id"].as_str()).collect();
    assert_eq!((code, ids), (200, vec!["p"]));
    assert_eq!(call(&s, "GET", "/api/b/q", "ana", "editor", "p", None).0, 404);
    assert_eq!(call(&s, "GET", "/api/b/q/cards/1", "ana", "editor", "p", None).0, 404);
    assert_eq!(call(&s, "GET", "/api/rev?board=q", "ana", "editor", "p", None).0, 404);
    let (_, found) = call(&s, "GET", "/api/search?q=A", "ana", "editor", "p", None);
    assert!(found.as_array().unwrap().iter().all(|f| f["board"] == "p"), "{found}");
    assert_eq!(call(&s, "POST", "/api/b/q/cards/1/message", "ana", "editor", "p", Some(json!({"text": "oi"}))).0, 404);
}

/// Puts card 1 of p and of q on For you: both are for the person, q:1 also carries an open request and a stored attachment.
fn for_you(s: &Srv) {
    for b in ["p", "q"] {
        dev(&s._home, &["set", "1", "--for", "user", "--board", b]);
    }
    dev(&s._home, &["ask", "1", "segredo de q?", "--board", "q", "--by", "codex"]);
    let f = s._t.path().join("q.txt");
    std::fs::write(&f, "so de q").unwrap();
    dev(&s._home, &["attach", "1", f.to_str().unwrap(), "--board", "q"]);
}

/// Returns the card ids of a JSON list (or of its `cards`), each under `key`.
fn ids(v: &Value, key: &str) -> Vec<String> {
    v.get("cards").unwrap_or(v).as_array().unwrap().iter().filter_map(|c| c[key].as_str().map(str::to_string)).collect()
}

#[test]
fn for_you_shows_a_member_only_the_boards_it_may_open() {
    let s = start();
    for_you(&s);
    for boards in ["p", "p,user"] {
        let get = |path: &str| call(&s, "GET", path, "ana", "editor", boards, None);
        let (code, b) = get("/api/b/user");
        assert_eq!((code, ids(&b, "id")), (200, vec!["p:1".to_string()]), "{boards}");
        assert_eq!(get("/api/b/user/requests").1, json!([]), "{boards}");
        assert!(ids(&get("/api/b/user/history?limit=0").1, "card").iter().all(|c| c == "p:1"), "{boards}");
        assert!(ids(&get("/api/b/user/pending").1, "id").iter().all(|c| c == "p:1"), "{boards}");
        for path in ["/api/b/user/cards/q:1", "/api/b/user/cards/q%3A1", "/api/b/user/cards/q:1/files/q.txt", "/api/b/user/cards/zz:1"] {
            let (code, v) = get(path);
            assert_eq!(code, 404, "{boards} {path}");
            assert!(!v.to_string().contains("segredo"), "{v}");
        }
        assert_eq!(get("/api/b/user/cards/p:1").0, 200);
        let (_, rows) = get("/api/boards");
        let row = rows.as_array().unwrap().iter().find(|r| r["id"] == "user").cloned().unwrap();
        assert_eq!((row["cards"].as_i64(), row["requests_open"].as_i64()), (Some(1), Some(0)), "{row}");
    }
    let rev = || call(&s, "GET", "/api/rev?board=user", "ana", "viewer", "p", None).1["rev"].clone();
    let before = rev();
    dev(&s._home, &["note", "1", "so em q", "--board", "q"]);
    assert_eq!(rev(), before);
    dev(&s._home, &["note", "1", "em p", "--board", "p"]);
    assert_ne!(rev(), before);
}

#[test]
fn for_you_still_shows_the_owner_every_board() {
    let s = start();
    for_you(&s);
    let get = |path: &str| call(&s, "GET", path, "dona", "viewer", "p,q,user", None);
    let mut seen = ids(&get("/api/b/user").1, "id");
    seen.sort();
    assert_eq!(seen, vec!["p:1", "q:1"]);
    assert_eq!(ids(&get("/api/b/user/requests").1, "card"), vec!["q:1"]);
    assert_eq!(get("/api/b/user/cards/q:1").1["source_board"], "q");
    assert_eq!(get("/api/b/user/cards/q:1/files/q.txt").0, 200);
}

#[test]
fn for_you_takes_no_writes_from_a_guest() {
    let s = start();
    for_you(&s);
    for card in ["p:1", "q:1"] {
        let e = call(&s, "GET", &format!("/api/b/{}/cards/1", &card[..1]), "dona", "editor", "p,q", None).1["etag"].clone();
        let op = json!({"board": "user", "ops": [{"op": "move", "card": card, "status": "doing", "etag": e}]});
        assert_eq!(call(&s, "POST", "/api/ops", "ana", "editor", "p,user", Some(op)).0, 403, "{card}");
    }
    let order = json!({"board": "user", "ops": [{"op": "user_order", "cards": ["p:1"]}]});
    assert_eq!(call(&s, "POST", "/api/ops", "dona", "editor", "p,q,user", Some(order)).0, 403);
    for path in ["/api/boards/user/archive", "/api/boards/user/group", "/api/b/user/cards/q:1/message"] {
        assert_eq!(call(&s, "POST", path, "ana", "editor", "p,user", Some(json!({"archived": true, "group": "x", "text": "oi"}))).0, 403, "{path}");
    }
    assert_eq!(call(&s, "GET", "/api/b/q/cards/1", "dona", "editor", "p,q", None).1["column"], "todo");
}

#[test]
fn mcp_opens_for_you_only_for_who_sees_every_board() {
    let s = start();
    for_you(&s);
    let (bad, out) = tool(&s, "ana.claude", "viewer", "p,user", "summary", json!({"board": "user"}));
    assert!(bad && out.contains("unknown board user") && !out.contains("q:1"), "{out}");
    let (bad, out) = tool(&s, "ana.claude", "viewer", "p,user", "show", json!({"board": "user", "card": "q:1"}));
    assert!(bad && !out.contains("segredo"), "{out}");
    let (_, list) = tool(&s, "ana.claude", "viewer", "p,user", "boards", json!({}));
    let rows: Value = serde_json::from_str(&list).unwrap();
    let row = rows.as_array().unwrap().iter().find(|r| r["id"] == "user").cloned().unwrap();
    assert_eq!((row["cards"].as_i64(), row["requests_open"].as_i64()), (Some(1), Some(0)), "{row}");
    let (bad, out) = tool(&s, "dona.claude", "viewer", "p,q,user", "summary", json!({"board": "user"}));
    assert!(!bad && out.contains("q:1") && out.contains("p:1"), "{out}");
}

#[test]
fn viewer_reads_and_never_writes() {
    let s = start();
    assert_eq!(call(&s, "GET", "/api/b/p", "vera", "viewer", "p", None).0, 200);
    let e = etag(&s, "p");
    assert_eq!(call(&s, "POST", "/api/b/p/cards/1/move", "vera", "viewer", "p", Some(json!({"etag": e, "status": "doing"}))).0, 403);
    assert_eq!(call(&s, "POST", "/api/b/p/cards/1/message", "vera", "viewer", "p", Some(json!({"text": "oi"}))).0, 403);
    assert_eq!(call(&s, "POST", "/api/ops", "vera", "viewer", "p", Some(json!({"board": "p", "ops": [{"op": "message", "card": "1", "text": "oi"}]}))).0, 403);
}

#[test]
fn commenter_only_leaves_messages_and_replies() {
    let s = start();
    let (code, m) = call(&s, "POST", "/api/b/p/cards/1/message", "carla", "commenter", "p", Some(json!({"text": "olha isso"})));
    assert_eq!((code, m["by"].as_str()), (201, Some("carla")));
    let (code, r) = call(&s, "POST", "/api/b/p/cards/1/reply", "carla", "commenter", "p", Some(json!({"n": 1, "text": "feito"})));
    assert_eq!(code, 200, "{r}");
    let e = etag(&s, "p");
    assert_eq!(call(&s, "POST", "/api/b/p/cards/1/move", "carla", "commenter", "p", Some(json!({"etag": e, "status": "doing"}))).0, 403);
    assert_eq!(call(&s, "POST", "/api/b/p/cards", "carla", "commenter", "p", Some(json!({"id": "2", "title": "B"}))).0, 403);
}

#[test]
fn editor_writes_signed_with_the_user() {
    let s = start();
    let e = etag(&s, "p");
    assert_eq!(call(&s, "POST", "/api/b/p/cards/1/move", "ana", "editor", "p", Some(json!({"etag": e, "status": "doing"}))).0, 200);
    let (code, _) = call(&s, "POST", "/api/ops", "ana", "editor", "p", Some(json!({"board": "p", "by": "someone-else", "ops": [{"op": "add", "card": "2", "title": "B"}]})));
    assert_eq!(code, 200);
    let (_, hist) = call(&s, "GET", "/api/b/p/history?limit=2", "ana", "editor", "p", None);
    let by: Vec<&str> = hist.as_array().unwrap().iter().filter_map(|h| h["by"].as_str()).collect();
    assert_eq!(by, vec!["ana", "ana"], "{hist}");
}

#[test]
fn refuses_what_runs_on_the_server() {
    let s = start();
    assert_eq!(call(&s, "POST", "/api/b/p/cards/1/agent", "ana", "editor", "p", Some(json!({}))).0, 403);
}

/// Calls MCP tool `name` with `args` as `user` with `role` on boards `boards`; returns (isError, text).
fn tool(s: &Srv, user: &str, role: &str, boards: &str, name: &str, args: Value) -> (bool, String) {
    let (code, v) = call(s, "POST", "/mcp", user, role, boards, Some(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": name, "arguments": args}})));
    assert_eq!(code, 200, "{v}");
    (v["result"]["isError"].as_bool().unwrap(), v["result"]["content"][0]["text"].as_str().unwrap().to_string())
}

#[test]
fn mcp_runs_as_the_guest() {
    let s = start();
    let (bad, list) = tool(&s, "ana.claude", "viewer", "p", "boards", json!({}));
    assert!(!bad && list.contains("\"id\":\"p\"") && !list.contains("\"id\":\"q\""), "{list}");
    assert!(tool(&s, "ana.claude", "viewer", "p", "summary", json!({"board": "q"})).0);
    assert!(!tool(&s, "ana.claude", "viewer", "p", "summary", json!({"board": "p"})).0);
    assert!(tool(&s, "ana.claude", "viewer", "p", "search", json!({"query": "A"})).0);
    assert!(tool(&s, "ana.claude", "editor", "p", "search", json!({"query": "board:q A", "board": "p"})).0);
    assert!(tool(&s, "ana.claude", "editor", "p", "create_board", json!({"board": "z", "title": "Z"})).0);
    assert!(tool(&s, "ana.claude", "viewer", "p", "claim", json!({"board": "p", "card": 1})).0);
    for (name, args) in [("archive", json!({"board": "p", "card": 1})), ("restore", json!({"board": "p", "card": 1})), ("import", json!({"board": "p", "data": {"cards": [{"title": "X"}]}}))] {
        assert!(tool(&s, "ana.claude", "commenter", "p", name, args).0, "{name}");
    }
    assert!(tool(&s, "ana.claude", "commenter", "p", "update", json!({"board": "p", "ops": [{"op": "note", "card": "1", "text": "x"}]})).0);
    assert!(!tool(&s, "ana.claude", "commenter", "p", "ask", json!({"board": "p", "card": 1, "text": "pode?"})).0);
    let (bad, out) = tool(&s, "ana.claude", "editor", "p", "update", json!({"board": "p", "by": "outro", "ops": [{"op": "note", "card": "1", "text": "via mcp"}]}));
    assert!(!bad, "{out}");
    let (_, hist) = call(&s, "GET", "/api/b/p/history?limit=1", "ana", "editor", "p", None);
    assert_eq!(hist[0]["by"], "ana.claude", "{hist}");
}

#[test]
fn mcp_creates_the_board_the_gateway_listed() {
    let s = start();
    let new = json!({"board": "z", "title": "Z"});
    assert!(tool(&s, "ana.claude", "viewer", "p,z", "create_board", new.clone()).0);
    assert!(tool(&s, "ana.claude", "editor", "p,z", "create_board", json!({"board": "z", "title": "Z", "repo": ["/srv"]})).0);
    let (bad, out) = tool(&s, "ana.claude", "editor", "p,z", "create_board", new.clone());
    assert!(!bad, "{out}");
    let (bad, out) = tool(&s, "ana.claude", "editor", "p,z", "update", json!({"board": "z", "ops": [{"op": "add", "card": "1", "title": "A"}]}));
    assert!(!bad, "{out}");
    assert!(tool(&s, "ana.claude", "editor", "p,z", "create_board", new).0);
}

#[test]
fn mcp_batch_runs_calls_in_order_on_the_board_of_the_batch() {
    let s = start();
    let add = |card: &str, title: &str| json!({"tool": "update", "arguments": {"ops": [{"op": "add", "card": card, "title": title}]}});
    let calls = json!([add("2", "Bravo"), {"tool": "summary", "arguments": {"board": "q"}}]);
    let (bad, out) = tool(&s, "ana.claude", "editor", "p", "batch", json!({"board": "p", "calls": calls}));
    assert!(!bad && out.contains("[2] summary") && out.contains("Bravo"), "{out}");
    let (bad, out) = tool(&s, "ana.claude", "editor", "p", "batch", json!({"board": "p", "calls": [{"tool": "verify", "arguments": {"card": 1}}, add("3", "Charlie")]}));
    assert!(bad && out.contains("your own machine") && out.contains("stopped: 1 call(s) not run"), "{out}");
    assert!(!tool(&s, "ana.claude", "editor", "p", "summary", json!({"board": "p"})).1.contains("Charlie"));
    assert!(tool(&s, "ana.claude", "viewer", "p", "batch", json!({"board": "p", "calls": [add("3", "Charlie")]})).0);
    assert!(tool(&s, "ana.claude", "editor", "p", "batch", json!({"calls": [{"tool": "boards"}]})).0);
    for inner in ["batch", "create_board"] {
        assert!(tool(&s, "ana.claude", "editor", "p", "batch", json!({"board": "p", "calls": [{"tool": inner}]})).0, "{inner}");
    }
}

#[test]
fn mcp_runs_no_command_for_a_remote_caller() {
    let s = start();
    let marker = s._t.path().join("ran");
    let ops = json!([{"op": "add", "card": "2", "title": "B", "fields": {"refs": [format!("check:mkdir {}", marker.display())]}}]);
    let (bad, out) = tool(&s, "ana.claude", "editor", "p", "update", json!({"board": "p", "ops": ops}));
    assert!(!bad, "{out}");
    let (bad, out) = tool(&s, "ana.claude", "editor", "p", "verify", json!({"board": "p", "card": 2}));
    assert!(bad && out.contains("your own machine"), "{out}");
    assert!(!marker.exists());
}

#[test]
fn serves_only_the_files_it_stored() {
    let s = start();
    let secret = s._t.path().join("secret.txt");
    std::fs::write(&secret, "server secret").unwrap();
    dev(&s._home, &["attach", "1", secret.to_str().unwrap(), "--link", "--board", "p"]);
    dev(&s._home, &["attach", "1", secret.to_str().unwrap(), "--board", "q"]);
    assert_eq!(call(&s, "GET", "/api/b/p/cards/1/files/secret.txt", "ana", "editor", "p,q", None).0, 404);
    assert_eq!(call(&s, "GET", "/api/b/q/cards/1/files/secret.txt", "ana", "editor", "p,q", None).0, 200);
}

#[test]
fn a_sync_push_brings_no_path_and_no_link_to_a_hidden_board() {
    let s = start();
    let attach = |name: &str, mode: &str| json!({"ts": "2026-01-01T00:00:00-03:00", "by": "ana", "kind": "attach", "name": name, "mode": mode, "path": "/etc/hostname", "size": 1, "sha1": ""}).to_string();
    let (_, mine) = call(&s, "GET", "/api/sync/p?since=0", "ana", "editor", "p", None);
    let mut board = mine["board"].clone();
    board["links"] = json!(["q:1"]);
    let renamed = json!({"ts": "2026-01-01T00:00:01-03:00", "by": "ana", "kind": "board"}).to_string();
    let push = json!({"since": 0, "board": board, "board_events": [renamed], "cards": [{"id": "1", "events": [attach("linked.txt", "link"), attach("../../../escaped.txt", "copy")]}]});
    let (code, v) = call(&s, "POST", "/api/sync/p", "ana", "editor", "p", Some(push));
    assert_eq!(code, 200, "{v}");
    let (_, card) = call(&s, "GET", "/api/b/p/cards/1", "ana", "editor", "p", None);
    assert!(!card.to_string().contains("linked.txt") && !card.to_string().contains("escaped.txt"), "{card}");
    let (_, b) = call(&s, "GET", "/api/b/p", "ana", "editor", "p", None);
    assert!(!b.to_string().contains("q:1"), "{b}");
}

#[test]
fn live_events_skip_other_boards() {
    let s = start();
    dev(&s._home, &["note", "1", "nota em q", "--board", "q"]);
    dev(&s._home, &["note", "1", "nota em p", "--board", "p"]);
    let mut c = TcpStream::connect(("127.0.0.1", s.port)).unwrap();
    let mut head = format!("GET /api/events?since=0 HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n", s.port);
    for (k, v) in who("ana", "viewer", "p") {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    c.write_all(head.as_bytes()).unwrap();
    c.set_read_timeout(Some(Duration::from_millis(1500))).unwrap();
    let mut got = Vec::new();
    let mut buf = [0u8; 4096];
    while let Ok(n) = c.read(&mut buf) {
        if n == 0 {
            break;
        }
        got.extend_from_slice(&buf[..n]);
    }
    let text = String::from_utf8_lossy(&got);
    assert!(text.contains("\"board\":\"p\""), "{text}");
    assert!(!text.contains("\"board\":\"q\""), "{text}");
}

#[test]
fn will_not_start_without_a_token() {
    let t = tempfile::tempdir().unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_devboard"))
        .args(["serve", "--port", "0", "--behind"])
        .env("DEVBOARD_HOME", t.path().join("home"))
        .env_remove("DEVBOARD_BEHIND_TOKEN")
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("DEVBOARD_BEHIND_TOKEN"), "{}", String::from_utf8_lossy(&out.stderr));
}
