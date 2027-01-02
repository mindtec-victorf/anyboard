use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, Command, Output, Stdio};

struct Srv(Child);

impl Drop for Srv {
    /// Stops the server process.
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Runs the devboard CLI on data root `home` with the Cloud at `url` and returns its output.
fn dev(home: &Path, url: &str, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_devboard"))
        .args(args)
        .env_remove("DEVBOARD_ROLLOUTS")
        .env_remove("DEVBOARD_CLOUD_BOARDS")
        .env_remove("DEVBOARD_SESSION")
        .env_remove("CLAUDE_CODE_SESSION_ID")
        .env("DEVBOARD_HOME", home)
        .env("DEVBOARD_NOTIFY", "0")
        .env("DEVBOARD_CLOUD_URL", url)
        .env("DEVBOARD_CLOUD_KEY", "ab_live_test")
        .output()
        .unwrap()
}

/// Runs the devboard CLI and returns its stdout, failing the test when the command fails.
fn ok(home: &Path, url: &str, args: &[&str]) -> String {
    let o = dev(home, url, args);
    assert!(o.status.success(), "{args:?}: {}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).into_owned()
}

/// Returns the key the page server at `url` asks of its writes, as `GET /api/config` gives it.
fn key_of(url: &str) -> String {
    let text = ureq::get(format!("{url}/api/config")).call().unwrap().body_mut().read_to_string().unwrap();
    serde_json::from_str::<serde_json::Value>(&text).unwrap()["key"].as_str().unwrap().to_string()
}

/// Stands for a Cloud in front of the page server at `real`: passes each request on with the key of that server, one per connection, and returns its address.
fn keyed(real: String) -> String {
    let key = key_of(&format!("http://{real}"));
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let (mut conn, real, key) = (conn.unwrap(), real.clone(), key.clone());
            std::thread::spawn(move || {
                let mut from = BufReader::new(conn.try_clone().unwrap());
                let mut head = String::new();
                while from.read_line(&mut head).unwrap_or(0) > 2 {}
                let kept: String = head.trim_end().split("\r\n").filter(|l| !["host:", "connection:"].iter().any(|k| l.to_lowercase().starts_with(k))).map(|l| format!("{l}\r\n")).collect();
                let Ok(mut up) = std::net::TcpStream::connect(&real) else { return };
                let _ = write!(up, "{kept}Host: {real}\r\nConnection: close\r\nX-Board-Key: {key}\r\n\r\n");
                let mut to = up.try_clone().unwrap();
                std::thread::spawn(move || std::io::copy(&mut from, &mut to));
                let _ = std::io::copy(&mut up, &mut conn);
                let _ = conn.shutdown(std::net::Shutdown::Both);
            });
        }
    });
    addr
}

/// Starts `devboard serve --port 0` on data root `home` to stand for the Cloud and returns it with the address that writes to it (see `keyed`).
fn serve(home: &Path) -> (Srv, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_devboard"))
        .args(["serve", "--port", "0"])
        .env_remove("DEVBOARD_ROLLOUTS")
        .env_remove("DEVBOARD_CLOUD_URL")
        .env("DEVBOARD_HOME", home)
        .env("DEVBOARD_NOTIFY", "0")
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();
    let port = line.split("127.0.0.1:").nth(1).unwrap().split('/').next().unwrap().to_string();
    (Srv(child), keyed(format!("127.0.0.1:{port}")))
}

#[test]
fn two_machines_meet_through_the_cloud_and_offline_work_waits() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a, b) = (t.path().join("cloud"), t.path().join("a"), t.path().join("b"));
    let (_srv, url) = serve(&cloud);
    ok(&a, &url, &["init", "s", "--title", "Site"]);
    ok(&a, &url, &["add", "1", "--title", "Hero", "--board", "s"]);
    assert!(ok(&a, &url, &["sync", "--board", "s"]).contains("s: sent 1 cards"));
    assert!(ok(&b, &url, &["sync", "--board", "s"]).contains("got"));
    assert!(ok(&b, &url, &["summary", "--all", "--board", "s"]).contains("Hero"));

    ok(&b, &url, &["note", "1", "nota da maquina b", "--board", "s"]);
    ok(&a, &url, &["add", "2", "--title", "Rodape", "--board", "s"]);
    let off = dev(&a, "http://127.0.0.1:9", &["sync", "--board", "s"]);
    assert!(!off.status.success());
    let told = format!("{}{}", String::from_utf8_lossy(&off.stdout), String::from_utf8_lossy(&off.stderr));
    assert_eq!((off.status.code(), told.matches("no connection to the Cloud").count(), told.contains("s: error: ")), (Some(2), 1, true), "{told}");

    ok(&a, &url, &["sync", "--board", "s"]);
    ok(&b, &url, &["sync", "--board", "s"]);
    ok(&a, &url, &["sync", "--board", "s"]);
    assert!(ok(&a, &url, &["show", "1", "--board", "s", "--events", "0"]).contains("nota da maquina b"));
    assert!(ok(&b, &url, &["summary", "--all", "--board", "s"]).contains("Rodape"));
    let once = ok(&b, &url, &["show", "1", "--board", "s", "--events", "0"]);
    assert_eq!(once.matches("nota da maquina b").count(), 1, "{once}");
    ok(&b, &url, &["sync", "--board", "s"]);
    assert!(ok(&b, &url, &["sync", "--board", "s"]).contains("sent 0 cards, got 0 events"));
}

/// Runs the devboard CLI on data root `home` with no Cloud settings in the environment, failing the test when the command fails.
fn bare(home: &Path, args: &[&str]) -> String {
    let o = Command::new(env!("CARGO_BIN_EXE_devboard"))
        .args(args)
        .env_remove("DEVBOARD_ROLLOUTS")
        .env_remove("DEVBOARD_CLOUD_BOARDS")
        .env_remove("DEVBOARD_CLOUD_URL")
        .env_remove("DEVBOARD_CLOUD_KEY")
        .env("DEVBOARD_HOME", home)
        .env("DEVBOARD_NOTIFY", "0")
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).into_owned()
}

#[test]
fn status_counts_what_waits_offline_and_flags_replace_the_environment() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a) = (t.path().join("cloud"), t.path().join("a"));
    let (_srv, url) = serve(&cloud);
    bare(&a, &["init", "s", "--title", "Site"]);
    bare(&a, &["add", "1", "--title", "Hero", "--board", "s"]);
    bare(&a, &["note", "1", "offline", "--board", "s"]);
    assert!(bare(&a, &["sync", "--board", "s", "--status"]).contains("s: 2 events pending"));
    let off = dev(&a, "http://127.0.0.1:9", &["sync", "--board", "s"]);
    assert!(!off.status.success());
    assert!(bare(&a, &["sync", "--board", "s", "--status"]).contains("s: 2 events pending"));
    assert!(bare(&a, &["sync", "--board", "s", "--cloud", &url, "--key", "ab_live_test"]).contains("s: sent 1 cards"));
    assert!(bare(&a, &["sync", "--board", "s", "--status"]).contains("s: 0 events pending"), "received events are not pending");
    let none = Command::new(env!("CARGO_BIN_EXE_devboard")).args(["sync", "--board", "s"]).env_remove("DEVBOARD_CLOUD_URL").env_remove("DEVBOARD_CLOUD_KEY").env("DEVBOARD_HOME", &a).output().unwrap();
    assert!(String::from_utf8_lossy(&none.stderr).contains("sync needs --cloud (or DEVBOARD_CLOUD_URL, or devboard login)"));
}

/// Runs the devboard CLI like `ok`, with the clock set to `at`.
fn at(home: &Path, url: &str, when: &str, args: &[&str]) -> String {
    let o = Command::new(env!("CARGO_BIN_EXE_devboard"))
        .args(args)
        .env_remove("DEVBOARD_ROLLOUTS")
        .env_remove("DEVBOARD_CLOUD_BOARDS")
        .env("DEVBOARD_HOME", home)
        .env("DEVBOARD_NOTIFY", "0")
        .env("DEVBOARD_NOW", when)
        .env("DEVBOARD_CLOUD_URL", url)
        .env("DEVBOARD_CLOUD_KEY", "ab_live_test")
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).into_owned()
}

#[test]
fn archiving_and_restoring_a_column_and_a_card_reach_the_other_machine() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a, b) = (t.path().join("cloud"), t.path().join("a"), t.path().join("b"));
    let (_srv, url) = serve(&cloud);
    ok(&a, &url, &["init", "s", "--title", "Site"]);
    at(&a, &url, "2026-01-01T10:00:00+00:00", &["add", "1", "--title", "Hero", "--board", "s"]);
    at(&a, &url, "2026-01-01T10:00:00+00:00", &["add", "2", "--title", "Rodape", "--board", "s"]);
    at(&a, &url, "2026-01-01T10:00:00+00:00", &["column", "review", "--status", "doing", "--board", "s"]);
    at(&a, &url, "2026-01-01T10:00:00+00:00", &["move", "2", "review", "--board", "s"]);
    ok(&a, &url, &["sync", "--board", "s"]);
    ok(&b, &url, &["sync", "--board", "s"]);

    at(&a, &url, "2026-01-01T11:00:00+00:00", &["archive", "--card", "1", "--board", "s"]);
    at(&a, &url, "2026-01-01T11:00:00+00:00", &["archive", "--column", "review", "--board", "s"]);
    ok(&a, &url, &["sync", "--board", "s"]);
    ok(&b, &url, &["sync", "--board", "s"]);
    let sum = ok(&b, &url, &["summary", "--all", "--board", "s"]);
    assert!(!sum.contains("Hero") && !sum.contains("Rodape"), "{sum}");
    assert!(ok(&b, &url, &["columns", "--board", "s"]).contains("archived"));

    at(&b, &url, "2026-01-01T12:00:00+00:00", &["restore", "--card", "1", "--board", "s"]);
    at(&b, &url, "2026-01-01T12:00:00+00:00", &["restore", "--column", "review", "--board", "s"]);
    ok(&b, &url, &["sync", "--board", "s"]);
    ok(&a, &url, &["sync", "--board", "s"]);
    let sum = ok(&a, &url, &["summary", "--all", "--board", "s"]);
    assert!(sum.contains("Hero") && sum.contains("Rodape"), "{sum}");
    assert!(!ok(&a, &url, &["columns", "--board", "s"]).contains("archived"));
}

#[test]
fn field_conflict_keeps_the_newest_write_and_logs_it_once() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a, b) = (t.path().join("cloud"), t.path().join("a"), t.path().join("b"));
    let (_srv, url) = serve(&cloud);
    ok(&a, &url, &["init", "s", "--title", "Site"]);
    at(&a, &url, "2026-01-01T10:00:00+00:00", &["add", "1", "--title", "Hero", "--board", "s"]);
    ok(&a, &url, &["sync", "--board", "s"]);
    ok(&b, &url, &["sync", "--board", "s"]);

    at(&a, &url, "2026-01-01T11:00:00+00:00", &["set", "1", "--priority", "1", "--for", "user", "--board", "s"]);
    at(&b, &url, "2026-01-01T12:00:00+00:00", &["set", "1", "--priority", "2", "--tag", "b", "--board", "s"]);
    for h in [&a, &b, &a] {
        ok(h, &url, &["sync", "--board", "s"]);
    }
    for (name, h) in [("a", &a), ("b", &b), ("cloud", &cloud)] {
        let card = ok(h, &url, &["show", "1", "--board", "s", "--json"]);
        let v: serde_json::Value = serde_json::from_str(&card).unwrap();
        let c = v.get("card").unwrap_or(&v);
        assert_eq!(c["priority"], 2, "{name}: newest write wins: {card}");
        assert_eq!(c["assignee"], "user", "{name}: a field only the older side changed survives: {card}");
        assert_eq!(c["tags"], serde_json::json!(["b"]), "{name}: {card}");
        let hist = ok(h, &url, &["show", "1", "--board", "s", "--events", "0", "--json"]);
        assert_eq!(hist.matches("\"conflict\"").count(), 1, "{name}: one conflict event: {hist}");
        assert!(hist.contains("\"lost\""), "{name}: {hist}");
    }
}

#[test]
fn a_synced_board_goes_up_on_its_own_after_a_write_and_waits_out_a_failure() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a) = (t.path().join("cloud"), t.path().join("a"));
    let (_srv, url) = serve(&cloud);
    ok(&a, &url, &["init", "s", "--title", "Site"]);
    ok(&a, &url, &["add", "1", "--title", "Hero", "--board", "s"]);
    assert!(!bare(&cloud, &["boards"]).contains("Site"), "a board that never synced stays here");
    ok(&a, &url, &["sync", "--board", "s"]);
    ok(&a, &url, &["add", "2", "--title", "Rodape", "--board", "s"]);
    assert!(until(15.0, || bare(&cloud, &["summary", "--all", "--board", "s"]).contains("Rodape")));
    assert!(until(15.0, || !sending(&a)));

    let mut mcp = Command::new(env!("CARGO_BIN_EXE_devboard"))
        .arg("mcp")
        .env_remove("DEVBOARD_CLOUD_BOARDS")
        .env("DEVBOARD_HOME", &a)
        .env("DEVBOARD_NOTIFY", "0")
        .env("DEVBOARD_CLOUD_URL", &url)
        .env("DEVBOARD_CLOUD_KEY", "ab_live_test")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let add = serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "run", "arguments": {"board": "s", "steps": [{"tool": "update", "arguments": {"ops": [{"op": "add", "card": "3", "title": "Pelo MCP"}]}}]}}});
    writeln!(mcp.stdin.take().unwrap(), "{add}").unwrap();
    assert!(mcp.wait_with_output().unwrap().status.success());
    assert!(until(15.0, || bare(&cloud, &["summary", "--all", "--board", "s"]).contains("Pelo MCP")));
    assert!(until(15.0, || !sending(&a)));

    let other = t.path().join("other");
    let (_other, elsewhere) = serve(&other);
    ok(&a, &elsewhere, &["add", "6", "--title", "Outro destino", "--board", "s"]);
    assert!(!bare(&other, &["boards"]).contains("Site"), "a board goes only to the address it synced with");

    add_naming(&a, "http://127.0.0.1:9", "s", "4", "Sem rede");
    assert!(until(5.0, || sending(&a)), "the failed write starts a sender");
    assert!(until(15.0, || !sending(&a)));
    ok(&a, &url, &["add", "5", "--title", "Cedo demais", "--board", "s"]);
    assert!(!until(3.0, || sending(&a) || bare(&cloud, &["summary", "--all", "--board", "s"]).contains("Cedo demais")), "within 30 s of a failure no sender starts");
    let waiting = bare(&a, &["sync", "--board", "s", "--status"]);
    assert!(waiting.contains(" events pending") && !waiting.contains("s: 0 events pending"), "{waiting}");
}

/// Adds card `card` to board `s` of `home`, with the Cloud at `url` and `boards` as `DEVBOARD_CLOUD_BOARDS`, failing the test when the command fails.
fn add_naming(home: &Path, url: &str, boards: &str, card: &str, title: &str) {
    let o = Command::new(env!("CARGO_BIN_EXE_devboard"))
        .args(["add", card, "--title", title, "--board", "s"])
        .env("DEVBOARD_HOME", home)
        .env("DEVBOARD_NOTIFY", "0")
        .env("DEVBOARD_CLOUD_URL", url)
        .env("DEVBOARD_CLOUD_KEY", "ab_live_test")
        .env("DEVBOARD_CLOUD_BOARDS", boards)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
}

#[test]
fn a_board_that_fails_does_not_hold_the_others() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a) = (t.path().join("cloud"), t.path().join("a"));
    let (_srv, url) = serve(&cloud);
    bare(&a, &["init", "s", "--title", "Site"]);
    add_naming(&a, &url, "x y,s", "1", "Depois do ruim");
    assert!(until(15.0, || shows(&cloud, "Depois do ruim")));
}

#[test]
fn board_links_travel_with_the_board() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a, b) = (t.path().join("cloud"), t.path().join("a"), t.path().join("b"));
    let (_srv, url) = serve(&cloud);
    ok(&a, &url, &["init", "s", "--title", "Site"]);
    ok(&a, &url, &["add", "1", "--title", "Hero", "--board", "s"]);
    ok(&a, &url, &["sync", "--board", "s"]);
    ok(&b, &url, &["sync", "--board", "s"]);
    ok(&a, &url, &["bookmarks", "--board", "s", "--add", "https://figma.com/f", "--name", "Identidade", "--pin"]);
    ok(&a, &url, &["sync", "--board", "s"]);
    ok(&b, &url, &["sync", "--board", "s"]);
    assert_eq!(ok(&b, &url, &["bookmarks", "--board", "s"]), "* Identidade  https://figma.com/f  [figma]\n");
    ok(&b, &url, &["bookmarks", "--board", "s", "--add", "https://chat.whatsapp.com/g"]);
    ok(&b, &url, &["sync", "--board", "s"]);
    ok(&a, &url, &["sync", "--board", "s"]);
    assert!(ok(&a, &url, &["bookmarks", "--board", "s"]).ends_with("- chat.whatsapp.com  https://chat.whatsapp.com/g  [chat]\n"));
}

#[test]
fn syncs_that_overlap_write_each_event_once() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a) = (t.path().join("cloud"), t.path().join("a"));
    let (_srv, url) = serve(&cloud);
    ok(&a, &url, &["init", "s", "--title", "Site"]);
    ok(&a, &url, &["add", "1", "--title", "Hero", "--board", "s"]);
    ok(&a, &url, &["sync", "--board", "s"]);
    bare(&a, &["note", "1", "nota local", "--board", "s"]);
    bare(&cloud, &["note", "1", "nota da nuvem", "--board", "s"]);
    std::thread::scope(|s| {
        for _ in 0..6 {
            s.spawn(|| ok(&a, &url, &["sync", "--board", "s"]));
        }
    });
    ok(&a, &url, &["sync", "--board", "s"]);
    for home in [&a, &cloud] {
        let card = bare(home, &["show", "1", "--board", "s", "--events", "0"]);
        assert_eq!((card.matches("nota local").count(), card.matches("nota da nuvem").count()), (1, 1), "{card}");
    }
    assert!(bare(&a, &["sync", "--board", "s", "--status"]).contains("s: 0 events pending"));
}

#[test]
fn the_page_server_brings_a_synced_board_up_to_date_when_it_starts() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a) = (t.path().join("cloud"), t.path().join("a"));
    let (_srv, url) = serve(&cloud);
    ok(&a, &url, &["init", "s", "--title", "Site"]);
    ok(&a, &url, &["add", "1", "--title", "Hero", "--board", "s"]);
    ok(&a, &url, &["sync", "--board", "s"]);
    bare(&cloud, &["add", "2", "--title", "Da nuvem", "--board", "s"]);
    let _local = Srv(Command::new(env!("CARGO_BIN_EXE_devboard"))
        .args(["serve", "--port", "0"])
        .env_remove("DEVBOARD_ROLLOUTS")
        .env_remove("DEVBOARD_CLOUD_BOARDS")
        .env("DEVBOARD_HOME", &a)
        .env("DEVBOARD_NOTIFY", "0")
        .env("DEVBOARD_CLOUD_URL", &url)
        .env("DEVBOARD_CLOUD_KEY", "ab_live_test")
        .stdout(Stdio::null())
        .spawn()
        .unwrap());
    let arrived = (0..100).any(|_| {
        std::thread::sleep(std::time::Duration::from_millis(200));
        bare(&a, &["summary", "--all", "--board", "s"]).contains("Da nuvem")
    });
    assert!(arrived);
}

/// Posts a batch of page ops for board `board` to the server at `url` and returns the HTTP status line.
fn post_ops(url: &str, board: &str, ops: serde_json::Value) -> String {
    let addr = url.trim_start_matches("http://");
    let body = serde_json::json!({"board": board, "ops": ops}).to_string();
    let mut c = std::net::TcpStream::connect(addr).unwrap();
    write!(c, "POST /api/ops HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nX-Board: 1\r\nX-Board-Key: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", key_of(url), body.len()).unwrap();
    let mut line = String::new();
    BufReader::new(c).read_line(&mut line).unwrap();
    line
}

#[test]
fn reactions_and_mentions_travel_through_the_cloud() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a, b) = (t.path().join("cloud"), t.path().join("a"), t.path().join("b"));
    let (_srv, url) = serve(&cloud);
    ok(&a, &url, &["init", "s", "--title", "Site"]);
    ok(&a, &url, &["add", "1", "--title", "Hero", "--board", "s"]);
    ok(&a, &url, &["sync", "--board", "s"]);
    let (_page, page) = serve(&a);
    let ops = serde_json::json!([{"op": "message", "card": "1", "text": "@[claude-igor](agent:claude-igor) olha"}, {"op": "react", "card": "1", "n": 1, "emoji": "🎉"}]);
    assert!(post_ops(&page, "s", ops).contains("200"));
    ok(&a, &url, &["sync", "--board", "s"]);
    ok(&b, &url, &["sync", "--board", "s"]);
    ok(&b, &url, &["reply", "1", "1", "resposta de b", "--board", "s", "--by", "claude-b"]);
    ok(&b, &url, &["sync", "--board", "s"]);
    ok(&a, &url, &["sync", "--board", "s"]);
    let seen: serde_json::Value = serde_json::from_str(&ok(&a, &url, &["show", "1", "--board", "s", "--json"])).unwrap();
    let ts = seen["messages"][0]["replies"][0]["ts"].clone();
    let ops = serde_json::json!([{"op": "react", "card": "1", "n": 1, "reply_by": "claude-b", "reply_ts": ts, "emoji": "👀"}]);
    assert!(post_ops(&page, "s", ops).contains("200"));
    ok(&a, &url, &["sync", "--board", "s"]);
    ok(&b, &url, &["sync", "--board", "s"]);
    let card: serde_json::Value = serde_json::from_str(&ok(&b, &url, &["show", "1", "--board", "s", "--json"])).unwrap();
    let m = &card["messages"][0];
    assert_eq!(m["text"], "@[claude-igor](agent:claude-igor) olha", "{card}");
    assert_eq!(m["reactions"], serde_json::json!([{"emoji": "🎉", "by": ["human"]}]), "{card}");
    assert_eq!(m["replies"][0]["reactions"], serde_json::json!([{"emoji": "👀", "by": ["human"]}]), "{card}");
}

#[test]
fn divider_and_link_cards_reach_the_other_machine() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a, b) = (t.path().join("cloud"), t.path().join("a"), t.path().join("b"));
    let (_srv, url) = serve(&cloud);
    ok(&a, &url, &["init", "s", "--title", "Site"]);
    ok(&a, &url, &["add", "1", "--title", "Identidade visual", "--kind", "divider", "--board", "s"]);
    ok(&a, &url, &["add", "2", "--title", "Pasta", "--kind", "link", "--url", "https://drive.google.com/x", "--board", "s"]);
    ok(&a, &url, &["sync", "--board", "s"]);
    ok(&b, &url, &["sync", "--board", "s"]);
    let one = ok(&b, &url, &["show", "1", "--board", "s", "--json"]);
    let two = ok(&b, &url, &["show", "2", "--board", "s", "--json"]);
    assert!(one.contains("\"kind\": \"divider\""), "{one}");
    assert!(two.contains("\"kind\": \"link\"") && two.contains("\"url\": \"https://drive.google.com/x\""), "{two}");
    ok(&b, &url, &["set", "2", "--url", "#/b/s/c/1", "--board", "s"]);
    ok(&b, &url, &["sync", "--board", "s"]);
    ok(&a, &url, &["sync", "--board", "s"]);
    assert!(ok(&a, &url, &["show", "2", "--board", "s"]).contains("url: #/b/s/c/1"));
}

#[test]
fn relations_and_text_edits_travel_both_ways() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a, b) = (t.path().join("cloud"), t.path().join("a"), t.path().join("b"));
    let (_srv, url) = serve(&cloud);
    for (board, card, title) in [("s", "1", "Hero"), ("t", "3", "Banner")] {
        ok(&a, &url, &["init", board, "--title", board]);
        ok(&a, &url, &["add", card, "--title", title, "--board", board]);
    }
    at(&a, &url, "2026-01-01T10:00:00+00:00", &["relate", "1", "t/3", "--board", "s"]);
    let f = t.path().join("ops.json");
    std::fs::write(&f, r#"{"board": "s", "ops": [{"op": "text", "card": "1", "md": "versao 2\n"}]}"#).unwrap();
    at(&a, &url, "2026-01-01T10:01:00+00:00", &["apply", f.to_str().unwrap()]);
    for home in [&a, &b] {
        for board in ["s", "t"] {
            ok(home, &url, &["sync", "--board", board]);
        }
    }
    let show = |home: &Path| -> serde_json::Value { serde_json::from_str(&ok(home, &url, &["show", "1", "--board", "s", "--events", "0", "--json"])).unwrap() };
    let got = show(&b);
    assert_eq!(got["related"], serde_json::json!(["t:3"]));
    assert_eq!(got["related_cards"][0]["title"], "Banner");
    assert_eq!(got["md"], "versao 2\n");
    let text = got["events"].as_array().unwrap().iter().find(|e| e["kind"] == "text").cloned().unwrap();
    assert_eq!(text["md"], "versao 2\n");
    let in_t: serde_json::Value = serde_json::from_str(&ok(&b, &url, &["show", "3", "--board", "t", "--json"])).unwrap();
    assert_eq!(in_t["related_cards"][0]["ref"], "s:1");

    at(&b, &url, "2026-01-01T11:00:00+00:00", &["unrelate", "1", "t/3", "--board", "s"]);
    std::fs::write(&f, serde_json::json!({"board": "s", "ops": [{"op": "text", "card": "1", "md": text["was"]}]}).to_string()).unwrap();
    at(&b, &url, "2026-01-01T11:01:00+00:00", &["apply", f.to_str().unwrap()]);
    ok(&b, &url, &["sync", "--board", "s"]);
    ok(&a, &url, &["sync", "--board", "s"]);
    let back = show(&a);
    assert!(back["related"].is_null(), "{back}");
    assert_eq!(back["md"], text["was"]);
    assert_eq!(back["events"].as_array().unwrap().iter().filter(|e| e["kind"] == "text").count(), 2);
}

/// Checks that a card text edited without devboard goes to the other machine, and that a newer change of another field there does not bring the old text back.
#[test]
fn a_file_edited_outside_travels_through_the_cloud() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a, b) = (t.path().join("cloud"), t.path().join("a"), t.path().join("b"));
    let (_srv, url) = serve(&cloud);
    ok(&a, &url, &["init", "s", "--title", "Site"]);
    ok(&a, &url, &["add", "1", "--title", "Hero", "--board", "s"]);
    ok(&a, &url, &["sync", "--board", "s"]);
    ok(&b, &url, &["sync", "--board", "s"]);
    std::fs::write(a.join("s/cards/1.md"), "## Plan\nby hand\n").unwrap();
    ok(&b, &url, &["set", "1", "--next", "ship", "--board", "s"]);
    for home in [&b, &a, &b] {
        ok(home, &url, &["sync", "--board", "s"]);
    }
    for home in [&a, &b] {
        let got: serde_json::Value = serde_json::from_str(&ok(home, &url, &["show", "1", "--board", "s", "--events", "0", "--json"])).unwrap();
        assert_eq!((&got["md"], &got["next"]), (&serde_json::json!("## Plan\nby hand\n"), &serde_json::json!("ship")), "{got}");
        let texts: Vec<&serde_json::Value> = got["events"].as_array().unwrap().iter().filter(|e| e["kind"] == "text").collect();
        assert!(texts.len() == 1 && texts[0]["by"] == "outside", "{texts:?}");
    }
}

#[test]
fn a_tag_color_goes_through_the_cloud_with_the_board() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a, b) = (t.path().join("cloud"), t.path().join("a"), t.path().join("b"));
    let (_srv, url) = serve(&cloud);
    ok(&a, &url, &["init", "s", "--title", "Site"]);
    ok(&a, &url, &["add", "1", "--title", "Hero", "--tag", "bug", "--board", "s"]);
    ok(&a, &url, &["sync", "--board", "s"]);
    ok(&b, &url, &["sync", "--board", "s"]);
    assert!(ok(&b, &url, &["tags", "--board", "s"]).contains("bug #d9534f auto (1 cards)"));

    ok(&a, &url, &["tag", "bug", "--color", "#7B61FF", "--board", "s"]);
    ok(&a, &url, &["sync", "--board", "s"]);
    ok(&b, &url, &["sync", "--board", "s"]);
    let tags: serde_json::Value = serde_json::from_str(&ok(&b, &url, &["tags", "--board", "s", "--json"])).unwrap();
    assert_eq!(tags, serde_json::json!([{"tag": "bug", "color": "#7b61ff", "chosen": true, "cards": 1}]));

    ok(&b, &url, &["tag", "bug", "--color", "", "--board", "s"]);
    ok(&b, &url, &["sync", "--board", "s"]);
    ok(&a, &url, &["sync", "--board", "s"]);
    assert!(ok(&a, &url, &["tags", "--board", "s"]).contains("bug #d9534f auto"));
}

#[test]
fn a_column_template_and_the_column_made_from_it_reach_the_other_machine() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a, b) = (t.path().join("cloud"), t.path().join("a"), t.path().join("b"));
    let (_srv, url) = serve(&cloud);
    ok(&a, &url, &["init", "s", "--title", "Site"]);
    at(&a, &url, "2026-01-01T10:00:00+00:00", &["add", "1", "--title", "Hero", "--board", "s"]);
    at(&a, &url, "2026-01-01T10:00:00+00:00", &["add", "2", "--title", "Roteiro", "--board", "s"]);
    at(&a, &url, "2026-01-01T10:00:00+00:00", &["column", "video", "--title", "Video", "--board", "s"]);
    at(&a, &url, "2026-01-01T10:00:00+00:00", &["move", "2", "video", "--board", "s"]);
    at(&a, &url, "2026-01-01T10:00:00+00:00", &["template", "Gravação", "--save", "video", "--board", "s"]);
    ok(&a, &url, &["sync", "--board", "s"]);
    ok(&b, &url, &["sync", "--board", "s"]);
    assert!(ok(&b, &url, &["templates"]).contains("Gravação  (board s, 1 card(s))"));

    at(&b, &url, "2026-01-01T11:00:00+00:00", &["template", "Gravação", "--title", "Gravação 2", "--board", "s"]);
    ok(&b, &url, &["sync", "--board", "s"]);
    ok(&a, &url, &["sync", "--board", "s"]);
    assert!(ok(&a, &url, &["columns", "--board", "s"]).contains("gravacao-2 \"Gravação 2\""));
    let sum = ok(&a, &url, &["summary", "--all", "--board", "s"]);
    assert!(sum.contains("1 todo") && sum.contains("2 video") && sum.contains("3 gravacao-2"), "{sum}");
}

/// Reads one HTTP/1.1 message head and body from `s`: returns (the first line, the lowercase headers, the body, decoded when chunked; a response with neither length nor chunks runs until the connection closes, a request with neither has none).
fn read_message(s: &mut impl BufRead) -> (String, Vec<(String, String)>, Vec<u8>) {
    let mut first = String::new();
    s.read_line(&mut first).unwrap();
    let mut headers = Vec::new();
    loop {
        let mut h = String::new();
        s.read_line(&mut h).unwrap();
        let h = h.trim_end();
        if h.is_empty() {
            break;
        }
        let (k, v) = h.split_once(':').unwrap();
        headers.push((k.trim().to_lowercase(), v.trim().to_string()));
    }
    let get = |k: &str| headers.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
    let mut body = Vec::new();
    if get("transfer-encoding").is_some_and(|v| v.contains("chunked")) {
        loop {
            let mut size = String::new();
            s.read_line(&mut size).unwrap();
            let n = usize::from_str_radix(size.trim(), 16).unwrap();
            let mut chunk = vec![0; n + 2];
            std::io::Read::read_exact(s, &mut chunk).unwrap();
            if n == 0 {
                break;
            }
            body.extend_from_slice(&chunk[..n]);
        }
    } else if let Some(n) = get("content-length").and_then(|v| v.parse::<usize>().ok()) {
        body = vec![0; n];
        std::io::Read::read_exact(s, &mut body).unwrap();
    } else if first.starts_with("HTTP/") {
        std::io::Read::read_to_end(s, &mut body).unwrap();
    }
    (first.trim_end().to_string(), headers, body)
}

/// Starts a fake Cloud in front of the real one at `real` and returns its address and the list of (method and path, JSON body) of every request it got. `POST /api/sync` answers `old` when given, like a Cloud that lacks the batch route; otherwise board `refuse`, when given, is taken out of the batch and answered `{error, status: 403}`. Every other request goes through unchanged.
fn fake(real: &str, old: Option<u16>, refuse: Option<&'static str>) -> (String, std::sync::Arc<std::sync::Mutex<Vec<(String, serde_json::Value)>>>) {
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = format!("http://{}", listener.local_addr().unwrap());
    let (real, log) = (real.trim_start_matches("http://").to_string(), seen.clone());
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let mut conn = conn.unwrap();
            let (first, headers, body) = read_message(&mut BufReader::new(conn.try_clone().unwrap()));
            let mut parts = first.split(' ');
            let (method, path) = (parts.next().unwrap().to_string(), parts.next().unwrap().to_string());
            let mut sent: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
            log.lock().unwrap().push((format!("{method} {path}"), sent.clone()));
            let batch = method == "POST" && path == "/api/sync";
            let (code, out) = if let (true, Some(code)) = (batch, old) {
                (code, serde_json::json!({"error": "not found"}).to_string().into_bytes())
            } else {
                if let (true, Some(b)) = (batch, refuse) {
                    sent["boards"].as_object_mut().unwrap().remove(b);
                }
                let fwd = if body.is_empty() { Vec::new() } else { sent.to_string().into_bytes() };
                let auth = headers.iter().find(|(k, _)| k == "authorization").map(|(_, v)| v.clone()).unwrap_or_default();
                let mut up = std::net::TcpStream::connect(&real).unwrap();
                write!(up, "{method} {path} HTTP/1.1\r\nHost: {real}\r\nConnection: close\r\nX-Board: 1\r\nAuthorization: {auth}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n", fwd.len()).unwrap();
                up.write_all(&fwd).unwrap();
                let (status, _, mut back) = read_message(&mut BufReader::new(up));
                let code: u16 = status.split(' ').nth(1).unwrap().parse().unwrap();
                if let (true, Some(b), 200) = (batch, refuse, code) {
                    let mut v: serde_json::Value = serde_json::from_slice(&back).unwrap();
                    v["boards"][b] = serde_json::json!({"error": "your role cannot do this on this board", "status": 403, "off": b == "gone"});
                    back = v.to_string().into_bytes();
                }
                (code, back)
            };
            let _ = write!(conn, "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", out.len());
            let _ = conn.write_all(&out);
        }
    });
    (addr, seen)
}

/// Runs `devboard sync --drain` on data root `home` with the Cloud at `url` and `boards` as `DEVBOARD_CLOUD_BOARDS`, so one automatic sync round runs on those boards; fails the test when the command fails.
fn round_on(home: &Path, url: &str, boards: &str) {
    round_as(home, url, "ab_live_test", boards);
}

/// Runs the automatic round of `round_on` signed with agent key `key`.
fn round_as(home: &Path, url: &str, key: &str, boards: &str) {
    let o = Command::new(env!("CARGO_BIN_EXE_devboard"))
        .args(["sync", "--drain"])
        .env_remove("DEVBOARD_ROLLOUTS")
        .env("DEVBOARD_HOME", home)
        .env("DEVBOARD_NOTIFY", "0")
        .env("DEVBOARD_CLOUD_URL", url)
        .env("DEVBOARD_CLOUD_KEY", key)
        .env("DEVBOARD_CLOUD_BOARDS", boards)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
}

/// Creates boards s and t on data root `home` with one card each, written with no Cloud, so both have events waiting.
fn two_boards(home: &Path) {
    for (b, title) in [("s", "Hero"), ("t", "Banner")] {
        bare(home, &["init", b, "--title", b]);
        bare(home, &["add", "1", "--title", title, "--board", b]);
    }
}

/// Returns the requests of `seen` whose method and path are `what`.
fn requests(seen: &std::sync::Mutex<Vec<(String, serde_json::Value)>>, what: &str) -> Vec<serde_json::Value> {
    seen.lock().unwrap().iter().filter(|(p, _)| p == what).map(|(_, b)| b.clone()).collect()
}

#[test]
fn two_boards_go_in_one_request() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a) = (t.path().join("cloud"), t.path().join("a"));
    let (_srv, real) = serve(&cloud);
    let (url, seen) = fake(&real, None, None);
    two_boards(&a);
    round_on(&a, &url, "s,t");
    let batches = requests(&seen, "POST /api/sync");
    assert_eq!(batches.len(), 1, "{:?}", seen.lock().unwrap());
    let keys: Vec<&String> = batches[0]["boards"].as_object().unwrap().keys().collect();
    assert_eq!(keys, ["s", "t"]);
    assert!(requests(&seen, "POST /api/sync/s").is_empty() && requests(&seen, "POST /api/sync/t").is_empty());
    assert!(bare(&cloud, &["summary", "--all", "--board", "s"]).contains("Hero"));
    assert!(bare(&cloud, &["summary", "--all", "--board", "t"]).contains("Banner"));
    for b in ["s", "t"] {
        assert!(bare(&a, &["sync", "--board", b, "--status"]).contains(&format!("{b}: 0 events pending")));
    }
}

#[test]
fn a_board_deleted_in_the_cloud_stays_here_and_is_not_sent_again() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a) = (t.path().join("cloud"), t.path().join("a"));
    let (_srv, real) = serve(&cloud);
    let (url, seen) = fake(&real, None, Some("gone"));
    two_boards(&a);
    bare(&a, &["init", "gone", "--title", "Gone"]);
    bare(&a, &["add", "1", "--title", "Kept", "--board", "gone"]);
    round_on(&a, &url, "s,gone");
    bare(&a, &["add", "2", "--title", "Later", "--board", "gone"]);
    bare(&a, &["add", "9", "--title", "Later", "--board", "s"]);
    round_on(&a, &url, "s,gone");
    let sent = requests(&seen, "POST /api/sync");
    assert_eq!(sent.len(), 2);
    assert!(sent[0]["boards"]["gone"].is_object() && sent[1]["boards"]["gone"].is_null(), "{sent:?}");
    let sum = bare(&a, &["summary", "--all", "--board", "gone"]);
    assert!(sum.contains("Kept") && sum.contains("Later"), "{sum}");
    assert!(bare(&a, &["sync", "--board", "gone", "--status"]).contains("deleted in the Cloud"));
    assert!(!bare(&cloud, &["boards"]).contains("Gone"));
}

#[test]
fn a_refused_board_does_not_stop_the_batch() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a) = (t.path().join("cloud"), t.path().join("a"));
    let (_srv, real) = serve(&cloud);
    let (url, seen) = fake(&real, None, Some("t"));
    two_boards(&a);
    round_on(&a, &url, "s,t");
    assert_eq!(requests(&seen, "POST /api/sync").len(), 1);
    assert!(bare(&cloud, &["summary", "--all", "--board", "s"]).contains("Hero"));
    assert!(bare(&a, &["sync", "--board", "s", "--status"]).contains("s: 0 events pending"));
    let refused = bare(&a, &["sync", "--board", "t", "--status"]);
    assert!(!refused.contains("t: 0 events pending") && refused.contains("synced up to local seq 0"), "{refused}");
}

#[test]
fn an_old_cloud_falls_back_to_one_request_per_board() {
    for code in [404, 405, 403] {
        let t = tempfile::tempdir().unwrap();
        let (cloud, a) = (t.path().join("cloud"), t.path().join("a"));
        let (_srv, real) = serve(&cloud);
        let (url, seen) = fake(&real, Some(code), None);
        two_boards(&a);
        round_on(&a, &url, "s,t");
        assert_eq!(requests(&seen, "POST /api/sync").len(), 1, "{code}");
        assert_eq!((requests(&seen, "POST /api/sync/s").len(), requests(&seen, "POST /api/sync/t").len()), (1, 1), "{code}: {:?}", seen.lock().unwrap());
        assert!(bare(&cloud, &["summary", "--all", "--board", "s"]).contains("Hero"), "{code}");
        assert!(bare(&cloud, &["summary", "--all", "--board", "t"]).contains("Banner"), "{code}");
        for b in ["s", "t"] {
            assert!(bare(&a, &["sync", "--board", b, "--status"]).contains(&format!("{b}: 0 events pending")), "{code}");
        }
    }
}

#[test]
fn a_repeated_event_in_the_same_second_survives_the_sync() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a, b) = (t.path().join("cloud"), t.path().join("a"), t.path().join("b"));
    let (_srv, url) = serve(&cloud);
    ok(&a, &url, &["init", "s", "--title", "Site"]);
    at(&a, &url, "2026-01-01T10:00:00+00:00", &["add", "1", "--title", "Hero", "--board", "s"]);
    ok(&a, &url, &["sync", "--board", "s"]);
    for cmd in ["archive", "restore", "archive"] {
        at(&a, &url, "2026-01-01T11:00:00+00:00", &[cmd, "--card", "1", "--board", "s"]);
    }
    ok(&a, &url, &["sync", "--board", "s"]);
    ok(&b, &url, &["sync", "--board", "s"]);
    for (name, h) in [("cloud", &cloud), ("b", &b)] {
        let v: serde_json::Value = serde_json::from_str(&ok(h, &url, &["show", "1", "--board", "s", "--events", "0", "--json"])).unwrap();
        let c = v.get("card").unwrap_or(&v);
        assert_eq!(c["archived"], true, "{name}: {v}");
        let flips = v["events"].as_array().unwrap().iter().filter(|e| e["changes"].get("archived").is_some()).count();
        assert_eq!(flips, 3, "{name}: {v}");
    }
}

/// Starts a fake Cloud in front of the real one at `real` and returns its address and the switch of the account's role: while it is true the account may only read, so every POST is answered 403; every other request goes to the real Cloud.
fn reader(real: &str) -> (String, std::sync::Arc<std::sync::atomic::AtomicBool>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = format!("http://{}", listener.local_addr().unwrap());
    let reads = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let (real, on) = (real.trim_start_matches("http://").to_string(), reads.clone());
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let mut conn = conn.unwrap();
            let (first, headers, body) = read_message(&mut BufReader::new(conn.try_clone().unwrap()));
            if first.starts_with("POST ") && on.load(std::sync::atomic::Ordering::SeqCst) {
                let _ = write!(conn, "HTTP/1.1 403 X\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                continue;
            }
            let mut up = std::net::TcpStream::connect(&real).unwrap();
            write!(up, "{first}\r\nHost: {real}\r\nConnection: close\r\nX-Board: 1\r\n").unwrap();
            for (k, v) in headers.iter().filter(|(k, _)| matches!(k.as_str(), "authorization" | "content-type" | "x-filename" | "range")) {
                write!(up, "{k}: {v}\r\n").unwrap();
            }
            write!(up, "Content-Length: {}\r\n\r\n", body.len()).unwrap();
            up.write_all(&body).unwrap();
            let (status, _, back) = read_message(&mut BufReader::new(up));
            let _ = write!(conn, "{status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", back.len());
            let _ = conn.write_all(&back);
        }
    });
    (addr, reads)
}

#[test]
fn what_a_reader_wrote_goes_up_once_they_may_edit() {
    for by_hand in [true, false] {
        let t = tempfile::tempdir().unwrap();
        let (cloud, a) = (t.path().join("cloud"), t.path().join("a"));
        let (_srv, real) = serve(&cloud);
        let (url, reads) = reader(&real);
        let sync = || if by_hand { ok(&a, &url, &["sync", "--board", "s"]); } else { round_on(&a, &url, "s") };
        let waiting = || bare(&a, &["sync", "--board", "s", "--status"]).split(" events pending").next().unwrap().to_string();
        let card = |home: &Path| bare(home, &["show", "1", "--board", "s", "--events", "0"]);
        two_boards(&cloud);
        ok(&a, &url, &["sync", "--board", "s"]);
        assert!(card(&a).contains("Hero"));
        assert_eq!(waiting(), "s: 0");

        bare(&a, &["note", "1", "nota do leitor", "--board", "s"]);
        bare(&a, &["add", "2", "--title", "Card do leitor", "--board", "s"]);
        let f = t.path().join("nota.txt");
        std::fs::write(&f, "conteudo").unwrap();
        bare(&a, &["attach", "1", f.to_str().unwrap(), "--board", "s"]);
        let mine = waiting();
        assert_ne!(mine, "s: 0");
        for n in ["primeira", "segunda"] {
            bare(&cloud, &["note", "1", &format!("nota {n} do Cloud"), "--board", "s"]);
            sync();
            assert!(card(&a).contains(&format!("nota {n} do Cloud")), "by hand {by_hand}: a reader still receives");
            assert_eq!(waiting(), mine, "by hand {by_hand}: what the reader wrote waits, and what came does not");
        }
        assert!(!card(&cloud).contains("nota do leitor"));

        reads.store(false, std::sync::atomic::Ordering::SeqCst);
        sync();
        assert_eq!(waiting(), "s: 0");
        for home in [&cloud, &a] {
            let one = card(home);
            assert_eq!((one.matches("nota do leitor").count(), one.matches("nota segunda do Cloud").count()), (1, 1), "by hand {by_hand}: {one}");
            assert!(bare(home, &["summary", "--all", "--board", "s"]).contains("Card do leitor"));
            assert!(!bare(home, &["show", "1", "--board", "s", "--events", "0", "--json"]).contains("\"conflict\""), "by hand {by_hand}: nothing was in dispute");
        }
        assert_eq!(std::fs::read_to_string(cloud.join("s/files/1/nota.txt")).unwrap(), "conteudo");
        assert!(ok(&a, &url, &["sync", "--board", "s"]).contains("sent 0 cards, got 0 events"));
    }
}

#[test]
fn the_batch_route_checks_each_board_of_a_guest() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    for b in ["p", "q"] {
        bare(&home, &["init", b, "--title", b]);
        bare(&home, &["add", "1", "--title", "A", "--board", b]);
    }
    rusqlite::Connection::open(home.join("devboard.db")).unwrap().execute("DELETE FROM meta WHERE key = 'person'", []).unwrap();
    let token = "s3cret-token-for-tests-0123456789";
    let mut child = Command::new(env!("CARGO_BIN_EXE_devboard"))
        .args(["serve", "--port", "0", "--behind"])
        .env_remove("DEVBOARD_ROLLOUTS")
        .env_remove("DEVBOARD_CLOUD_URL")
        .env("DEVBOARD_HOME", &home)
        .env("DEVBOARD_NOTIFY", "0")
        .env("DEVBOARD_BEHIND_TOKEN", token)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();
    let _srv = Srv(child);
    let addr = line.split("http://").nth(1).unwrap().split('/').next().unwrap().to_string();
    let note = |text: &str| serde_json::json!({"since": 0, "cards": [{"id": "1", "events": [serde_json::json!({"ts": "2026-01-01T10:00:00+00:00", "by": "ana", "kind": "note", "note": text}).to_string()]}]});
    let push = |role: &str, boards: &str, body: serde_json::Value| {
        let body = body.to_string();
        let mut c = std::net::TcpStream::connect(&addr).unwrap();
        write!(c, "POST /api/sync HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nX-Board: 1\r\nAuthorization: Bearer {token}\r\nX-AnyBoard-User: ana\r\nX-AnyBoard-Role: {role}\r\nX-AnyBoard-Boards: {boards}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
        read_message(&mut BufReader::new(c))
    };
    for role in ["viewer", "commenter"] {
        let (status, _, back) = push(role, "p,q", serde_json::json!({"boards": {"p": note("lote do leitor"), "q": note("lote do leitor")}}));
        assert!(status.contains(" 200 "), "{role}: {status}");
        let back: serde_json::Value = serde_json::from_slice(&back).unwrap();
        assert!(back["boards"]["p"]["cards"].is_array(), "{role}: a reader still gets the changes: {back}");
        assert_eq!(back["boards"]["p"]["read"], true, "{role}: the answer says nothing was taken: {back}");
    }
    for b in ["p", "q"] {
        assert!(!bare(&home, &["show", "1", "--board", b, "--events", "0"]).contains("lote do leitor"), "a reader writes nothing through the batch");
    }
    let (status, _, back) = push("editor", "p", serde_json::json!({"boards": {"p": note("lote em p"), "q": note("lote em q")}}));
    assert!(status.contains(" 200 "), "{status}: {}", String::from_utf8_lossy(&back));
    let back: serde_json::Value = serde_json::from_slice(&back).unwrap();
    assert_eq!(back["boards"]["q"]["status"], 404, "{back}");
    assert!(back["boards"]["q"]["error"].is_string(), "{back}");
    assert!(back["seq"].is_i64() && back["boards"]["p"]["cards"].is_array(), "{back}");
    assert!(bare(&home, &["show", "1", "--board", "p", "--events", "0"]).contains("lote em p"));
    assert!(!bare(&home, &["show", "1", "--board", "q", "--events", "0"]).contains("lote em q"));
}

struct Live {
    url: String,
    seen: std::sync::Arc<std::sync::Mutex<Vec<(String, serde_json::Value)>>>,
    down: std::sync::Arc<std::sync::atomic::AtomicBool>,
    streams: std::sync::Arc<std::sync::Mutex<Vec<std::net::TcpStream>>>,
    brief: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl Live {
    /// Starts a fake Cloud in front of the real one at `real`, serving every connection on a thread of its own: `seen` logs (method and path, JSON body) of each request, or `DOWN` for one dropped while `down` is set; `POST /api/sync` is answered after `delay`; `GET /api/sync/events` is a held event stream, kept in `streams`, when `stream` is set (one that ends right after its first ping while `brief` is set), else 404; every other request goes to the real Cloud.
    fn start(real: &str, delay: std::time::Duration, stream: bool) -> Live {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let live = Live { url: format!("http://{}", listener.local_addr().unwrap()), seen: Default::default(), down: Default::default(), streams: Default::default(), brief: Default::default() };
        let (real, seen, down, streams, brief) = (real.trim_start_matches("http://").to_string(), live.seen.clone(), live.down.clone(), live.streams.clone(), live.brief.clone());
        std::thread::spawn(move || {
            for conn in listener.incoming() {
                let (real, seen, down, streams, brief) = (real.clone(), seen.clone(), down.clone(), streams.clone(), brief.clone());
                std::thread::spawn(move || {
                    let mut conn = conn.unwrap();
                    if down.load(std::sync::atomic::Ordering::SeqCst) {
                        seen.lock().unwrap().push(("DOWN".into(), serde_json::Value::Null));
                        return;
                    }
                    let (first, headers, body) = read_message(&mut BufReader::new(conn.try_clone().unwrap()));
                    let mut parts = first.split(' ');
                    let (method, path) = (parts.next().unwrap().to_string(), parts.next().unwrap().to_string());
                    seen.lock().unwrap().push((format!("{method} {path}"), serde_json::from_slice(&body).unwrap_or_default()));
                    if path == "/api/sync/events" {
                        if stream {
                            write!(conn, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\n\r\n: ping\n\n").unwrap();
                            if !brief.load(std::sync::atomic::Ordering::SeqCst) {
                                streams.lock().unwrap().push(conn);
                            }
                        } else {
                            let _ = write!(conn, "HTTP/1.1 404 X\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                        }
                        return;
                    }
                    if method == "POST" && path == "/api/sync" {
                        std::thread::sleep(delay);
                    }
                    let auth = headers.iter().find(|(k, _)| k == "authorization").map(|(_, v)| v.clone()).unwrap_or_default();
                    let mut up = std::net::TcpStream::connect(&real).unwrap();
                    write!(up, "{method} {path} HTTP/1.1\r\nHost: {real}\r\nConnection: close\r\nX-Board: 1\r\nAuthorization: {auth}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n", body.len()).unwrap();
                    up.write_all(&body).unwrap();
                    let (status, _, back) = read_message(&mut BufReader::new(up));
                    let code = status.split(' ').nth(1).unwrap().to_string();
                    let _ = write!(conn, "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", back.len());
                    let _ = conn.write_all(&back);
                });
            }
        });
        live
    }

    /// Returns how many requests of the log are `what` (method and path).
    fn count(&self, what: &str) -> usize {
        self.seen.lock().unwrap().iter().filter(|(p, _)| p == what).count()
    }

    /// Writes `line` and a blank line to every open event stream.
    fn emit(&self, line: &str) {
        for s in self.streams.lock().unwrap().iter_mut() {
            let _ = write!(s, "{line}\n\n");
        }
    }
}

/// Runs the devboard CLI on data root `home` with the Cloud at `url`, `boards` as `DEVBOARD_CLOUD_BOARDS` and the test key, failing the test when the command fails.
fn cli(home: &Path, url: &str, boards: &str, args: &[&str]) -> String {
    let o = Command::new(env!("CARGO_BIN_EXE_devboard"))
        .args(args)
        .env_remove("DEVBOARD_ROLLOUTS")
        .env("DEVBOARD_HOME", home)
        .env("DEVBOARD_NOTIFY", "0")
        .env("DEVBOARD_CLOUD_URL", url)
        .env("DEVBOARD_CLOUD_KEY", "ab_live_test")
        .env("DEVBOARD_CLOUD_BOARDS", boards)
        .output()
        .unwrap();
    assert!(o.status.success(), "{args:?}: {}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).into_owned()
}

/// Starts `devboard serve --port 0` on data root `home` with the Cloud at `url`, `boards` as `DEVBOARD_CLOUD_BOARDS`, the test key and the extra variables `env`.
fn pumping(home: &Path, url: &str, boards: &str, env: &[(&str, &str)]) -> Srv {
    let mut c = Command::new(env!("CARGO_BIN_EXE_devboard"));
    c.args(["serve", "--port", "0"])
        .env_remove("DEVBOARD_ROLLOUTS")
        .env("DEVBOARD_HOME", home)
        .env("DEVBOARD_NOTIFY", "0")
        .env("DEVBOARD_CLOUD_URL", url)
        .env("DEVBOARD_CLOUD_KEY", "ab_live_test")
        .env("DEVBOARD_CLOUD_BOARDS", boards)
        .envs(env.iter().copied())
        .stdout(Stdio::null());
    Srv(c.spawn().unwrap())
}

/// Returns whether `check` turns true within `secs` seconds, checking every 50 ms.
fn until(secs: f64, mut check: impl FnMut() -> bool) -> bool {
    let end = std::time::Instant::now() + std::time::Duration::from_secs_f64(secs);
    while std::time::Instant::now() < end {
        if check() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    check()
}

/// Returns whether card 1 of board s on data root `home` shows `text`, false while the board or the card is missing.
fn shows(home: &Path, text: &str) -> bool {
    let o = Command::new(env!("CARGO_BIN_EXE_devboard")).args(["show", "1", "--board", "s", "--events", "0"]).env_remove("DEVBOARD_CLOUD_URL").env("DEVBOARD_HOME", home).output().unwrap();
    String::from_utf8_lossy(&o.stdout).contains(text)
}

/// Returns whether a process holds the sync sender lock of data root `home`, by trying to take it.
fn sending(home: &Path) -> bool {
    std::fs::OpenOptions::new().write(true).open(home.join("sync.lock")).is_ok_and(|f| f.try_lock().is_err())
}

/// Returns whether a `devboard sync --drain` of data root `home` is running on this machine, read from /proc (always false where there is none).
fn draining(home: &Path) -> bool {
    let want = format!("DEVBOARD_HOME={}", home.display());
    std::fs::read_dir("/proc").into_iter().flatten().flatten().any(|p| {
        let cmd = std::fs::read(p.path().join("cmdline")).unwrap_or_default();
        let env = std::fs::read(p.path().join("environ")).unwrap_or_default();
        cmd.split(|b| *b == 0).any(|a| a == b"--drain") && env.split(|b| *b == 0).any(|a| a == want.as_bytes())
    })
}

#[test]
fn cli_returns_without_waiting_for_the_cloud() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a) = (t.path().join("cloud"), t.path().join("a"));
    let (_srv, real) = serve(&cloud);
    let live = Live::start(&real, std::time::Duration::from_secs(10), false);
    bare(&a, &["init", "s", "--title", "Site"]);
    bare(&a, &["add", "1", "--title", "Hero", "--board", "s"]);
    let took = (0..3)
        .map(|_| {
            let start = std::time::Instant::now();
            cli(&a, &live.url, "s", &["note", "1", "sem esperar a rede", "--board", "s"]);
            start.elapsed()
        })
        .min()
        .unwrap();
    assert!(took < std::time::Duration::from_secs(2), "the CLI waited {took:?}");
    assert!(until(20.0, || shows(&cloud, "sem esperar a rede")), "{:?}", live.seen.lock().unwrap());
}

#[test]
fn a_burst_goes_out_in_one_request() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a) = (t.path().join("cloud"), t.path().join("a"));
    let (_srv, real) = serve(&cloud);
    let live = Live::start(&real, std::time::Duration::ZERO, false);
    bare(&a, &["init", "s", "--title", "Site"]);
    bare(&a, &["add", "1", "--title", "Hero", "--board", "s"]);
    let start = std::time::Instant::now();
    for i in 0..20 {
        cli(&a, &live.url, "s", &["note", "1", &format!("rajada {i}"), "--board", "s"]);
    }
    let windows = start.elapsed().as_millis() as usize / 1500;
    assert!(until(15.0, || shows(&cloud, "rajada 19")), "{:?}", live.seen.lock().unwrap());
    std::thread::sleep(std::time::Duration::from_secs(3));
    let seen = live.seen.lock().unwrap().clone();
    let posts: Vec<&serde_json::Value> = seen.iter().filter(|(p, _)| p.starts_with("POST /api/sync")).map(|(_, b)| b).collect();
    assert!(posts.len() <= 1 + windows, "{} sends in {windows} quiet windows: {seen:?}", posts.len());
    assert_eq!(posts.iter().map(|p| p.to_string().matches("rajada ").count()).sum::<usize>(), 20, "{seen:?}");
}

#[test]
fn only_one_sender_at_a_time() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a) = (t.path().join("cloud"), t.path().join("a"));
    let (_srv, real) = serve(&cloud);
    let live = Live::start(&real, std::time::Duration::ZERO, false);
    bare(&a, &["init", "s", "--title", "Site"]);
    bare(&a, &["add", "1", "--title", "Hero", "--board", "s"]);
    cli(&a, &live.url, "s", &["note", "1", "sem app", "--board", "s"]);
    if cfg!(target_os = "linux") {
        assert!(until(1.0, || draining(&a)), "with no app running the CLI starts a sender");
    }
    assert!(until(15.0, || shows(&cloud, "sem app")));
    assert!(until(10.0, || !sending(&a)));
    let _app = pumping(&a, &live.url, "s", &[]);
    assert!(until(10.0, || sending(&a)), "the server takes the sender lock");
    cli(&a, &live.url, "s", &["note", "1", "com app", "--board", "s"]);
    if cfg!(target_os = "linux") {
        assert!(!until(1.5, || draining(&a)), "with a server running the CLI starts no sender");
    }
    assert!(until(15.0, || shows(&cloud, "com app")), "the server sends it");
}

#[test]
fn offline_keeps_the_queue() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a) = (t.path().join("cloud"), t.path().join("a"));
    let (_srv, real) = serve(&cloud);
    let live = Live::start(&real, std::time::Duration::ZERO, false);
    live.down.store(true, std::sync::atomic::Ordering::SeqCst);
    bare(&a, &["init", "s", "--title", "Site"]);
    bare(&a, &["add", "1", "--title", "Hero", "--board", "s"]);
    cli(&a, &live.url, "s", &["note", "1", "sem rede", "--board", "s"]);
    assert!(until(15.0, || live.count("DOWN") > 0));
    assert!(until(15.0, || !sending(&a)));
    let waiting = bare(&a, &["sync", "--board", "s", "--status"]);
    assert!(waiting.contains(" events pending") && !waiting.contains("s: 0 events pending"), "{waiting}");
    live.down.store(false, std::sync::atomic::Ordering::SeqCst);
    live.seen.lock().unwrap().clear();
    cli(&a, &live.url, "s", &["sync", "--drain"]);
    assert_eq!(live.count("POST /api/sync"), 1, "{:?}", live.seen.lock().unwrap());
    assert!(bare(&a, &["sync", "--board", "s", "--status"]).contains("s: 0 events pending"));
    assert!(shows(&cloud, "sem rede"));
}

#[test]
fn a_cloud_event_pulls_at_once() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a) = (t.path().join("cloud"), t.path().join("a"));
    let (_srv, real) = serve(&cloud);
    let live = Live::start(&real, std::time::Duration::ZERO, true);
    bare(&a, &["init", "s", "--title", "Site"]);
    bare(&a, &["add", "1", "--title", "Hero", "--board", "s"]);
    let _app = pumping(&a, &live.url, "s", &[]);
    assert!(until(15.0, || !live.streams.lock().unwrap().is_empty() && live.count("POST /api/sync") > 0), "{:?}", live.seen.lock().unwrap());
    std::thread::sleep(std::time::Duration::from_secs(4));
    let before = live.count("POST /api/sync");
    live.emit(r#"data: {"board":"s","seq":9}"#);
    assert!(until(2.0, || live.count("POST /api/sync") > before), "{:?}", live.seen.lock().unwrap());
}

#[test]
fn a_cloud_without_the_stream_is_polled() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a) = (t.path().join("cloud"), t.path().join("a"));
    let (_srv, real) = serve(&cloud);
    let live = Live::start(&real, std::time::Duration::ZERO, false);
    bare(&a, &["init", "s", "--title", "Site"]);
    bare(&a, &["add", "1", "--title", "Hero", "--board", "s"]);
    let _app = pumping(&a, &live.url, "s", &[("DEVBOARD_SYNC_PULL_MS", "500")]);
    assert!(until(15.0, || live.count("GET /api/sync/events") > 0 && live.count("POST /api/sync") > 0), "{:?}", live.seen.lock().unwrap());
    let before = live.count("POST /api/sync");
    assert!(until(15.0, || live.count("POST /api/sync") >= before + 3), "{:?}", live.seen.lock().unwrap());
}

#[test]
fn an_endless_line_on_the_stream_drops_it() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a) = (t.path().join("cloud"), t.path().join("a"));
    let (_srv, real) = serve(&cloud);
    let live = Live::start(&real, std::time::Duration::ZERO, true);
    bare(&a, &["init", "s", "--title", "Site"]);
    let _app = pumping(&a, &live.url, "s", &[]);
    assert!(until(15.0, || !live.streams.lock().unwrap().is_empty()), "{:?}", live.seen.lock().unwrap());
    let long = format!("data: {}", "x".repeat(200 << 10));
    for s in live.streams.lock().unwrap().iter_mut() {
        let _ = s.write_all(long.as_bytes());
    }
    assert!(until(15.0, || live.count("GET /api/sync/events") >= 2), "a line over the limit ends the stream and it connects again: {:?}", live.seen.lock().unwrap());
}

#[test]
fn a_stream_that_ends_at_once_waits_longer_each_time() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a) = (t.path().join("cloud"), t.path().join("a"));
    let (_srv, real) = serve(&cloud);
    let live = Live::start(&real, std::time::Duration::ZERO, true);
    live.brief.store(true, std::sync::atomic::Ordering::SeqCst);
    bare(&a, &["init", "s", "--title", "Site"]);
    let _app = pumping(&a, &live.url, "s", &[]);
    assert!(until(15.0, || live.count("GET /api/sync/events") > 0), "{:?}", live.seen.lock().unwrap());
    std::thread::sleep(std::time::Duration::from_secs(13));
    assert!(live.count("GET /api/sync/events") <= 2, "a stream that ends at once is not opened again every 5 s: {:?}", live.seen.lock().unwrap());
}

/// Starts the page server on data root `home` signed to the Cloud at `url` with a key, and returns it with its address.
fn serve_signed(home: &Path, url: &str) -> (Srv, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_devboard"))
        .args(["serve", "--port", "0"])
        .env_remove("DEVBOARD_ROLLOUTS")
        .env_remove("DEVBOARD_CLOUD_BOARDS")
        .env("DEVBOARD_HOME", home)
        .env("DEVBOARD_NOTIFY", "0")
        .env("DEVBOARD_CLOUD_URL", url)
        .env("DEVBOARD_CLOUD_KEY", "ab_live_test")
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();
    let port = line.split("127.0.0.1:").nth(1).unwrap().split('/').next().unwrap().to_string();
    (Srv(child), format!("http://127.0.0.1:{port}"))
}

/// Posts `body` to `path` of the page server at `page` as the page does and returns the HTTP status and the answer.
fn post_cloud(page: &str, path: &str, body: serde_json::Value) -> (u16, serde_json::Value) {
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    let mut r = agent.post(format!("{page}{path}")).header("Content-Type", "application/json").header("X-Board", "1").header("X-Board-Key", key_of(page)).send(body.to_string()).unwrap();
    (r.status().as_u16(), serde_json::from_str(&r.body_mut().read_to_string().unwrap()).unwrap_or_default())
}

#[test]
fn sync_all_takes_every_board_but_the_personal_one() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a) = (t.path().join("cloud"), t.path().join("a"));
    let (_srv, url) = serve(&cloud);
    two_boards(&a);
    let (_page, page) = serve_signed(&a, &url);
    let (code, status) = post_cloud(&page, "/api/cloud/all", serde_json::json!({"on": true}));
    assert_eq!(code, 200, "{status}");
    let boards = status["boards"].as_array().unwrap();
    assert_eq!(boards.len(), 2, "{status}");
    assert!(boards.iter().all(|b| b["on"] == true), "{status}");
    assert!(until(15.0, || shows_on(&cloud, "s", "Hero") && shows_on(&cloud, "t", "Banner")));
    assert_eq!(post_cloud(&page, "/api/cloud/all", serde_json::json!({"on": "yes"})).0, 400);
    let (_, off) = post_cloud(&page, "/api/cloud/all", serde_json::json!({"on": false}));
    assert!(off["boards"].as_array().unwrap().iter().all(|b| b["on"] == false), "{off}");
}

#[test]
fn a_board_created_after_sync_all_syncs() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a) = (t.path().join("cloud"), t.path().join("a"));
    let (_srv, url) = serve(&cloud);
    two_boards(&a);
    let (_page, page) = serve_signed(&a, &url);
    assert_eq!(post_cloud(&page, "/api/cloud/all", serde_json::json!({"on": true})).0, 200);
    ok(&a, &url, &["init", "u", "--title", "Late"]);
    ok(&a, &url, &["add", "1", "--title", "Nasceu depois", "--board", "u"]);
    assert!(until(20.0, || shows_on(&cloud, "u", "Nasceu depois")));
}

#[test]
fn a_board_switched_off_stays_out() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a) = (t.path().join("cloud"), t.path().join("a"));
    let (_srv, url) = serve(&cloud);
    two_boards(&a);
    let (_page, page) = serve_signed(&a, &url);
    assert_eq!(post_cloud(&page, "/api/cloud/all", serde_json::json!({"on": true})).0, 200);
    assert!(until(15.0, || shows_on(&cloud, "t", "Banner")));
    let (code, status) = post_cloud(&page, "/api/cloud/boards/t", serde_json::json!({"on": false}));
    assert_eq!(code, 200, "{status}");
    let on: Vec<(&str, bool)> = status["boards"].as_array().unwrap().iter().map(|b| (b["id"].as_str().unwrap(), b["on"].as_bool().unwrap())).collect();
    assert_eq!(on, [("s", true), ("t", false)]);
    ok(&a, &url, &["add", "2", "--title", "Fica so aqui", "--board", "t"]);
    ok(&a, &url, &["add", "2", "--title", "Vai junto", "--board", "s"]);
    assert!(until(20.0, || shows_on(&cloud, "s", "Vai junto")));
    assert!(!bare(&cloud, &["summary", "--all", "--board", "t"]).contains("Fica so aqui"));
    ok(&a, &url, &["init", "w", "--title", "Novo"]);
    ok(&a, &url, &["add", "1", "--title", "Novo card", "--board", "w"]);
    assert!(until(20.0, || shows_on(&cloud, "w", "Novo card")));
    assert!(!bare(&cloud, &["summary", "--all", "--board", "t"]).contains("Fica so aqui"), "a board off stays off while others are added");
    let (_, back) = post_cloud(&page, "/api/cloud/boards/t", serde_json::json!({"on": true}));
    assert!(back["boards"].as_array().unwrap().iter().any(|b| b["id"] == "t" && b["on"] == true), "{back}");
    assert!(bare(&cloud, &["summary", "--all", "--board", "t"]).contains("Fica so aqui"), "switching it back on sends what was waiting");
}

/// Returns whether the summary of board `board` on data root `home` shows `text`, false while the board is missing.
fn shows_on(home: &Path, board: &str, text: &str) -> bool {
    let o = Command::new(env!("CARGO_BIN_EXE_devboard")).args(["summary", "--all", "--board", board]).env_remove("DEVBOARD_CLOUD_URL").env("DEVBOARD_HOME", home).output().unwrap();
    String::from_utf8_lossy(&o.stdout).contains(text)
}

/// Returns whether data root `home` has board `board` archived, as `devboard boards --all` shows it.
fn is_archived(home: &Path, board: &str) -> bool {
    bare(home, &["boards", "--all"]).lines().any(|l| l.starts_with(&format!("{board} ")) && l.contains("archived"))
}

#[test]
fn archiving_and_restoring_a_board_travel_both_ways() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a, b) = (t.path().join("cloud"), t.path().join("a"), t.path().join("b"));
    let (_srv, url) = serve(&cloud);
    ok(&a, &url, &["init", "s", "--title", "Site"]);
    ok(&a, &url, &["sync", "--board", "s"]);
    ok(&b, &url, &["sync", "--board", "s"]);

    at(&a, &url, "2030-01-01T10:00:00+00:00", &["archive", "s"]);
    ok(&a, &url, &["sync", "--board", "s"]);
    assert!(is_archived(&cloud, "s"));
    ok(&b, &url, &["sync", "--board", "s"]);
    assert!(is_archived(&b, "s"));

    ok(&b, &url, &["add", "1", "--title", "Depois", "--board", "s"]);
    ok(&b, &url, &["sync", "--board", "s"]);
    ok(&a, &url, &["sync", "--board", "s"]);
    assert!(is_archived(&a, "s") && is_archived(&cloud, "s"), "a card change does not bring the board back");

    at(&cloud, &url, "2030-01-01T11:00:00+00:00", &["unarchive", "s"]);
    ok(&a, &url, &["sync", "--board", "s"]);
    ok(&b, &url, &["sync", "--board", "s"]);
    assert!(!is_archived(&a, "s") && !is_archived(&b, "s"));
    ok(&a, &url, &["sync", "--board", "s"]);
    assert!(ok(&a, &url, &["sync", "--board", "s"]).contains("got 0 events"), "applying it writes nothing to send back");
}

#[test]
fn the_newest_archiving_rules_whatever_arrives_last() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a, b) = (t.path().join("cloud"), t.path().join("a"), t.path().join("b"));
    let (_srv, url) = serve(&cloud);
    ok(&a, &url, &["init", "s", "--title", "Site"]);
    ok(&a, &url, &["sync", "--board", "s"]);
    ok(&b, &url, &["sync", "--board", "s"]);
    at(&b, &url, "2030-01-01T10:00:00+00:00", &["unarchive", "s"]);
    at(&a, &url, "2030-01-01T08:00:00-03:00", &["archive", "s"]);
    ok(&a, &url, &["sync", "--board", "s"]);
    ok(&b, &url, &["sync", "--board", "s"]);
    ok(&a, &url, &["sync", "--board", "s"]);
    assert!([&cloud, &a, &b].iter().all(|h| is_archived(h, "s")), "an older restore that arrives later changes nothing");

    at(&a, &url, "2030-01-01T11:00:00+00:00", &["unarchive", "s"]);
    ok(&a, &url, &["sync", "--board", "s"]);
    ok(&b, &url, &["sync", "--board", "s"]);
    assert!([&cloud, &a, &b].iter().all(|h| !is_archived(h, "s")), "undone in the same second, the last action still rules");
}

#[test]
fn an_archiving_an_older_version_received_applies_on_the_next_sync() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a) = (t.path().join("cloud"), t.path().join("a"));
    let (_srv, url) = serve(&cloud);
    ok(&a, &url, &["init", "s", "--title", "Site"]);
    ok(&a, &url, &["sync", "--board", "s"]);
    ok(&a, &url, &["archive", "s"]);
    ok(&a, &url, &["sync", "--board", "s"]);
    rusqlite::Connection::open(cloud.join("devboard.db")).unwrap().execute("DELETE FROM archive_log", []).unwrap();
    assert!(!is_archived(&cloud, "s"));
    ok(&a, &url, &["sync", "--board", "s"]);
    assert!(is_archived(&cloud, "s") && is_archived(&a, "s"));
}

#[test]
fn an_archived_board_the_cloud_does_not_have_waits_for_a_yes() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a) = (t.path().join("cloud"), t.path().join("a"));
    let (_srv, url) = serve(&cloud);
    two_boards(&a);
    bare(&a, &["archive", "t"]);
    round_on(&a, &url, "s,t");
    assert!(ok(&a, &url, &["sync", "--board", "t"]).contains("t: archived and not on the Cloud yet, skipped"));
    let there = bare(&cloud, &["boards", "--all"]);
    assert!(there.contains("s ") && !there.lines().any(|l| l.starts_with("t ")), "{there}");
    ok(&a, &url, &["sync", "--board", "t", "--include-archived"]);
    assert!(is_archived(&cloud, "t"));
}

/// Returns why the last sync of board `board` on data root `home` failed, None when no failure is on record.
fn sync_error(home: &Path, board: &str) -> Option<String> {
    let db = rusqlite::Connection::open(home.join("devboard.db")).unwrap();
    db.query_row("SELECT value FROM meta WHERE key = ?1", [format!("sync.{board}.error")], |r| r.get(0)).ok()
}

#[test]
fn a_failure_stays_on_its_board_until_that_board_syncs() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a) = (t.path().join("cloud"), t.path().join("a"));
    let (_srv, url) = serve(&cloud);
    two_boards(&a);
    let (refusing, _) = fake(&url, None, Some("t"));
    round_on(&a, &refusing, "s,t");
    assert_eq!((sync_error(&a, "s"), sync_error(&a, "t").as_deref()), (None, Some("access")));
    ok(&a, &refusing, &["sync", "--board", "s"]);
    assert_eq!(sync_error(&a, "t").as_deref(), Some("access"), "another board that syncs later does not hide it");
    ok(&a, &url, &["sync", "--board", "t"]);
    assert_eq!(sync_error(&a, "t"), None);
}

#[test]
fn a_sync_by_hand_that_fails_is_on_the_status_of_the_page() {
    let t = tempfile::tempdir().unwrap();
    let a = t.path().join("a");
    two_boards(&a);
    let nowhere = "http://127.0.0.1:9";
    assert!(!dev(&a, nowhere, &["sync", "--board", "s"]).status.success());
    assert_eq!(sync_error(&a, "s").as_deref(), Some("offline"));
    let (_page, page) = serve_signed(&a, nowhere);
    let (_, status) = post_cloud(&page, "/api/cloud/cancel", serde_json::json!({}));
    let errors: Vec<&serde_json::Value> = status["boards"].as_array().unwrap().iter().map(|b| &b["error"]).collect();
    assert_eq!(errors, [&serde_json::json!("offline"), &serde_json::Value::Null], "{status}");
}

#[test]
fn a_newer_note_or_title_keeps_the_ticks_of_the_other_machine() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a, b) = (t.path().join("cloud"), t.path().join("a"), t.path().join("b"));
    let (_srv, url) = serve(&cloud);
    ok(&a, &url, &["init", "s", "--title", "Site"]);
    for card in ["1", "2"] {
        at(&a, &url, "2026-01-01T10:00:00+00:00", &["add", card, "--title", "Hero", "--board", "s"]);
        at(&a, &url, "2026-01-01T10:01:00+00:00", &["set", card, "--item", "one", "--item", "two", "--board", "s"]);
    }
    for h in [&a, &b] {
        ok(h, &url, &["sync", "--board", "s"]);
    }
    for card in ["1", "2"] {
        at(&a, &url, "2026-01-01T11:00:00+00:00", &["check", card, "1", "--board", "s"]);
    }
    at(&b, &url, "2026-01-01T12:00:00+00:00", &["note", "1", "draft sent", "--board", "s"]);
    at(&b, &url, "2026-01-01T12:00:00+00:00", &["set", "2", "--title", "Banner", "--board", "s"]);
    for h in [&a, &b, &a] {
        ok(h, &url, &["sync", "--board", "s"]);
    }
    for (name, h) in [("a", &a), ("b", &b), ("cloud", &cloud)] {
        for (card, title) in [("1", "# Hero"), ("2", "# Banner")] {
            let v: serde_json::Value = serde_json::from_str(&ok(h, &url, &["show", card, "--board", "s", "--json"])).unwrap();
            let md = v["md"].as_str().unwrap().replace('\r', "");
            assert!(md.starts_with(title) && md.contains("- [x] one\n- [ ] two"), "{name} {card}: {md}");
            let when = |s: &str| devboard::model::time::parse_ts(s).unwrap();
            assert_eq!(when(v["updated"].as_str().unwrap()), when("2026-01-01T12:00:00+00:00"), "{name} {card}: the note is the last change");
        }
    }
}

#[test]
fn a_long_history_goes_in_parts_and_arrives_whole() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a, b) = (t.path().join("cloud"), t.path().join("a"), t.path().join("b"));
    let (_srv, real) = serve(&cloud);
    let (url, seen) = fake(&real, None, None);
    bare(&a, &["init", "s", "--title", "Site"]);
    bare(&a, &["add", "1", "--title", "Hero", "--board", "s"]);
    {
        let db = devboard::store::db::Db::open_rw(&a).unwrap();
        for n in 0..30 {
            let ev = serde_json::json!({"ts": format!("2026-01-01T10:00:{n:02}+00:00"), "by": "claude-1", "kind": "note", "note": format!("part {n} {}", "x".repeat(400_000))});
            devboard::store::board::insert_event(&db.conn, "s", "1", ev.as_object().unwrap(), None).unwrap();
        }
    }
    bare(&a, &["add", "2", "--title", "Rodape", "--board", "s"]);
    ok(&a, &url, &["sync", "--board", "s"]);
    let sizes: Vec<usize> = requests(&seen, "POST /api/sync/s").iter().map(|r| r.to_string().len()).collect();
    assert!(sizes.len() > 2 && sizes.iter().all(|n| *n < 5 << 20), "{sizes:?}");
    ok(&b, &url, &["sync", "--board", "s"]);
    for h in [&a, &b] {
        assert!(bare(h, &["sync", "--board", "s", "--status"]).contains("s: 0 events pending"));
    }
    let lines = |h: &Path| -> Vec<String> {
        let db = devboard::store::db::Db::open_ro(h).unwrap().unwrap();
        let mut st = db.conn.prepare("SELECT line FROM events WHERE board = 's' ORDER BY line").unwrap();
        let rows = st.query_map([], |r| r.get(0)).unwrap();
        rows.map(|r| r.unwrap()).collect()
    };
    let all = lines(&a);
    assert!(all.len() >= 32, "{}", all.len());
    assert!(all == lines(&cloud) && all == lines(&b), "every copy has the same history");
    assert!(bare(&b, &["summary", "--all", "--board", "s"]).contains("Rodape"));
}

#[test]
fn what_two_machines_add_to_a_text_at_the_same_time_all_stays() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a, b, c) = (t.path().join("cloud"), t.path().join("a"), t.path().join("b"), t.path().join("c"));
    let (_srv, url) = serve(&cloud);
    ok(&a, &url, &["init", "s", "--title", "Site"]);
    at(&a, &url, "2026-01-01T10:00:00+00:00", &["add", "1", "--title", "Hero", "--item", "base", "--board", "s"]);
    for h in [&a, &b, &c] {
        ok(h, &url, &["sync", "--board", "s"]);
    }
    at(&a, &url, "2026-01-01T11:00:00+00:00", &["set", "1", "--title", "Hero A", "--item", "from a", "--by", "ana", "--board", "s"]);
    at(&b, &url, "2026-01-01T12:00:00+00:00", &["set", "1", "--item", "from b", "--by", "bia", "--board", "s"]);
    at(&c, &url, "2026-01-01T13:00:00+00:00", &["check", "1", "1", "--by", "cau", "--board", "s"]);
    for h in [&c, &b, &a, &c, &b, &a] {
        ok(h, &url, &["sync", "--board", "s"]);
    }
    let read = |h: &Path| -> serde_json::Value { serde_json::from_str(&ok(h, &url, &["show", "1", "--board", "s", "--events", "0", "--json"])).unwrap() };
    let md = read(&cloud)["md"].as_str().unwrap().to_string();
    assert!(md.starts_with("# Hero A\n") && md.contains("- [x] base\n- [ ] from a\n- [ ] from b\n"), "{md}");
    for h in [&a, &b, &c, &cloud] {
        let v = read(h);
        assert_eq!(v["md"], md.as_str());
        assert!(!v.to_string().contains("\"conflict\""), "{v}");
        assert!(ok(h, &url, &["today", "--board", "s"]).lines().all(|l| !l.contains("lost to a newer one")));
    }
    assert!(ok(&a, &url, &["sync", "--board", "s"]).contains("sent 0 cards, got 0 events"));
}

/// Returns card `card` of board `s` on data root `h`, its events included.
fn whole(h: &Path, url: &str, card: &str) -> serde_json::Value {
    serde_json::from_str(&ok(h, url, &["show", card, "--board", "s", "--events", "0", "--json"])).unwrap()
}

#[test]
fn each_field_keeps_its_own_newest_change() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a, b) = (t.path().join("cloud"), t.path().join("a"), t.path().join("b"));
    let (_srv, url) = serve(&cloud);
    ok(&a, &url, &["init", "s", "--title", "Site"]);
    for (card, order) in [("1", [&a, &b, &a, &b]), ("2", [&b, &a, &b, &a])] {
        at(&a, &url, "2026-01-01T10:00:00+00:00", &["add", card, "--title", "Hero", "--board", "s"]);
        for h in [&a, &b] {
            ok(h, &url, &["sync", "--board", "s"]);
        }
        at(&a, &url, "2026-01-01T11:00:00+00:00", &["set", card, "--title", "Hero A", "--by", "ana", "--board", "s"]);
        at(&b, &url, "2026-01-01T12:00:00+00:00", &["set", card, "--title", "Hero B", "--by", "bia", "--board", "s"]);
        at(&a, &url, "2026-01-01T13:00:00+00:00", &["set", card, "--priority", "1", "--by", "ana", "--board", "s"]);
        for h in order {
            ok(h, &url, &["sync", "--board", "s"]);
        }
        for h in [&a, &b, &cloud] {
            let v = whole(h, &url, card);
            assert_eq!((&v["title"], &v["priority"]), (&"Hero B".into(), &1.into()), "{v}");
        }
    }
}

#[test]
fn a_title_and_a_text_changed_on_both_sides_list_the_title_once() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a, b) = (t.path().join("cloud"), t.path().join("a"), t.path().join("b"));
    let (_srv, url) = serve(&cloud);
    ok(&a, &url, &["init", "s", "--title", "Site"]);
    at(&a, &url, "2026-01-01T10:00:00+00:00", &["add", "1", "--title", "Hero", "--item", "base", "--board", "s"]);
    for h in [&a, &b] {
        ok(h, &url, &["sync", "--board", "s"]);
    }
    at(&a, &url, "2026-01-01T11:00:00+00:00", &["set", "1", "--title", "Hero A", "--item-text", "1", "from a", "--by", "ana", "--board", "s"]);
    at(&b, &url, "2026-01-01T12:00:00+00:00", &["set", "1", "--title", "Hero B", "--item-text", "1", "from b", "--by", "bia", "--board", "s"]);
    for h in [&a, &b, &a] {
        ok(h, &url, &["sync", "--board", "s"]);
    }
    for h in [&a, &b, &cloud] {
        let v = whole(h, &url, "1");
        let lost: Vec<&serde_json::Value> = v["events"].as_array().unwrap().iter().filter(|e| e["kind"] == "conflict").map(|e| &e["fields"]).collect();
        assert_eq!(lost.len(), 1, "{v}");
        assert_eq!(lost[0]["title"]["lost"], "Hero A");
        assert_eq!(lost[0]["md"]["gone"], serde_json::json!(["- [ ] from a"]));
    }
}

#[test]
fn a_line_taken_out_on_one_side_does_not_come_back() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a, b) = (t.path().join("cloud"), t.path().join("a"), t.path().join("b"));
    let (_srv, url) = serve(&cloud);
    ok(&a, &url, &["init", "s", "--title", "Site"]);
    at(&a, &url, "2026-01-01T10:00:00+00:00", &["add", "1", "--title", "Hero", "--item", "one", "--item", "two", "--item", "three", "--board", "s"]);
    for h in [&a, &b] {
        ok(h, &url, &["sync", "--board", "s"]);
    }
    at(&a, &url, "2026-01-01T11:00:00+00:00", &["item", "1", "--remove", "1", "--by", "ana", "--board", "s"]);
    at(&b, &url, "2026-01-01T12:00:00+00:00", &["item", "1", "four", "--by", "bia", "--board", "s"]);
    for h in [&a, &b, &a, &b] {
        ok(h, &url, &["sync", "--board", "s"]);
    }
    for h in [&a, &b, &cloud] {
        let v = whole(h, &url, "1");
        assert!(v["md"].as_str().unwrap().contains("\n- [ ] two\n- [ ] three\n- [ ] four\n") && !v["md"].as_str().unwrap().contains("- [ ] one"), "{v}");
    }
    assert!(ok(&a, &url, &["sync", "--board", "s"]).contains("sent 0 cards, got 0 events"));
}

#[test]
fn a_text_both_sides_changed_keeps_the_one_that_lost() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a, b) = (t.path().join("cloud"), t.path().join("a"), t.path().join("b"));
    let (_srv, url) = serve(&cloud);
    ok(&a, &url, &["init", "s", "--title", "Site"]);
    at(&a, &url, "2026-01-01T10:00:00+00:00", &["add", "1", "--title", "Hero", "--item", "base", "--board", "s"]);
    for h in [&a, &b] {
        ok(h, &url, &["sync", "--board", "s"]);
    }
    at(&a, &url, "2026-01-01T11:00:00+00:00", &["set", "1", "--item-text", "1", "from a", "--by", "ana", "--board", "s"]);
    at(&b, &url, "2026-01-01T12:00:00+00:00", &["set", "1", "--item-text", "1", "from b", "--by", "bia", "--board", "s"]);
    for h in [&a, &b, &a] {
        ok(h, &url, &["sync", "--board", "s"]);
    }
    for (name, h) in [("a", &a), ("b", &b), ("cloud", &cloud)] {
        let v: serde_json::Value = serde_json::from_str(&ok(h, &url, &["show", "1", "--board", "s", "--events", "0", "--json"])).unwrap();
        assert!(v["md"].as_str().unwrap().contains("from b"), "{name}: {v}");
        let lost: Vec<&serde_json::Value> = v["events"].as_array().unwrap().iter().filter(|e| e["kind"] == "conflict").map(|e| &e["fields"]["md"]).collect();
        assert_eq!(lost.len(), 1, "{name}: {v}");
        assert!(lost[0]["lost"].as_str().unwrap().contains("from a") && lost[0]["by"] == "ana", "{name}: {lost:?}");
    }
}

#[test]
fn an_uploaded_background_reaches_the_other_machine_with_its_image() {
    const IMAGE: &[u8] = b"\x89PNG\r\n\x1a\nimagem";
    let t = tempfile::tempdir().unwrap();
    let (cloud, a, b) = (t.path().join("cloud"), t.path().join("a"), t.path().join("b"));
    let (_srv, url) = serve(&cloud);
    ok(&a, &url, &["init", "s", "--title", "Site"]);
    let mut db = devboard::store::db::Db::open_rw(&a).unwrap();
    devboard::store::admin::set_background(&mut db, "s", serde_json::json!({"kind": "upload", "id": "e9d8c9da"}), "human").unwrap();
    drop(db);
    std::fs::write(a.join("s/_bg.png"), IMAGE).unwrap();
    ok(&a, &url, &["sync", "--board", "s"]);
    assert_eq!(std::fs::read(cloud.join("s/_bg.png")).unwrap(), IMAGE);
    ok(&b, &url, &["sync", "--board", "s"]);
    assert_eq!(std::fs::read(b.join("s/_bg.png")).unwrap(), IMAGE);
    assert!(ok(&a, &url, &["sync", "--board", "s"]).contains("got 0 events"), "sending the image writes no event");
}

#[test]
fn an_attachment_stays_in_the_cloud_and_comes_when_someone_opens_it() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a, b) = (t.path().join("cloud"), t.path().join("a"), t.path().join("b"));
    let (_srv, url) = serve(&cloud);
    ok(&a, &url, &["init", "s", "--title", "Site"]);
    ok(&a, &url, &["add", "1", "--title", "Hero", "--board", "s"]);
    let f = t.path().join("tela ação.txt");
    std::fs::write(&f, "conteudo").unwrap();
    ok(&a, &url, &["attach", "1", f.to_str().unwrap(), "--board", "s"]);
    ok(&a, &url, &["sync", "--board", "s"]);
    let kept = |home: &Path| std::fs::read_dir(home.join("s/files/1")).map(|d| d.flatten().map(|e| std::fs::read_to_string(e.path()).unwrap()).collect::<Vec<_>>()).unwrap_or_default();
    assert_eq!(kept(&cloud), ["conteudo"]);
    ok(&b, &url, &["sync", "--board", "s"]);
    assert!(kept(&b).is_empty(), "the sync alone downloads nothing");
    ok(&b, &url, &["files", "1", "--board", "s"]);
    assert_eq!(kept(&b), ["conteudo"]);
    assert!(ok(&a, &url, &["sync", "--board", "s"]).contains("got 0 events"), "sending the bytes writes no event");
}

#[test]
fn two_messages_with_the_same_number_both_stay_and_each_answer_finds_its_own() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a, b) = (t.path().join("cloud"), t.path().join("a"), t.path().join("b"));
    let (_srv, url) = serve(&cloud);
    ok(&a, &url, &["init", "s", "--title", "Site"]);
    ok(&a, &url, &["add", "1", "--title", "Hero", "--board", "s"]);
    ok(&a, &url, &["sync", "--board", "s"]);
    ok(&b, &url, &["sync", "--board", "s"]);
    at(&a, &url, "2026-01-01T10:00:00-03:00", &["ask", "1", "pergunta da maquina a", "--board", "s"]);
    at(&b, &url, "2026-01-01T10:00:05-03:00", &["ask", "1", "pergunta da maquina b", "--board", "s"]);
    at(&b, &url, "2026-01-01T10:00:09-03:00", &["reply", "1", "1", "resposta para b", "--board", "s"]);
    for home in [&a, &b, &a, &b] {
        ok(home, &url, &["sync", "--board", "s"]);
    }
    for home in [&a, &b, &cloud] {
        let v: serde_json::Value = serde_json::from_str(&ok(home, &url, &["show", "1", "--board", "s", "--json"])).unwrap();
        let got: Vec<(i64, String, usize)> = v["messages"].as_array().unwrap().iter().map(|m| (m["n"].as_i64().unwrap(), m["text"].as_str().unwrap().to_string(), m["replies"].as_array().unwrap().len())).collect();
        let mut sorted = got.clone();
        sorted.sort();
        assert_eq!(sorted, [(1, "pergunta da maquina a".to_string(), 0), (2, "pergunta da maquina b".to_string(), 1)], "{got:?}");
    }
}

/// Starts one address that leads to a different Cloud by account and returns it. Each entry of `rooms` is (agent key, server, account id): a request signed with that key goes unchanged to that server, as two accounts of one Cloud reach two spaces, and `GET /api/sync` also answers `space` and `account.id`, both that id.
fn door(rooms: &[(&str, &str, i64)]) -> String {
    let rooms: Vec<(String, String, i64)> = rooms.iter().map(|(k, url, id)| (format!("Bearer {k}"), url.trim_start_matches("http://").to_string(), *id)).collect();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let mut conn = conn.unwrap();
            let (first, headers, body) = read_message(&mut BufReader::new(conn.try_clone().unwrap()));
            let auth = headers.iter().find(|(k, _)| k == "authorization").map(|(_, v)| v.clone()).unwrap_or_default();
            let (_, real, id) = rooms.iter().find(|(k, _, _)| *k == auth).unwrap();
            let mut up = std::net::TcpStream::connect(real).unwrap();
            write!(up, "{first}\r\nHost: {real}\r\nConnection: close\r\nX-Board: 1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n", body.len()).unwrap();
            up.write_all(&body).unwrap();
            let (status, _, mut back) = read_message(&mut BufReader::new(up));
            if first.starts_with("GET /api/sync ") {
                let mut v: serde_json::Value = serde_json::from_slice(&back).unwrap();
                v["space"] = serde_json::json!(id);
                v["account"] = serde_json::json!({"id": id, "handle": "ana"});
                back = v.to_string().into_bytes();
            }
            let _ = write!(conn, "{status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", back.len());
            let _ = conn.write_all(&back);
        }
    });
    addr
}

#[test]
fn another_cloud_gets_the_whole_board() {
    let t = tempfile::tempdir().unwrap();
    let (one, two, a) = (t.path().join("one"), t.path().join("two"), t.path().join("a"));
    let ((_srv, first), (_other, second)) = (serve(&one), serve(&two));
    two_boards(&a);
    let f = t.path().join("nota.txt");
    std::fs::write(&f, "conteudo").unwrap();
    bare(&a, &["attach", "1", f.to_str().unwrap(), "--board", "s"]);
    ok(&a, &first, &["sync", "--board", "s"]);
    round_on(&a, &second, "s");
    assert!(!shows_on(&two, "s", "Hero"), "nothing goes to another Cloud on its own");
    ok(&a, &second, &["sync", "--board", "s"]);
    assert!(bare(&two, &["summary", "--all", "--board", "s"]).contains("Hero"));
    assert_eq!(std::fs::read_to_string(two.join("s/files/1/nota.txt")).unwrap(), "conteudo");

    bare(&a, &["note", "1", "nota da maquina", "--board", "s"]);
    bare(&one, &["note", "1", "nota da primeira", "--board", "s"]);
    ok(&a, &second, &["sync", "--board", "s"]);
    ok(&a, &first, &["sync", "--board", "s"]);
    for home in [&one, &a] {
        let card = bare(home, &["show", "1", "--board", "s", "--events", "0"]);
        assert_eq!((card.matches("nota da maquina").count(), card.matches("nota da primeira").count()), (1, 1), "{card}");
    }
    assert!(ok(&a, &first, &["sync", "--board", "s"]).contains("sent 0 cards, got 0 events"));
}

#[test]
fn another_account_gets_nothing_on_its_own_and_the_whole_board_when_asked() {
    let t = tempfile::tempdir().unwrap();
    let (ana, bia, a) = (t.path().join("ana"), t.path().join("bia"), t.path().join("a"));
    let ((_srv, first), (_other, second)) = (serve(&ana), serve(&bia));
    let url = door(&[("ab_live_ana", &first, 1), ("ab_live_bia", &second, 2)]);
    two_boards(&a);
    round_as(&a, &url, "ab_live_ana", "s");
    assert!(shows_on(&ana, "s", "Hero"));
    bare(&bia, &["init", "s", "--title", "Outro"]);
    bare(&bia, &["add", "9", "--title", "Da outra conta", "--board", "s"]);
    bare(&a, &["note", "1", "nota nova", "--board", "s"]);

    round_as(&a, &url, "ab_live_bia", "s");
    assert!(!shows_on(&bia, "s", "Hero") && !shows_on(&a, "s", "Da outra conta"));
    let waiting = bare(&a, &["sync", "--board", "s", "--status"]);
    assert!(waiting.contains("syncs with another account") && !waiting.contains("s: 0 events pending"), "{waiting}");

    let sync = |key: &str| bare(&a, &["sync", "--board", "s", "--cloud", &url, "--key", key]);
    sync("ab_live_bia");
    assert!(shows_on(&bia, "s", "Hero") && shows_on(&a, "s", "Da outra conta"));
    assert!(bare(&bia, &["show", "1", "--board", "s", "--events", "0"]).contains("nota nova"));
    let status = bare(&a, &["sync", "--board", "s", "--status"]);
    assert!(status.contains("s: 0 events pending") && !status.contains("another account"), "{status}");
    assert!(sync("ab_live_bia").contains("sent 0 cards, got 0 events"));
}

#[test]
fn the_page_holds_the_boards_of_another_account_until_one_is_switched_on() {
    let t = tempfile::tempdir().unwrap();
    let (ana, bia, a) = (t.path().join("ana"), t.path().join("bia"), t.path().join("a"));
    let ((_srv, first), (_other, second)) = (serve(&ana), serve(&bia));
    let url = door(&[("ab_live_ana", &first, 1), ("ab_live_test", &second, 2)]);
    two_boards(&a);
    round_as(&a, &url, "ab_live_ana", "s,t");
    let (_page, page) = serve_signed(&a, &url);
    let (code, status) = post_cloud(&page, "/api/cloud/sync", serde_json::json!({}));
    assert_eq!(code, 200, "{status}");
    for b in status["boards"].as_array().unwrap() {
        assert_eq!((b["on"].as_bool(), b["held"].as_bool(), b["error"].as_str()), (Some(true), Some(true), Some("access")), "{status}");
        assert!(b["pending"].as_i64().unwrap() > 0, "{status}");
    }
    assert!(!shows_on(&bia, "s", "Hero") && !shows_on(&bia, "t", "Banner"));
    let (code, status) = post_cloud(&page, "/api/cloud/boards/s", serde_json::json!({"on": true}));
    assert_eq!(code, 200, "{status}");
    assert!(shows_on(&bia, "s", "Hero") && !shows_on(&bia, "t", "Banner"), "{status}");
    let s = status["boards"].as_array().unwrap().iter().find(|b| b["id"] == "s").unwrap();
    assert!(s["error"].is_null() && s.get("held").is_none() && s["pending"] == 0, "{status}");
}

#[test]
fn sync_all_of_one_account_does_not_send_new_boards_to_another() {
    let t = tempfile::tempdir().unwrap();
    let (ana, bia, a) = (t.path().join("ana"), t.path().join("bia"), t.path().join("a"));
    let ((_srv, first), (_other, second)) = (serve(&ana), serve(&bia));
    let url = door(&[("ab_live_test", &first, 1), ("ab_live_bia", &second, 2)]);
    two_boards(&a);
    let (server, page) = serve_signed(&a, &url);
    assert_eq!(post_cloud(&page, "/api/cloud/all", serde_json::json!({"on": true})).0, 200);
    assert!(until(15.0, || shows_on(&ana, "s", "Hero") && shows_on(&ana, "t", "Banner")));
    drop(server);
    bare(&a, &["init", "u", "--title", "u"]);
    bare(&a, &["add", "1", "--title", "Criado depois", "--board", "u"]);
    round_as(&a, &url, "ab_live_bia", "s,t,u");
    for (b, title) in [("s", "Hero"), ("t", "Banner"), ("u", "Criado depois")] {
        assert!(!shows_on(&bia, b, title), "{b}");
    }
    round_as(&a, &url, "ab_live_test", "s,t,u");
    assert!(shows_on(&ana, "u", "Criado depois"), "the account that turned it on still gets new boards");
}

/// Changes the meta table of data root `home` with `sql`.
fn meta(home: &Path, sql: &str) {
    rusqlite::Connection::open(home.join("devboard.db")).unwrap().execute(sql, []).unwrap();
}

/// Runs `devboard sync` without a board on data root `home`, signed with `key` at `url`, outside any board folder, and returns what it printed.
fn sync_folder(home: &Path, url: &str, key: &str) -> String {
    let o = Command::new(env!("CARGO_BIN_EXE_devboard"))
        .args(["sync"])
        .current_dir(home)
        .env_remove("DEVBOARD_ROLLOUTS")
        .env_remove("DEVBOARD_CLOUD_BOARDS")
        .env("DEVBOARD_HOME", home)
        .env("DEVBOARD_NOTIFY", "0")
        .env("DEVBOARD_CLOUD_URL", url)
        .env("DEVBOARD_CLOUD_KEY", key)
        .output()
        .unwrap();
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

#[test]
fn sync_without_a_board_keeps_a_new_board_from_another_account() {
    let t = tempfile::tempdir().unwrap();
    let (ana, bia, a) = (t.path().join("ana"), t.path().join("bia"), t.path().join("a"));
    let ((_srv, first), (_other, second)) = (serve(&ana), serve(&bia));
    let url = door(&[("ab_live_test", &first, 1), ("ab_live_bia", &second, 2)]);
    two_boards(&a);
    let (server, page) = serve_signed(&a, &url);
    assert_eq!(post_cloud(&page, "/api/cloud/all", serde_json::json!({"on": true})).0, 200);
    assert!(until(15.0, || shows_on(&ana, "s", "Hero") && shows_on(&ana, "t", "Banner")));
    drop(server);
    bare(&a, &["init", "u", "--title", "u"]);
    bare(&a, &["add", "1", "--title", "Criado depois", "--board", "u"]);
    let said = sync_folder(&a, &url, "ab_live_bia");
    assert!(said.contains("u: syncs with another account"), "{said}");
    for (b, title) in [("s", "Hero"), ("t", "Banner"), ("u", "Criado depois")] {
        assert!(!shows_on(&bia, b, title), "{b}");
    }
    sync_folder(&a, &url, "ab_live_test");
    assert!(shows_on(&ana, "u", "Criado depois"));
}

#[test]
fn sync_all_without_a_known_account_changes_nothing() {
    let t = tempfile::tempdir().unwrap();
    let a = t.path().join("a");
    two_boards(&a);
    let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
    let (_page, page) = serve_signed(&a, &format!("http://{closed}"));
    let (code, said) = post_cloud(&page, "/api/cloud/all", serde_json::json!({"on": true}));
    assert!(code >= 400 && said.to_string().contains("nothing changed"), "{code} {said}");
    let db = rusqlite::Connection::open(a.join("devboard.db")).unwrap();
    let on: i64 = db.query_row("SELECT count(*) FROM meta WHERE key LIKE 'sync.all%'", [], |r| r.get(0)).unwrap();
    assert_eq!(on, 0);
}

#[test]
fn a_data_folder_of_an_earlier_version_goes_on_and_then_holds_another_account() {
    let t = tempfile::tempdir().unwrap();
    let (ana, bia, a) = (t.path().join("ana"), t.path().join("bia"), t.path().join("a"));
    let ((_srv, first), (_other, second)) = (serve(&ana), serve(&bia));
    let (url, seen) = fake(&door(&[("ab_live_ana", &first, 1), ("ab_live_bia", &second, 2)]), None, None);
    two_boards(&a);
    round_as(&a, &url, "ab_live_ana", "s,t");
    meta(&a, "DELETE FROM meta WHERE key LIKE 'sync.%.with'");
    meta(&a, &format!("INSERT INTO meta (key, value) VALUES ('sync.all', '{url}')"));
    bare(&a, &["add", "2", "--title", "Depois", "--board", "s"]);
    sync_folder(&a, &url, "ab_live_ana");
    assert!(shows_on(&ana, "s", "Depois"));
    let pushes = requests(&seen, "POST /api/sync/s");
    let push = pushes.last().unwrap();
    assert!(push["since"].as_i64().unwrap() > 0 && push["cards"].as_array().unwrap().len() == 1, "{push}");

    bare(&a, &["init", "u", "--title", "u"]);
    bare(&a, &["add", "1", "--title", "Criado depois", "--board", "u"]);
    bare(&a, &["note", "1", "nota nova", "--board", "t"]);
    let before = requests(&seen, "POST /api/sync").len();
    round_as(&a, &url, "ab_live_bia", "s,t,u");
    sync_folder(&a, &url, "ab_live_bia");
    assert_eq!(requests(&seen, "POST /api/sync").len(), before, "nothing is sent");
    for (b, title) in [("s", "Hero"), ("t", "Banner"), ("u", "Criado depois")] {
        assert!(!shows_on(&bia, b, title), "{b}");
    }
}

#[test]
fn the_first_account_after_an_update_gets_only_what_is_new_and_then_holds_the_others() {
    let t = tempfile::tempdir().unwrap();
    let (ana, bia, a) = (t.path().join("ana"), t.path().join("bia"), t.path().join("a"));
    let ((_srv, first), (_other, second)) = (serve(&ana), serve(&bia));
    let (url, seen) = fake(&door(&[("ab_live_ana", &first, 1), ("ab_live_bia", &second, 2)]), None, None);
    two_boards(&a);
    for n in ["5", "6", "7"] {
        bare(&a, &["add", n, "--title", &format!("Antigo {n}"), "--board", "s"]);
    }
    round_as(&a, &url, "ab_live_ana", "s");
    meta(&a, "DELETE FROM meta WHERE key LIKE 'sync.%.with'");
    for n in ["2", "3"] {
        bare(&a, &["add", n, "--title", &format!("Novo {n}"), "--board", "s"]);
        round_as(&a, &url, "ab_live_bia", "s");
        let sent = requests(&seen, "POST /api/sync");
        let ids: Vec<&str> = sent.last().unwrap()["boards"]["s"]["cards"].as_array().unwrap().iter().map(|c| c["id"].as_str().unwrap()).collect();
        assert_eq!(ids, [n], "only what is new goes, though this Cloud is behind the position kept");
        assert!(shows_on(&bia, "s", &format!("Novo {n}")));
    }
    assert!(requests(&seen, "POST /api/sync/s").is_empty(), "nothing goes again");
    assert!(!shows_on(&bia, "s", "Hero") && !shows_on(&bia, "s", "Antigo"));
    round_as(&a, &url, "ab_live_ana", "s");
    assert!(!shows_on(&ana, "s", "Novo"), "the window is closed: any other account is held");
}

#[test]
fn the_same_account_signed_in_again_goes_on_from_where_it_was() {
    for marked in [true, false] {
        let t = tempfile::tempdir().unwrap();
        let (cloud, a) = (t.path().join("cloud"), t.path().join("a"));
        let (_srv, real) = serve(&cloud);
        let (url, seen) = fake(&door(&[("ab_live_before", &real, 1), ("ab_live_after", &real, 1)]), None, None);
        two_boards(&a);
        round_as(&a, &url, "ab_live_before", "s");
        if !marked {
            meta(&a, "DELETE FROM meta WHERE key = 'sync.s.with'");
        }
        bare(&a, &["add", "2", "--title", "Depois", "--board", "s"]);
        round_as(&a, &url, "ab_live_after", "s");
        assert!(shows_on(&cloud, "s", "Depois"));
        let sent = requests(&seen, "POST /api/sync");
        let push = &sent.last().unwrap()["boards"]["s"];
        assert!(push["since"].as_i64().unwrap() > 0, "marked {marked}: {push}");
        let ids: Vec<&str> = push["cards"].as_array().unwrap().iter().map(|c| c["id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["2"], "marked {marked}: only what is new goes");
    }
}

#[test]
fn a_cloud_restored_from_a_backup_gets_back_what_it_lost() {
    for by_hand in [true, false] {
        let t = tempfile::tempdir().unwrap();
        let (cloud, a) = (t.path().join("cloud"), t.path().join("a"));
        let (_srv, url) = serve(&cloud);
        let sync = || if by_hand { ok(&a, &url, &["sync", "--board", "s"]); } else { round_on(&a, &url, "s") };
        two_boards(&a);
        sync();
        let db = rusqlite::Connection::open(cloud.join("devboard.db")).unwrap();
        let backup: i64 = db.query_row("SELECT max(seq) FROM events", [], |r| r.get(0)).unwrap();
        for n in ["2", "3"] {
            bare(&a, &["add", n, "--title", &format!("Depois {n}"), "--board", "s"]);
        }
        sync();
        assert!(bare(&cloud, &["summary", "--all", "--board", "s"]).contains("Depois 3"));
        db.execute("DELETE FROM events WHERE seq > ?1", [backup]).unwrap();
        db.execute("DELETE FROM cards WHERE id != '1'", []).unwrap();
        db.execute("UPDATE sqlite_sequence SET seq = ?1 WHERE name = 'events'", [backup]).unwrap();
        assert!(!bare(&cloud, &["summary", "--all", "--board", "s"]).contains("Depois 3"));

        bare(&a, &["note", "1", "depois da volta", "--board", "s"]);
        sync();
        let there = bare(&cloud, &["summary", "--all", "--board", "s"]);
        assert!(there.contains("Depois 2") && there.contains("Depois 3"), "by hand {by_hand}: {there}");
        assert!(bare(&a, &["sync", "--board", "s", "--status"]).contains("s: 0 events pending"));
        assert_eq!(bare(&a, &["show", "1", "--board", "s", "--events", "0"]).matches("depois da volta").count(), 1);
    }
}

/// Returns the metadata of board s on data root `home`.
fn settings_of(home: &Path) -> serde_json::Value {
    let db = devboard::store::db::Db::open_ro(home).unwrap().unwrap();
    let text: String = db.conn.query_row("SELECT meta_json FROM boards WHERE id = 's'", [], |r| r.get(0)).unwrap();
    serde_json::from_str(&text).unwrap()
}

/// Returns the `fields` of every `conflict` event of board s itself on data root `home`.
fn board_conflicts(home: &Path) -> Vec<serde_json::Value> {
    let db = devboard::store::db::Db::open_ro(home).unwrap().unwrap();
    let mut st = db.conn.prepare("SELECT line FROM events WHERE board = 's' AND card = '' AND kind = 'conflict'").unwrap();
    let rows = st.query_map([], |r| r.get::<_, String>(0)).unwrap();
    rows.map(|r| serde_json::from_str::<serde_json::Value>(&r.unwrap()).unwrap()["fields"].clone()).collect()
}

#[test]
fn board_settings_changed_on_two_machines_all_stay() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a, b) = (t.path().join("cloud"), t.path().join("a"), t.path().join("b"));
    let (_srv, url) = serve(&cloud);
    two_boards(&a);
    for h in [&a, &b] {
        ok(h, &url, &["sync", "--board", "s"]);
    }
    at(&a, &url, "2026-01-01T12:00:00+00:00", &["column", "review", "--status", "doing", "--board", "s"]);
    at(&a, &url, "2026-01-01T12:00:00+00:00", &["link-card", "t/1", "--board", "s"]);
    at(&b, &url, "2026-01-01T11:00:00+00:00", &["brief", "--set", "Leia antes", "--board", "s"]);
    at(&b, &url, "2026-01-01T13:00:00+00:00", &["tag", "bug", "--color", "#7b61ff", "--board", "s"]);
    for h in [&b, &a, &b] {
        ok(h, &url, &["sync", "--board", "s"]);
    }
    for (name, h) in [("a", &a), ("b", &b), ("cloud", &cloud)] {
        let m = settings_of(h);
        assert!(m["lanes"].to_string().contains("\"review\""), "{name}: {m}");
        assert_eq!((&m["brief"], &m["tag_colors"]["bug"], &m["links"]), (&serde_json::json!("Leia antes"), &serde_json::json!("#7b61ff"), &serde_json::json!(["t:1"])), "{name}");
        assert!(board_conflicts(h).is_empty(), "{name}: {:?}", board_conflicts(h));
    }
}

#[test]
fn a_board_setting_both_sides_changed_keeps_the_one_that_lost() {
    for (when_a, when_b, kept) in [("11", "12", "from b"), ("12", "11", "from a"), ("11", "11", "from a")] {
        let t = tempfile::tempdir().unwrap();
        let (cloud, a, b) = (t.path().join("cloud"), t.path().join("a"), t.path().join("b"));
        let (_srv, url) = serve(&cloud);
        ok(&a, &url, &["init", "s", "--title", "Site"]);
        for h in [&a, &b] {
            ok(h, &url, &["sync", "--board", "s"]);
        }
        at(&a, &url, &format!("2026-01-01T{when_a}:00:00+00:00"), &["brief", "--set", "from a", "--by", "ana", "--board", "s"]);
        at(&b, &url, &format!("2026-01-01T{when_b}:00:00+00:00"), &["brief", "--set", "from b", "--by", "bia", "--board", "s"]);
        for h in [&a, &b, &a] {
            ok(h, &url, &["sync", "--board", "s"]);
        }
        let (lost, by) = if kept == "from a" { ("from b", "bia") } else { ("from a", "ana") };
        for (name, h) in [("a", &a), ("b", &b), ("cloud", &cloud)] {
            assert_eq!(settings_of(h)["brief"], kept, "{name} {when_a} {when_b}");
            let logged = board_conflicts(h);
            assert_eq!(logged.len(), 1, "{name} {when_a} {when_b}: {logged:?}");
            assert_eq!((&logged[0]["brief"]["lost"], &logged[0]["brief"]["by"]), (&serde_json::json!(lost), &serde_json::json!(by)), "{name}");
        }
    }
}

#[test]
fn the_one_who_lost_a_board_setting_takes_it_back_and_the_others_get_it() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a, b) = (t.path().join("cloud"), t.path().join("a"), t.path().join("b"));
    let (_srv, url) = serve(&cloud);
    ok(&a, &url, &["init", "s", "--title", "Site"]);
    for (h, name) in [(&a, "Ana"), (&b, "Igor")] {
        ok(h, &url, &["me", name]);
        ok(h, &url, &["sync", "--board", "s"]);
    }
    ok(&a, &url, &["brief", "--set", "meu", "--by", "human", "--board", "s"]);
    std::thread::sleep(std::time::Duration::from_millis(1100));
    ok(&b, &url, &["brief", "--set", "do igor", "--by", "human", "--board", "s"]);
    for h in [&a, &b, &a] {
        ok(h, &url, &["sync", "--board", "s"]);
    }
    let (_other, igor) = serve_signed(&b, &url);
    assert_eq!(post_cloud(&igor, "/api/cloud/sync", serde_json::json!({})).1["conflicts"], serde_json::json!([]));
    let (_page, page) = serve_signed(&a, &url);
    let (_, status) = post_cloud(&page, "/api/cloud/sync", serde_json::json!({}));
    let c = &status["conflicts"][0];
    assert_eq!((c["field"].as_str(), c["kept"].as_str(), c["lost"].as_str(), c["kept_by"].as_str()), (Some("brief"), Some("do igor"), Some("meu"), Some("Igor")), "{status}");
    let path = format!("/api/cloud/conflicts/s/{}/brief", c["seq"]);
    let (code, status) = post_cloud(&page, &path, serde_json::json!({"back": true}));
    assert_eq!((code, status["conflicts"].as_array().map(Vec::len)), (200, Some(0)), "{status}");
    assert_eq!(post_cloud(&page, &path, serde_json::json!({"back": true})).0, 404);
    for h in [&a, &b] {
        ok(h, &url, &["sync", "--board", "s"]);
        assert_eq!(settings_of(h)["brief"], "meu");
    }
}

/// Runs the devboard CLI on data root `home` with no Cloud and the clock at `when`, failing the test when the command fails.
fn bare_at(home: &Path, when: &str, args: &[&str]) {
    let o = Command::new(env!("CARGO_BIN_EXE_devboard"))
        .args(args)
        .env_remove("DEVBOARD_ROLLOUTS")
        .env_remove("DEVBOARD_CLOUD_BOARDS")
        .env_remove("DEVBOARD_CLOUD_URL")
        .env_remove("DEVBOARD_CLOUD_KEY")
        .env("DEVBOARD_HOME", home)
        .env("DEVBOARD_NOTIFY", "0")
        .env("DEVBOARD_NOW", when)
        .output()
        .unwrap();
    assert!(o.status.success(), "{args:?}: {}", String::from_utf8_lossy(&o.stderr));
}

#[test]
fn board_settings_of_both_sides_stay_when_the_board_goes_to_another_account() {
    let t = tempfile::tempdir().unwrap();
    let (ana, bia, a) = (t.path().join("ana"), t.path().join("bia"), t.path().join("a"));
    let ((_srv, first), (_other, second)) = (serve(&ana), serve(&bia));
    let url = door(&[("ab_live_ana", &first, 1), ("ab_live_bia", &second, 2)]);
    let sync = |key: &str| bare(&a, &["sync", "--board", "s", "--cloud", &url, "--key", key]);
    two_boards(&a);
    bare_at(&a, "2026-01-01T09:00:00+00:00", &["column", "review", "--status", "doing", "--board", "s"]);
    sync("ab_live_ana");
    bare_at(&a, "2026-01-01T12:00:00+00:00", &["brief", "--set", "Da maquina", "--board", "s"]);
    bare(&bia, &["init", "s", "--title", "Outro"]);
    bare_at(&bia, "2026-01-01T11:00:00+00:00", &["tag", "bug", "--color", "#7b61ff", "--board", "s"]);
    bare_at(&bia, "2026-01-01T13:00:00+00:00", &["brief", "--set", "Da outra conta", "--board", "s"]);
    for key in ["ab_live_bia", "ab_live_bia", "ab_live_ana", "ab_live_bia"] {
        sync(key);
    }
    for (name, h) in [("a", &a), ("bia", &bia), ("ana", &ana)] {
        let m = settings_of(h);
        assert!(m["lanes"].to_string().contains("\"review\""), "{name}: {m}");
        assert_eq!((&m["brief"], &m["tag_colors"]["bug"]), (&serde_json::json!("Da outra conta"), &serde_json::json!("#7b61ff")), "{name}");
        let lost = board_conflicts(h);
        assert_eq!(lost.len(), 1, "{name}: {lost:?}");
        assert_eq!(lost[0].as_object().unwrap().keys().collect::<Vec<_>>(), ["brief"], "{name}");
        assert_eq!(lost[0]["brief"]["lost"], "Da maquina", "{name}");
    }
}

#[test]
fn board_settings_of_both_sides_stay_when_the_cloud_comes_back_from_a_backup() {
    for (by_hand, late) in [(true, true), (true, false), (false, true), (false, false)] {
        let t = tempfile::tempdir().unwrap();
        let (cloud, a) = (t.path().join("cloud"), t.path().join("a"));
        let (_srv, url) = serve(&cloud);
        let sync = || if by_hand { ok(&a, &url, &["sync", "--board", "s"]); } else { round_on(&a, &url, "s") };
        two_boards(&a);
        bare_at(&a, "2026-01-01T09:00:00+00:00", &["tag", "bug", "--color", "#111111", "--board", "s"]);
        bare_at(&a, "2026-01-01T09:00:00+00:00", &["brief", "--set", "Primeiro", "--board", "s"]);
        sync();
        let db = rusqlite::Connection::open(cloud.join("devboard.db")).unwrap();
        let backup: i64 = db.query_row("SELECT max(seq) FROM events", [], |r| r.get(0)).unwrap();
        let saved = settings_of(&cloud).to_string();
        bare_at(&a, "2026-01-01T10:00:00+00:00", &["brief", "--set", "Segundo", "--board", "s"]);
        bare_at(&a, "2026-01-01T10:00:00+00:00", &["column", "review", "--status", "doing", "--board", "s"]);
        for n in 0..6 {
            bare(&a, &["note", "1", &format!("antes da volta {n}"), "--board", "s"]);
        }
        sync();
        db.execute("DELETE FROM events WHERE seq > ?1", [backup]).unwrap();
        db.execute("UPDATE sqlite_sequence SET seq = ?1 WHERE name = 'events'", [backup]).unwrap();
        db.execute("UPDATE boards SET meta_json = ?1 WHERE id = 's'", [&saved]).unwrap();
        bare_at(&cloud, "2026-01-01T11:00:00+00:00", &["brief", "--set", "Do Cloud", "--board", "s"]);
        bare_at(&cloud, "2026-01-01T12:00:00+00:00", &["tag", "bug", "--color", "#222222", "--board", "s"]);
        bare_at(&a, if late { "2026-01-01T13:00:00+00:00" } else { "2026-01-01T10:30:00+00:00" }, &["brief", "--set", "Terceiro", "--board", "s"]);
        sync();
        sync();
        let (stays, goes) = if late { ("Terceiro", "Do Cloud") } else { ("Do Cloud", "Terceiro") };
        for (name, h) in [("a", &a), ("cloud", &cloud)] {
            let at = format!("{name}, by hand {by_hand}, late {late}");
            let m = settings_of(h);
            assert!(m["lanes"].to_string().contains("\"review\""), "{at}: {m}");
            assert_eq!((&m["brief"], &m["tag_colors"]["bug"]), (&serde_json::json!(stays), &serde_json::json!("#222222")), "{at}");
            let lost = board_conflicts(h);
            assert_eq!(lost.len(), 1, "{at}: only what both sides changed is a conflict: {lost:?}");
            assert_eq!(lost[0].as_object().unwrap().keys().collect::<Vec<_>>(), ["brief"], "{at}");
            assert_eq!(lost[0]["brief"]["lost"], goes, "{at}");
        }
    }
}

#[test]
fn a_whole_history_in_many_parts_makes_no_conflict_of_a_setting_only_one_side_changed() {
    let t = tempfile::tempdir().unwrap();
    let (a, b) = (t.path().join("a"), t.path().join("b"));
    let open = |home: &Path| devboard::store::db::Db::open_rw(home).unwrap();
    two_boards(&a);
    bare_at(&a, "2026-01-01T09:00:00+00:00", &["brief", "--set", "Primeiro", "--board", "s"]);
    let known = devboard::sync::changes(&open(&a), "s", 0, &mut { devboard::sync::ROOM }).unwrap();
    devboard::sync::merge(&mut open(&b), "s", &known, 0).unwrap();
    for n in 0..3 {
        bare(&a, &["note", "1", &format!("nota {n}"), "--board", "s"]);
    }
    bare_at(&a, "2026-01-01T10:00:00+00:00", &["brief", "--set", "Segundo", "--board", "s"]);
    bare(&a, &["note", "1", "ultima nota", "--board", "s"]);
    let (mut since, mut parts) = (0, 0);
    loop {
        let part = devboard::sync::changes(&open(&a), "s", since, &mut 1).unwrap();
        devboard::sync::merge(&mut open(&b), "s", &part, 0).unwrap();
        (since, parts) = (part["seq"].as_i64().unwrap(), parts + 1);
        if part["more"] != true {
            break;
        }
    }
    assert!(parts > 3, "{parts}");
    assert_eq!(settings_of(&b)["brief"], "Segundo");
    assert!(board_conflicts(&b).is_empty(), "{:?}", board_conflicts(&b));
    assert!(bare(&b, &["show", "1", "--board", "s", "--events", "0"]).contains("ultima nota"));
}

/// Returns how many events of board s on data root `home` wait to go out, as `sync --status` says.
fn pending(home: &Path) -> i64 {
    let said = bare(home, &["sync", "--board", "s", "--status"]);
    said.trim_start_matches("s: ").split(' ').next().unwrap().parse().unwrap()
}

/// Returns how many events of board s on data root `home` have `text` in their line.
fn events_with(home: &Path, text: &str) -> i64 {
    let db = devboard::store::db::Db::open_ro(home).unwrap().unwrap();
    db.conn.query_row("SELECT count(*) FROM events WHERE board = 's' AND instr(line, ?1) > 0", [text], |r| r.get(0)).unwrap()
}

#[test]
fn what_a_reader_wrote_waits_for_its_own_account() {
    for to_other in [false, true] {
        let t = tempfile::tempdir().unwrap();
        let (ana, bia, a) = (t.path().join("ana"), t.path().join("bia"), t.path().join("a"));
        let ((_srv, first), (_other, second)) = (serve(&ana), serve(&bia));
        let (url, reads) = reader(&door(&[("ab_live_ana", &first, 1), ("ab_live_bia", &second, 2)]));
        two_boards(&ana);
        bare(&bia, &["init", "s", "--title", "Outro"]);
        bare(&bia, &["add", "9", "--title", "Da outra conta", "--board", "s"]);
        let ask = |key: &str| bare(&a, &["sync", "--board", "s", "--cloud", &url, "--key", key]);
        ask("ab_live_ana");
        bare(&a, &["note", "1", "nota do leitor", "--board", "s"]);
        bare(&a, &["add", "2", "--title", "Card do leitor", "--board", "s"]);
        round_as(&a, &url, "ab_live_ana", "s");
        let mine = pending(&a);
        assert!(mine > 0);

        reads.store(false, std::sync::atomic::Ordering::SeqCst);
        round_as(&a, &url, "ab_live_bia", "s");
        assert!(!shows_on(&bia, "s", "Card do leitor") && !shows_on(&a, "s", "Da outra conta"), "nothing goes or comes on its own");
        assert!(pending(&a) >= mine, "what the reader wrote still waits");
        reads.store(true, std::sync::atomic::Ordering::SeqCst);
        if to_other {
            ask("ab_live_bia");
            assert!(shows_on(&a, "s", "Da outra conta") && !shows_on(&bia, "s", "Card do leitor"));
            let waits = pending(&a);
            assert!(waits >= mine, "{waits}");
            ask("ab_live_bia");
            assert_eq!(pending(&a), waits);
        } else {
            round_as(&a, &url, "ab_live_ana", "s");
            assert_eq!(pending(&a), mine, "back on the first account, the same events wait");
        }

        reads.store(false, std::sync::atomic::Ordering::SeqCst);
        let (key, there) = if to_other { ("ab_live_bia", &bia) } else { ("ab_live_ana", &ana) };
        round_as(&a, &url, key, "s");
        assert_eq!(pending(&a), 0);
        assert!(shows_on(there, "s", "Card do leitor") && shows_on(there, "s", "Hero"), "to other {to_other}");
        assert_eq!((events_with(there, "nota do leitor"), events_with(&a, "nota do leitor")), (1, 1));
    }
}

#[test]
fn a_reader_of_a_cloud_restored_from_a_backup_keeps_what_waits() {
    for by_hand in [true, false] {
        let t = tempfile::tempdir().unwrap();
        let (cloud, a) = (t.path().join("cloud"), t.path().join("a"));
        let (_srv, real) = serve(&cloud);
        let (log, seen) = fake(&real, None, None);
        let (url, reads) = reader(&log);
        let sync = || if by_hand { ok(&a, &url, &["sync", "--board", "s"]); } else { round_on(&a, &url, "s") };
        let asked = || seen.lock().unwrap().iter().filter(|(p, _)| p.starts_with("GET /api/sync/s?")).count();
        two_boards(&cloud);
        let db = rusqlite::Connection::open(cloud.join("devboard.db")).unwrap();
        let backup: i64 = db.query_row("SELECT max(seq) FROM events", [], |r| r.get(0)).unwrap();
        for n in 0..6 {
            bare(&cloud, &["note", "1", &format!("perdida {n}"), "--board", "s"]);
        }
        ok(&a, &url, &["sync", "--board", "s"]);
        bare(&a, &["note", "1", "nota do leitor", "--board", "s"]);
        bare(&a, &["add", "2", "--title", "Card do leitor", "--board", "s"]);
        sync();
        let mine = pending(&a);
        assert!(mine > 0);

        db.execute("DELETE FROM events WHERE seq > ?1", [backup]).unwrap();
        db.execute("UPDATE sqlite_sequence SET seq = ?1 WHERE name = 'events'", [backup]).unwrap();
        bare(&cloud, &["note", "1", "depois da volta", "--board", "s"]);
        for turn in [if by_hand { 2 } else { 3 }, 1, 1] {
            let start = asked();
            sync();
            assert_eq!(asked() - start, turn, "by hand {by_hand}: one read, one more only to start over and, in the automatic sync, one after a round that brought something");
            assert_eq!(events_with(&a, "depois da volta"), 1);
            assert_eq!(pending(&a), mine + 6, "by hand {by_hand}: what the reader wrote and what the Cloud lost wait");
        }

        reads.store(false, std::sync::atomic::Ordering::SeqCst);
        sync();
        assert_eq!(pending(&a), 0);
        for home in [&cloud, &a] {
            assert_eq!((events_with(home, "nota do leitor"), events_with(home, "perdida"), events_with(home, "depois da volta")), (1, 6, 1), "by hand {by_hand}");
            assert!(shows_on(home, "s", "Card do leitor"));
        }
    }
}

#[test]
fn a_setting_a_reader_and_the_cloud_changed_makes_one_conflict() {
    for (late, read_first) in [(true, true), (true, false), (false, true), (false, false)] {
        let t = tempfile::tempdir().unwrap();
        let (cloud, a) = (t.path().join("cloud"), t.path().join("a"));
        let (_srv, real) = serve(&cloud);
        let (url, reads) = reader(&real);
        two_boards(&cloud);
        ok(&a, &url, &["sync", "--board", "s"]);
        bare_at(&a, "2026-01-01T09:00:00+00:00", &["column", "review", "--status", "doing", "--board", "s"]);
        bare_at(&a, if late { "2026-01-01T12:00:00+00:00" } else { "2026-01-01T10:00:00+00:00" }, &["brief", "--set", "Do leitor", "--board", "s"]);
        ok(&a, &url, &["sync", "--board", "s"]);
        bare_at(&cloud, "2026-01-01T11:00:00+00:00", &["brief", "--set", "Do Cloud", "--board", "s"]);
        bare_at(&cloud, "2026-01-01T11:00:00+00:00", &["tag", "bug", "--color", "#7b61ff", "--board", "s"]);
        if read_first {
            ok(&a, &url, &["sync", "--board", "s"]);
            assert!(pending(&a) > 0);
        }
        reads.store(false, std::sync::atomic::Ordering::SeqCst);
        ok(&a, &url, &["sync", "--board", "s"]);
        ok(&a, &url, &["sync", "--board", "s"]);
        assert_eq!(pending(&a), 0);
        let (stays, goes) = if late { ("Do leitor", "Do Cloud") } else { ("Do Cloud", "Do leitor") };
        for (name, h) in [("a", &a), ("cloud", &cloud)] {
            let at = format!("{name}, late {late}, read first {read_first}");
            let m = settings_of(h);
            assert!(m["lanes"].to_string().contains("\"review\""), "{at}: {m}");
            assert_eq!((&m["brief"], &m["tag_colors"]["bug"]), (&serde_json::json!(stays), &serde_json::json!("#7b61ff")), "{at}");
            let lost = board_conflicts(h);
            assert_eq!(lost.len(), 1, "{at}: {lost:?}");
            assert_eq!(lost[0].as_object().unwrap().keys().collect::<Vec<_>>(), ["brief"], "{at}");
            assert_eq!(lost[0]["brief"]["lost"], goes, "{at}");
        }
    }
}

#[test]
fn what_a_reader_wrote_goes_up_whole_in_many_parts() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a) = (t.path().join("cloud"), t.path().join("a"));
    let (_srv, real) = serve(&cloud);
    let (log, seen) = fake(&real, None, None);
    let (url, reads) = reader(&log);
    two_boards(&cloud);
    ok(&a, &url, &["sync", "--board", "s"]);
    {
        let db = devboard::store::db::Db::open_rw(&a).unwrap();
        for n in 0..30 {
            let ev = serde_json::json!({"ts": format!("2026-01-01T10:00:{n:02}+00:00"), "by": "claude-1", "kind": "note", "note": format!("part {n} {}", "x".repeat(400_000))});
            devboard::store::board::insert_event(&db.conn, "s", "1", ev.as_object().unwrap(), None).unwrap();
        }
    }
    bare(&a, &["add", "2", "--title", "Rodape", "--board", "s"]);
    let mine = pending(&a);
    assert!(mine > 30);
    for n in ["primeira", "segunda"] {
        bare(&cloud, &["note", "1", &format!("nota {n} do Cloud"), "--board", "s"]);
        ok(&a, &url, &["sync", "--board", "s"]);
        assert_eq!(pending(&a), mine, "a push cut by its size leaves nothing out of what waits");
    }
    reads.store(false, std::sync::atomic::Ordering::SeqCst);
    ok(&a, &url, &["sync", "--board", "s"]);
    let sizes: Vec<usize> = requests(&seen, "POST /api/sync/s").iter().map(|r| r.to_string().len()).collect();
    assert!(sizes.len() > 2 && sizes.iter().all(|n| *n < 5 << 20), "{sizes:?}");
    assert_eq!(pending(&a), 0);
    for home in [&cloud, &a] {
        assert_eq!((events_with(home, "xxxxxxxx"), events_with(home, "nota segunda do Cloud")), (30, 1));
        assert!(shows_on(home, "s", "Rodape"));
    }
}

/// Runs one command on each of two data roots (see `at`), with the clock at `when` on both.
fn both_at(homes: [&Path; 2], url: &str, when: &str, args: [&[&str]; 2]) {
    for (h, a) in homes.into_iter().zip(args) {
        at(h, url, when, a);
    }
}

#[test]
fn changes_of_the_same_second_end_the_same_everywhere() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a, b, c) = (t.path().join("cloud"), t.path().join("a"), t.path().join("b"), t.path().join("c"));
    let (_srv, url) = serve(&cloud);
    ok(&a, &url, &["init", "s", "--title", "Site"]);
    at(&a, &url, "2026-01-01T10:00:00+00:00", &["add", "1", "--title", "Hero", "--board", "s"]);
    at(&a, &url, "2026-01-01T10:30:00+00:00", &["text", "1", "--section", "Nota", "--set", "texto", "--board", "s"]);
    for h in [&a, &b, &c] {
        ok(h, &url, &["sync", "--board", "s"]);
    }
    let when = "2026-01-01T11:00:00+00:00";
    both_at([&a, &b], &url, when, [&["set", "1", "--priority", "1", "--title", "Hero de A", "--tag", "a", "--board", "s"], &["set", "1", "--priority", "2", "--title", "Hero de B", "--for", "user", "--board", "s"]]);
    both_at([&a, &b], &url, when, [&["text", "1", "--section", "Nota", "--set", "texto de A", "--board", "s"], &["text", "1", "--section", "Nota", "--set", "texto de B", "--board", "s"]]);
    both_at([&a, &b], &url, when, [&["column", "review", "--title", "De A", "--status", "doing", "--board", "s"], &["column", "review", "--title", "De B", "--status", "doing", "--board", "s"]]);
    for h in [&a, &b, &a, &c, &b] {
        ok(h, &url, &["sync", "--board", "s"]);
    }
    let of = |h: &Path| {
        let mut v: serde_json::Value = serde_json::from_str(&bare(h, &["show", "1", "--board", "s", "--json"])).unwrap();
        let card = v.get_mut("card").map(serde_json::Value::take).unwrap_or(v);
        let picked: Vec<_> = ["title", "priority", "assignee", "tags", "updated"].iter().map(|k| card[k].clone()).collect();
        (picked, std::fs::read_to_string(h.join("s/cards/1.md")).unwrap(), settings_of(h)["lanes"].clone())
    };
    let all = of(&cloud);
    for h in [&a, &b, &c] {
        assert_eq!(of(h), all);
    }
    assert_eq!((&all.0[2], &all.0[3]), (&serde_json::json!("user"), &serde_json::json!(["a"])), "what only one side changed stays");
    assert_eq!(all.1.matches("texto de").count(), 1);
}

#[test]
fn a_board_that_exists_nowhere_is_an_error_and_makes_nothing() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a) = (t.path().join("cloud"), t.path().join("a"));
    let (_srv, real) = serve(&cloud);
    let (url, seen) = fake(&real, None, None);
    two_boards(&a);
    let o = dev(&a, &url, &["sync", "--board", "nada"]);
    let said = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    assert!(!o.status.success() && said.contains("board nada is not on this computer") && !said.contains("offline"), "{said}");
    round_on(&a, &url, "s,nada");
    let sent = seen.lock().unwrap().iter().filter(|(at, body)| at.starts_with("POST") && format!("{at}{body}").contains("nada")).count();
    assert_eq!(sent, 0, "a board that does not exist is never sent");
    assert!(shows_on(&cloud, "s", "Hero"), "the others go on");
    for h in [&a, &cloud] {
        assert!(!bare(h, &["boards", "--all"]).contains("nada"));
    }
}

#[test]
fn two_cards_with_the_same_number_both_stay_whole() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a, b) = (t.path().join("cloud"), t.path().join("a"), t.path().join("b"));
    let (_srv, url) = serve(&cloud);
    ok(&a, &url, &["init", "s", "--title", "Site"]);
    bare(&a, &["add", "1", "--title", "Primeiro", "--board", "s"]);
    ok(&a, &url, &["sync", "--board", "s"]);
    ok(&b, &url, &["sync", "--board", "s"]);
    let f = t.path().join("nota.txt");
    for (h, name) in [(&a, "A"), (&b, "B")] {
        std::fs::write(&f, format!("arquivo de {name}")).unwrap();
        bare(h, &["add", "2", "--title", &format!("Card de {name}"), "--board", "s"]);
        bare(h, &["note", "2", &format!("nota de {name}"), "--board", "s"]);
        bare(h, &["text", "2", "--section", "Nota", "--set", &format!("texto de {name}"), "--board", "s"]);
        bare(h, &["attach", "2", f.to_str().unwrap(), "--board", "s"]);
        bare(h, &["add", if name == "A" { "3" } else { "9" }, "--title", &format!("Filho de {name}"), "--parent", "2", "--board", "s"]);
    }
    bare(&b, &["relate", "1", "s/2", "--board", "s"]);
    for h in [&a, &b, &a, &b] {
        ok(h, &url, &["sync", "--board", "s"]);
    }
    for h in [&cloud, &a, &b] {
        let show = |c: &str| bare(h, &["show", c, "--board", "s", "--events", "0", "--json"]);
        for (card, name, other, kid) in [("2", "A", "B", "3"), ("10", "B", "A", "9")] {
            let all = show(card);
            for what in ["Card de", "nota de"] {
                assert!(all.contains(&format!("{what} {name}")) && !all.contains(&format!("{what} {other}")), "{all}");
            }
            let md = std::fs::read_to_string(h.join(format!("s/cards/{card}.md"))).unwrap();
            assert!(md.contains(&format!("texto de {name}")) && !md.contains(&format!("texto de {other}")), "{md}");
            let v: serde_json::Value = serde_json::from_str(&show(kid)).unwrap();
            assert_eq!(v.get("card").unwrap_or(&v)["parent"], card);
        }
        assert!(show("1").contains("s:10"));
        assert_eq!(bare(h, &["summary", "--all", "--board", "s"]).matches("Card de").count(), 2);
    }
    assert_eq!(std::fs::read_to_string(cloud.join("s/files/10/nota.txt")).unwrap(), "arquivo de B");
    assert_eq!(std::fs::read_to_string(cloud.join("s/files/2/nota.txt")).unwrap(), "arquivo de A");
    assert!(ok(&b, &url, &["sync", "--board", "s"]).contains("sent 0 cards, got 0 events"));
}

#[test]
fn two_files_with_the_same_name_both_stay_whole() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a, b, c) = (t.path().join("cloud"), t.path().join("a"), t.path().join("b"), t.path().join("c"));
    let (_srv, url) = serve(&cloud);
    ok(&a, &url, &["init", "s", "--title", "Site"]);
    bare(&a, &["add", "1", "--title", "Hero", "--board", "s"]);
    ok(&a, &url, &["sync", "--board", "s"]);
    ok(&b, &url, &["sync", "--board", "s"]);
    let f = t.path().join("tela.png");
    for (h, text) in [(&a, "de A"), (&b, "de B, maior")] {
        std::fs::write(&f, text).unwrap();
        bare(h, &["attach", "1", f.to_str().unwrap(), "--board", "s"]);
    }
    for h in [&a, &b, &a, &c] {
        ok(h, &url, &["sync", "--board", "s"]);
    }
    let bytes = |h: &Path, name: &str| std::fs::read_to_string(h.join("s/files/1").join(name)).unwrap();
    for h in [&cloud, &b] {
        assert_eq!(bytes(h, "tela-2.png"), "de B, maior");
    }
    for h in [&cloud, &a] {
        assert_eq!(bytes(h, "tela.png"), "de A");
    }
    for h in [&cloud, &a, &b, &c] {
        let list: serde_json::Value = serde_json::from_str(&bare(h, &["files", "1", "--board", "s", "--json"])).unwrap();
        let list = list.as_array().or_else(|| list["files"].as_array()).unwrap_or_else(|| panic!("{list}")).clone();
        let mut got: Vec<_> = list.iter().map(|f| (f["name"].as_str().unwrap().to_string(), f["size"].as_u64().unwrap())).collect();
        got.sort();
        assert_eq!(got, [("tela-2.png".into(), 11), ("tela.png".into(), 4)]);
    }
}

#[test]
fn syncs_of_one_machine_at_once_send_a_file_once_and_make_no_conflict() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a, b) = (t.path().join("cloud"), t.path().join("a"), t.path().join("b"));
    let (_srv, url) = serve(&cloud);
    ok(&a, &url, &["init", "s", "--title", "Site"]);
    bare(&a, &["add", "1", "--title", "Hero", "--board", "s"]);
    ok(&a, &url, &["sync", "--board", "s"]);
    ok(&b, &url, &["sync", "--board", "s"]);
    let f = t.path().join("nota.txt");
    for i in 0..4 {
        std::fs::write(&f, format!("volta {i}")).unwrap();
        bare(&a, &["attach", "1", f.to_str().unwrap(), "--board", "s"]);
        bare(&b, &["set", "1", "--tag", &format!("t{i}"), "--board", "s"]);
        ok(&b, &url, &["sync", "--board", "s"]);
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| ok(&a, &url, &["sync", "--board", "s"]));
            }
        });
    }
    ok(&b, &url, &["sync", "--board", "s"]);
    for h in [&cloud, &a, &b] {
        let all = bare(h, &["show", "1", "--board", "s", "--events", "0", "--json"]);
        assert_eq!(all.matches("\"conflict\"").count(), 0, "{all}");
    }
    assert_eq!(std::fs::read_dir(cloud.join("s/files/1")).unwrap().count(), 4);
}

#[test]
fn a_file_replaced_by_another_of_the_same_name_reaches_everyone() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a, b) = (t.path().join("cloud"), t.path().join("a"), t.path().join("b"));
    let (_srv, url) = serve(&cloud);
    ok(&a, &url, &["init", "s", "--title", "Site"]);
    bare(&a, &["add", "1", "--title", "Hero", "--board", "s"]);
    let f = t.path().join("relatorio.txt");
    for text in ["primeiro", "segundo"] {
        std::fs::write(&f, text).unwrap();
        if text == "segundo" {
            bare(&a, &["detach", "1", "relatorio.txt", "--board", "s"]);
        }
        bare(&a, &["attach", "1", f.to_str().unwrap(), "--board", "s"]);
        ok(&a, &url, &["sync", "--board", "s"]);
        ok(&b, &url, &["sync", "--board", "s"]);
        ok(&b, &url, &["files", "1", "--board", "s"]);
        for h in [&cloud, &b] {
            assert_eq!(std::fs::read_to_string(h.join("s/files/1/relatorio.txt")).unwrap(), text);
        }
    }
}

/// Runs `sync --board s` on `home` like an agent session does, from folder `cwd`, and fails the test when it fails.
fn sync_as_agent(home: &Path, url: &str, cwd: &Path) {
    let o = Command::new(env!("CARGO_BIN_EXE_devboard"))
        .args(["sync", "--board", "s"])
        .current_dir(cwd)
        .env_remove("DEVBOARD_ROLLOUTS")
        .env_remove("DEVBOARD_CLOUD_BOARDS")
        .env("DEVBOARD_SESSION", "sessao-1")
        .env("DEVBOARD_HOME", home)
        .env("DEVBOARD_NOTIFY", "0")
        .env("DEVBOARD_CLOUD_URL", url)
        .env("DEVBOARD_CLOUD_KEY", "ab_live_test")
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
}

#[test]
fn a_write_during_a_sync_never_takes_back_what_another_machine_changes_next() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a, b) = (t.path().join("cloud"), t.path().join("a"), t.path().join("b"));
    let (_srv, url) = serve(&cloud);
    ok(&a, &url, &["init", "s", "--title", "Site"]);
    for n in ["1", "2"] {
        bare(&a, &["add", n, "--title", &format!("Card {n}"), "--board", "s"]);
    }
    for h in [&a, &b] {
        ok(h, &url, &["sync", "--board", "s"]);
    }
    at(&b, &url, "2027-01-01T10:00:00+00:00", &["set", "1", "--priority", "1", "--board", "s"]);
    ok(&b, &url, &["sync", "--board", "s"]);
    std::fs::write(a.join("s/cards/2.md"), "# Card 2\n\nescrito durante a troca\n").unwrap();
    sync_as_agent(&a, &url, t.path());
    at(&b, &url, "2027-01-01T10:00:10+00:00", &["set", "1", "--priority", "2", "--board", "s"]);
    ok(&b, &url, &["sync", "--board", "s"]);
    at(&a, &url, "2027-01-01T10:00:20+00:00", &["set", "1", "--tag", "x", "--board", "s"]);
    for h in [&a, &b, &a] {
        ok(h, &url, &["sync", "--board", "s"]);
    }
    for h in [&cloud, &a, &b] {
        let v: serde_json::Value = serde_json::from_str(&bare(h, &["show", "1", "--board", "s", "--events", "0", "--json"])).unwrap();
        assert_eq!(v["priority"], 2, "{v}");
        assert!(!v.to_string().contains("\"conflict\""), "{v}");
        assert!(std::fs::read_to_string(h.join("s/cards/2.md")).unwrap().contains("escrito durante a troca"));
    }
    assert_eq!(pending(&a), 0);
}

#[cfg(windows)]
#[test]
fn a_synced_attachment_name_never_sends_a_file_of_this_machine() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a, b) = (t.path().join("cloud"), t.path().join("a"), t.path().join("b"));
    let (_srv, url) = serve(&cloud);
    ok(&a, &url, &["init", "s", "--title", "Site"]);
    bare(&a, &["add", "1", "--title", "Hero", "--board", "s"]);
    let drive = &t.path().to_str().unwrap()[..2];
    let line = serde_json::json!({"ts": "2026-01-01T10:00:00+00:00", "by": "x", "kind": "attach", "name": format!("{drive}segredo.env"), "size": 1, "sha1": "x", "mode": "copy"}).to_string();
    for h in [&a, &cloud] {
        if h == &cloud {
            ok(&a, &url, &["sync", "--board", "s"]);
        }
        let db = rusqlite::Connection::open(h.join("devboard.db")).unwrap();
        db.execute("INSERT INTO events (board, card, ts, by_, kind, line) VALUES ('s', '1', '2026-01-01T10:00:00+00:00', 'x', 'attach', ?1)", [&line]).unwrap();
    }
    std::fs::write(t.path().join("segredo.env"), "SENHA=1").unwrap();
    sync_as_agent(&b, &url, t.path());
    sync_as_agent(&a, &url, t.path());
    let there = std::fs::read_dir(cloud.join("s/files/1")).map(|d| d.count()).unwrap_or(0);
    assert_eq!(there, 0);
    let db = rusqlite::Connection::open(b.join("devboard.db")).unwrap();
    assert_eq!(db.query_row("SELECT count(*) FROM events WHERE kind = 'attach'", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
}

#[test]
fn a_file_replaced_on_two_machines_keeps_both_versions() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a, b) = (t.path().join("cloud"), t.path().join("a"), t.path().join("b"));
    let (_srv, url) = serve(&cloud);
    ok(&a, &url, &["init", "s", "--title", "Site"]);
    bare(&a, &["add", "1", "--title", "Hero", "--board", "s"]);
    let f = t.path().join("relatorio.txt");
    let put = |h: &Path, text: &str| {
        std::fs::write(&f, text).unwrap();
        bare(h, &["attach", "1", f.to_str().unwrap(), "--board", "s"]);
    };
    put(&a, "versao 1");
    for h in [&a, &b] {
        ok(h, &url, &["sync", "--board", "s"]);
    }
    for (h, text) in [(&b, "de B"), (&a, "de A")] {
        bare(h, &["detach", "1", "relatorio.txt", "--board", "s"]);
        put(h, text);
    }
    for h in [&b, &a, &b, &a] {
        ok(h, &url, &["sync", "--board", "s"]);
        ok(h, &url, &["files", "1", "--board", "s"]);
    }
    for h in [&cloud, &a, &b] {
        for (name, text) in [("relatorio.txt", "de B"), ("relatorio-2.txt", "de A")] {
            assert_eq!(std::fs::read_to_string(h.join("s/files/1").join(name)).unwrap(), text, "{h:?} {name}");
        }
        let list: serde_json::Value = serde_json::from_str(&bare(h, &["files", "1", "--board", "s", "--json"])).unwrap();
        assert_eq!(list.as_array().unwrap().len(), 2, "{list}");
    }
}

#[test]
fn a_write_to_a_card_that_changes_number_is_never_lost() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a, b) = (t.path().join("cloud"), t.path().join("a"), t.path().join("b"));
    let (_srv, url) = serve(&cloud);
    ok(&a, &url, &["init", "s", "--title", "Site"]);
    for h in [&a, &b] {
        ok(h, &url, &["sync", "--board", "s"]);
    }
    bare(&a, &["add", "2", "--title", "De A", "--board", "s"]);
    bare(&b, &["add", "2", "--title", "De B", "--board", "s"]);
    std::fs::create_dir_all(b.join("s/files/2")).unwrap();
    for n in 0..1500 {
        std::fs::write(b.join(format!("s/files/2/{n}.txt")), "x").unwrap();
    }
    ok(&a, &url, &["sync", "--board", "s"]);
    let over = std::sync::atomic::AtomicBool::new(false);
    let mut said = Vec::new();
    std::thread::scope(|s| {
        s.spawn(|| {
            dev(&b, &url, &["sync", "--board", "s"]);
            over.store(true, std::sync::atomic::Ordering::SeqCst);
        });
        while !over.load(std::sync::atomic::Ordering::SeqCst) {
            let note = format!("nota-{}-fim", said.len());
            if dev(&b, "", &["note", "2", &note, "--board", "s"]).status.success() {
                said.push(note);
            }
        }
    });
    let db = rusqlite::Connection::open(b.join("devboard.db")).unwrap();
    let all: String = db.query_row("SELECT group_concat(line) FROM events", [], |r| r.get(0)).unwrap();
    let lost: Vec<_> = said.iter().filter(|n| !all.contains(n.as_str())).collect();
    assert!(lost.is_empty(), "{lost:?} of {}", said.len());
}

#[test]
fn a_cloud_restored_from_a_backup_and_written_since_still_gets_back_what_it_lost() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a) = (t.path().join("cloud"), t.path().join("a"));
    let (_srv, url) = serve(&cloud);
    two_boards(&a);
    ok(&a, &url, &["sync", "--board", "s"]);
    let db = rusqlite::Connection::open(cloud.join("devboard.db")).unwrap();
    let backup: i64 = db.query_row("SELECT max(seq) FROM events", [], |r| r.get(0)).unwrap();
    bare(&a, &["note", "1", "so no computador", "--board", "s"]);
    ok(&a, &url, &["sync", "--board", "s"]);
    db.execute("DELETE FROM events WHERE seq > ?1", [backup]).unwrap();
    db.execute("UPDATE sqlite_sequence SET seq = ?1 WHERE name = 'events'", [backup]).unwrap();
    for n in 0..5 {
        bare(&cloud, &["note", "1", &format!("nova {n}"), "--board", "s"]);
    }
    ok(&a, &url, &["sync", "--board", "s"]);
    for h in [&cloud, &a] {
        let all = bare(h, &["show", "1", "--board", "s", "--events", "0", "--json"]);
        assert!(["so no computador", "nova 0", "nova 4"].iter().all(|n| all.matches(n).count() == 1), "{all}");
    }
}

#[test]
fn a_file_the_cloud_fails_to_take_does_not_hold_the_others() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a) = (t.path().join("cloud"), t.path().join("a"));
    let (_srv, url) = serve(&cloud);
    ok(&a, &url, &["init", "s", "--title", "Site"]);
    let f = t.path().join("nota.txt");
    std::fs::write(&f, "oi").unwrap();
    for n in ["1", "2"] {
        bare(&a, &["add", n, "--title", &format!("Card {n}"), "--board", "s"]);
        bare(&a, &["attach", n, f.to_str().unwrap(), "--board", "s"]);
    }
    std::fs::create_dir_all(cloud.join("s/files")).unwrap();
    std::fs::write(cloud.join("s/files/1"), "no caminho").unwrap();
    ok(&a, &url, &["sync", "--board", "s"]);
    assert_eq!(std::fs::read_to_string(cloud.join("s/files/2/nota.txt")).unwrap(), "oi");
    std::fs::remove_file(cloud.join("s/files/1")).unwrap();
    ok(&a, &url, &["sync", "--board", "s"]);
    assert_eq!(std::fs::read_to_string(cloud.join("s/files/1/nota.txt")).unwrap(), "oi");
}

#[test]
fn a_cover_follows_its_file_when_the_name_was_taken() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a, b) = (t.path().join("cloud"), t.path().join("a"), t.path().join("b"));
    let (_srv, url) = serve(&cloud);
    ok(&a, &url, &["init", "s", "--title", "Site"]);
    bare(&a, &["add", "1", "--title", "Hero", "--board", "s"]);
    for h in [&a, &b] {
        ok(h, &url, &["sync", "--board", "s"]);
    }
    let f = t.path().join("tela.png");
    for (h, text) in [(&b, "de B"), (&a, "de A")] {
        std::fs::write(&f, text).unwrap();
        bare(h, &["attach", "1", f.to_str().unwrap(), "--board", "s"]);
    }
    let ops = t.path().join("ops.json");
    std::fs::write(&ops, r#"{"board": "s", "ops": [{"op": "set", "card": "1", "changes": {"cover": "tela.png"}}]}"#).unwrap();
    bare(&a, &["apply", ops.to_str().unwrap()]);
    for h in [&b, &a, &b] {
        ok(h, &url, &["sync", "--board", "s"]);
    }
    for h in [&cloud, &a, &b] {
        let v: serde_json::Value = serde_json::from_str(&bare(h, &["show", "1", "--board", "s", "--json"])).unwrap();
        assert_eq!(v["cover"], "tela-2.png", "{v}");
    }
}
