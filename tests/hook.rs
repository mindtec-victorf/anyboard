use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Runs `devboard <args>` for `home` from `cwd` with extra env, feeding `stdin`; returns (stdout, stderr, code, elapsed).
fn run(home: &Path, cwd: &Path, args: &[&str], env: &[(&str, &str)], stdin: &str) -> (String, String, i32, Duration) {
    let mut c = Command::new(env!("CARGO_BIN_EXE_devboard"));
    c.args(args).current_dir(cwd).env("DEVBOARD_HOME", home).env("DEVBOARD_NOTIFY", "0").env_remove("DEVBOARD_ROLLOUTS").env_remove("DEVBOARD_LANG").env_remove("DEVBOARD_TEMPLATE").env_remove("BOARD_ACTOR").env_remove("DEVBOARD_AGENT").env_remove("DEVBOARD_SESSION").env_remove("DEVBOARD_BINARY").env_remove("CLAUDE_CODE_SESSION_ID").env_remove("CLAUDE_CODE_HOST_SESSION_ID").env_remove("CLAUDE_CODE_REMOTE_SESSION_ID").env_remove("CLAUDE_CODE_SESSION_ATTENDED");
    for (k, v) in env {
        c.env(k, v);
    }
    let start = Instant::now();
    let mut child = c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(stdin.as_bytes()).unwrap();
    let o = child.wait_with_output().unwrap();
    (String::from_utf8_lossy(&o.stdout).into(), String::from_utf8_lossy(&o.stderr).into(), o.status.code().unwrap_or(-1), start.elapsed())
}

/// Builds a board `p` whose repo is the temp dir, with card 1 assigned to any agent and titled `title`; returns (temp guard, home, repo).
fn board(title: &str, env: &[(&str, &str)]) -> (tempfile::TempDir, std::path::PathBuf, std::path::PathBuf) {
    let t = tempfile::tempdir().unwrap();
    let (home, repo) = (t.path().join("home"), t.path().join("repo"));
    std::fs::create_dir_all(&repo).unwrap();
    assert_eq!(run(&home, &repo, &["init", "p", "--title", "P", "--repo", "."], env, "").2, 0);
    assert_eq!(run(&home, &repo, &["add", "1", "--title", title, "--for", "agent"], env, "").2, 0);
    (t, home, repo)
}

/// Runs `f` on `board` as the page does when the person clicks there.
fn page<T>(home: &Path, board: &str, f: impl FnOnce(&devboard::store::board::Board, &mut devboard::store::db::Db) -> devboard::error::Result<T>) {
    let mut db = devboard::store::db::Db::open_rw(home).unwrap();
    db.person = true;
    let b = devboard::store::board::Board::open(&db.conn, home, board).unwrap();
    assert!(f(&b, &mut db).is_ok());
}

/// Answers message `n` of card `card` of `board` as the person does on the page.
fn answered(home: &Path, board: &str, card: &str, n: i64, text: &str) {
    page(home, board, |b, db| b.reply(db, card, n, text, "human", None));
}

/// Checks that an answer signed as the person on the command line arrives, marked as not signed by them.
#[test]
fn an_answer_from_the_command_line_is_not_told_as_the_user() {
    let (t, home, repo) = board("x", &[]);
    let other = other_board(t.path(), &home, &["opens in Excel"]);
    context(&home, &repo, "SessionStart");
    assert_eq!(run(&home, &other, &["ask", "7", "When?"], &SESSION, "").2, 0);
    assert_eq!(run(&home, &other, &["reply", "7", "1", "on Friday", "--by", "human"], &[], "").2, 0);
    let text = context(&home, &repo, "UserPromptSubmit");
    assert!(text.contains("on Friday") && text.contains("human (from the command line) answered your question") && text.contains("not signed by the user") && !text.contains("the user decided"), "{text}");
}

/// Returns the hook payload for an event in `repo` with session id s1.
fn payload(event: &str, repo: &Path) -> String {
    serde_json::json!({"hook_event_name": event, "cwd": repo, "session_id": "s1"}).to_string()
}

#[test]
fn hook_ascii_escapes() {
    let title = format!("A{}{}o {} {}", '\u{e7}', '\u{e3}', '\u{b7}', '\u{2713}');
    let (_t, home, repo) = board(&title, &[]);
    let (out, _, code, _) = run(&home, &repo, &["hook"], &[], &payload("UserPromptSubmit", &repo));
    assert_eq!(code, 0);
    let escaped = format!("A{0}00e7{0}00e3o {0}00b7 {0}2713", "\\u");
    assert!(out.contains(&escaped), "{out}");
    assert!(out.is_ascii());
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert!(v["hookSpecificOutput"]["additionalContext"].as_str().unwrap().contains(&title));
}

#[test]
fn hook_silent_on_locked_db() {
    let env = [("DEVBOARD_SHARED", "1")];
    let (_t, home, repo) = board("A", &env);
    let conn = rusqlite::Connection::open(home.join("devboard.db")).unwrap();
    conn.execute_batch("BEGIN EXCLUSIVE; UPDATE cards SET updated = updated;").unwrap();
    let (out, err, code, took) = run(&home, &repo, &["hook"], &env, &payload("SessionStart", &repo));
    assert_eq!((out.as_str(), err.as_str(), code), ("", "", 0));
    assert!(took < Duration::from_millis(1000), "{took:?}");
    conn.execute_batch("ROLLBACK").unwrap();
}

#[test]
fn hook_silent_on_corrupt_db() {
    let (_t, home, repo) = board("A", &[]);
    for ext in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(home.join(format!("devboard.db{ext}")));
    }
    std::fs::write(home.join("devboard.db"), b"this is not a database at all, just garbage bytes......").unwrap();
    let (out, err, code, _) = run(&home, &repo, &["hook"], &[], &payload("SessionStart", &repo));
    assert_eq!((out.as_str(), err.as_str(), code), ("", "", 0));
    let (out, _, code, _) = run(&home, &repo, &["hint"], &[], "");
    assert_eq!((out.as_str(), code), ("", 0));
}

#[test]
fn hook_reuses_0x_seen_files() {
    let (_t, home, repo) = board("A", &[]);
    std::fs::create_dir_all(home.join(".seen")).unwrap();
    std::fs::write(home.join(".seen/s1.json"), "[\"a:1:agent\"]").unwrap();
    let (out, _, code, _) = run(&home, &repo, &["hook"], &[], &payload("UserPromptSubmit", &repo));
    assert_eq!((out.as_str(), code), ("", 0));
    assert_eq!(run(&home, &repo, &["ask", "1", "q?"], &[], "").2, 0);
    answered(&home, "p", "1", 1, "yes");
    let (out, _, _, _) = run(&home, &repo, &["hook"], &[], &payload("UserPromptSubmit", &repo));
    assert!(out.contains("the user answered agent's request"), "{out}");
}

#[cfg(unix)]
#[test]
fn hook_never_migrates() {
    let t = tempfile::tempdir().unwrap();
    let tar = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/homes/rich.tar.gz");
    assert!(Command::new("tar").arg("-xzf").arg(&tar).arg("-C").arg(t.path()).status().unwrap().success());
    let home = t.path().join("home");
    let conn_free = !home.join("devboard.db").exists();
    assert!(conn_free);
    let (out, _, code, _) = run(&home, t.path(), &["hint", "--cwd", "/nowhere"], &[], "");
    assert_eq!((out.as_str(), code), ("", 0));
    let repo = t.path().canonicalize().unwrap().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let mut board: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(home.join("p/board.json")).unwrap()).unwrap();
    board["repos"] = serde_json::json!([repo]);
    std::fs::write(home.join("p/board.json"), board.to_string()).unwrap();
    let (out, _, code, _) = run(&home, t.path(), &["hook"], &[], &serde_json::json!({"hook_event_name": "SessionStart", "cwd": repo}).to_string());
    assert_eq!(code, 0);
    assert!(out.contains("Board p: 1 card(s) assigned here") && out.contains("p:10"), "{out}");
    assert!(!home.join("devboard.db").exists() && home.join("p/board.json").exists(), "the hook must not migrate");
}

/// Returns the active claim of card `card` on board p as {agent, until, ...}, or Null.
fn claim(home: &Path, repo: &Path, card: &str) -> serde_json::Value {
    let (out, _, code, _) = run(home, repo, &["who", "--json"], &[], "");
    assert_eq!(code, 0, "{out}");
    let all: Vec<serde_json::Value> = serde_json::from_str(&out).unwrap();
    all.into_iter().find(|c| c["card"] == card).unwrap_or(serde_json::Value::Null)
}

const SESSION: [(&str, &str); 2] = [("DEVBOARD_SESSION", "s1"), ("DEVBOARD_AGENT", "claude-s1")];

#[test]
fn session_start_names_the_session_in_the_env_file() {
    let (t, home, repo) = board("x", &[]);
    let env_file = t.path().join("env.sh");
    let f = env_file.to_str().unwrap();
    let start = serde_json::json!({"hook_event_name": "SessionStart", "cwd": repo, "session_id": "0f3a9c1e-77b2-4d1a-9f00-aa11bb22cc33"}).to_string();
    assert_eq!(run(&home, &repo, &["hook"], &[("CLAUDE_ENV_FILE", f)], &start).2, 0);
    let text = std::fs::read_to_string(&env_file).unwrap();
    assert!(text.contains("export DEVBOARD_SESSION=0f3a9c1e-77b2-4d1a-9f00-aa11bb22cc33\n"), "{text}");
    assert!(text.contains("export DEVBOARD_AGENT=claude-0f3a9c1e\n"), "{text}");
    let bin = std::path::Path::new(env!("CARGO_BIN_EXE_devboard")).canonicalize().unwrap().to_string_lossy().replace('\\', "/");
    assert!(text.contains(&format!("export DEVBOARD_BINARY='{}'\n", bin.trim_start_matches("//?/"))), "{text}");
    std::fs::remove_file(&env_file).unwrap();
    assert_eq!(run(&home, &repo, &["hook"], &[("CLAUDE_ENV_FILE", f), ("DEVBOARD_AGENT", "codex-1")], &start).2, 0);
    let text = std::fs::read_to_string(&env_file).unwrap();
    assert!(text.contains("DEVBOARD_SESSION") && !text.contains("DEVBOARD_AGENT") && text.contains("devboard() {"), "{text}");
}

#[test]
fn writes_from_a_session_claim_the_card() {
    let (_t, home, repo) = board("x", &[]);
    assert_eq!(run(&home, &repo, &["note", "1", "plain write"], &[("DEVBOARD_AGENT", "claude-s1")], "").2, 0);
    assert!(claim(&home, &repo, "1").is_null(), "no session, no claim");
    let (_, err, code, _) = run(&home, &repo, &["set", "1", "--progress", "10"], &SESSION, "");
    assert_eq!(code, 0, "{err}");
    assert!(err.contains("show as working on card") && err.contains("release 1 --board p"), "{err}");
    assert_eq!(claim(&home, &repo, "1")["agent"], "claude-s1");
    let (_, err, _, _) = run(&home, &repo, &["set", "1", "--progress", "20"], &SESSION, "");
    assert!(!err.contains("show as working on card"), "told once: {err}");
    assert_eq!(run(&home, &repo, &["move", "1", "done"], &SESSION, "").2, 0);
    assert!(claim(&home, &repo, "1").is_null(), "done releases the claim");
}

#[test]
fn planning_writes_from_a_session_leave_the_card_free() {
    let (_t, home, repo) = board("x", &[]);
    for args in [&["set", "1", "--next", "plan it"][..], &["set", "1", "--priority", "1"], &["set", "1", "--title", "Renamed"], &["move", "1", "blocked"], &["move", "1", "todo"], &["note", "1", "seen it"], &["set", "1", "--note", "a word"], &["set", "1", "--item", "one"], &["ask", "1", "When?"]] {
        assert_eq!(run(&home, &repo, args, &SESSION, "").2, 0, "{args:?}");
        assert!(claim(&home, &repo, "1").is_null(), "{args:?} claimed the card");
    }
    assert_eq!(run(&home, &repo, &["set", "1", "--start", "--sem-checklist", "test"], &SESSION, "").2, 0);
    assert_eq!(claim(&home, &repo, "1")["agent"], "claude-s1");
}

#[test]
fn claims_record_the_app_that_runs_the_session() {
    let (_t, home, repo) = board("x", &[]);
    for id in ["2", "3"] {
        assert_eq!(run(&home, &repo, &["add", id, "--title", id], &[], "").2, 0);
    }
    assert_eq!(run(&home, &repo, &["claim", "1", "--sem-checklist", "test"], &[SESSION[0], SESSION[1], ("CLAUDE_CODE_HOST_SESSION_ID", "local_abc")], "").2, 0);
    let c = claim(&home, &repo, "1");
    assert_eq!((c["session"].as_str(), c["host"].as_str()), (Some("s1"), Some("local_abc")), "{c}");
    let (out, _, _, _) = run(&home, &repo, &["show", "1", "--json"], &[], "");
    assert!(out.contains("\"host\": \"local_abc\"") || out.contains("\"host\":\"local_abc\""), "the card view carries the host: {out}");
    assert_eq!(run(&home, &repo, &["claim", "2", "--sem-checklist", "test"], &[SESSION[0], SESSION[1], ("CLAUDE_CODE_REMOTE_SESSION_ID", "session_01H")], "").2, 0);
    assert_eq!(claim(&home, &repo, "2")["host"], "session_01H");
    assert_eq!(run(&home, &repo, &["claim", "3", "--sem-checklist", "test"], &SESSION, "").2, 0);
    assert!(claim(&home, &repo, "3").get("host").is_none(), "a terminal session has no host");
    assert_eq!(run(&home, &repo, &["claim", "3", "--as", "codex-1", "--force"], &[("CLAUDE_CODE_HOST_SESSION_ID", "local_abc")], "").2, 0);
    assert!(claim(&home, &repo, "3").get("host").is_none(), "no session, no host");
}

#[test]
fn writes_from_a_session_leave_another_agents_claim() {
    let (_t, home, repo) = board("x", &[]);
    assert_eq!(run(&home, &repo, &["claim", "1", "--as", "codex-1", "--sem-checklist", "test"], &[], "").2, 0);
    let (_, err, code, _) = run(&home, &repo, &["note", "1", "hi"], &SESSION, "");
    assert_eq!(code, 0, "{err}");
    assert_eq!(claim(&home, &repo, "1")["agent"], "codex-1");
}

#[test]
fn prompts_renew_and_session_end_releases_the_sessions_claims() {
    let (_t, home, repo) = board("x", &[]);
    assert_eq!(run(&home, &repo, &["claim", "1", "--ttl", "30m", "--sem-checklist", "test"], &SESSION, "").2, 0);
    let before = claim(&home, &repo, "1")["until"].clone();
    assert_eq!(run(&home, &repo, &["hook"], &[], &payload("UserPromptSubmit", &repo)).2, 0);
    let after = claim(&home, &repo, "1");
    assert_eq!(after["agent"], "claude-s1");
    assert!(after["until"].as_str() > before.as_str(), "{before} -> {after}");
    assert_eq!(run(&home, &repo, &["hook"], &[], &payload("UserPromptSubmit", &repo)).2, 0);
    let (out, _, _, _) = run(&home, &repo, &["history", "--json"], &[], "");
    assert_eq!(out.matches("\"claim\"").count(), 2, "a claim with more than an hour left is not renewed again");
    assert_eq!(run(&home, &repo, &["hook"], &[], &payload("SessionEnd", &repo)).2, 0);
    assert!(claim(&home, &repo, "1").is_null());
}

/// Checks that a prompt renews only a card the session wrote on or claimed in the last 2 hours, its own renewals not counting.
#[test]
fn a_card_left_alone_is_not_renewed() {
    let (_t, home, repo) = board("x", &[]);
    let at = |time: &str, args: &[&str], stdin: &str| {
        let now = format!("2026-12-20T{time}:00-03:00");
        assert_eq!(run(&home, &repo, args, &[SESSION[0], SESSION[1], ("DEVBOARD_NOW", &now)], stdin).2, 0, "{args:?}");
    };
    let prompt = payload("UserPromptSubmit", &repo);
    let claims = || run(&home, &repo, &["history", "--json"], &[], "").0.matches("\"claim\"").count();
    at("10:00", &["claim", "1", "--sem-checklist", "test"], "");
    at("11:30", &["hook"], &prompt);
    assert_eq!(claims(), 2, "claimed 90 minutes before");
    at("12:45", &["hook"], &prompt);
    assert_eq!(claims(), 2, "nothing written for 2 h 45: it runs out");
    at("12:50", &["note", "1", "tela pronta"], "");
    at("12:51", &["hook"], &prompt);
    assert_eq!(claims(), 3, "written on again");
}

/// Checks the plugin's SessionStart command from hooks/hooks.json as Claude Code runs it (through a POSIX shell, with CLAUDE_PLUGIN_ROOT set): it reaches the binary through the launcher and prints the board summary as the session's context.
#[test]
fn plugin_session_start_command_prints_the_board() {
    let (_t, home, repo) = board("Ship it", &[]);
    let hooks: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("hooks/hooks.json")).unwrap()).unwrap();
    let cmd = hooks["hooks"]["SessionStart"][0]["hooks"][0]["command"].as_str().unwrap();
    let root = env!("CARGO_MANIFEST_DIR").replace('\\', "/");
    let bin = env!("CARGO_BIN_EXE_devboard").replace('\\', "/");
    let mut c = Command::new("sh");
    c.args(["-c", cmd]).current_dir(&repo).env("CLAUDE_PLUGIN_ROOT", root).env("DEVBOARD_BINARY", bin).env("DEVBOARD_HOME", &home).env("DEVBOARD_NOTIFY", "0");
    for k in ["DEVBOARD_AGENT", "DEVBOARD_SESSION", "CLAUDE_ENV_FILE", "DEVBOARD_LANG"] {
        c.env_remove(k);
    }
    let mut child = c.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(payload("SessionStart", &repo).as_bytes()).unwrap();
    let o = child.wait_with_output().unwrap();
    let out = String::from_utf8_lossy(&o.stdout);
    let v: serde_json::Value = serde_json::from_str(&out).unwrap_or_else(|e| panic!("{e}: {out}"));
    assert!(v["hookSpecificOutput"]["additionalContext"].as_str().unwrap().contains("Board p"), "{v}");
}

#[test]
fn a_question_on_the_card_is_repeated_for_the_chat_and_recalled_by_the_hook() {
    let (_t, home, repo) = board("x", &[]);
    assert_eq!(run(&home, &repo, &["add", "2", "--title", "y"], &[], "").2, 0);
    let (out, err, code, _) = run(&home, &repo, &["ask", "1", "Which  domain\nfor the passkey?"], &SESSION, "");
    assert_eq!(code, 0, "{err}");
    assert!(out.ends_with("\nRepeat in the chat: Which domain for the passkey?\n"), "{out}");
    let (out, _, _, _) = run(&home, &repo, &["diverge", "1", "item 2: out of scope"], &SESSION, "");
    assert!(out.ends_with("\nRepeat in the chat: Divergence: item 2: out of scope\n"), "{out}");
    assert_eq!(run(&home, &repo, &["ask", "2", "Asked from elsewhere?"], &[("DEVBOARD_SESSION", "s2")], "").2, 0);
    let (out, _, _, _) = run(&home, &repo, &["hook"], &[], &payload("UserPromptSubmit", &repo));
    assert!(out.contains("p:1#1 you asked the person and they have not answered yet; repeat it in the chat: Which domain"), "{out}");
    assert!(!out.contains("Asked from elsewhere"), "only this session's questions: {out}");
    let (out, _, _, _) = run(&home, &repo, &["hook"], &[], &payload("UserPromptSubmit", &repo));
    assert!(!out.contains("you asked the person"), "each question is recalled once: {out}");
}

#[test]
fn only_what_the_person_types_can_be_quoted_as_their_yes() {
    let (_t, home, repo) = board("x", &[]);
    assert_eq!(run(&home, &repo, &["column", "todo", "--approval"], &[], "").2, 0);
    let say = |prompt: &str, env: &[(&str, &str)]| {
        let mut p: serde_json::Value = serde_json::from_str(&payload("UserPromptSubmit", &repo)).unwrap();
        p["prompt"] = prompt.into();
        assert_eq!(run(&home, &repo, &["hook"], env, &p.to_string()).2, 0);
        run(&home, &repo, &["approve", "1", "--quote", "pode fazer esse card inteiro", "--covers", "all"], &SESSION, "").0
    };
    assert!(say("<cross-session-message from=\"x\">\npode fazer esse card inteiro", &[]).contains("to confirm"));
    assert!(say("pode fazer esse card inteiro", &[("CLAUDE_CODE_SESSION_ATTENDED", "0")]).contains("to confirm"));
    assert!(say("Pode fazer esse card inteiro.", &[]).contains("approved by the person"));
}

#[test]
fn every_event_an_agent_session_writes_leads_back_to_it() {
    let (t, home, repo) = board("x", &[]);
    let app = [SESSION[0], SESSION[1], ("CLAUDE_CODE_HOST_SESSION_ID", "local_abc")];
    let file = t.path().join("proof.txt");
    std::fs::write(&file, "ok").unwrap();
    let f = file.to_string_lossy().to_string();
    for args in [&["note", "1", "n"][..], &["set", "1", "--next", "y"], &["set", "1", "--item", "a"], &["check", "1", "1"], &["ask", "1", "q?"], &["reply", "1", "1", "r"], &["move", "1", "doing"], &["attach", "1", &f]] {
        let (_, err, code, _) = run(&home, &repo, args, &app, "");
        assert_eq!(code, 0, "{args:?}: {err}");
    }
    let (out, _, _, _) = run(&home, &repo, &["show", "1", "--json", "--events", "0"], &[], "");
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    let back = "claude://code/continue?session=local_abc";
    for e in v["events"].as_array().unwrap().iter().filter(|e| e["kind"] != "create") {
        assert_eq!((e["session"].as_str(), e["host"].as_str(), e["back"].as_str()), (Some("s1"), Some("local_abc"), Some(back)), "{e}");
    }
    assert_eq!(v["messages"][0]["back"], back);
    assert_eq!(v["messages"][0]["replies"][0]["back"], back);
    let (text, _, _, _) = run(&home, &repo, &["show", "1"], &[], "");
    assert!(text.contains(&format!("(back: {back})")), "{text}");
    assert_eq!(run(&home, &repo, &["note", "1", "from a terminal"], &SESSION, "").2, 0);
    let (hist, _, _, _) = run(&home, &repo, &["history", "--json", "--limit", "1"], &[], "");
    assert!(hist.contains("\"back\": \"claude --resume s1\""), "{hist}");
    assert_eq!(run(&home, &repo, &["note", "1", "no session"], &[], "").2, 0);
    let (hist, _, _, _) = run(&home, &repo, &["history", "--json", "--limit", "1"], &[], "");
    assert!(!hist.contains("\"session\""), "{hist}");
}

/// Adds board `q`, whose folder is not the session's, with card 7 (title "Ship the export") and its checklist `items`, claimed by session s1 when it has items; returns that folder.
fn other_board(t: &Path, home: &Path, items: &[&str]) -> std::path::PathBuf {
    let other = t.join("other");
    std::fs::create_dir_all(&other).unwrap();
    assert_eq!(run(home, &other, &["init", "q", "--title", "Q", "--repo", "."], &[], "").2, 0);
    assert_eq!(run(home, &other, &["add", "7", "--title", "Ship the export", "--brief", "CSV with accents", "--next", "run it in staging"], &[], "").2, 0);
    for i in items {
        let (_, err, code, _) = run(home, &other, &["set", "7", "--item", i], &SESSION, "");
        assert_eq!(code, 0, "{err}");
    }
    if !items.is_empty() {
        assert_eq!(run(home, &other, &["claim", "7"], &SESSION, "").2, 0);
    }
    other
}

/// Runs the hook for `event` of session s1 in `repo` and returns the context it gives the agent, empty when it prints nothing.
fn context(home: &Path, repo: &Path, event: &str) -> String {
    let (out, err, code, _) = run(home, repo, &["hook"], &[], &payload(event, repo));
    assert_eq!(code, 0, "{err}");
    if out.is_empty() {
        return out;
    }
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    v["hookSpecificOutput"]["additionalContext"].as_str().unwrap().to_string()
}

#[test]
fn a_compaction_keeps_out_the_card_the_session_holds() {
    let (t, home, repo) = board("x", &[]);
    let before = |repo: &Path| {
        let (out, err, code, _) = run(&home, repo, &["hook"], &[], &payload("PreCompact", repo));
        assert_eq!(code, 0, "{err}");
        out
    };
    assert_eq!(before(&repo), "", "no card, no words");
    other_board(t.path(), &home, &["opens in Excel"]);
    let out = before(&repo);
    assert!(out.starts_with("You hold on AnyBoard: q:7. ") && out.contains(" text 7 --section \"<name>\" --board q)") && out.contains("not on the card yet"), "{out}");
    assert!(out.chars().count() < 10_000 && !out.contains("hookSpecificOutput"), "{out}");
}

#[test]
fn a_session_hears_about_the_card_it_holds_not_about_the_folder() {
    let (t, home, repo) = board("x", &[]);
    assert!(context(&home, &repo, "SessionStart").contains("Board p:"));
    let other = other_board(t.path(), &home, &["opens in Excel", "keeps accents"]);
    assert_eq!(run(&home, &other, &["check", "7", "1"], &SESSION, "").2, 0);
    let text = context(&home, &repo, "UserPromptSubmit");
    assert_eq!(text, "", "its card was just taken, and p stays quiet");
    let text = context(&home, &repo, "SessionStart");
    for part in ["You hold q:7 — Ship the export", "brief: CSV with accents", "next step: run it in staging\nrecorded after the next step was written:\n", "open items: 1 of 2 (1 done)\n  2. keeps accents", "/q/cards/7.md", "check q:7 <n> --proof"] {
        assert!(text.contains(part), "{part}: {text}");
    }
    assert!(!text.contains("Board ") && !text.contains("open item 1"), "only what is of the card: {text}");
    assert_eq!(run(&home, &other, &["ask", "7", "When?"], &SESSION, "").2, 0);
    answered(&home, "q", "7", 1, "please hurry");
    let text = context(&home, &repo, "UserPromptSubmit");
    assert!(text.contains("the user decided q:7#1") && text.matches("please hurry").count() == 1, "{text}");
    assert!(!context(&home, &repo, "UserPromptSubmit").contains("please hurry"), "told once");
}

#[test]
fn a_resumed_session_finds_its_last_open_card() {
    let (t, home, repo) = board("x", &[]);
    let other = other_board(t.path(), &home, &["opens in Excel"]);
    context(&home, &repo, "SessionEnd");
    assert_eq!(run(&home, &other, &["who", "--json"], &[], "").0.trim(), "[]");
    let text = context(&home, &repo, "SessionStart");
    assert!(text.contains("Your last card, not held now (claim it to go on): q:7 — Ship the export"), "{text}");
    assert_eq!(run(&home, &other, &["check", "7", "1"], &SESSION, "").2, 0);
    assert_eq!(run(&home, &other, &["move", "7", "done"], &SESSION, "").2, 0);
    let text = context(&home, &repo, "SessionStart");
    assert!(!text.contains("q:7"), "a done card is not offered: {text}");
}

/// Checks that a resumed session is offered the card it wrote on last, not the last one it claimed, and that writing on a card nobody started does not count.
#[test]
fn a_resumed_session_finds_the_card_it_wrote_on_last() {
    let (t, home, repo) = board("x", &[]);
    let other = other_board(t.path(), &home, &["opens in Excel"]);
    for id in ["8", "9"] {
        assert_eq!(run(&home, &other, &["add", id, "--title", "Card"], &[], "").2, 0);
    }
    assert_eq!(run(&home, &other, &["claim", "8", "--as", "bia", "--sem-checklist", "x"], &[], "").2, 0);
    assert_eq!(run(&home, &other, &["set", "8", "--start"], &[("DEVBOARD_AGENT", "bia")], "").2, 0);
    for id in ["8", "9"] {
        assert_eq!(run(&home, &other, &["text", id, "--add", "found it"], &SESSION, "").2, 0);
    }
    context(&home, &repo, "SessionEnd");
    let text = context(&home, &repo, "SessionStart");
    assert!(text.contains("Your last card, not held now (claim it to go on): q:8"), "{text}");
}

/// Checks that a next step that names a done card says so to who opens the card.
#[test]
fn a_next_step_that_names_a_done_card_is_flagged() {
    let (t, home, _) = board("x", &[]);
    let other = other_board(t.path(), &home, &["opens in Excel"]);
    assert_eq!(run(&home, &other, &["add", "1", "--title", "Base"], &[], "").2, 0);
    assert_eq!(run(&home, &other, &["set", "7", "--next", "ship after card 1"], &[], "").2, 0);
    let claim = || run(&home, &other, &["claim", "7"], &SESSION, "").0;
    assert!(!claim().contains("done already"));
    assert_eq!(run(&home, &other, &["move", "1", "done"], &[], "").2, 0);
    let text = claim();
    assert!(text.contains("the next step names q:1, done already"), "{text}");
}

/// Checks that `set --summary` writes the summary as `text --summary` does, with the same limit.
#[test]
fn set_writes_the_summary_too() {
    let (t, home, _) = board("x", &[]);
    let other = other_board(t.path(), &home, &[]);
    let (out, err, code, _) = run(&home, &other, &["set", "7", "--summary", "CSV first"], &[], "");
    assert!(code == 0 && out.contains("summary saved"), "{out}{err}");
    assert!(run(&home, &other, &["text", "7", "--summary"], &[], "").0.contains("CSV first"));
    let long = "x".repeat(601);
    assert_eq!(run(&home, &other, &["set", "7", "--summary", &long], &[], "").2, 2);
}

#[test]
fn a_card_another_session_took_is_offered_with_who_is_on_it() {
    let (t, home, repo) = board("x", &[]);
    let other = other_board(t.path(), &home, &["opens in Excel"]);
    context(&home, &repo, "SessionEnd");
    assert_eq!(run(&home, &other, &["claim", "7"], &[("DEVBOARD_SESSION", "s2"), ("DEVBOARD_AGENT", "claude-s2")], "").2, 0);
    let text = context(&home, &repo, "SessionStart");
    assert!(text.contains("q:7") && text.contains("others: claude-s2"), "{text}");
}

#[test]
fn the_opening_context_is_capped_on_whole_items() {
    let (t, home, repo) = board("x", &[]);
    let items: Vec<String> = (1..=30).map(|n| format!("item {n} checks that the exported file keeps every accent and opens clean END{n}.")).collect();
    let other = other_board(t.path(), &home, &items.iter().map(String::as_str).collect::<Vec<_>>());
    assert_eq!(run(&home, &other, &["set", "7", "--brief", &"long brief ".repeat(70)], &SESSION, "").2, 0);
    let text = context(&home, &repo, "SessionStart");
    assert!(text.chars().count() <= 2500, "{}: {text}", text.chars().count());
    assert!(text.contains("q:7") && text.contains(" more open: ") && text.contains(" show 7 --full --board q"), "{text}");
    for l in text.lines().filter(|l| l.contains("checks that")) {
        assert!(l.contains("END") && l.ends_with('.'), "cut in the middle: {l}");
    }
}

#[test]
fn a_session_without_card_or_writes_keeps_the_folder_board() {
    let (t, home, repo) = board("x", &[]);
    other_board(t.path(), &home, &[]);
    let text = context(&home, &repo, "SessionStart");
    assert!(text.contains("Board p: 1 card(s) assigned here") && text.lines().count() == 3 && text.chars().count() <= 150, "{text}");
}

#[test]
fn a_stale_card_is_told_once_per_episode() {
    use devboard::cli::context::{stale_line, untold};
    let view = |stale: serde_json::Value| serde_json::json!({"id": "7", "title": "x", "stale": stale}).as_object().unwrap().clone();
    let commits = |n: i64, since: &str| stale_line("q", &view(serde_json::json!({"why": "commits", "commits": n, "since": since}))).unwrap();
    let mut seen = Vec::new();
    let told = untold(&mut seen, vec![commits(3, "2026-01-02T10:00:00-03:00")]);
    assert!(told[0].contains("card q:7 is out of date (3 commits not told on it since 2026-01-02 10:00)") && told[0].contains("set 7 ") && told[0].contains("--board q"), "{told:?}");
    assert!(untold(&mut seen, vec![commits(4, "2026-01-02T10:00:00-03:00")]).is_empty(), "the same episode is told once");
    assert_eq!(untold(&mut seen, vec![commits(1, "2026-01-03T10:00:00-03:00")]).len(), 1, "a new episode is told again");
    let silent = stale_line("q", &view(serde_json::json!({"why": "silent", "since": "2026-01-02T10:00:00-03:00"}))).unwrap();
    assert!(silent.1.contains("no update since 2026-01-02 10:00"), "{silent:?}");
    assert!(stale_line("q", serde_json::json!({"id": "7"}).as_object().unwrap()).is_none(), "a current card has no line");
}

/// Checks through the hook itself that a card three commits behind is told on one prompt only, that neither more commits nor a resumed session tell it again, and that falling behind after an update is told again.
#[test]
fn prompts_tell_a_card_behind_once_until_it_is_updated() {
    let (_t, home, repo) = board("Ship the export", &[]);
    assert_eq!(run(&home, &repo, &["set", "1", "--item", "opens in Excel", "--start"], &SESSION, "").2, 0);
    let commit = |sha: &str| {
        let p = serde_json::json!({
            "hook_event_name": "PostToolUse", "cwd": repo, "session_id": "s1", "tool_name": "Bash",
            "tool_input": {"command": "git commit -m x"},
            "tool_response": {"stdout": format!("[main {sha}] work\n 1 file changed\n"), "stderr": "", "interrupted": false, "isImage": false}
        });
        assert_eq!(run(&home, &repo, &["hook"], &[], &p.to_string()).2, 0);
    };
    let behind = |event: &str| context(&home, &repo, event).matches("card p:1 is out of date").count();
    context(&home, &repo, "SessionStart");
    ["1111111", "2222222"].iter().for_each(|sha| commit(sha));
    assert_eq!(behind("UserPromptSubmit"), 0, "two commits are not a delay");
    commit("3333333");
    assert_eq!(behind("UserPromptSubmit"), 1);
    assert_eq!(behind("UserPromptSubmit"), 0, "told once");
    commit("4444444");
    assert_eq!(behind("UserPromptSubmit"), 0, "the same delay with one more commit");
    context(&home, &repo, "SessionStart");
    assert_eq!(behind("UserPromptSubmit"), 0, "a resumed session keeps what it was told");
    std::thread::sleep(Duration::from_millis(1100));
    assert_eq!(run(&home, &repo, &["note", "1", "where it stands"], &SESSION, "").2, 0);
    assert_eq!(behind("UserPromptSubmit"), 0);
    ["5555555", "6666666", "7777777"].iter().for_each(|sha| commit(sha));
    assert_eq!(behind("UserPromptSubmit"), 1, "a new delay is told");
}

#[test]
fn tool_and_subagent_events_print_nothing() {
    let (_t, home, repo) = board("x", &[]);
    for event in ["PostToolUse", "SubagentStop"] {
        assert_eq!(context(&home, &repo, event), "", "{event}");
    }
}

#[test]
fn a_comment_on_the_held_card_reaches_the_session_once() {
    let (t, home, repo) = board("x", &[]);
    let other = other_board(t.path(), &home, &["opens in Excel"]);
    context(&home, &repo, "SessionStart");
    assert_eq!(run(&home, &other, &["ask", "7", "When?"], &SESSION, "").2, 0);
    answered(&home, "q", "7", 1, "on Friday");
    let text = context(&home, &repo, "SessionStart");
    assert!(text.contains("the user decided q:7#1 \"When?\": \"on Friday\""), "the answer comes with the opening: {text}");
    let stop = |again: bool| run(&home, &repo, &["hook"], &[], &serde_json::json!({"hook_event_name": "Stop", "cwd": repo, "session_id": "s1", "stop_hook_active": again}).to_string()).0;
    assert_eq!(stop(false), "", "the opening told it");
    let s2 = [("DEVBOARD_SESSION", "s2"), ("DEVBOARD_AGENT", "claude-s2")];
    assert_eq!(run(&home, &other, &["ask", "7", "Which color?"], &s2, "").2, 0);
    answered(&home, "q", "7", 2, "dark green");
    context(&home, &repo, "SessionStart");
    assert!(stop(false).contains("dark green"), "an answer to another session is not lost at the opening");
    answered(&home, "q", "7", 1, "on Monday");
    assert_eq!(stop(true), "");
    let v: serde_json::Value = serde_json::from_str(&stop(false)).unwrap();
    assert!(v["decision"] == "block" && v["reason"].as_str().unwrap().contains("on Monday"), "{v}");
    assert_eq!(stop(false), "");
    let text = context(&home, &repo, "UserPromptSubmit");
    assert!(!text.contains("on Friday") && !text.contains("on Monday"), "{text}");
    let (out, err, code, _) = run(&home, &repo, &["watch", "--once", "--timeout", "0"], &SESSION, "");
    assert_eq!((out.as_str(), code), ("no new comment on your cards\n", 0), "{err}");
    answered(&home, "q", "7", 1, "after lunch");
    let (out, _, _, _) = run(&home, &repo, &["watch", "--once", "--timeout", "0"], &SESSION, "");
    assert!(out.contains("after lunch") && out.lines().count() == 1, "{out}");
}

#[test]
fn a_claim_says_how_to_hear_comments_until_a_watch_runs() {
    let (t, home, repo) = board("x", &[]);
    let other = other_board(t.path(), &home, &["opens in Excel"]);
    let claim = || run(&home, &other, &["claim", "7"], &SESSION, "").0;
    assert!(claim().contains(" watch` running in the background"));
    std::fs::create_dir_all(home.join(".seen")).unwrap();
    std::fs::write(home.join(".seen/s1.watch"), "1 1").unwrap();
    assert!(!claim().contains("watch`"));
    context(&home, &repo, "SessionEnd");
    assert!(!home.join(".seen/s1.watch").exists());
    assert!(!run(&home, &other, &["claim", "7"], &[SESSION[0], SESSION[1], ("CLAUDE_CODE_SESSION_ID", "s1")], "").0.contains("watch`"));
}

/// Checks that a claim shows the brief of the parent once per session and name, then only how to read it, and shows it again when it changes, to another name and after the session starts again.
#[test]
fn a_claim_shows_the_brief_of_the_parent_once() {
    let (_t, home, repo) = board("Pai", &[]);
    let ok = |args: &[&str]| assert_eq!(run(&home, &repo, args, &[], "").2, 0, "{args:?}");
    ok(&["set", "1", "--brief", "o pacote"]);
    for id in ["a", "b", "c", "d", "e"] {
        ok(&["add", id, "--title", id, "--parent", "1", "--brief", &format!("parte {id}")]);
    }
    let claim = |id: &str, more: &[&str]| run(&home, &repo, &[&["claim", id, "--sem-checklist", "teste"][..], more].concat(), &SESSION, "").0;
    let whole = |out: &str| out.contains("#1 Pai: o pacote\n");
    assert!(whole(&claim("a", &[])));
    let second = claim("b", &[]);
    assert!(!whole(&second) && second.contains("briefs you already read in this session: #1 · again: ") && second.contains(" brief b --board p\n") && second.contains("#b b: parte b\n"), "{second}");
    assert!(whole(&claim("c", &["--as", "codex-1"])), "another name has not read it");
    ok(&["set", "1", "--brief", "o pacote novo"]);
    assert!(claim("d", &[]).contains("#1 Pai: o pacote novo\n"));
    context(&home, &repo, "SessionStart");
    assert!(claim("e", &[]).contains("#1 Pai: o pacote novo\n"), "a session that starts again lost what it read");
}

/// Checks the plugin's background Stop command from hooks/hooks.json, run through a POSIX shell and the launcher with a chosen binary that ends with `code` after printing `text`: it exits 2, with the text on both outputs, only when the binary prints something, so a binary that does not know the wait, or fails, never wakes the session.
#[test]
fn only_a_comment_wakes_the_session() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let hooks: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("hooks/hooks.json")).unwrap()).unwrap();
    let hook = &hooks["hooks"]["Stop"][0]["hooks"][1];
    assert!(hook["asyncRewake"] == true && hook["timeout"].as_u64().unwrap() > 24 * 3600, "the hook outlives its own wait: {hook}");
    let slashed = |p: &Path| p.to_string_lossy().replace('\\', "/");
    let t = tempfile::tempdir().unwrap();
    let chosen = t.path().join("chosen");
    for (text, code, want) in [("a comment", 0, 2), ("a comment", 2, 2), ("", 0, 0), ("", 2, 0)] {
        std::fs::write(&chosen, format!("#!/bin/sh\nprintf '%s' '{text}'; echo warning >&2; exit {code}\n")).unwrap();
        #[cfg(unix)]
        std::fs::set_permissions(&chosen, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let o = Command::new("sh").args(["-c", hook["command"].as_str().unwrap()]).env("CLAUDE_PLUGIN_ROOT", slashed(root)).env("DEVBOARD_BINARY", slashed(&chosen)).output().unwrap();
        let shown = if want == 2 { format!("{text}\n") } else { String::new() };
        assert_eq!((o.status.code(), String::from_utf8_lossy(&o.stdout).as_ref(), String::from_utf8_lossy(&o.stderr).as_ref()), (Some(want), shown.as_str(), shown.as_str()), "{text:?} {code}");
    }
}

/// Checks the plugin's PostToolUse command for shell calls that edit a card file, from hooks/hooks.json: it hands the call to devboard when it names a file of a `cards` folder, and starts nothing for other calls.
#[test]
fn only_a_command_on_a_card_file_reaches_devboard() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let hooks: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("hooks/hooks.json")).unwrap()).unwrap();
    let hook = hooks["hooks"]["PostToolUse"][0]["hooks"].as_array().unwrap().iter().find(|h| h.get("if").is_none()).unwrap();
    let slashed = |p: &Path| p.to_string_lossy().replace('\\', "/");
    let t = tempfile::tempdir().unwrap();
    let chosen = t.path().join("chosen");
    std::fs::write(&chosen, "#!/bin/sh\ncat\n").unwrap();
    #[cfg(unix)]
    std::fs::set_permissions(&chosen, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    for (command, reaches) in [("echo a >> /h/p/cards/7.md", true), ("cargo test", false)] {
        let call = serde_json::json!({"tool_input": {"command": command}}).to_string();
        let mut sh = Command::new("sh").args(["-c", hook["command"].as_str().unwrap()]).env("CLAUDE_PLUGIN_ROOT", slashed(root)).env("DEVBOARD_BINARY", slashed(&chosen)).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        sh.stdin.take().unwrap().write_all(call.as_bytes()).unwrap();
        let o = sh.wait_with_output().unwrap();
        assert_eq!((o.status.code(), String::from_utf8_lossy(&o.stdout).as_ref()), (Some(0), if reaches { call.as_str() } else { "" }), "{command}");
    }
}

/// Checks that `hook --wait` ends with 2 and the comment on both outputs when one waits, and with 0 and nothing for a session nobody attends, a session without a card or an input it cannot read.
#[test]
fn the_wait_ends_with_the_code_that_wakes_the_session() {
    let (t, home, repo) = board("x", &[]);
    let other = other_board(t.path(), &home, &["opens in Excel"]);
    let wait = |session: &str| run(&home, &repo, &["hook", "--wait"], &[], &serde_json::json!({"hook_event_name": "Stop", "cwd": repo, "session_id": session}).to_string());
    assert_eq!(run(&home, &other, &["ask", "7", "When?"], &SESSION, "").2, 0);
    answered(&home, "q", "7", 1, "on Friday");
    let stop = serde_json::json!({"hook_event_name": "Stop", "cwd": repo, "session_id": "s1"}).to_string();
    let (out, err, code, _) = run(&home, &repo, &["hook", "--wait"], &[("CLAUDE_CODE_SESSION_ATTENDED", "0")], &stop);
    assert_eq!((out.as_str(), err.as_str(), code), ("", "", 0), "nobody attends the session");
    let (out, err, code, _) = wait("s1");
    assert!(code == 2 && out.contains("on Friday") && out == err, "{code} {out} {err}");
    let (out, err, code, _) = wait("s9");
    assert_eq!((out.as_str(), err.as_str(), code), ("", "", 0));
    assert_eq!(run(&home, &repo, &["hook", "--wait"], &[], "not json").2, 0);
}

#[test]
fn a_session_starts_with_the_handoff_text_of_its_card() {
    let (t, home, repo) = board("x", &[]);
    let other = other_board(t.path(), &home, &["opens in Excel"]);
    let write = |body: &str| assert_eq!(run(&home, &other, &["text", "7", "--section", "Context", "--set", body, "--next", "open the file"], &SESSION, "").2, 0);
    write("The export lives in src/export.rs.\nNever change the separator.");
    let text = context(&home, &repo, "SessionStart");
    assert!(text.contains("Context:\nThe export lives in src/export.rs.\nNever change the separator.\n"), "{text}");
    assert!(text.contains("next step: open the file") && !text.contains("its text has") && !text.contains(" — run: "), "{text}");
    write(&format!("First line.\n{}", "long line ".repeat(200)));
    let text = context(&home, &repo, "SessionStart");
    assert!(!text.contains("First line.") && text.contains("sections, in characters: Context (2011)") && text.contains("/cards/7.md"), "a long text comes by name, never cut: {text}");
    assert!(text.chars().count() <= 2000, "{text}");
    let (out, _, code, _) = run(&home, &other, &["text", "7", "--summary", &"x".repeat(601)], &SESSION, "");
    assert!(code == 2 && out.is_empty(), "{code} {out}");
    let (out, ..) = run(&home, &other, &["text", "7", "--summary", "Comma stays.\nExcel needs the BOM."], &SESSION, "");
    assert!(out.starts_with("saved · section \"Summary\" (") && !out.contains("no summary") && !out.contains("older"), "{out}");
    let text = context(&home, &repo, "SessionStart");
    assert!(text.contains("summary: Comma stays.\nExcel needs the BOM.") && text.contains("Context (2011)"), "{text}");
    let db = rusqlite::Connection::open(home.join("devboard.db")).unwrap();
    db.execute("UPDATE events SET ts = '2026-01-01T10:00:00-03:00' WHERE card = '7'", []).unwrap();
    let (out, ..) = run(&home, &other, &["text", "7", "--section", "Report", "--set", "It opens in Excel."], &SESSION, "");
    assert!(out.contains("has a summary older than this") && out.contains(" text 7 --summary "), "{out}");
    let text = context(&home, &repo, "SessionStart");
    assert!(text.contains("summary (section \"Report\" is newer): Comma stays."), "{text}");
}

/// Runs the hook for `event` of session `session` in `repo` with the extra payload fields `more` and returns what it prints.
fn told(home: &Path, repo: &Path, event: &str, session: &str, more: serde_json::Value) -> String {
    let mut v = serde_json::json!({"hook_event_name": event, "cwd": repo, "session_id": session});
    v.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    let (out, err, code, _) = run(home, repo, &["hook"], &[], &v.to_string());
    assert_eq!(code, 0, "{err}");
    out
}

#[test]
fn a_request_that_names_a_card_starts_the_session_on_it() {
    let (t, home, repo) = board("x", &[]);
    let other = other_board(t.path(), &home, &["accents kept"]);
    assert_eq!(run(&home, &other, &["release", "7", "--as", "claude-s1"], &[], "").2, 0);
    let ask = |session: &str| told(&home, &repo, "UserPromptSubmit", session, serde_json::json!({"prompt": "Your card is `q:7`. Read p:404 too."}));
    let first = ask("child-01");
    assert!(first.contains("names card q:7: you now show as working on it") && first.contains("You hold q:7") && first.contains("run it in staging"), "{first}");
    assert_eq!(claim(&home, &other, "7")["agent"], "claude-child-01");
    assert!(!ask("child-01").contains("names card"), "only the first request");
    let second = ask("child-02");
    assert!(second.contains("you now show as working on it, beside claude-child-01") && second.contains("You hold q:7"), "{second}");
    assert_eq!(told(&home, &repo, "UserPromptSubmit", "child-03", serde_json::json!({"prompt": "see p:404"})).contains("names card"), false);
}

#[test]
fn a_message_from_another_session_that_names_a_card_never_takes_it() {
    let (t, home, repo) = board("x", &[]);
    let other = other_board(t.path(), &home, &["accents kept"]);
    assert_eq!(run(&home, &other, &["release", "7", "--as", "claude-s1"], &[], "").2, 0);
    let ask = |session: &str, prompt: &str| told(&home, &repo, "UserPromptSubmit", session, serde_json::json!({"prompt": prompt}));
    for (session, open, tag) in [("peer-001", "Another Claude session sent a message:\n", "cross-session-message"), ("peer-002", "Another Claude session sent a message:\n", "agent-message"), ("peer-003", "", "task-notification"), ("peer-004", "", "system-reminder"), ("peer-005", "", "side-sessions-event")] {
        let prompt = format!("{open}<{tag} from=\"x\">\nq:7 is ready for review\n</{tag}>");
        let out = ask(session, &prompt);
        assert!(out.contains("A message from another session or agent names card q:7; to work on it") && out.contains("claim 7 --board q") && !out.contains("Your request"), "{tag}: {out}");
        assert!(claim(&home, &other, "7").is_null(), "{tag}");
        assert!(!ask(session, &prompt).contains("names card"), "{tag}: told once");
    }
    let own = ask("peer-001", "Take q:7. The other one wrote <agent-message> about it.");
    assert!(own.contains("Your request names card q:7: you now show as working on it"), "{own}");
    assert_eq!(claim(&home, &other, "7")["agent"], "claude-peer-001");
}

#[test]
fn work_with_nothing_written_is_asked_for_once_at_the_end_of_the_turn() {
    let (t, home, repo) = board("x", &[]);
    let seen = home.join(".seen/s1.json");
    let stop = |more: serde_json::Value| told(&home, &repo, "Stop", "s1", more);
    let turn = |ago: i64| {
        told(&home, &repo, "UserPromptSubmit", "s1", serde_json::json!({}));
        let mut keys: Vec<String> = serde_json::from_str(&std::fs::read_to_string(&seen).unwrap()).unwrap();
        let k = keys.iter_mut().find(|k| k.starts_with("turn:")).expect("the turn began");
        *k = format!("turn:{}", k[5..].parse::<i64>().unwrap() - ago);
        std::fs::write(&seen, serde_json::to_string(&keys).unwrap()).unwrap();
    };
    turn(60);
    assert_eq!(stop(serde_json::json!({})), "");
    turn(1900);
    let out = stop(serde_json::json!({}));
    assert!(out.contains("\"block\"") && out.contains("min without writing") && out.contains("belongs on no card"), "{out}");
    assert_eq!(stop(serde_json::json!({"stop_hook_active": true})), "");
    let other = other_board(t.path(), &home, &["accents kept"]);
    turn(1900);
    assert_eq!(stop(serde_json::json!({})), "", "it wrote during the turn");
    assert_eq!(run(&home, &other, &["check", "7", "1"], &SESSION, "").2, 0);
    let db = rusqlite::Connection::open(home.join("devboard.db")).unwrap();
    db.execute("UPDATE events SET ts = '2026-01-02T10:00:00-03:00'", []).unwrap();
    turn(1900);
    let out = stop(serde_json::json!({}));
    assert!(out.contains("q:7") && out.contains("run it in staging") && out.contains("--item"), "{out}");
    assert_eq!(run(&home, &other, &["release", "7", "--as", "claude-s1"], &SESSION, "").2, 0);
    db.execute("UPDATE events SET ts = '2026-01-02T10:00:00-03:00'", []).unwrap();
    turn(1900);
    let out = stop(serde_json::json!({}));
    assert!(out.contains("you last wrote on q:7") && out.contains("text 7 --section") && out.contains("nothing changed"), "{out}");
}

#[test]
fn a_note_says_what_was_saved_and_no_alarm_about_the_next_step() {
    let (_t, home, repo) = board("x", &[]);
    let note = |args: &[&str]| run(&home, &repo, &[&["note", "1"][..], args].concat(), &SESSION, "");
    assert!(note(&["the /api/x answers"]).0.contains("saved · note, 18 characters"));
    assert_eq!(run(&home, &repo, &["set", "1", "--next", "ship", "--item", "one"], &SESSION, "").2, 0);
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let (one, _, code, _) = note(&["--text", "as a flag"]);
    assert!(code == 0 && one.contains("note, 9 characters") && !one.contains("older"), "{one}");
    note(&["b"]);
    let three = note(&["c"]).0;
    assert!(!three.contains("older") && !three.contains("every item"), "{three}");
    let show = run(&home, &repo, &["show", "1"], &SESSION, "").0;
    assert!(show.contains("recorded after the next step was written:\n") && show.matches("as a flag").count() == 1 && !show.contains("--- events"), "{show}");
    note(&["c2"]);
    assert!(note(&["c3"]).0.contains("0 of 1 items ticked, none in the last 6 entries"));
    assert_eq!(run(&home, &repo, &["show", "p", "1"], &[], "").0, run(&home, &repo, &["card", "1", "--board", "p"], &[], "").0);
    assert_eq!(run(&home, &repo, &["show", "p", "1", "--board", "q"], &[], "").2, 2);
    assert_eq!(run(&home, &repo, &["check", "1", "1"], &SESSION, "").2, 0);
    assert!(note(&["d"]).0.contains("for new work, add an item"));
    assert_eq!(note(&[]).2, 2);
    let d = |args: &[&str]| run(&home, &repo, args, &SESSION, "").0;
    d(&["text", "1", "--section", "Decisions", "--set", "keep it"]);
    assert!(d(&["show", "1"]).contains("text Decisions"), "{}", d(&["show", "1"]));
}

#[test]
fn another_name_of_the_same_session_is_not_another_agent() {
    let (_t, home, repo) = board("x", &[]);
    assert_eq!(run(&home, &repo, &["claim", "1", "--as", "claude-main", "--sem-checklist", "t"], &SESSION, "").2, 0);
    assert!(!run(&home, &repo, &["note", "1", "mine"], &SESSION, "").1.contains("claimed by"));
    let other = |args: &[&str]| run(&home, &repo, args, &[("DEVBOARD_SESSION", "s2"), ("DEVBOARD_AGENT", "codex-1")], "").1;
    assert!(!other(&["note", "1", "theirs"]).contains("claimed by"), "a note from another agent is welcome");
    assert!(!other(&["set", "1", "--next", "theirs"]).contains("claimed by"), "a claim is only presence");
}

#[test]
fn a_file_of_findings_imported_again_updates_the_same_cards() {
    let (home, repo) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let d = |args: &[&str]| run(home.path(), repo.path(), args, &[], "");
    d(&["init", "p", "--title", "P", "--repo", "."]);
    d(&["add", "1", "--title", "Pacote"]);
    let file = repo.path().join("f.md");
    let bring = |rows: &str| {
        std::fs::write(&file, format!("## Lista\n\n### Kernel\n\n| Ficha | Gravidade | Falha |\n|---|---|---|\n{rows}")).unwrap();
        d(&["import", file.to_str().unwrap(), "--section", "Lista", "--parent", "1", "--board", "p"]).0
    };
    assert!(bring("| M03 = U08 | leve | Menu torto |\n| F1 | grave | Menu aberto |\n").contains("2 new card(s), 0 updated, 0 the same"));
    d(&["set", "1-m03", "--situation", "corrigida", "--tag", "minha", "--board", "p"]);
    let again = bring("| M03 = U08 | grave | Menu torto |\n");
    assert!(again.contains("0 new card(s), 1 updated, 0 the same") && again.contains("1-f1"), "{again}");
    let card: serde_json::Value = serde_json::from_str(&d(&["show", "1-m03", "--board", "p", "--json"]).0).unwrap();
    assert_eq!((card["situation"].as_str(), card["priority"].as_i64()), (Some("corrigida"), Some(1)));
    assert_eq!(card["tags"], serde_json::json!(["minha", "gravidade:grave", "dono:kernel"]));
    d(&["set", "1-m03", "--priority", "3", "--board", "p"]);
    let found = d(&["search", "menu parent:1", "--board", "p"]).0;
    assert!(found.find("1-f1 ").unwrap() < found.find("1-m03 ").unwrap(), "{found}");
}

#[test]
fn finish_then_takes_the_next_card_or_changes_nothing() {
    let (home, repo) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let env = [("DEVBOARD_SESSION", "abcdefgh-1"), ("DEVBOARD_AGENT", "claude-abcdefgh")];
    let d = |args: &[&str]| run(home.path(), repo.path(), args, &env, "");
    d(&["init", "p", "--title", "P", "--repo", "."]);
    for id in ["a", "b", "c"] {
        d(&["add", id, "--title", id]);
        d(&["set", id, "--item", "one", "--item", "two", "--item", "three", "--item", "- four"]);
    }
    d(&["claim", "a", "--as", "nina"]);
    d(&["note", "a", "signed by the name that holds it"]);
    assert!(d(&["show", "a", "--events", "0"]).0.contains("nina note signed"));
    assert_eq!(d(&["note", "a", "- text with a dash", "--board", "p"]).2, 0);
    assert_eq!(d(&["note", "a", "--", "- after the mark"]).2, 0);
    let whole = d(&["show", "a", "--events", "0"]).0;
    assert!(whole.contains("note - text with a dash") && whole.contains("note - after the mark"), "{whole}");
    assert_ne!(d(&["finish", "a", "--did", "9", "--then", "b"]).2, 0);
    let who = d(&["who"]).0;
    assert!(who.contains("nina") && !who.contains("(b)"), "{who}");
    assert_eq!(d(&["check", "a", "3-1"]).2, 2);
    let (out, err, code, _) = d(&["finish", "a", "--did", "1-2,4", "--note", "- waits for the person", "--then", "b"]);
    assert!(code == 0 && out.contains("ticked: 1, 2, 4") && out.contains("still open: 3. three") && out.contains("now on b:") && out.contains("[ ] one"), "{out}{err}");
    let who = d(&["who"]).0;
    assert!(who.contains("(b)") && !who.contains("(a)"), "{who}");
    assert!(d(&["show", "b"]).0.contains("doing"));
    d(&["add", "pai", "--title", "Pai"]);
    for id in ["f1", "f2"] {
        d(&["add", id, "--title", id, "--parent", "pai"]);
        d(&["set", id, "--item", "one", "--item", "two"]);
    }
    let out = d(&["finish", "b", "--did", "1-4"]).0;
    assert!(out.contains("card b is in final (") && out.contains("devboard move b done") && !out.contains("in done"), "nothing proves it: {out}");
    d(&["claim", "b"]);
    let out = d(&["finish", "b", "--did", "1-4", "--proof", "cargo test: ok"]).0;
    assert!(out.contains("card b is in done (every item is ticked); released") && !out.contains("next ready card") && !out.contains("no card is ready"), "a card without a parent suggests nothing: {out}");
    d(&["claim", "f1"]);
    let out = d(&["finish", "f1", "--did", "1"]).0;
    assert!(out.contains("card f1 is in doing (1 of 2 item(s) open); released") && out.contains("next ready card: f2") && out.contains("claim f2 --board p"), "{out}");
    d(&["claim", "f2"]);
    d(&["check", "f2", "1", "2"]);
    d(&["claim", "f1"]);
    let out = d(&["finish", "f1", "--did", "2", "--proof", "seen"]).0;
    assert!(out.contains("card f1 is in done") && !out.contains("no card is ready"), "no sibling is ready: {out}");
}

#[test]
fn a_folder_with_nothing_for_the_session_opens_in_silence() {
    let (home, root) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let sub = root.path().join("site");
    std::fs::create_dir(&sub).unwrap();
    let d = |args: &[&str]| run(home.path(), root.path(), args, &[], "");
    let start = |cwd: &Path, id: &str| {
        let payload = serde_json::json!({"session_id": id, "hook_event_name": "SessionStart", "cwd": cwd}).to_string();
        run(home.path(), cwd, &["hook"], &[], &payload).0
    };
    d(&["init", "all", "--title", "All", "--repo", "."]);
    d(&["init", "site", "--title", "Site", "--repo", sub.to_str().unwrap()]);
    assert_eq!(start(root.path(), "s1"), "");
    d(&["add", "1", "--title", "X", "--for", "agent", "--board", "site"]);
    assert_eq!(start(root.path(), "s1"), "");
    assert!(start(&sub, "s2").contains("Board site: 1 card(s) assigned here"));
}

#[test]
fn work_another_session_left_is_named_when_a_new_one_opens() {
    let (_t, home, repo) = board("x", &[]);
    let ok = |args: &[&str], env: &[(&str, &str)], at: &str| {
        let env = [env, &[("DEVBOARD_NOW", at)]].concat();
        let (_, err, code, _) = run(&home, &repo, args, &env, "");
        assert_eq!(code, 0, "{args:?} {err}");
    };
    for (id, at) in [("20", "2026-12-01T10:00:00-03:00"), ("21", "2026-12-01T11:00:00-03:00")] {
        ok(&["add", id, "--title", &format!("Export {id} {}", "of the whole ledger ".repeat(9)), "--board", "p"], &[], at);
        ok(&["set", id, "--item", "opens", "--start", "--next", &"run it in staging and compare ".repeat(9), "--board", "p"], &[], at);
    }
    let text = context(&home, &repo, "SessionStart");
    assert!(text.contains("nobody is on it: p:21 — Export 21") && text.contains("next: run it in staging") && text.contains(" · +1 more. If your task continues this work, claim it first: that is part of the task, no need to ask: devboard claim 21 --board p · notes go on it: text 21 --add"), "{text}");
    assert!(text.contains("assigned here") && text.chars().count() <= 400, "{}: {text}", text.chars().count());
    ok(&["claim", "21", "--board", "p"], &[("DEVBOARD_SESSION", "s2"), ("DEVBOARD_AGENT", "claude-s2")], "2026-12-01T11:00:00-03:00");
    let (out, ..) = run(&home, &repo, &["hook"], &[("DEVBOARD_NOW", "2026-12-01T11:05:00-03:00")], &serde_json::json!({"session_id": "s3", "hook_event_name": "SessionStart", "cwd": repo}).to_string());
    assert!(out.contains("p:20") && !out.contains("p:21") && !out.contains(" more. "), "{out}");
    ok(&["text", "20", "--section", "Decisions", "--set", "- comma, because Excel\n- no dates", "--board", "p"], &[], "2026-12-01T12:00:00-03:00");
    let opened = || {
        let (out, ..) = run(&home, &repo, &["hook"], &[("DEVBOARD_NOW", "2026-12-01T12:05:00-03:00")], &serde_json::json!({"session_id": "s4", "hook_event_name": "SessionStart", "cwd": repo}).to_string());
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        v["hookSpecificOutput"]["additionalContext"].as_str().unwrap().to_string()
    };
    let text = opened();
    for part in ["claim it first: that is part of the task, no need to ask: ", " claim 20 --board p. These rules hold either way.\n", "/p/cards/20.md\n", "decisions and limits:\n- comma, because Excel\n- no dates\n", "next step: run it in staging", "recorded after the next step was written:\n  2026-12-01 ", "open items: 1 of 1"] {
        assert!(text.contains(part), "{part}: {text}");
    }
    let rules: Vec<String> = (1..40).map(|n| format!("- rule {n} is told whole or not at all")).collect();
    ok(&["text", "20", "--section", "Decisions", "--set", &rules.join("\n"), "--board", "p"], &[], "2026-12-01T12:00:00-03:00");
    let text = opened();
    assert!(text.chars().count() <= 1200 && text.contains("39 decision(s) and rule(s) are on it; `claim` prints them whole.") && !text.contains("- rule") && !text.contains("These rules hold"), "{}: {text}", text.chars().count());
    let (card, ..) = run(&home, &repo, &["show", "20", "--board", "p"], &[], "");
    assert!(card.contains("Export 20") && !card.contains("claimed:"), "the card is not taken on its own: {card}");
}

#[test]
fn an_answer_reaches_who_asked_from_any_folder_once_and_says_what_it_replaces() {
    let (t, home, repo) = board("x", &[]);
    let far = t.path().join("far");
    std::fs::create_dir_all(&far).unwrap();
    let ok = |args: &[&str], env: &[(&str, &str)]| {
        let (out, err, code, _) = run(&home, &repo, args, env, "");
        assert_eq!(code, 0, "{args:?} {err}");
        out
    };
    ok(&["ask", "1", "Swap the tab?", "--option", "Yes", "--option", "No, a fourth", "--suggest", "1", "--meanwhile", "as it is"], &SESSION);
    let v: serde_json::Value = serde_json::from_str(&ok(&["requests", "--json"], &[])).unwrap();
    assert!(v.to_string().contains(r#""options":["Yes","No, a fourth"]"#) && v.to_string().contains(r#""suggest":1"#), "{v}");
    assert_eq!(run(&home, &repo, &["ask", "1", "x?", "--option", "a", "--suggest", "2"], &SESSION, "").2, 2);
    answered(&home, "p", "1", 1, "Yes");
    let out = context(&home, &far, "UserPromptSubmit");
    assert!(out.contains("the user decided p:1#1") && out.contains("Yes") && !out.contains("replaces") && !out.contains("answered"), "{out}");
    assert!(!run(&home, &far, &["hook"], &[], &payload("UserPromptSubmit", &far)).0.contains("decided"));
    ok(&["add", "2", "--title", "Other"], &[]);
    ok(&["item", "2", "keep the tab, as 1#1 says", "see 1#12"], &[]);
    answered(&home, "p", "1", 1, "No, a fourth");
    assert!(ok(&["reply", "1", "1", "done"], &SESSION).contains("answered") && ok(&["show", "1"], &[]).contains("[answered: No, a fourth]"));
    let out = context(&home, &far, "SessionStart");
    assert!(out.contains("No, a fourth") && out.contains("it replaces the answer of") && out.contains("still citing the old one: p:2 item 1"), "{out}");
    assert!(!out.contains("p:2 item 2"), "{out}");
    assert!(!run(&home, &far, &["hook"], &[], &payload("SessionStart", &far)).0.contains("decided"));
}

#[test]
fn a_session_hears_what_the_person_did_to_the_cards_it_created() {
    let (_t, home, repo) = board("x", &[]);
    for id in ["2", "3", "4"] {
        assert_eq!(run(&home, &repo, &["add", id, "--title", "Mine", "--brief", "b"], &SESSION, "").2, 0);
    }
    context(&home, &repo, "SessionStart");
    page(&home, "p", |b, db| b.move_(db, "2", "done", "human", None, None, None));
    assert_eq!(run(&home, &repo, &["archive", "--card", "3", "--by", "human"], &[], "").2, 0);
    assert_eq!(run(&home, &repo, &["move", "4", "doing", "--by", "claude-b"], &[], "").2, 0);
    let out = context(&home, &repo, "UserPromptSubmit");
    assert!(out.contains("your card p:2 ") && out.contains("was closed by the user") && out.contains("was archived by human (from the command line)") && !out.contains("p:4"), "{out}");
    let (out, ..) = run(&home, &repo, &["hook"], &[], &payload("SessionStart", &repo));
    assert!(!out.contains("by the user") && !out.contains("by human"), "each is told once, also after a new start: {out}");
}

#[test]
fn a_small_change_after_the_summary_asks_for_no_new_one() {
    let (t, home, _repo) = board("x", &[]);
    let other = other_board(t.path(), &home, &["opens in Excel"]);
    let write = |args: &[&str]| run(&home, &other, &[&["text", "7"], args].concat(), &SESSION, "").0;
    let long = "A long line of the plan. ".repeat(60);
    write(&["--section", "Plan", "--set", &long]);
    write(&["--summary", "Comma stays."]);
    let out = write(&["--section", "Plan", "--set", &format!("{long}One more word.")]);
    assert!(!out.contains("summary older"), "{out}");
    let out = write(&["--section", "Plan", "--set", &"Another plan altogether, ".repeat(60)]);
    assert!(out.contains("has a summary older than this"), "{out}");
}

#[test]
fn who_edits_without_a_card_hears_once_about_the_one_left_there() {
    let (t, home, repo) = board("x", &[]);
    let ok = |args: &[&str], env: &[(&str, &str)]| {
        let (out, err, code, _) = run(&home, &repo, args, env, "");
        assert_eq!(code, 0, "{args:?} {err}");
        out
    };
    ok(&["add", "20", "--title", "Export", "--board", "p"], &[]);
    ok(&["set", "20", "--item", "opens", "--start", "--board", "p"], &[]);
    let talk = |name: &str, tool: &str, file: &Path| {
        let path = t.path().join(format!("{name}.jsonl"));
        let line = serde_json::json!({"type": "assistant", "message": {"content": [{"type": "tool_use", "name": tool, "input": {"file_path": file}}]}});
        std::fs::write(&path, format!("{line}\n")).unwrap();
        path
    };
    let stop = |session: &str, talk: &Path, env: &[(&str, &str)]| {
        let call = |event: &str| serde_json::json!({"session_id": session, "hook_event_name": event, "cwd": repo, "prompt": "go", "transcript_path": talk}).to_string();
        run(&home, &repo, &["hook"], env, &call("UserPromptSubmit"));
        run(&home, &repo, &["hook"], env, &call("Stop")).0
    };
    assert_eq!(stop("r1", &talk("r1", "Read", &repo.join("a.rs")), &[]), "", "it only read");
    assert_eq!(stop("r2", &talk("r2", "Edit", &t.path().join("far/a.rs")), &[]), "", "it edited elsewhere");
    let wrote = talk("e1", "Edit", &repo.join("a.rs"));
    let out = stop("e1", &wrote, &[]);
    assert!(out.contains("p:20") && out.contains(" text 20 --section ") && out.contains(" claim 20 --board p") && !out.contains("answer again"), "{out}");
    assert_eq!(stop("e1", &wrote, &[]), "", "once per session");
    assert!(stop("e2", &wrote, &[("CLAUDE_CODE_SESSION_ATTENDED", "0")]).contains("give your whole answer again"));
    assert!(!ok(&["show", "20", "--board", "p"], &[]).contains("claimed:"), "the card is not taken on its own");
    ok(&["text", "20", "--section", "Decisions", "--add", "comma, because Excel", "--board", "p"], &[("DEVBOARD_SESSION", "e3")]);
    assert_eq!(stop("e3", &wrote, &[]), "", "it wrote on the card without a claim");
}

#[test]
fn a_card_answered_after_its_session_ended_opens_the_next_one() {
    let (_t, home, repo) = board("x", &[]);
    let next = [("DEVBOARD_SESSION", "s2"), ("DEVBOARD_AGENT", "claude-s2")];
    let ok = |args: &[&str], env: &[(&str, &str)]| {
        let (out, err, code, _) = run(&home, &repo, args, env, "");
        assert_eq!(code, 0, "{args:?} {err}");
        out
    };
    let opened = || run(&home, &repo, &["hook"], &next, &serde_json::json!({"session_id": "s2", "hook_event_name": "SessionStart", "cwd": repo}).to_string()).0;
    ok(&["move", "1", "done"], &[]);
    ok(&["add", "2", "--title", "Paint"], &[]);
    ok(&["set", "2", "--item", "a", "--start"], &[]);
    ok(&["claim", "2"], &SESSION);
    ok(&["ask", "2", "Which color?"], &SESSION);
    ok(&["reply", "2", "1", "blue", "--by", "human"], &[]);
    assert_eq!(opened(), "", "who asked still holds it");
    ok(&["finish", "2"], &SESSION);
    assert!(opened().contains("Started, and nobody is on it: p:2 "), "{}", opened());
    assert!(ok(&["next"], &next).starts_with("started, and nobody is on it: 2 "));
}

#[test]
fn a_session_opens_with_the_card_next_gives_and_names_the_one_left_started() {
    let (_t, home, repo) = board("x", &[]);
    let ok = |args: &[&str]| {
        let (out, err, code, _) = run(&home, &repo, args, &[], "");
        assert_eq!(code, 0, "{args:?} {err}");
        out
    };
    ok(&["add", "20", "--title", "Left halfway"]);
    ok(&["set", "20", "--item", "opens", "--start"]);
    ok(&["text", "20", "--section", "Decisions", "--set", "- comma, because Excel"]);
    let opened = || context(&home, &repo, "SessionStart");
    let next = ok(&["next"]);
    assert!(next.starts_with("started, and nobody is on it: 20 · Left halfway\n  its next step, the first open item: 1. opens\n  go on with it: ") && next.contains(" claim 20 --board p"), "{next}");
    assert!(opened().contains("Started, and nobody is on it: p:20") && opened().contains("- comma, because Excel"), "{}", opened());
    for (id, priority) in [("21", "2"), ("22", "1")] {
        ok(&["add", id, "--title", &format!("Planned {id}"), "--priority", priority]);
        ok(&["set", id, "--item", "done when seen"]);
    }
    ok(&["brief", "--set", "Payments first, then the site."]);
    let text = opened();
    assert!(ok(&["next"]).starts_with("next ready card: 22 · Planned 22\n  its next step, the first open item: 1. done when seen\n  start: "));
    assert!(text.contains("next here: p:22 — Planned 22 (priority 1) · take it: ") && text.contains(" claim 22 --board p\nits next step, the first open item: 1. done when seen\nalso started, nobody on it: p:20 — Left halfway · 1 decision(s) and rule(s) on it · to continue it: ") && text.contains(" claim 20 --board p\nits next step, the first open item: 1. opens\nboard: Payments first, then the site.\n"), "{text}");
    assert!(!text.contains("Started, and nobody") && !text.contains("comma"), "{text}");
    ok(&["brief", "--set", &"Payments first. ".repeat(20)]);
    ok(&["set", "22", "--next", "draw the form"]);
    let text = opened();
    assert!(text.contains(" claim 22 --board p\nits next step: draw the form\nalso started"), "{text}");
    assert!(!text.contains("Payments") && text.contains("what the board is for, in ") && text.contains(" brief --board p"), "{text}");
}
