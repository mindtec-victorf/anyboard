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

/// Starts `devboard serve --port 0 --behind` with `DEVBOARD_BEHIND_TOKEN` set to TOKEN on a fresh data root holding boards p and q, each with card 1 and without the mark the terminal leaves (see `server::mark_used`); returns the server.
fn start() -> Srv {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    for b in ["p", "q"] {
        dev(&home, &["init", b, "--title", &b.to_uppercase()]);
        dev(&home, &["add", "1", "--title", "A", "--board", b]);
    }
    rusqlite::Connection::open(home.join("devboard.db")).unwrap().execute("DELETE FROM meta WHERE key = 'person'", []).unwrap();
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
        ("X-AnyBoard-Person", user.split('.').next().unwrap_or(user).into()),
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
    let (bad, out) = tool(&s, "ana.claude", "viewer", "p,user", "summary", json!({"board": "user", "all": true}));
    assert!(bad && out.contains("unknown board user") && !out.contains("q:1"), "{out}");
    let (bad, out) = tool(&s, "ana.claude", "viewer", "p,user", "show", json!({"board": "user", "card": "q:1"}));
    assert!(bad && !out.contains("segredo"), "{out}");
    let (_, list) = tool(&s, "ana.claude", "viewer", "p,user", "boards", json!({}));
    let rows: Value = serde_json::from_str(&list).unwrap();
    let row = rows.as_array().unwrap().iter().find(|r| r["id"] == "user").cloned().unwrap();
    assert_eq!((row["cards"].as_i64(), row["requests_open"].as_i64()), (Some(1), Some(0)), "{row}");
    let (bad, out) = tool(&s, "dona.claude", "viewer", "p,q,user", "summary", json!({"board": "user", "all": true}));
    assert!(!bad && out.contains("q:1") && out.contains("p:1"), "{out}");
}

#[test]
fn deep_search_shows_only_the_listed_boards() {
    let s = start();
    dev(&s._home, &["note", "1", "--board", "p", "--by", "ana", "panetone aberto"]);
    dev(&s._home, &["note", "1", "--board", "q", "--by", "bia", "panetone fechado"]);
    for q in ["panetone", "panetone%20board%3Aq", "panetone%20board%3Auser", "fechado"] {
        let (code, found) = call(&s, "GET", &format!("/api/search?q={q}&deep=1"), "ana", "editor", "p", None);
        assert_eq!(code, 200, "{q}: {found}");
        assert!(found.as_array().unwrap().iter().all(|f| f["board"] == "p"), "{q}: {found}");
        assert!(!found.to_string().contains("fechado"), "{q}: {found}");
    }
    let (_, found) = call(&s, "GET", "/api/search?q=panetone&deep=1", "ana", "editor", "p", None);
    assert_eq!(found.as_array().unwrap().len(), 1, "{found}");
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
fn the_board_is_read_only_to_a_viewer_only() {
    let s = start();
    for (role, ro) in [("viewer", true), ("commenter", false), ("editor", false)] {
        assert_eq!(call(&s, "GET", "/api/b/p", "vera", role, "p", None).1["readonly"], json!(ro), "{role}");
    }
}

#[test]
fn commenter_only_leaves_messages_replies_and_reactions() {
    let s = start();
    let (code, m) = call(&s, "POST", "/api/b/p/cards/1/message", "carla", "commenter", "p", Some(json!({"text": "olha isso"})));
    assert_eq!((code, m["by"].as_str()), (201, Some("carla")));
    let (code, r) = call(&s, "POST", "/api/b/p/cards/1/reply", "carla", "commenter", "p", Some(json!({"n": 1, "text": "feito"})));
    assert_eq!(code, 200, "{r}");
    let (code, r) = call(&s, "POST", "/api/ops", "carla", "commenter", "p", Some(json!({"board": "p", "ops": [{"op": "react", "card": "1", "n": 1, "emoji": "👍"}]})));
    assert_eq!(code, 200, "{r}");
    assert_eq!(call(&s, "GET", "/api/b/p/cards/1", "carla", "commenter", "p", None).1["messages"][0]["reactions"], json!([{"emoji": "👍", "by": ["carla"]}]));
    let e = etag(&s, "p");
    assert_eq!(call(&s, "POST", "/api/b/p/cards/1/move", "carla", "commenter", "p", Some(json!({"etag": e, "status": "doing"}))).0, 403);
    assert_eq!(call(&s, "POST", "/api/b/p/cards", "carla", "commenter", "p", Some(json!({"id": "2", "title": "B"}))).0, 403);
}

#[test]
fn editor_writes_signed_with_the_user() {
    let s = start();
    let e = etag(&s, "p");
    assert_eq!(call(&s, "POST", "/api/b/p/cards/1/move", "ana", "editor", "p", Some(json!({"etag": e, "status": "doing"}))).0, 200);
    let (code, _) = call(&s, "POST", "/api/ops", "ana", "editor", "p", Some(json!({"board": "p", "by": "someone-else", "ops": [{"op": "add", "card": "2", "title": "B", "fields": {"assignee": "user"}}]})));
    assert_eq!(code, 200);
    assert_eq!(call(&s, "GET", "/api/b/p/cards/2", "ana", "editor", "p", None).1["assignee"], "user");
    let (_, hist) = call(&s, "GET", "/api/b/p/history?limit=2", "ana", "editor", "p", None);
    let by: Vec<&str> = hist.as_array().unwrap().iter().filter_map(|h| h["by"].as_str()).collect();
    assert_eq!(by, vec!["ana", "ana"], "{hist}");
}

#[test]
fn an_editor_moves_a_for_you_card_through_its_own_board() {
    let s = start();
    for_you(&s);
    let e = etag(&s, "p");
    let op = json!({"board": "p", "ops": [{"op": "move", "card": "1", "status": "doing", "etag": e}]});
    assert_eq!(call(&s, "POST", "/api/ops", "ana", "editor", "p", Some(op)).0, 200);
    assert_eq!(call(&s, "GET", "/api/b/p/cards/1", "ana", "editor", "p", None).1["column"], "doing");
    let e = call(&s, "GET", "/api/b/p/cards/1", "ana", "editor", "p", None).1["etag"].clone();
    let op = json!({"board": "user", "ops": [{"op": "move", "card": "p:1", "status": "done", "etag": e}]});
    assert_eq!(call(&s, "POST", "/api/ops", "ana", "editor", "p,user", Some(op)).0, 403);
}

#[test]
fn only_an_editor_archives_and_restores() {
    let s = start();
    let card = |on: bool| json!({"board": "p", "ops": [{"op": "set", "card": "1", "changes": {"archived": on}}]});
    let col = |on: bool| json!({"board": "p", "ops": [{"op": "column", "key": "todo", "archived": on}]});
    for role in ["viewer", "commenter"] {
        assert_eq!(call(&s, "POST", "/api/ops", "vera", role, "p", Some(card(true))).0, 403, "{role}");
        assert_eq!(call(&s, "POST", "/api/ops", "vera", role, "p", Some(col(false))).0, 403, "{role}");
    }
    assert_eq!(call(&s, "POST", "/api/ops", "ana", "editor", "p", Some(card(true))).0, 200);
    let (_, found) = call(&s, "GET", "/api/search?q=is:archived%20board:p", "vera", "viewer", "p", None);
    assert_eq!(found.as_array().unwrap().len(), 1, "{found}");
    assert_eq!(call(&s, "POST", "/api/ops", "vera", "commenter", "p", Some(card(false))).0, 403);
    assert_eq!(call(&s, "POST", "/api/ops", "ana", "editor", "p", Some(card(false))).0, 200);
    assert_eq!(call(&s, "POST", "/api/ops", "ana", "editor", "p", Some(col(false))).0, 200);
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

/// Calls write tool `name` with `args` as the one step of a `run` on the board `args` names, as `user` with `role` on boards `boards`; returns (isError, text).
fn write(s: &Srv, user: &str, role: &str, boards: &str, name: &str, args: Value) -> (bool, String) {
    tool(s, user, role, boards, "run", json!({"board": args["board"], "steps": [{"tool": name, "arguments": args}]}))
}

#[test]
fn mcp_runs_as_the_guest() {
    let s = start();
    let (bad, list) = tool(&s, "ana.claude", "viewer", "p", "boards", json!({}));
    assert!(!bad && list.contains("\"id\":\"p\"") && !list.contains("\"id\":\"q\""), "{list}");
    assert!(tool(&s, "ana.claude", "viewer", "p", "summary", json!({"board": "q", "all": true})).0);
    assert!(!tool(&s, "ana.claude", "viewer", "p", "summary", json!({"board": "p", "all": true})).0);
    assert!(tool(&s, "ana.claude", "viewer", "p", "search", json!({"query": "A"})).0);
    assert!(tool(&s, "ana.claude", "editor", "p", "search", json!({"query": "board:q A", "board": "p"})).0);
    assert!(tool(&s, "ana.claude", "editor", "p", "create_board", json!({"board": "z", "title": "Z"})).0);
    assert!(write(&s, "ana.claude", "viewer", "p", "claim", json!({"board": "p", "card": 1})).0);
    for (name, args) in [("archive", json!({"board": "p", "card": 1})), ("restore", json!({"board": "p", "card": 1})), ("import", json!({"board": "p", "data": {"cards": [{"title": "X"}]}}))] {
        assert!(write(&s, "ana.claude", "commenter", "p", name, args).0, "{name}");
    }
    assert!(write(&s, "ana.claude", "commenter", "p", "update", json!({"board": "p", "ops": [{"op": "note", "card": "1", "text": "x"}]})).0);
    assert!(!write(&s, "ana.claude", "commenter", "p", "ask", json!({"board": "p", "card": 1, "text": "pode?"})).0);
    let (bad, out) = write(&s, "ana.claude", "editor", "p", "update", json!({"board": "p", "by": "outro", "ops": [{"op": "note", "card": "1", "text": "via mcp"}]}));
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
    let (bad, out) = write(&s, "ana.claude", "editor", "p,z", "update", json!({"board": "z", "ops": [{"op": "add", "card": "1", "title": "A"}]}));
    assert!(!bad, "{out}");
    assert!(tool(&s, "ana.claude", "editor", "p,z", "create_board", new).0);
}

#[test]
fn mcp_run_runs_steps_in_order_on_the_board_of_the_run() {
    let s = start();
    let add = |card: &str, title: &str| json!({"tool": "update", "arguments": {"ops": [{"op": "add", "card": card, "title": title}]}});
    let steps = json!([add("2", "Bravo"), {"tool": "summary", "arguments": {"board": "q", "all": true}}]);
    let (bad, out) = tool(&s, "ana.claude", "editor", "p", "run", json!({"board": "p", "steps": steps}));
    assert!(!bad && out.contains("[1] summary") && out.contains("Bravo"), "{out}");
    let (bad, out) = tool(&s, "ana.claude", "editor", "p", "run", json!({"board": "p", "steps": [{"tool": "verify", "arguments": {"card": 1}}, add("3", "Charlie")]}));
    assert!(bad && out.contains("your own machine") && out.contains("stopped at step 0 (verify): 1 step(s) not run"), "{out}");
    assert!(!tool(&s, "ana.claude", "editor", "p", "summary", json!({"board": "p", "all": true})).1.contains("Charlie"));
    assert!(tool(&s, "ana.claude", "viewer", "p", "run", json!({"board": "p", "steps": [add("3", "Charlie")]})).0);
    assert!(tool(&s, "ana.claude", "editor", "p", "run", json!({"steps": [{"tool": "boards"}]})).0);
    for inner in ["run", "create_board"] {
        assert!(tool(&s, "ana.claude", "editor", "p", "run", json!({"board": "p", "steps": [{"tool": inner}]})).0, "{inner}");
    }
}

/// Checks that a remote caller is checked on every step of `run`: a step its role cannot do is refused after the steps before it ran, a step naming a board it cannot open is refused, and a run on a board it cannot open, or on no board, does not start.
#[test]
fn a_remote_caller_is_checked_on_every_step() {
    let s = start();
    let steps = json!([{"tool": "ask", "arguments": {"card": 1, "text": "pode?"}}, {"tool": "update", "arguments": {"ops": [{"op": "note", "card": "1", "text": "escondido"}]}}]);
    let (bad, out) = tool(&s, "carla.claude", "commenter", "p", "run", json!({"board": "p", "steps": steps}));
    assert!(bad && out.contains("[0] ask") && out.contains("your role cannot do this"), "{out}");
    let (bad, out) = tool(&s, "ana.claude", "editor", "p", "run", json!({"board": "p", "steps": [{"tool": "column_template", "arguments": {"name": "Base", "from": "q"}}]}));
    assert!(bad && out.contains("unknown board q; the boards you can open on this server: p."), "{out}");
    assert!(tool(&s, "ana.claude", "editor", "p", "run", json!({"board": "q", "steps": [{"tool": "summary"}]})).0);
    assert!(tool(&s, "ana.claude", "editor", "p", "run", json!({"steps": [{"tool": "summary", "arguments": {"board": "p", "all": true}}]})).0);
    let (_, hist) = call(&s, "GET", "/api/b/p/history?limit=5", "ana", "editor", "p", None);
    assert!(!hist.to_string().contains("escondido"), "{hist}");
}

#[test]
fn mcp_opens_no_page_for_a_remote_caller() {
    let s = start();
    let refs = |r: &str| json!({"board": "p", "ops": [{"op": "add", "card": "2", "title": "B", "fields": {"refs": [r]}}]});
    assert!(write(&s, "ana.claude", "editor", "p", "update", refs("check:exit 0")).0, "a command is no reference");
    let (bad, out) = write(&s, "ana.claude", "editor", "p", "update", refs("anyfeedback:c/a@http://127.0.0.1:1/x"));
    assert!(!bad, "{out}");
    let (bad, out) = write(&s, "ana.claude", "editor", "p", "verify", json!({"board": "p", "card": 2}));
    assert!(bad && out.contains("your own machine"), "{out}");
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
    let renamed = json!({"ts": "2026-01-01T00:00:01-03:00", "by": "ana", "kind": "links"}).to_string();
    let push = json!({"since": 0, "board": board, "board_events": [renamed], "cards": [{"id": "1", "events": [attach("linked.txt", "link"), attach("../../../escaped.txt", "copy")]}]});
    let (code, v) = call(&s, "POST", "/api/sync/p", "ana", "editor", "p", Some(push));
    assert_eq!(code, 200, "{v}");
    let (_, card) = call(&s, "GET", "/api/b/p/cards/1", "ana", "editor", "p", None);
    assert!(!card.to_string().contains("linked.txt") && !card.to_string().contains("escaped.txt"), "{card}");
    let (_, b) = call(&s, "GET", "/api/b/p", "ana", "editor", "p", None);
    assert!(!b.to_string().contains("q:1"), "{b}");
}

#[test]
fn a_sync_push_keeps_the_owner_links_to_a_hidden_board() {
    let s = start();
    secret_on_q(&s);
    let (_, mine) = call(&s, "GET", "/api/sync/p?since=0", "ana", "editor", "p", None);
    assert!(!mine.to_string().contains("q:2"), "{mine}");
    let renamed = json!({"ts": "2026-01-01T00:00:01-03:00", "by": "ana", "kind": "links"}).to_string();
    let push = json!({"since": 0, "board": mine["board"].clone(), "board_events": [renamed], "cards": []});
    let (code, v) = call(&s, "POST", "/api/sync/p", "ana", "editor", "p", Some(push));
    assert_eq!(code, 200, "{v}");
    assert!(call(&s, "GET", "/api/b/p", "dona", "editor", "p,q", None).1.to_string().contains("q:2"));
    assert!(!call(&s, "GET", "/api/b/p", "ana", "editor", "p", None).1.to_string().contains("q:2"));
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

/// Adds card 2 of q, "Plano de Q", with SEGREDO-Q in its brief, a note, a request to the person, a message to the agents, a claim and a stored attachment, due on a date, and links it on p.
fn secret_on_q(s: &Srv) {
    let h = &s._home;
    dev(h, &["add", "2", "--title", "Plano de Q", "--due", "2027-01-01", "--brief", "SEGREDO-Q no brief", "--board", "q"]);
    dev(h, &["note", "2", "SEGREDO-Q na nota", "--board", "q"]);
    dev(h, &["ask", "2", "SEGREDO-Q pergunta?", "--board", "q", "--by", "codex"]);
    dev(h, &["claim", "2", "--as", "codex", "--note", "SEGREDO-Q no claim", "--sem-checklist", "teste", "--board", "q"]);
    let f = s._t.path().join("segredo-q.txt");
    std::fs::write(&f, "SEGREDO-Q no anexo").unwrap();
    dev(h, &["attach", "2", f.to_str().unwrap(), "--board", "q"]);
    assert_eq!(call(s, "POST", "/api/b/q/cards/2/message", "dona", "editor", "p,q", Some(json!({"text": "SEGREDO-Q para o agente"}))).0, 201);
    dev(h, &["link-card", "q/2", "--board", "p"]);
}

/// Asserts that an answer carries nothing of card q:2: neither SEGREDO-Q, nor its title, nor its attachment.
fn clean(what: &str, text: &str) {
    for leak in ["SEGREDO-Q", "Plano de Q", "segredo-q"] {
        assert!(!text.contains(leak), "{what} leaks {leak}: {text}");
    }
}

#[test]
fn a_conflict_over_links_names_no_hidden_board_to_a_guest() {
    for when in ["2026-01-01T00:00:01-03:00", "2099-01-01T00:00:01-03:00"] {
        let s = start();
        dev(&s._home, &["init", "r", "--title", "R"]);
        dev(&s._home, &["add", "1", "--title", "A", "--board", "r"]);
        secret_on_q(&s);
        dev(&s._home, &["brief", "--set", "da dona", "--board", "p"]);
        let event = |kind: &str| json!({"ts": when, "by": "bia", "kind": kind}).to_string();
        let mut board = call(&s, "GET", "/api/sync/p?since=0", "bia", "editor", "p,r", None).1["board"].clone();
        board["links"] = json!(["r:1"]);
        board["brief"] = json!("da bia");
        let push = json!({"since": 0, "board": board, "board_events": [event("links"), event("brief")], "cards": []});
        let (code, answer) = call(&s, "POST", "/api/sync/p", "bia", "editor", "p,r", Some(push));
        assert_eq!(code, 200, "{answer}");
        let read = |user: &str, role: &str, boards: &str| call(&s, "GET", "/api/sync/p?since=0", user, role, boards, None).1;
        for (who, v) in [("answer", answer), ("same access", read("bia", "editor", "p,r")), ("less access", read("ana", "viewer", "p"))] {
            assert!(!v.to_string().contains("q:2"), "{when} {who}: {v}");
            assert!(v["board_events"].to_string().contains("da bia"), "{when} {who}: the other conflicts still show: {v}");
        }
        assert!(!read("ana", "viewer", "p").to_string().contains("r:1"), "{when}");
        let owner = read("dona", "editor", "p,q,r");
        assert!(owner["board"]["links"].to_string().contains("q:2"), "{when}: {owner}");
        let logged = owner["board_events"].as_array().unwrap().iter().map(|l| serde_json::from_str::<Value>(l.as_str().unwrap()).unwrap()).find(|e| e["fields"]["links"].is_object()).unwrap();
        assert!(logged["fields"]["links"]["kept"].to_string().contains("q:2") && logged["fields"]["links"]["lost"].to_string().contains("q:2"), "{when}: {logged}");
    }
}

/// Returns the number of events of card 2 of q, read by the owner.
fn q2_events(s: &Srv) -> usize {
    call(s, "GET", "/api/b/q/cards/2?events=0", "dona", "editor", "p,q", None).1["events"].as_array().unwrap().len()
}

#[test]
fn a_linked_card_of_a_hidden_board_stays_out_of_every_route() {
    let s = start();
    secret_on_q(&s);
    let before = q2_events(&s);
    let rev = |user: &str, boards: &str| call(&s, "GET", "/api/rev?board=p", user, "viewer", boards, None).1["rev"].clone();
    let (mine, owner) = (rev("ana", "p"), rev("dona", "p,q"));
    for path in [
        "/api/boards", "/api/b/p", "/api/b/p/history?limit=0", "/api/b/p/pending", "/api/b/p/timeline", "/api/b/p/inbox", "/api/b/p/requests",
        "/api/b/p/claims", "/api/b/p/cards/q:2", "/api/b/p/cards/q%3A2?events=0", "/api/b/p/cards/q:2/files/segredo-q.txt", "/api/search?q=SEGREDO-Q",
        "/api/search?q=Plano", "/api/search?q=board:q", "/api/search?q=is:open", "/api/sync/p?since=0", "/api/rev?board=p",
    ] {
        let (code, v) = call(&s, "GET", path, "ana", "editor", "p", None);
        assert!(code == 200 || (400..500).contains(&code), "{path}: {code} {v}");
        clean(path, &v.to_string());
    }
    for path in ["/api/b/p", "/api/b/p/history?limit=0", "/api/sync/p?since=0"] {
        assert!(!call(&s, "GET", path, "ana", "editor", "p", None).1.to_string().contains("q:2"), "{path}");
    }
    let (code, v) = call(&s, "POST", "/api/sync/p", "ana", "editor", "p", Some(json!({"since": 0, "cards": []})));
    assert_eq!(code, 200, "{v}");
    assert!(!v.to_string().contains("q:2"), "{v}");
    clean("POST /api/sync/p", &v.to_string());
    for path in ["/api/b/p/cards/q:2", "/api/b/p/cards/q:2/files/segredo-q.txt"] {
        assert_ne!(call(&s, "GET", path, "ana", "editor", "p", None).0, 200, "{path}");
    }
    let row = call(&s, "GET", "/api/boards", "ana", "editor", "p", None).1.as_array().unwrap().iter().find(|r| r["id"] == "p").cloned().unwrap();
    assert_eq!((row["cards"].as_i64(), row["messages_open"].as_i64(), row["requests_open"].as_i64()), (Some(1), Some(0), Some(0)), "{row}");
    let e = call(&s, "GET", "/api/b/q/cards/2", "dona", "editor", "p,q", None).1["etag"].clone();
    for (path, body) in [
        ("/api/b/p/cards/q:2/message", json!({"text": "oi"})),
        ("/api/b/p/cards/q:2/reply", json!({"n": 1, "text": "oi"})),
        ("/api/b/p/cards/q:2/move", json!({"status": "done", "etag": e})),
        ("/api/b/p/cards/q:2/check", json!({"index": 1, "etag": e})),
        ("/api/b/p/cards/q:2/detach", json!({"name": "segredo-q.txt"})),
        ("/api/b/p/cards/q:2", json!({"changes": {"title": "x"}, "etag": e})),
        ("/api/ops", json!({"board": "p", "ops": [{"op": "note", "card": "q:2", "text": "oi"}]})),
        ("/api/ops", json!({"board": "p", "ops": [{"op": "move", "card": "q:2", "status": "done", "etag": e}]})),
    ] {
        let (code, v) = call(&s, "POST", path, "ana", "editor", "p", Some(body));
        assert!((400..500).contains(&code), "{path}: {code} {v}");
        clean(path, &v.to_string());
    }
    let mut h = who("ana", "editor", "p");
    h.push(("X-Filename", "x.txt".into()));
    let (code, v) = raw(s.port, "POST", "/api/b/p/cards/q:2/files", &h, b"x");
    assert!((400..500).contains(&code), "{code} {v}");
    assert_eq!(q2_events(&s), before);
    dev(&s._home, &["note", "2", "mais em q", "--board", "q"]);
    assert_eq!(rev("ana", "p"), mine);
    assert_ne!(rev("dona", "p,q"), owner);
}

#[test]
fn the_owner_still_sees_the_linked_card() {
    let s = start();
    secret_on_q(&s);
    let get = |path: &str| call(&s, "GET", path, "dona", "viewer", "p,q", None);
    assert!(get("/api/b/p").1.to_string().contains("Plano de Q"));
    assert!(get("/api/b/p/cards/q:2?events=0").1.to_string().contains("SEGREDO-Q na nota"));
    assert_eq!(get("/api/b/p/cards/q:2/files/segredo-q.txt").0, 200);
    assert!(get("/api/b/p/requests").1.to_string().contains("SEGREDO-Q pergunta"));
    assert!(get("/api/b/p/inbox").1.to_string().contains("SEGREDO-Q para o agente"));
    assert!(get("/api/b/p/claims").1.to_string().contains("q:2"));
    assert!(get("/api/sync/p?since=0").1["board"]["links"].to_string().contains("q:2"));
    assert!(get("/api/search?q=Plano").1.to_string().contains("Plano de Q"));
    let (bad, out) = tool(&s, "dona.claude", "viewer", "p,q", "show", json!({"board": "p", "card": "q:2", "events": 0}));
    assert!(!bad && out.contains("SEGREDO-Q na nota"), "{out}");
    let (bad, out) = tool(&s, "dona.claude", "viewer", "p,q", "search", json!({"board": "q", "query": "SEGREDO-Q", "deep": true}));
    assert!(!bad && out.contains("Plano de Q"), "{out}");
}

#[test]
fn mcp_keeps_a_hidden_board_out_of_every_tool() {
    let s = start();
    secret_on_q(&s);
    let before = q2_events(&s);
    let card = json!("q:2");
    let mut calls = vec![
        ("boards", json!({})),
        ("boards", json!({"all": true})),
        ("summary", json!({"board": "p", "all": true})),
        ("show", json!({"board": "p", "card": card, "events": 0})),
        ("inbox", json!({"board": "p"})),
        ("requests", json!({"board": "p"})),
        ("requests", json!({})),
        ("brief", json!({"board": "p"})),
        ("brief", json!({"board": "p", "card": card})),
        ("columns", json!({"board": "p"})),
        ("search", json!({"query": "SEGREDO-Q"})),
        ("search", json!({"query": "SEGREDO-Q board:q", "board": "p"})),
        ("show", json!({"board": "q", "card": 2})),
        ("summary", json!({"board": "q", "all": true})),
        ("where", json!({})),
        ("where", json!({"board": "p"})),
        ("where", json!({"board": "q"})),
        ("list", json!({"board": "p", "what": "todo"})),
        ("list", json!({"board": "p", "what": card})),
        ("list", json!({"board": "q", "what": "todo"})),
        ("show", json!({"board": "p", "card": 2})),
        ("run", json!({"board": "p", "steps": [{"tool": "where"}, {"tool": "list", "arguments": {"what": "todo"}}]})),
        ("run", json!({"board": "p", "steps": [{"tool": "summary"}, {"tool": "show", "arguments": {"card": card}}]})),
        ("run", json!({"board": "p", "steps": [{"tool": "search", "arguments": {"query": "SEGREDO-Q", "deep": true}}, {"tool": "search", "arguments": {"query": "Plano", "deep": true}}, {"tool": "inbox"}, {"tool": "requests"}, {"tool": "columns"}, {"tool": "tags"}, {"tool": "bookmarks"}, {"tool": "boards"}, {"tool": "brief", "arguments": {"card": card}}]})),
    ];
    for deep in [false, true] {
        for q in ["SEGREDO-Q", "Plano", "is:open", "has:files", "for:user", "claimed:codex"] {
            calls.push(("search", json!({"query": q, "board": "p", "deep": deep})));
        }
    }
    for (name, args) in &calls {
        let (_, out) = tool(&s, "ana.claude", "viewer", "p", name, args.clone());
        clean(&format!("{name} {args}"), &out);
    }
    let writes = [
        ("update", json!({"board": "p", "ops": [{"op": "note", "card": card, "text": "oi"}]})),
        ("update", json!({"board": "p", "ops": [{"op": "set", "card": card, "changes": {"status": "done"}}]})),
        ("ask", json!({"board": "p", "card": card, "text": "oi?"})),
        ("reply", json!({"board": "p", "card": card, "n": 1, "text": "oi"})),
        ("diverge", json!({"board": "p", "card": card, "text": "a: b"})),
        ("claim", json!({"board": "p", "card": card, "no_checklist": "x"})),
        ("release", json!({"board": "p", "card": card})),
        ("finish", json!({"board": "p", "card": card, "next": "x"})),
        ("advance", json!({"board": "p", "card": card})),
        ("archive", json!({"board": "p", "card": card})),
        ("restore", json!({"board": "p", "card": card})),
        ("brief", json!({"board": "p", "card": card, "set": "trocado"})),
    ];
    for (name, args) in &writes {
        let (bad, out) = write(&s, "ana.claude", "editor", "p", name, args.clone());
        assert!(bad, "{name} wrote through the link: {out}");
        clean(name, &out);
    }
    assert_eq!(q2_events(&s), before);
}

#[test]
fn will_not_serve_a_folder_used_in_the_terminal() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    dev(&home, &["init", "p", "--title", "P"]);
    let out = Command::new(env!("CARGO_BIN_EXE_devboard")).args(["serve", "--port", "0", "--behind"]).env("DEVBOARD_HOME", &home).env("DEVBOARD_BEHIND_TOKEN", TOKEN).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("DEVBOARD_HOME"), "{}", String::from_utf8_lossy(&out.stderr));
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

#[test]
fn the_cloud_login_of_the_machine_is_not_served_to_guests() {
    let s = start();
    for (m, path) in [("GET", "/api/cloud"), ("POST", "/api/cloud/login"), ("POST", "/api/cloud/logout"), ("POST", "/api/cloud/boards/p")] {
        assert_eq!(call(&s, m, path, "ana", "editor", "p,q", Some(json!({"on": true}))).0, 404, "{m} {path}");
    }
}

/// Reads `/api/events?since=0` for 1.5 s as `user` on boards `boards` and returns what came.
fn sse(s: &Srv, boards: &str) -> String {
    let mut c = TcpStream::connect(("127.0.0.1", s.port)).unwrap();
    let mut head = format!("GET /api/events?since=0 HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n", s.port);
    for (k, v) in who("ana", "editor", boards) {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    c.write_all(format!("{head}\r\n").as_bytes()).unwrap();
    c.set_read_timeout(Some(Duration::from_millis(1500))).unwrap();
    let (mut got, mut buf) = (Vec::new(), [0u8; 4096]);
    while let Ok(n) = c.read(&mut buf) {
        if n == 0 {
            break;
        }
        got.extend_from_slice(&buf[..n]);
    }
    String::from_utf8_lossy(&got).into_owned()
}

#[test]
fn a_related_card_of_a_hidden_board_shows_nothing_of_it() {
    let s = start();
    let secret = s._t.path().join("q.md");
    std::fs::write(&secret, "texto secreto de q\n").unwrap();
    dev(&s._home, &["add", "2", "--title", "Segredo de Q", "--board", "q", "--md-file", secret.to_str().unwrap()]);
    dev(&s._home, &["set", "2", "--next", "proximo passo secreto", "--board", "q"]);
    dev(&s._home, &["relate", "1", "q/2", "--board", "p"]);
    dev(&s._home, &["relate", "2", "p/1", "--board", "q"]);
    let owner = call(&s, "GET", "/api/b/p/cards/1", "dona", "editor", "p,q", None).1;
    assert_eq!(owner["related_cards"][0]["title"], "Segredo de Q", "{owner}");
    assert_eq!(owner["related_cards"][1]["ref"], "q:2", "{owner}");

    let (code, d) = call(&s, "GET", "/api/b/p/cards/1", "ana", "editor", "p", None);
    assert_eq!(code, 200);
    assert_eq!(d["related_cards"], Value::Null);
    let e = d["etag"].as_str().unwrap().to_string();
    let mut seen = vec![d.to_string()];
    for path in ["/api/b/p", "/api/b/p/history?limit=0", "/api/b/p/timeline", "/api/b/p/pending", "/api/b/p/inbox", "/api/b/p/requests", "/api/b/p/claims", "/api/boards", "/api/sync/p?since=0", "/api/rev?board=p", "/api/search?q=Segredo", "/api/search?q=A", "/api/b/q/cards/2", "/api/b/user"] {
        seen.push(call(&s, "GET", path, "ana", "editor", "p", None).1.to_string());
    }
    let ops = json!({"board": "p", "ops": [{"op": "relate", "card": "1", "to": "q/1"}, {"op": "text", "card": "1", "md": "novo", "etag": e}]});
    let (code, wrote) = call(&s, "POST", "/api/ops", "ana", "editor", "p", Some(ops));
    assert_eq!(code, 200, "{wrote}");
    seen.push(wrote.to_string());
    seen.push(call(&s, "GET", "/api/b/p/cards/1", "ana", "editor", "p", None).1.to_string());
    for (name, args) in [("show", json!({"board": "p", "card": "1", "events": 0})), ("summary", json!({"board": "p", "all": true}))] {
        seen.push(tool(&s, "ana.claude", "editor", "p", name, args).1);
    }
    for text in &seen {
        for leak in ["Segredo", "secreto"] {
            assert!(!text.contains(leak), "{leak} in {text}");
        }
    }
    assert!(!sse(&s, "p").contains("\"board\":\"q\""));
    assert!(sse(&s, "p,q").contains("\"board\":\"q\""));
}

#[test]
fn only_an_editor_adds_pins_or_removes_board_links() {
    let s = start();
    let op = |role: &str, o: Value| call(&s, "POST", "/api/ops", "ana", role, "p", Some(json!({"board": "p", "ops": [o]}))).0;
    let add = json!({"op": "bookmark", "url": "https://figma.com/f"});
    for (verb, o) in [("add", add.clone()), ("pin", json!({"op": "bookmark", "url": "https://figma.com/f", "pinned": true})), ("remove", json!({"op": "unbookmark", "url": "https://figma.com/f"}))] {
        assert_eq!(op("viewer", o.clone()), 403, "{verb}");
        assert_eq!(op("commenter", o.clone()), 403, "{verb}");
        assert_eq!(op("editor", o), 200, "{verb}");
    }
    assert_eq!(op("editor", json!({"op": "bookmark", "url": "javascript:alert(1)"})), 400);
    assert_eq!(call(&s, "POST", "/api/ops", "ana", "editor", "p", Some(json!({"board": "q", "ops": [add]}))).0, 404);
    assert_eq!(op("editor", json!({"op": "archive"})), 403);
    assert_eq!(op("editor", json!({"op": "save_board_template", "name": "Base", "cards": "none", "background": false})), 200);
    let other = json!({"board": "q", "ops": [{"op": "save_board_template", "name": "Base", "cards": "none", "background": false}]});
    assert_eq!(call(&s, "POST", "/api/ops", "ana", "editor", "q", Some(other)).0, 400);
    assert!(write(&s, "ana.claude", "commenter", "p", "bookmarks", json!({"board": "p", "add": "https://figma.com/f"})).0);
    assert!(!tool(&s, "ana.claude", "commenter", "p", "bookmarks", json!({"board": "p"})).0);
    let (bad, out) = write(&s, "ana.claude", "editor", "p", "bookmarks", json!({"board": "p", "add": "https://figma.com/f", "pin": true}));
    assert!(!bad && out.contains("https://figma.com/f"), "{out}");
    let (bad, out) = tool(&s, "ana.claude", "editor", "p", "bookmarks", json!({"board": "p"}));
    assert!(!bad && out.contains("* figma.com  https://figma.com/f  [figma]"), "{out}");
}

#[test]
fn only_an_editor_changes_a_tag_color() {
    let s = start();
    let op = json!({"board": "p", "ops": [{"op": "tag_color", "tag": "bug", "color": "#7b61ff"}]});
    assert_eq!(call(&s, "POST", "/api/ops", "vera", "viewer", "p", Some(op.clone())).0, 403);
    assert_eq!(call(&s, "POST", "/api/ops", "carla", "commenter", "p", Some(op.clone())).0, 403);
    assert!(call(&s, "GET", "/api/b/p", "ana", "editor", "p", None).1["board"].get("tag_colors").is_none());
    assert_eq!(call(&s, "POST", "/api/ops", "ana", "editor", "p", Some(op)).0, 200);
    let (_, b) = call(&s, "GET", "/api/b/p", "carla", "commenter", "p", None);
    assert_eq!(b["board"]["tag_colors"], json!({"bug": "#7b61ff"}));
    let (bad, _) = write(&s, "carla.claude", "commenter", "p", "tag", json!({"board": "p", "tag": "bug", "color": ""}));
    assert!(bad);
    let (bad, text) = tool(&s, "carla.claude", "commenter", "p", "tags", json!({"board": "p"}));
    assert!(!bad && text.contains("bug #7b61ff"), "{text}");
}

#[test]
fn only_an_editor_adds_a_column_from_a_template_of_a_board_it_sees() {
    let s = start();
    dev(&s._home, &["template", "Base", "--save", "todo", "--board", "q"]);
    let (_, list) = call(&s, "GET", "/api/templates", "vera", "viewer", "p", None);
    assert_eq!(list, json!([]));
    assert_eq!(call(&s, "GET", "/api/templates", "vera", "viewer", "p,q", None).1[0]["name"], "Base");
    let add = json!({"board": "p", "ops": [{"op": "new_column", "from": {"board": "q", "template": "Base"}}]});
    let save = json!({"board": "p", "ops": [{"op": "save_template", "key": "todo", "name": "Mine"}]});
    for role in ["viewer", "commenter"] {
        assert_eq!(call(&s, "POST", "/api/ops", "vera", role, "p,q", Some(add.clone())).0, 403, "{role}");
        assert_eq!(call(&s, "POST", "/api/ops", "vera", role, "p,q", Some(save.clone())).0, 403, "{role}");
    }
    assert_eq!(call(&s, "POST", "/api/ops", "ana", "editor", "p", Some(add.clone())).0, 404);
    assert_eq!(call(&s, "POST", "/api/ops", "ana", "editor", "p,q", Some(add)).0, 200);
    assert_eq!(call(&s, "POST", "/api/ops", "ana", "editor", "p,q", Some(save)).0, 200);
    let (_, b) = call(&s, "GET", "/api/b/p", "ana", "editor", "p,q", None);
    assert_eq!(b["cards"].as_array().unwrap().len(), 2, "{b}");
    let (bad, list) = tool(&s, "ana.claude", "viewer", "p", "column_templates", json!({}));
    assert!(!bad && list.contains("Mine") && !list.contains("Base"), "{list}");
    let use_q = json!({"board": "p", "name": "Base", "from": "q"});
    assert!(write(&s, "ana.claude", "editor", "p", "column_template", use_q.clone()).0);
    assert!(write(&s, "ana.claude", "commenter", "p,q", "column_template", use_q.clone()).0);
    assert!(!write(&s, "ana.claude", "editor", "p,q", "column_template", use_q).0);
}

#[test]
fn a_guest_neither_sees_nor_uses_a_template_of_a_board_it_cannot_open() {
    let s = start();
    dev(&s._home, &["init", "hidden-q", "--title", "Hidden"]);
    dev(&s._home, &["add", "1", "--title", "Secret", "--board", "hidden-q"]);
    dev(&s._home, &["template", "Base", "--save", "todo", "--board", "hidden-q"]);
    let (bad, list) = tool(&s, "ana.claude", "editor", "p", "column_templates", json!({}));
    assert!(!bad && !list.contains("Base") && !list.contains("hidden-q"), "{list}");
    let (bad, out) = write(&s, "ana.claude", "editor", "p", "column_template", json!({"board": "p", "name": "Base"}));
    assert!(bad && !out.contains("hidden-q"), "{out}");
    let (bad, out) = write(&s, "ana.claude", "editor", "p", "column_template", json!({"board": "p", "name": "Base", "from": "hidden-q"}));
    assert!(bad && out.contains("unknown board"), "{out}");
    let (_, b) = call(&s, "GET", "/api/b/p", "ana", "editor", "p", None);
    assert_eq!(b["cards"].as_array().unwrap().len(), 1, "{b}");
    let (_, list) = call(&s, "GET", "/api/templates", "ana", "editor", "p", None);
    assert_eq!(list, json!([]));
}

#[test]
fn an_editor_saves_a_board_as_a_template_of_the_space_and_a_member_creates_a_board_from_it() {
    let s = start();
    let save = json!({"board": "p", "ops": [{"op": "save_board_template", "name": "Mine", "cards": "titles"}]});
    assert_eq!(call(&s, "POST", "/api/ops", "ana", "editor", "p", Some(save)).0, 200);
    let (code, list) = call(&s, "GET", "/api/board-templates", "bia", "viewer", "p,q", None);
    assert_eq!(code, 200);
    assert_eq!(list[0]["name"], "Mine");
    let make = json!({"id": "z", "title": "Z", "template": "Mine"});
    assert_eq!(call(&s, "POST", "/api/boards", "bia", "editor", "p,q", Some(make)).0, 201);
    assert_eq!(call(&s, "GET", "/api/b/z/cards/1", "bia", "editor", "p,q,z", None).1["title"], "A");
}

#[test]
fn a_guest_neither_lists_nor_uses_a_board_template_saved_from_a_board_it_cannot_open() {
    let s = start();
    let save = json!({"board": "p", "ops": [{"op": "save_board_template", "name": "Mine", "cards": "titles"}]});
    assert_eq!(call(&s, "POST", "/api/ops", "ana", "editor", "p", Some(save)).0, 200);
    assert_eq!(call(&s, "GET", "/api/board-templates", "bia", "editor", "q", None).1, json!([]));
    let make = json!({"id": "z", "title": "Z", "template": "Mine"});
    assert_eq!(call(&s, "POST", "/api/boards", "bia", "editor", "q", Some(make)).0, 404);
    assert_eq!(call(&s, "GET", "/api/board-templates", "ana", "editor", "p", None).1[0]["name"], "Mine");
}

#[test]
fn a_viewer_and_a_commenter_cannot_save_a_board_template_and_a_board_out_of_reach_stays_hidden() {
    let s = start();
    let save = json!({"board": "p", "ops": [{"op": "save_board_template", "name": "Mine"}]});
    assert_eq!(call(&s, "POST", "/api/ops", "vera", "viewer", "p", Some(save.clone())).0, 403);
    assert_eq!(call(&s, "POST", "/api/ops", "cami", "commenter", "p", Some(save.clone())).0, 403);
    assert_eq!(call(&s, "POST", "/api/ops", "ana", "editor", "q", Some(save)).0, 404);
    assert_eq!(call(&s, "GET", "/api/board-templates", "ana", "editor", "p", None).1, json!([]));
}

#[test]
fn a_guest_still_cannot_move_a_card_out_of_its_board() {
    let s = start();
    let out = json!({"board": "p", "ops": [{"op": "move_board", "card": "1", "to": "q"}]});
    assert_eq!(call(&s, "POST", "/api/ops", "ana", "editor", "p,q", Some(out)).0, 403);
}

#[test]
fn a_sync_says_whose_account_sent_each_event() {
    let s = start();
    let note = |n: i64, by: &str| json!({"ts": format!("2026-01-01T00:00:0{n}-03:00"), "by": by, "kind": "note", "note": format!("n{n}"), "eid": format!("cerne:{n}")}).to_string();
    let push = |line: String| json!({"contract": 1, "since": 0, "cards": [{"id": "1", "events": [line]}]});
    for (n, user) in [(1, "ana"), (2, "bia")] {
        let (code, v) = call(&s, "POST", "/api/sync/p", user, "editor", "p", Some(push(note(n, "human"))));
        assert_eq!((code, &v["account"], &v["contract"]), (200, &json!(user), &json!(1)), "{v}");
    }
    call(&s, "POST", "/api/sync/p", "bia", "editor", "p", Some(push(note(1, "human"))));
    let (_, v) = call(&s, "GET", "/api/sync/p?since=0", "caio", "viewer", "p", None);
    let card = v["cards"].as_array().unwrap().iter().find(|c| c["id"] == "1").unwrap().clone();
    let (events, from) = (card["events"].as_array().unwrap(), card["from"].as_array().unwrap());
    assert_eq!(events.len(), from.len());
    let of = |n: i64| events.iter().position(|e| *e == json!(note(n, "human"))).map(|i| from[i].clone());
    assert_eq!((of(1), of(2)), (Some(json!("ana")), Some(json!("bia"))), "a line sent again keeps its first sender: {card}");
    let (code, v) = call(&s, "POST", "/api/sync/p", "ana", "editor", "p", Some(json!({"contract": 2, "since": 0, "cards": [{"id": "1", "events": [note(3, "human")]}]})));
    assert_eq!(code, 409, "{v}");
    assert!(!call(&s, "GET", "/api/sync/p?since=0", "ana", "editor", "p", None).1.to_string().contains("cerne:3"));
}

#[test]
fn the_sync_lists_only_the_boards_the_person_opens() {
    let s = start();
    let (code, v) = call(&s, "GET", "/api/sync", "ana", "viewer", "p", None);
    assert_eq!(code, 200, "{v}");
    let boards: Vec<&Value> = v["boards"].as_array().unwrap().iter().map(|b| &b["id"]).collect();
    assert_eq!(boards, [&json!("p")]);
    assert!(v["boards"][0]["title"].is_string() && v["boards"][0]["archived"] == false, "{v}");
}

#[test]
fn an_agent_belongs_to_its_person_and_only_they_get_its_session() {
    let s = start();
    let line = |by: &str, n: i64, session: bool| {
        let mut e = json!({"ts": format!("2026-01-01T00:00:0{n}-03:00"), "by": by, "kind": "note", "note": format!("n{n}"), "owner": "ana"});
        if session {
            e["session"] = json!("sess-ana");
            e["host"] = json!("local_ana");
        }
        e.to_string()
    };
    let push = json!({"since": 0, "cards": [{"id": "1", "events": [line("claude-1", 1, true), line("human", 2, false)]}]});
    assert_eq!(call(&s, "POST", "/api/sync/p", "ana", "editor", "p", Some(push)).0, 200);
    let events = |user: &str| call(&s, "GET", "/api/b/p/cards/1?events=0", user, "editor", "p", None).1["events"].as_array().unwrap().clone();
    let find = |user: &str, note: &str| events(user).into_iter().find(|e| e["note"] == note).unwrap();
    assert_eq!(find("ana", "n1")["session"], "sess-ana");
    assert!(find("ana", "n1").get("theirs").is_none() && find("ana", "n2")["by"] == "human");
    let other = find("bia", "n1");
    assert!(other["theirs"] == true && other["owner"] == "ana" && !other.to_string().contains("sess-ana") && !other.to_string().contains("local_ana"), "{other}");
    assert_eq!(find("bia", "n2")["by"], "user:ana", "what a person wrote is not taken for the reader");
}

#[test]
fn an_event_of_an_unknown_kind_is_kept_and_given_back_as_it_came() {
    let s = start();
    let line = r#"{"ts":"2026-01-01T00:00:01-03:00","by":"human","kind":"message_edit","de":"cerne","n":1,"texto":"ação  nova"}"#;
    let push = json!({"since": 0, "cards": [{"id": "1", "events": [line]}]});
    assert_eq!(call(&s, "POST", "/api/sync/p", "ana", "editor", "p", Some(push)).0, 200);
    let (_, v) = call(&s, "GET", "/api/sync/p?since=0", "bia", "editor", "p", None);
    let card = v["cards"].as_array().unwrap().iter().find(|c| c["id"] == "1").unwrap();
    assert!(card["events"].as_array().unwrap().contains(&json!(line)), "{card}");
    assert_eq!(call(&s, "GET", "/api/b/p/cards/1", "ana", "editor", "p", None).0, 200);
}

#[test]
fn only_who_manages_the_board_approves_on_the_page_and_never_an_agent() {
    let s = start();
    dev(&s._home, &["column", "todo", "--approval", "--board", "p"]);
    let ask = |user: &str, manages: &str, agent: &str, method: &str, path: &str, body: Option<Value>| {
        let mut h = who(user, "editor", "p,q");
        h.extend([("X-AnyBoard-Manages", manages.to_string()), ("X-AnyBoard-Agent", agent.to_string())]);
        raw(s.port, method, path, &h, &body.map(|b| b.to_string().into_bytes()).unwrap_or_default())
    };
    let seen = |user: &str, manages: &str, agent: &str| ask(user, manages, agent, "GET", "/api/b/p/cards/1", None).1["approval_request"].clone();
    assert!(seen("bia", "", "0").is_null() && seen("bia", "q", "0").is_null() && seen("ana", "p", "1").is_null());
    let etag = seen("ana", "p", "0")["etag"].clone();
    let yes = |user: &str, manages: &str, agent: &str, etag: &Value| ask(user, manages, agent, "POST", "/api/ops", Some(json!({"board": "p", "ops": [{"op": "approve", "card": "1", "yes": true, "etag": etag}]})));
    for (user, manages) in [("bia", ""), ("bia", "q")] {
        assert_eq!(yes(user, manages, "0", &etag).1["code"], "admin");
    }
    assert_eq!(yes("ana", "p", "1", &etag).0, 400);
    let (code, r) = yes("ana", "p", "0", &json!("old"));
    assert_eq!((code, &r["code"]), (409, &json!("stale")));
    assert_eq!(yes("ana", "p", "0", &etag).0, 200);
    assert!(seen("ana", "p", "0").is_null());
    assert!(ask("bia", "", "0", "GET", "/api/b/p/cards/1", None).1["candidate"].is_null());
}

#[test]
fn a_busy_board_answers_503_and_keeps_nothing_of_the_write() {
    let s = start();
    let before = call(&s, "GET", "/api/b/p/cards/1", "ana", "editor", "p", None).1;
    let other = rusqlite::Connection::open(s._home.join("devboard.db")).unwrap();
    other.execute_batch("BEGIN IMMEDIATE").unwrap();
    let line = json!({"ts": "2026-01-01T00:00:01-03:00", "by": "human", "kind": "note", "note": "pushed"}).to_string();
    let push = json!({"since": 0, "cards": [{"id": "1", "events": [line]}]});
    let busy = |r: (u16, Value)| assert_eq!((r.0, r.1["code"].as_str()), (503, Some("busy")), "{}", r.1);
    busy(call(&s, "POST", "/api/ops", "ana", "editor", "p", Some(json!({"board": "p", "ops": [{"op": "note", "card": "1", "text": "x"}]}))));
    busy(call(&s, "POST", "/api/b/p/cards/1/message", "ana", "editor", "p", Some(json!({"text": "x"}))));
    busy(call(&s, "POST", "/api/sync/p", "ana", "editor", "p", Some(push.clone())));
    let (code, all) = call(&s, "POST", "/api/sync", "ana", "editor", "p", Some(json!({"boards": {"p": push.clone()}})));
    assert_eq!((code, &all["boards"]["p"]["status"]), (200, &json!(503)), "{all}");
    other.execute_batch("ROLLBACK").unwrap();
    assert_eq!(call(&s, "GET", "/api/b/p/cards/1", "ana", "editor", "p", None).1, before);
    assert_eq!(call(&s, "POST", "/api/sync/p", "ana", "editor", "p", Some(push)).0, 200);
}
