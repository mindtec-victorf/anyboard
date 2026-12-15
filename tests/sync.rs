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

/// Starts `devboard serve --port 0` on data root `home` and returns it with its address.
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
    (Srv(child), format!("http://127.0.0.1:{port}"))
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
    assert!(ok(&b, &url, &["summary", "--board", "s"]).contains("Hero"));

    ok(&b, &url, &["note", "1", "nota da maquina b", "--board", "s"]);
    ok(&a, &url, &["add", "2", "--title", "Rodape", "--board", "s"]);
    let off = dev(&a, "http://127.0.0.1:9", &["sync", "--board", "s"]);
    assert!(!off.status.success());
    assert!(String::from_utf8_lossy(&off.stdout).contains("offline"));

    ok(&a, &url, &["sync", "--board", "s"]);
    ok(&b, &url, &["sync", "--board", "s"]);
    ok(&a, &url, &["sync", "--board", "s"]);
    assert!(ok(&a, &url, &["show", "1", "--board", "s", "--events", "0"]).contains("nota da maquina b"));
    assert!(ok(&b, &url, &["summary", "--board", "s"]).contains("Rodape"));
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
    let sum = ok(&b, &url, &["summary", "--board", "s"]);
    assert!(!sum.contains("Hero") && !sum.contains("Rodape"), "{sum}");
    assert!(ok(&b, &url, &["columns", "--board", "s"]).contains("archived"));

    at(&b, &url, "2026-01-01T12:00:00+00:00", &["restore", "--card", "1", "--board", "s"]);
    at(&b, &url, "2026-01-01T12:00:00+00:00", &["restore", "--column", "review", "--board", "s"]);
    ok(&b, &url, &["sync", "--board", "s"]);
    ok(&a, &url, &["sync", "--board", "s"]);
    let sum = ok(&a, &url, &["summary", "--board", "s"]);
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
    assert!(bare(&cloud, &["summary", "--board", "s"]).contains("Rodape"));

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
    let add = serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "update", "arguments": {"board": "s", "ops": [{"op": "add", "card": "3", "title": "Pelo MCP"}]}}});
    writeln!(mcp.stdin.take().unwrap(), "{add}").unwrap();
    assert!(mcp.wait_with_output().unwrap().status.success());
    assert!(bare(&cloud, &["summary", "--board", "s"]).contains("Pelo MCP"));

    let other = t.path().join("other");
    let (_other, elsewhere) = serve(&other);
    ok(&a, &elsewhere, &["add", "6", "--title", "Outro destino", "--board", "s"]);
    assert!(!bare(&other, &["boards"]).contains("Site"), "a board goes only to the address it synced with");

    add_naming(&a, "http://127.0.0.1:9", "s", "4", "Sem rede");
    ok(&a, &url, &["add", "5", "--title", "Cedo demais", "--board", "s"]);
    assert!(!bare(&cloud, &["summary", "--board", "s"]).contains("Cedo demais"));
    assert!(bare(&a, &["sync", "--board", "s", "--status"]).contains("s: 3 events pending"));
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
    assert!(bare(&cloud, &["summary", "--board", "s"]).contains("Depois do ruim"));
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
        bare(&a, &["summary", "--board", "s"]).contains("Da nuvem")
    });
    assert!(arrived);
}

/// Posts a batch of page ops for board `board` to the server at `url` and returns the HTTP status line.
fn post_ops(url: &str, board: &str, ops: serde_json::Value) -> String {
    let addr = url.trim_start_matches("http://");
    let body = serde_json::json!({"board": board, "ops": ops}).to_string();
    let mut c = std::net::TcpStream::connect(addr).unwrap();
    write!(c, "POST /api/ops HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nX-Board: 1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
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
    let sum = ok(&a, &url, &["summary", "--board", "s"]);
    assert!(sum.contains("1 todo") && sum.contains("2 video") && sum.contains("3 gravacao-2"), "{sum}");
}
