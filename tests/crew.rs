use std::path::Path;
use std::process::Command;

/// Runs devboard on data root `home` as agent `who` of a session of the same name, and returns stdout, stderr and the exit code.
fn dev(home: &Path, who: &str, args: &[&str]) -> (String, String, i32) {
    let o = Command::new(env!("CARGO_BIN_EXE_devboard"))
        .args(args)
        .current_dir(home)
        .env_clear()
        .envs(std::env::vars().filter(|(k, _)| !k.starts_with("DEVBOARD_") && !k.starts_with("CLAUDE_")))
        .env("DEVBOARD_HOME", home)
        .env("DEVBOARD_NOTIFY", "0")
        .env("DEVBOARD_AGENT", who)
        .env("DEVBOARD_SESSION", who)
        .output()
        .unwrap();
    (String::from_utf8_lossy(&o.stdout).into(), String::from_utf8_lossy(&o.stderr).into(), o.status.code().unwrap_or(-1))
}

/// Returns a data root with board `p` and card 1, whose checklist has the items A, B and C.
fn root() -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    assert_eq!(dev(t.path(), "setup", &["init", "p", "--title", "P"]).2, 0);
    assert_eq!(dev(t.path(), "setup", &["add", "1", "--board", "p", "--title", "Ship"]).2, 0);
    let (_, err, code) = dev(t.path(), "setup", &["set", "1", "--board", "p", "--item", "A", "--item", "B", "--item", "C"]);
    assert_eq!(code, 0, "{err}");
    t
}

#[test]
fn agents_share_a_card_by_item() {
    let t = root();
    let run = |who: &str, args: &[&str]| dev(t.path(), who, &[args, &["--board", "p"]].concat());
    let _ = run("setup", &["release", "1"]);
    let (out, err, code) = run("ana", &["claim", "1", "--item", "1"]);
    assert_eq!(code, 0, "{err}");
    assert!(out.starts_with("claimed item 1 for ana until ") && out.contains("1 [ ] A  @ana") && out.contains("2 [ ] B  (free)"), "{out}");
    let (_, err, code) = run("bia", &["claim", "1", "--item", "1"]);
    assert_eq!(code, 0, "nobody is refused: {err}");
    assert_eq!(run("bia", &["claim", "1", "--item", "2"]).2, 0);
    let (out, _, _) = run("bia", &["show", "1"]);
    assert!(out.contains("claimed: ana (1, last wrote ") && out.contains(", bia (2, last wrote ") && out.contains("- [ ] #2 B  @bia") && out.contains("- [ ] #3 C  (free)"), "{out}");
    let (out, _, _) = run("bia", &["who"]);
    assert!(out.contains("ana item 1 last wrote") && out.contains("bia item 2 last wrote"), "{out}");
    let (out, err, code) = run("ana", &["finish", "1", "--did", "1"]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("released item 1; still on the card: bia (2, last wrote ") && out.contains("next here: 3. C") && out.contains("claim 1 --item 3 --board p"), "{out}");
}

#[test]
fn finish_says_when_the_next_step_stays_because_others_hold_items() {
    let t = root();
    let run = |who: &str, args: &[&str]| dev(t.path(), who, &[args, &["--board", "p"]].concat());
    run("setup", &["release", "1"]);
    run("setup", &["set", "1", "--next", "review"]);
    run("ana", &["claim", "1", "--item", "1"]);
    run("bia", &["claim", "1", "--item", "2"]);
    let (out, err, code) = run("ana", &["finish", "1", "--did", "1", "--next", "publish"]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("next step NOT changed while others hold items; yours is in your release note, and set 1 --next \"...\" changes it"), "{out}");
    let shown = run("bia", &["show", "1"]).0;
    assert!(shown.contains("next: review") && shown.contains("ana release next: publish"), "{shown}");
    let out = run("bia", &["finish", "1", "--did", "2", "--next", "ship"]).0;
    assert!(out.contains("next step: ship") && !out.contains("NOT changed"), "{out}");
}

#[test]
fn time_is_added_and_imported_once() {
    let t = root();
    let run = |args: &[&str]| dev(t.path(), "setup", &[args, &["--board", "p"]].concat());
    let (out, err, code) = run(&["time", "add", "1", "1h30", "--day", "2026-12-22"]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("card 1: 1h30 on 2026-12-22; total 1h30 (1h30 typed)"), "{out}");
    let file = t.path().join("time.jsonl");
    let row = r#"{"board":"p","card":1,"day":"2026-12-21","seconds":3600,"how":"measured","source":"tracker","id":"e1"}"#;
    std::fs::write(&file, format!("{row}\n\n")).unwrap();
    let path = file.to_str().unwrap();
    assert_eq!(run(&["time", "import", path]).0, "1 time entries written, 0 already there\n");
    assert_eq!(run(&["time", "import", path]).0, "0 time entries written, 1 already there\n");
    assert!(run(&["show", "1"]).0.contains("time: 2h30 (1h measured, 1h30 typed)"));
    std::fs::write(&file, format!("{}\n{}\n", row.replace("e1", "e2"), row.replace("\"card\":1", "\"card\":9"))).unwrap();
    let (_, err, code) = run(&["time", "import", path]);
    assert!(code == 2 && err.contains("line 2"), "{err}");
    assert!(run(&["show", "1"]).0.contains("time: 2h30 "), "nothing of a bad file is written");
}

#[test]
fn talking_about_a_card_leaves_it_alone_and_working_on_it_marks_presence() {
    let t = root();
    let run = |who: &str, args: &[&str]| dev(t.path(), who, &[args, &["--board", "p"]].concat());
    std::fs::write(t.path().join("a.txt"), "x").unwrap();
    for args in [&["note", "1", "seen"][..], &["ask", "1", "ship?"], &["attach", "1", "a.txt"]] {
        let (_, err, code) = run("ana", args);
        assert!(code == 0 && !err.contains("release 1"), "{args:?} {err}");
    }
    assert!(!run("ana", &["who"]).0.contains("ana"));
    let (_, err, code) = run("ana", &["check", "1", "1"]);
    assert!(code == 0 && err.contains("you (ana) now show as working on card 1") && err.contains("release 1 --board p"), "{err}");
    assert!(run("ana", &["who"]).0.contains("ana"));
    assert!(!run("ana", &["check", "1", "2"]).1.contains("release 1"));
    assert_eq!(run("bia", &["claim", "1"]).2, 0, "presence holds nothing");
}

#[test]
fn three_sessions_record_on_one_card_at_once_and_nothing_is_lost() {
    let t = root();
    let file = t.path().join("p").join("cards").join("1.md");
    std::thread::scope(|s| {
        for who in ["ana", "bia", "leo"] {
            let home = t.path();
            s.spawn(move || {
                for args in [vec!["claim", "1"], vec!["text", "1", "--section", "Decisions", "--add"], vec!["note", "1"], vec!["finish", "1", "--next"]] {
                    let words = format!("{} by {who}", args[0]);
                    let mut all = args.clone();
                    if args[0] != "claim" {
                        all.push(&words);
                    }
                    let (_, err, code) = dev(home, who, &[&all[..], &["--board", "p"]].concat());
                    assert_eq!(code, 0, "{who} {args:?}: {err}");
                }
            });
        }
    });
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, format!("{text}\n- decided in the file\n")).unwrap();
    assert_eq!(dev(t.path(), "ana", &["text", "1", "--section", "Decisions", "--add", "after the file", "--board", "p"]).2, 0);
    let text = std::fs::read_to_string(&file).unwrap();
    let (events, _, _) = dev(t.path(), "ana", &["show", "1", "--json", "--board", "p"]);
    let events: serde_json::Value = serde_json::from_str(&events).unwrap();
    for who in ["ana", "bia", "leo"] {
        assert!(text.contains(&format!("text by {who}")), "{text}");
        for kind in ["text", "note", "set", "release"] {
            assert!(events["events"].as_array().unwrap().iter().any(|e| e["by"] == who && e["kind"] == kind), "{who} {kind}");
        }
    }
    assert!(text.contains("decided in the file") && text.contains("after the file"), "{text}");
}

#[test]
fn a_line_lost_to_an_old_copy_is_told_once_with_the_way_back() {
    let t = root();
    let file = t.path().join("p").join("cards").join("1.md");
    let old = std::fs::read_to_string(&file).unwrap();
    assert_eq!(dev(t.path(), "cris", &["text", "p:1", "--section", "Decisions", "--add", "use A, because B"]).2, 0);
    std::fs::write(&file, format!("{old}\n- from beto\n")).unwrap();
    std::fs::File::options().write(true).open(&file).unwrap().set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(60)).unwrap();
    let (_, err, _) = dev(t.path(), "dani", &["show", "p/1"]);
    assert!(err.contains("Taken out on purpose? Nothing to do."), "{err}");
    assert!(err.contains("cris wrote: - use A, because B") && err.contains("text 1 --section Decisions --add \"use A, because B\" --board p"), "{err}");
    assert!(!dev(t.path(), "dani", &["show", "p:1"]).1.contains("cris wrote"), "once for each");
    assert!(dev(t.path(), "cris", &["note", "p:1", "x"]).1.contains("cris wrote"), "who lost it is told too");
    assert_eq!(dev(t.path(), "cris", &["text", "p:1", "--section", "Decisions", "--append", "use A, because B"]).2, 0);
    assert!(!dev(t.path(), "leo", &["show", "p:1"]).1.contains("cris wrote"), "back in the text");
    let now = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, now.replace("- use A, because B", "- use C")).unwrap();
    let hook = r#"{"hook_event_name":"PostToolUse","session_id":"cris","tool_name":"Edit","tool_input":{"file_path":"FILE"}}"#.replace("FILE", &file.to_str().unwrap().replace('\\', "/"));
    let mut c = Command::new(env!("CARGO_BIN_EXE_devboard")).arg("hook").env("DEVBOARD_HOME", t.path()).stdin(std::process::Stdio::piped()).spawn().unwrap();
    std::io::Write::write_all(&mut c.stdin.take().unwrap(), hook.as_bytes()).unwrap();
    c.wait().unwrap();
    assert!(!dev(t.path(), "rui", &["show", "p:1"]).1.contains("cris wrote"), "an edit of the text as it is loses nothing");
}

/// Runs the hook on data root `home` for event `event` of session `who`, with request `prompt`, and returns what it prints.
fn hook(home: &Path, who: &str, event: &str, prompt: &str) -> String {
    let payload = serde_json::json!({"hook_event_name": event, "session_id": who, "cwd": home, "prompt": prompt, "source": "resume"}).to_string();
    let mut c = Command::new(env!("CARGO_BIN_EXE_devboard")).arg("hook").env("DEVBOARD_HOME", home).env("DEVBOARD_NOTIFY", "0").env("DEVBOARD_AGENT", who).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().unwrap();
    std::io::Write::write_all(&mut c.stdin.take().unwrap(), payload.as_bytes()).unwrap();
    String::from_utf8_lossy(&c.wait_with_output().unwrap().stdout).into()
}

#[test]
fn a_session_that_starts_again_gets_its_card_with_others_on_it() {
    let t = root();
    assert_eq!(dev(t.path(), "beto", &["note", "p:1", "mine"]).2, 0);
    assert_eq!(dev(t.path(), "beto", &["claim", "p:1"]).2, 0);
    assert_eq!(dev(t.path(), "ana", &["claim", "p:1"]).2, 0);
    let _ = hook(t.path(), "beto", "SessionEnd", "");
    let again = hook(t.path(), "beto", "SessionStart", "");
    assert!(again.contains("p:1 ") && again.contains("others: ana (last wrote ") && !again.contains("next here"), "{again}");
    let asked = hook(t.path(), "beto", "UserPromptSubmit", "termine a p:1");
    assert!(asked.contains("names card p:1: you now show as working on it, beside ana (last wrote ") && asked.contains("You hold p:1"), "{asked}");
    assert_eq!(dev(t.path(), "beto", &["add", "p:2", "Other"]).2, 0);
    let _ = dev(t.path(), "beto", &["release", "p:2"]);
    let other = hook(t.path(), "beto", "UserPromptSubmit", "veja a p:2");
    assert!(other.contains("names card p:2; to work on it: ") && !hook(t.path(), "beto", "UserPromptSubmit", "veja a p:2").contains("names card p:2"), "{other}");
}

#[test]
fn a_write_tells_the_open_comment_once_and_an_answer_can_ask_back() {
    let t = root();
    assert_eq!(dev(t.path(), "ana", &["claim", "p:1"]).2, 0);
    assert_eq!(dev(t.path(), "ana", &["ask", "p:1", "5%?"]).2, 0);
    for said in ["yes", "7%, not 5%"] {
        assert_eq!(dev(t.path(), "person", &["reply", "p:1", "1", said, "--by", "human"]).2, 0);
    }
    let (_, err, _) = dev(t.path(), "ana", &["note", "p:1", "batch 2 ran"]);
    assert!(err.contains("New comment on your card p:1") && err.contains("7%, not 5%"), "{err}");
    assert!(!dev(t.path(), "ana", &["note", "p:1", "batch 3 ran"]).1.contains("New comment"), "once");
    let (out, _, code) = dev(t.path(), "ana", &["reply", "p:1", "1", "Got it.", "--ask", "So 7% for all?"]);
    assert!(code == 0 && out.contains("#1 answered; #2 asks the user"), "{out}");
    assert!(dev(t.path(), "ana", &["requests", "--all"]).0.contains("So 7% for all?"));
}
