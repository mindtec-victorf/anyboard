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
    assert!(out.contains("claimed: ana (1), bia (2)") && out.contains("- [ ] #2 B  @bia") && out.contains("- [ ] #3 C  (free)"), "{out}");
    let (out, _, _) = run("bia", &["who"]);
    assert!(out.contains("ana item 1 until") && out.contains("bia item 2 until"), "{out}");
    let (out, err, code) = run("ana", &["finish", "1", "--did", "1"]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("released item 1; still on the card: bia (2)") && out.contains("next here: 3. C") && out.contains("claim 1 --item 3 --board p"), "{out}");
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
