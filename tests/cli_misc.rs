use std::path::Path;
use std::process::Command;

/// Runs the devboard binary in `repo` with DEVBOARD_HOME = `home`, notices off, and extra env pairs; returns (stdout, stderr, exit code).
fn dev(home: &Path, repo: &Path, args: &[&str], env: &[(&str, &str)]) -> (String, String, i32) {
    let mut c = Command::new(env!("CARGO_BIN_EXE_devboard"));
    c.args(args).current_dir(repo).env("DEVBOARD_HOME", home).env("DEVBOARD_NOTIFY", "0").env_remove("DEVBOARD_ROLLOUTS").env_remove("DEVBOARD_LANG").env_remove("DEVBOARD_TEMPLATE").env_remove("BOARD_ACTOR").env_remove("DEVBOARD_AGENT").env_remove("DEVBOARD_NOW");
    for (k, v) in env {
        c.env(k, v);
    }
    let o = c.output().unwrap();
    (String::from_utf8_lossy(&o.stdout).into(), String::from_utf8_lossy(&o.stderr).into(), o.status.code().unwrap_or(-1))
}

#[test]
fn claim_expired_frees() {
    let t = tempfile::tempdir().unwrap();
    let (home, repo) = (t.path().join("home"), t.path().to_path_buf());
    dev(&home, &repo, &["init", "p", "--title", "P", "--repo", "."], &[]);
    dev(&home, &repo, &["add", "1", "--title", "A"], &[]);
    assert_eq!(dev(&home, &repo, &["claim", "1", "--as", "codex-1", "--ttl", "1m", "--sem-checklist", "test"], &[]).2, 0);
    assert_eq!(dev(&home, &repo, &["claim", "1", "--as", "claude-x"], &[]).2, 0, "a claim is only presence");
    let later = chrono::Local::now() + chrono::Duration::hours(2);
    let later = later.to_rfc3339();
    let env = [("DEVBOARD_NOW", later.as_str())];
    assert_eq!(dev(&home, &repo, &["who"], &env).0, "nobody has claimed a card\n");
    let (out, _, code) = dev(&home, &repo, &["claim", "1", "--as", "claude-x"], &env);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("claimed: claude-x"));
}

#[test]
fn safe_name_cases() {
    let t = tempfile::tempdir().unwrap();
    let (home, repo) = (t.path().join("home"), t.path().to_path_buf());
    dev(&home, &repo, &["init", "p", "--title", "P", "--repo", "."], &[]);
    dev(&home, &repo, &["add", "1", "--title", "A"], &[]);
    let rlo = format!("a{}gpj.exe", '\u{202e}');
    for (raw, want) in [(rlo.as_str(), "agpj.exe"), ("CON.txt", "_CON.txt"), (" note. ", "note")] {
        std::fs::write(t.path().join(raw), b"x").unwrap();
        let (out, err, code) = dev(&home, &repo, &["attach", "1", &t.path().join(raw).to_string_lossy()], &[]);
        assert_eq!(code, 0, "{err}");
        assert!(out.starts_with(&format!("saved · 1: attached {want} (copy, 1 B")), "{raw:?} -> {out}");
        assert!(home.join("p/files/1").join(want).is_file());
    }
}

#[test]
fn short_upload_leaves_nothing() {
    use devboard::store::{board::Board, db::Db};
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    let mut db = Db::open_rw(&home).unwrap();
    let b = Board::init(&mut db, "p", "P", &[], None, t.path()).unwrap();
    b.add(&mut db, "1", "A", Default::default(), None, "agent", None).unwrap();
    let mut short: &[u8] = b"abc";
    let err = b.attach_stream(&mut db, "1", "x.bin", &mut short, 10, "human", None).unwrap_err();
    assert_eq!(err.render(), "error: upload ended early; nothing was attached");
    let left: Vec<_> = std::fs::read_dir(home.join("p/files/1")).unwrap().collect();
    assert!(left.is_empty());
    let mut ok: &[u8] = b"abc";
    let rec = b.attach_stream(&mut db, "1", "../../etc/pass\u{0}wd", &mut ok, 3, "human", None).unwrap();
    assert_eq!((rec["name"].as_str(), rec["by"].as_str()), (Some("passwd"), Some("human")));
}

#[test]
fn audit_detects_drift() {
    let t = tempfile::tempdir().unwrap();
    let (home, repo) = (t.path().join("home"), t.path().to_path_buf());
    dev(&home, &repo, &["init", "p", "--title", "P", "--repo", "."], &[]);
    dev(&home, &repo, &["add", "1", "--title", "A", "--next", "x"], &[]);
    let conn = rusqlite::Connection::open(home.join("devboard.db")).unwrap();
    let json: String = conn.query_row("SELECT json FROM cards WHERE id = '1'", [], |r| r.get(0)).unwrap();
    conn.execute("UPDATE cards SET json = ?1 WHERE id = '1'", [json.replace("\"x\"", "\"edited\"")]).unwrap();
    drop(conn);
    let (out, _, code) = dev(&home, &repo, &["audit"], &[]);
    assert_eq!((out.as_str(), code), ("1: next\n1 card(s) edited outside devboard\n", 1));
}

#[test]
fn external_md_edit_same_size_is_seen() {
    let t = tempfile::tempdir().unwrap();
    let (home, repo) = (t.path().join("home"), t.path().to_path_buf());
    let md = t.path().join("c.md");
    std::fs::write(&md, "- [ ] a\n").unwrap();
    dev(&home, &repo, &["init", "p", "--title", "P", "--repo", "."], &[]);
    dev(&home, &repo, &["add", "1", "--title", "A", "--md-file", &md.to_string_lossy()], &[]);
    assert!(dev(&home, &repo, &["summary", "--all"], &[]).0.contains("   0%"));
    std::fs::write(home.join("p/cards/1.md"), "- [x] a\n").unwrap();
    let out = dev(&home, &repo, &["summary", "--all"], &[]).0;
    assert!(out.contains(" 100%"), "{out}");
    assert!(dev(&home, &repo, &["show", "1"], &[]).0.contains("- [x] #1 a"));
}

#[test]
fn archive_is_an_event() {
    let t = tempfile::tempdir().unwrap();
    let (home, repo) = (t.path().join("home"), t.path().to_path_buf());
    dev(&home, &repo, &["init", "p", "--title", "P", "--repo", "."], &[]);
    assert_eq!(dev(&home, &repo, &["archive", "p"], &[]).2, 0);
    let conn = rusqlite::Connection::open(home.join("devboard.db")).unwrap();
    let last: (String, String) = conn.query_row("SELECT kind, card FROM events WHERE board = 'p' ORDER BY seq DESC LIMIT 1", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    assert_eq!(last, ("archive".to_string(), String::new()));
}

#[test]
fn board_events_stay_out_of_card_readers() {
    let t = tempfile::tempdir().unwrap();
    let (home, repo) = (t.path().join("home"), t.path().to_path_buf());
    dev(&home, &repo, &["init", "p", "--title", "P", "--repo", "."], &[]);
    dev(&home, &repo, &["add", "1", "--title", "A"], &[]);
    let reads = |h: &Path| -> Vec<String> {
        [vec!["history"], vec!["show", "1"], vec!["audit"]].iter().map(|a| dev(h, &repo, a, &[]).0).collect()
    };
    let before = reads(&home);
    assert_eq!(dev(&home, &repo, &["archive", "p"], &[]).2, 0);
    assert_eq!(dev(&home, &repo, &["unarchive", "p"], &[]).2, 0);
    assert_eq!(reads(&home), before);
    let out = t.path().join("out");
    let (_, err, code) = dev(&home, &repo, &["export", "--format", "files", "--to", &out.to_string_lossy()], &[]);
    assert_eq!(code, 0, "{err}");
    assert!(out.join("p/cards/1.jsonl").is_file());
    assert!(!out.join("p/cards/.jsonl").exists());
}

#[test]
fn spent_is_a_card_field() {
    let t = tempfile::tempdir().unwrap();
    let (home, repo) = (t.path().join("home"), t.path().to_path_buf());
    dev(&home, &repo, &["init", "p", "--title", "P", "--repo", "."], &[]);
    dev(&home, &repo, &["add", "1", "--title", "A", "--estimate", "~16h"], &[]);
    let (out, err, code) = dev(&home, &repo, &["set", "1", "--spent", "12h37"], &[]);
    assert_eq!(code, 0, "{out}{err}");
    let (show, _, _) = dev(&home, &repo, &["show", "1"], &[]);
    assert!(show.contains("  estimate: ~16h\n  spent: 12h37\n"), "{show}");
    let (json, _, _) = dev(&home, &repo, &["show", "1", "--json"], &[]);
    assert_eq!(serde_json::from_str::<serde_json::Value>(&json).unwrap()["spent"], "12h37", "{json}");
}

/// Checks the board timeline order: newest first by time (not by write order), then card id as text, then the event's index in its card; and that `--limit` keeps the newest.
#[test]
fn history_orders_by_time_then_card_then_seq() {
    let t = tempfile::tempdir().unwrap();
    let (home, repo) = (t.path().join("home"), t.path().join("repo"));
    std::fs::create_dir_all(&repo).unwrap();
    let at = |ts: &str, args: &[&str]| assert_eq!(dev(&home, &repo, args, &[("DEVBOARD_NOW", ts)]).2, 0, "{args:?}");
    at("2026-01-01T00:00:00Z", &["init", "h", "--title", "H", "--repo", repo.to_str().unwrap()]);
    for c in ["1", "2", "10"] {
        at("2026-01-01T00:00:00Z", &["add", c, "--title", "Card", "--board", "h"]);
    }
    at("2026-01-03T00:00:00Z", &["note", "1", "late", "--board", "h"]);
    at("2026-01-02T00:00:00Z", &["note", "2", "early", "--board", "h"]);
    at("2026-01-03T00:00:00Z", &["note", "10", "late too", "--board", "h"]);
    at("2026-01-03T00:00:00Z", &["note", "10", "late again", "--board", "h"]);
    let (out, _, code) = dev(&home, &repo, &["history", "--json", "--limit", "4", "--board", "h"], &[]);
    assert_eq!(code, 0);
    let evs: Vec<serde_json::Value> = serde_json::from_str(&out).unwrap();
    let got: Vec<(String, i64)> = evs.iter().map(|e| (e["card"].as_str().unwrap().to_string(), e["seq"].as_i64().unwrap())).collect();
    assert_eq!(got, vec![("10".into(), 2), ("10".into(), 1), ("1".into(), 1), ("2".into(), 1)]);
}

/// Checks the Timeline rows: a card with a due date runs from when it started (or was created, when it has not started) to its due date; a card without a due date or archived is left out.
#[test]
fn timeline_runs_from_start_or_creation_to_due() {
    let t = tempfile::tempdir().unwrap();
    let (home, repo) = (t.path().join("home"), t.path().join("repo"));
    std::fs::create_dir_all(&repo).unwrap();
    let at = |ts: &str, args: &[&str]| assert_eq!(dev(&home, &repo, args, &[("DEVBOARD_NOW", ts)]).2, 0, "{args:?}");
    at("2026-12-01T09:00:00-03:00", &["init", "h", "--title", "H"]);
    at("2026-12-01T09:00:00-03:00", &["add", "1", "--title", "Roteiro", "--due", "2026-12-08", "--board", "h"]);
    at("2026-12-02T09:00:00-03:00", &["add", "2", "--title", "Reunião", "--due", "2026-12-11", "--board", "h"]);
    at("2026-12-03T09:00:00-03:00", &["add", "3", "--title", "Sem prazo", "--board", "h"]);
    at("2026-12-04T09:00:00-03:00", &["add", "4", "--title", "Arquivado", "--due", "2026-12-20", "--board", "h"]);
    at("2026-12-05T09:00:00-03:00", &["move", "1", "doing", "--board", "h"]);
    at("2026-12-06T09:00:00-03:00", &["archive", "--card", "4", "--board", "h"]);
    let (out, _, code) = dev(&home, &repo, &["timeline", "--board", "h", "--json"], &[]);
    assert_eq!(code, 0, "{out}");
    let rows: Vec<serde_json::Value> = serde_json::from_str(&out).unwrap();
    let got: Vec<(String, String, String, bool)> = rows.iter().map(|r| (r["id"].as_str().unwrap().into(), r["start"].as_str().unwrap().into(), r["end"].as_str().unwrap().into(), r["started"].as_bool().unwrap())).collect();
    assert_eq!(got, vec![("1".into(), "2026-12-05".into(), "2026-12-08".into(), true), ("2".into(), "2026-12-02".into(), "2026-12-11".into(), false)]);
    let (out, _, _) = dev(&home, &repo, &["timeline", "--board", "h"], &[]);
    assert_eq!(out, "   1 2026-12-05 → 2026-12-08  Roteiro\n   2 2026-12-02 → 2026-12-11 (created)  Reunião\n");
}

#[test]
fn show_cuts_a_long_event_to_one_line_and_says_how_to_read_it_whole() {
    let t = tempfile::tempdir().unwrap();
    let (home, repo) = (t.path().join("home"), t.path().join("repo"));
    std::fs::create_dir_all(&repo).unwrap();
    let run = |args: &[&str]| dev(&home, &repo, args, &[]).0;
    run(&["init", "p", "--title", "P", "--repo", "."]);
    run(&["add", "1", "--title", "A"]);
    assert!(!run(&["show", "1"]).contains("events cut"));
    let brief = format!("entrega {}FIM", "palavra ".repeat(80));
    run(&["brief", "1", "--set", &brief]);
    let out = run(&["show", "1"]);
    let events = out.split("--- events\n").nth(1).unwrap();
    assert!(events.lines().all(|l| l.chars().count() <= 160) && !events.contains("FIM"), "{events}");
    assert!(events.contains("events cut to one line; whole: show 1 --json\n"), "{events}");
    assert!(run(&["show", "1", "--json"]).contains("FIM"));
    run(&["note", "1", &brief.replace("FIM", "ANTIGA")]);
    run(&["note", "1", &brief.replace("FIM", "NOVA")]);
    let out = run(&["show", "1"]);
    assert!(out.contains("NOVA") && !out.contains("ANTIGA"), "{out}");
}

#[test]
fn a_move_of_cards_of_two_boards_takes_each_on_its_own_board() {
    let t = tempfile::tempdir().unwrap();
    let (home, a, b) = (t.path().join("home"), t.path().join("a"), t.path().join("b"));
    for (id, dir) in [("a", &a), ("b", &b)] {
        std::fs::create_dir_all(dir).unwrap();
        dev(&home, dir, &["init", id, "--title", id, "--repo", "."], &[]);
        for card in ["1", "2"] {
            dev(&home, dir, &["add", card, "--title", card], &[]);
        }
    }
    let status = |id: &str, dir: &Path| dev(&home, dir, &["show", id, "--json"], &[]).0.contains("\"status\": \"doing\"");
    let (out, err, code) = dev(&home, &a, &["move", "1", "b:2", "doing"], &[]);
    assert_eq!(code, 0, "{out}{err}");
    assert_eq!([status("1", &a), status("2", &a), status("1", &b), status("2", &b)], [true, false, false, true], "{out}");
    assert_ne!(dev(&home, &a, &["move", "2", "b:1", "--to", "b"], &[]).2, 0);
}

#[test]
fn a_set_that_fails_keeps_nothing() {
    let t = tempfile::tempdir().unwrap();
    let (home, repo) = (t.path().join("home"), t.path().to_path_buf());
    dev(&home, &repo, &["init", "p", "--title", "P", "--repo", "."], &[]);
    dev(&home, &repo, &["add", "1", "--title", "A"], &[]);
    let file = home.join("p/cards/1.md");
    let before = std::fs::read(&file).unwrap();
    assert_ne!(dev(&home, &repo, &["set", "1", "--item", "x", "--due", "31/12"], &[]).2, 0);
    assert_eq!(std::fs::read(&file).unwrap(), before);
    let (out, err, code) = dev(&home, &repo, &["set", "1", "--item", "x", "--due", "2026-12-31"], &[]);
    assert!(code == 0 && out.contains("new item 1"), "{out}{err}");
}

#[test]
fn a_divergence_and_a_missing_proof_hold_the_card_on_every_way_in() {
    let t = tempfile::tempdir().unwrap();
    let (home, repo) = (t.path().join("home"), t.path().to_path_buf());
    let run = |args: &[&str]| dev(&home, &repo, args, &[("DEVBOARD_AGENT", "claude-t")]);
    run(&["init", "p", "--title", "P", "--repo", "."]);
    run(&["add", "1", "--title", "A"]);
    run(&["set", "1", "--item", "a", "--item", "b"]);
    assert_eq!(run(&["check", "1", "1"]).2, 0);
    assert_eq!(run(&["diverge", "1", "b: outra", "--item", "2"]).2, 0);
    assert_ne!(run(&["ask", "1", "outra pergunta", "--instead", "1"]).2, 0);
    let column = || {
        let (out, _, _) = run(&["show", "1", "--json"]);
        serde_json::from_str::<serde_json::Value>(&out).unwrap()["column"].as_str().unwrap().to_string()
    };
    let (out, err, code) = run(&["text", "1", "--replace", "- [ ] b", "--with", "- [x] b"]);
    assert_eq!(code, 0, "{out}{err}");
    assert_eq!(column(), "doing");
    assert_eq!(run(&["column", "review", "--title", "Review", "--free"]).2, 0);
    assert_eq!(run(&["move", "1", "review"]).2, 0);
    assert_ne!(run(&["column", "review", "--status", "done"]).2, 0);
    devboard::cli::heard::keep(&home, "s1", "aceito entregar sem isso").unwrap();
    assert_eq!(run(&["reply", "1", "1", "aceito entregar sem isso"]).2, 0);
    let (out, err, code) = run(&["column", "review", "--status", "done"]);
    assert_eq!(code, 0, "{out}{err}");
}

#[test]
fn the_command_line_answers_in_the_language_that_was_set() {
    let t = tempfile::tempdir().unwrap();
    let run = |lang: Option<&str>, args: &[&str]| {
        let mut c = Command::new(env!("CARGO_BIN_EXE_devboard"));
        c.args(args).current_dir(t.path()).env("DEVBOARD_HOME", t.path().join("home")).env("DEVBOARD_NOTIFY", "0").env("DEVBOARD_AGENT", "codex-1").env_remove("DEVBOARD_LANG").env_remove("DEVBOARD_SESSION").env_remove("DEVBOARD_TEMPLATE");
        if let Some(l) = lang {
            c.env("DEVBOARD_LANG", l);
        }
        let o = c.output().unwrap();
        (o.status.code().unwrap(), String::from_utf8(o.stdout).unwrap(), String::from_utf8(o.stderr).unwrap())
    };
    assert_eq!(run(None, &["init", "p", "--title", "P", "--template", "stages"]).0, 0);
    assert_eq!(run(Some("pt-BR"), &["add", "1", "--title", "A", "--item", "x", "--item", "y", "--board", "p"]).1, "card 1 criado em todo\n");
    let pt = |args: &[&str]| run(Some("pt-BR"), args);
    let missing = ["set", "9", "--next", "x", "--board", "p"];
    assert_eq!(pt(&missing), (2, String::new(), "erro: o card \"9\" não existe no quadro \"p\"\n".into()));
    assert_eq!(run(None, &missing), (2, String::new(), "error: card \"9\" not found in board \"p\"\n".into()));
    assert!(pt(&[&missing[..], &["--json"]].concat()).2.starts_with("error: card \"9\" not found"));
    assert_eq!(pt(&["note", "1", "feito", "--board", "p"]).1, "salvo · nota, 5 caracteres\n");
    assert!(pt(&["check", "1", "1", "--board", "p"]).1.contains("marcado 1 de 2 · próximo item 2: y"));
    assert!(pt(&["move", "1", "blocked", "--board", "p"]).1.starts_with("salvo · card 1 · coluna doing → blocked"));
    assert_eq!(pt(&["add", "2", "--title", "B", "--board", "p"]).0, 0);
    let (code, _, err) = pt(&["claim", "2", "--board", "p"]);
    assert_eq!((code, err.lines().next().unwrap().starts_with("erro: o card 2 não tem checklist")), (2, true), "{err}");
    let (code, _, err) = pt(&["set", "1", "--nada"]);
    assert_eq!((code, err.starts_with("erro: ")), (2, true), "{err}");
}

#[test]
fn what_programs_read_over_mcp_stays_in_english() {
    use std::io::Write;
    let t = tempfile::tempdir().unwrap();
    let cmd = || {
        let mut c = Command::new(env!("CARGO_BIN_EXE_devboard"));
        c.current_dir(t.path()).env("DEVBOARD_HOME", t.path().join("home")).env("DEVBOARD_NOTIFY", "0").env("DEVBOARD_LANG", "pt-BR").env_remove("DEVBOARD_SESSION");
        c
    };
    assert!(cmd().args(["init", "p", "--title", "P"]).status().unwrap().success());
    assert!(cmd().args(["add", "1", "--title", "A", "--item", "x", "--board", "p"]).status().unwrap().success());
    let mut mcp = cmd().arg("mcp").stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().unwrap();
    let call = |card: &str| serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "run", "arguments": {"steps": [{"tool": "release", "arguments": {"card": card, "board": "p"}}]}}});
    write!(mcp.stdin.take().unwrap(), "{}\n{}\n", call("1"), call("9")).unwrap();
    let out = String::from_utf8(mcp.wait_with_output().unwrap().stdout).unwrap();
    assert!(out.contains("card 1 was already free") && out.contains("error: card") && !out.contains("livre") && !out.contains("erro:"), "{out}");
}
