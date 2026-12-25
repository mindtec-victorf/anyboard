use devboard::cli::track::on_event;
use devboard::store::board::{Board, OUTSIDE};
use devboard::store::db::Db;
use devboard::store::outside::{record, SETTLE};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const FIRST: &str = "## Goal\nship\n\n## Plan\none\n";

const EDITED: &str = "## Goal\nship\n\n## Plan\none\ntwo\n";

/// Returns a data root with board `p` holding card 1 with the text `md`, and the path of that text.
fn root(md: &str) -> (tempfile::TempDir, Db, Board, PathBuf) {
    let t = tempfile::tempdir().unwrap();
    let mut db = Db::open_rw(t.path()).unwrap();
    let b = Board::init(&mut db, "p", "P", &[], None, t.path()).unwrap();
    b.add(&mut db, "1", "Card", Map::new(), Some(md.to_string()), "ana", None).unwrap();
    let file = b.md_path("1");
    (t, db, b, file)
}

/// Returns the `text` events of card 1, oldest first.
fn texts(db: &Db, b: &Board) -> Vec<Map<String, Value>> {
    b.events(&db.conn, "1").unwrap().into_iter().filter(|e| e["kind"] == "text").collect()
}

/// Reports to the PostToolUse hook that session `s1` ran `tool` with `input`.
fn call(home: &Path, tool: &str, input: Value) {
    on_event(home, "PostToolUse", &json!({"tool_name": tool, "tool_input": input, "cwd": home, "duration_ms": 40}), "s1").unwrap();
}

#[test]
fn an_edit_by_a_session_is_signed_by_it_once() {
    for tool in ["Edit", "Write", "Bash"] {
        let (t, mut db, b, file) = root(FIRST);
        b.hold(&mut db, "1", "claude-s1", "s1").unwrap();
        std::fs::write(&file, EDITED).unwrap();
        let input = if tool == "Bash" { json!({"command": format!("echo two >> \"{}\"", file.display())}) } else { json!({"file_path": file}) };
        call(t.path(), tool, input.clone());
        call(t.path(), tool, input);
        assert_eq!(record(t.path(), Duration::ZERO).unwrap(), 0, "{tool}");
        let got = texts(&db, &b);
        assert_eq!(got.len(), 1, "{tool}: {got:?}");
        let e = &got[0];
        assert_eq!((&e["by"], &e["session"], &e["note"], &e["was"], &e["md"]), (&json!("claude-s1"), &json!("s1"), &json!("Plan · +1 -0 lines\n+ two"), &json!(FIRST), &json!(EDITED)), "{tool}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), EDITED);
    }
}

#[test]
fn a_command_that_does_not_name_the_file_signs_nothing() {
    let (t, db, b, file) = root(FIRST);
    std::fs::write(&file, EDITED).unwrap();
    call(t.path(), "Bash", json!({"command": "python fill.py cards 2.md"}));
    call(t.path(), "Write", json!({"file_path": t.path().join("p/cards/2.md")}));
    assert!(texts(&db, &b).is_empty());
}

#[test]
fn an_edit_nobody_signed_is_recorded_as_outside_once() {
    let (t, db, b, file) = root(FIRST);
    std::fs::write(&file, EDITED).unwrap();
    assert_eq!(record(t.path(), SETTLE).unwrap(), 0, "the hook of the call may still sign it");
    let show = || {
        let mut c = Command::new(env!("CARGO_BIN_EXE_devboard"));
        c.args(["show", "1", "--board", "p"]).env("DEVBOARD_HOME", t.path()).env("DEVBOARD_NOTIFY", "0").env("DEVBOARD_AGENT", "reader");
        for k in ["DEVBOARD_ROLLOUTS", "DEVBOARD_SESSION", "CLAUDE_CODE_SESSION_ID", "DEVBOARD_CLOUD_URL"] {
            c.env_remove(k);
        }
        assert!(c.output().unwrap().status.success());
    };
    show();
    show();
    let got = texts(&db, &b);
    assert_eq!(got.len(), 1, "{got:?}");
    assert!(got[0]["by"] == OUTSIDE && !got[0].contains_key("session"), "{got:?}");
}

/// Checks that a command run in an agent session, which only read the card, does not sign an older edit of its file.
#[test]
fn the_session_that_reads_does_not_sign_the_edit() {
    let (t, db, b, file) = root(FIRST);
    std::fs::write(&file, EDITED).unwrap();
    std::fs::File::options().write(true).open(&file).unwrap().set_modified(std::time::SystemTime::now() - Duration::from_secs(60)).unwrap();
    let o = Command::new(env!("CARGO_BIN_EXE_devboard")).args(["show", "1", "--board", "p"]).env("DEVBOARD_HOME", t.path()).env("DEVBOARD_NOTIFY", "0").env("DEVBOARD_AGENT", "reader").env("DEVBOARD_SESSION", "s2").env_remove("DEVBOARD_ROLLOUTS").env_remove("DEVBOARD_CLOUD_URL").output().unwrap();
    assert!(o.status.success());
    let got = texts(&db, &b);
    assert!(got.len() == 1 && got[0]["by"] == OUTSIDE && !got[0].contains_key("session"), "{got:?}");
}

#[test]
fn a_file_touched_without_a_change_records_nothing() {
    let (t, db, b, file) = root(FIRST);
    std::fs::write(&file, FIRST).unwrap();
    assert_eq!(record(t.path(), Duration::ZERO).unwrap(), 0);
    assert!(texts(&db, &b).is_empty());
}

#[test]
fn a_write_over_an_edit_keeps_it_in_the_history() {
    let (_t, mut db, b, file) = root(FIRST);
    std::fs::write(&file, EDITED).unwrap();
    b.rewrite(&mut db, "1", "new\n", "ana", None).unwrap();
    let got = texts(&db, &b);
    assert_eq!(got.iter().map(|e| (e["by"].clone(), e["md"].clone())).collect::<Vec<_>>(), [(json!(OUTSIDE), json!(EDITED)), (json!("ana"), json!("new\n"))]);
}

#[test]
fn an_edit_that_ticks_the_last_item_goes_to_final_and_says_who() {
    for by in ["claude-s1", OUTSIDE] {
        let (t, mut db, b, file) = root("- [ ] a\n");
        b.hold(&mut db, "1", "claude-s1", "s1").unwrap();
        std::fs::write(&file, "- [x] a\n").unwrap();
        if by == OUTSIDE {
            assert_eq!(record(t.path(), Duration::ZERO).unwrap(), 1);
        } else {
            call(t.path(), "Edit", json!({"file_path": file}));
        }
        assert_eq!(b.view(&db.conn, "1").unwrap()["column"], "final", "{by}");
        let e = texts(&db, &b).remove(0);
        assert_eq!((&e["by"], &e["note"]), (&json!(by), &json!("+1 -1 lines\n- - [ ] a\n+ - [x] a")));
    }
}

#[test]
fn a_write_right_after_the_tick_does_not_finish_the_card() {
    let (_t, mut db, b, file) = root("- [ ] a\n");
    std::fs::write(&file, "- [x] a\n").unwrap();
    b.rewrite(&mut db, "1", "- [x] a\nmore\n", "claude-s1", None).unwrap();
    assert_eq!(b.view(&db.conn, "1").unwrap()["column"], "final");
}

#[test]
fn the_note_of_an_edit_has_the_old_and_the_new_line_and_a_limit() {
    let note = |was: &str, now: &str| devboard::model::derive::edit_note(was, now);
    assert_eq!(note("## Plan\nuse A\nsame\n", "## Plan\nuse B\nsame\n"), "Plan · +1 -1 lines\n- use A\n+ use B");
    let many: String = (0..100).map(|i| format!("{i} {}\n", "x".repeat(300))).collect();
    let got = note("old\n", &many);
    assert!(got.contains("\n- old\n") && got.ends_with("\n+ … 97 more") && got.chars().count() < 1400, "{got}");
}
