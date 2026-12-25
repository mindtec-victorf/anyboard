use std::path::Path;
use std::process::Command;

/// Runs devboard with DEVBOARD_HOME = `home` on board `p` as agent `ana` of session s1 at time `at`; returns (stdout, stderr, exit code).
fn at(home: &Path, at: &str, args: &[&str]) -> (String, String, i32) {
    let mut c = Command::new(env!("CARGO_BIN_EXE_devboard"));
    c.args(args).args(["--board", "p"]).env("DEVBOARD_HOME", home).env("DEVBOARD_NOTIFY", "0").env("DEVBOARD_NOW", at).env("DEVBOARD_AGENT", "ana").env("DEVBOARD_SESSION", "s1");
    for k in ["DEVBOARD_ROLLOUTS", "DEVBOARD_LANG", "DEVBOARD_TEMPLATE", "BOARD_ACTOR"] {
        c.env_remove(k);
    }
    let o = c.output().unwrap();
    (String::from_utf8_lossy(&o.stdout).into(), String::from_utf8_lossy(&o.stderr).into(), o.status.code().unwrap_or(-1))
}

const NOW: &str = "2026-12-01T10:00:00-03:00";

/// Runs `at` at a fixed time and returns stdout, after checking the command worked.
fn ok(home: &Path, args: &[&str]) -> String {
    let (out, err, code) = at(home, NOW, args);
    assert_eq!(code, 0, "{args:?}: {err}");
    out
}

/// Returns a home with board `p` holding card 1.
fn board() -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    let o = Command::new(env!("CARGO_BIN_EXE_devboard")).args(["init", "p", "--title", "P"]).env("DEVBOARD_HOME", t.path()).env("DEVBOARD_NOTIFY", "0").env_remove("DEVBOARD_TEMPLATE").env_remove("DEVBOARD_LANG").output().unwrap();
    assert!(o.status.success());
    ok(t.path(), &["add", "1", "--title", "Login"]);
    t
}

#[test]
fn a_long_card_is_read_short_with_its_decisions_and_whole_when_asked() {
    let t = board();
    let h = t.path();
    let rules = "Never delete a row. ".repeat(100);
    ok(h, &["item", "1", "one", "two"]);
    ok(h, &["text", "1", "--section", "Goal", "--set", "I want ONE screen."]);
    ok(h, &["text", "1", "--section", "Decisions", "--set", &rules]);
    ok(h, &["text", "1", "--section", "Plan", "--set", &"step by step. ".repeat(400)]);
    let show = ok(h, &["show", "1"]);
    assert!(show.contains("I want ONE screen.") && show.contains(rules.trim()) && show.contains("2. two") && show.contains("Plan (") && !show.contains("step by step"), "{show}");
    let last = show.lines().last().unwrap();
    assert!(last.starts_with("left out: ") && last.contains("the whole card: show 1 --full --board p"), "{last}");
    assert!(ok(h, &["show", "1", "--full"]).contains("step by step") && ok(h, &["text", "1"]).contains("step by step"));
    let claim = ok(h, &["claim", "1"]);
    assert!(claim.contains(rules.trim()) && claim.contains("Plan (") && claim.contains("the whole text (") && !claim.contains("the card, whole:"), "{claim}");
    let out = ok(h, &["check", "1", "1", "2"]);
    assert!(out.contains("the card, whole:") && out.contains("step by step"), "the last tick still gives the whole text: {out}");
}

#[test]
fn a_summary_shows_what_is_in_progress_and_counts_the_rest() {
    let t = board();
    let h = t.path();
    for (id, column) in [("2", "doing"), ("3", "blocked"), ("4", "done")] {
        ok(h, &["add", id, "--title", &format!("Card{id}")]);
        ok(h, &["move", id, column]);
    }
    let out = ok(h, &["summary"]);
    assert!(out.contains("Card2") && !out.contains("Card3") && !out.contains("Login"), "{out}");
    assert!(out.lines().last().unwrap().starts_with("left out: 1 todo, 1 blocked, 1 done; all of them: summary --all --board p"), "{out}");
    let all = ok(h, &["summary", "--all"]);
    assert!(all.contains("Card3") && all.contains("Card4") && all.contains("Login") && !all.contains("left out"), "{all}");
}

#[test]
fn a_step_keeps_what_is_not_proven_until_a_proof_covers_it() {
    let t = board();
    let h = t.path();
    ok(h, &["item", "1", "a", "b"]);
    let out = ok(h, &["check", "1", "1", "--proof", "cargo check: 0 errors", "--unproven", "offline copy", "--unproven", "Excel", "--next", "open it"]);
    assert!(out.lines().count() == 1 && out.starts_with("saved · card 1 · ") && out.contains("ticked 1: a") && out.contains("proof: cargo check: 0 errors") && out.contains("not proven yet: 1. offline copy; 2. Excel") && out.contains("next: open it"), "{out}");
    let doubts = |out: &str| (out.contains("1. offline copy"), out.contains("2. Excel"), out.contains("1. Excel"));
    assert_eq!(doubts(&ok(h, &["show", "1"])), (true, true, false));
    assert_eq!(at(h, NOW, &["check", "1", "--proves", "1"]).2, 2, "a proof says what it is");
    assert_eq!(at(h, NOW, &["check", "1", "2", "--proof", "x", "--proves", "9"]).2, 2);
    assert!(!ok(h, &["show", "1", "--json"]).contains("[x] b"), "a wrong number writes nothing");
    let out = ok(h, &["check", "1", "--proof", "a commit"]);
    assert!(out.contains("not proven yet: 1. offline copy; 2. Excel"), "a proof alone clears nothing: {out}");
    let out = ok(h, &["check", "1", "--proof", "ran it with no network", "--proves", "1"]);
    assert!(out.contains("1 point(s) now proven") && out.contains("not proven yet: 1. Excel"), "{out}");
    assert_eq!(doubts(&ok(h, &["claim", "1"])), (false, false, true));
    std::fs::write(h.join("proof.txt"), "ok").unwrap();
    let out = ok(h, &["finish", "1", "--did", "2", "--proof", h.join("proof.txt").to_str().unwrap(), "--unproven", "print"]);
    assert!(out.contains("proof: proof.txt") && out.contains("2. print"), "{out}");
    let show = ok(h, &["show", "1"]);
    assert!(show.contains("1. Excel") && show.contains("2. print") && show.contains("proof.txt"), "{show}");
}

#[test]
fn a_section_text_with_headings_answers_with_each_section() {
    let t = board();
    let out = ok(t.path(), &["text", "1", "--section", "Report", "--set", "done\n\n## Left\n\nnothing"]);
    assert!(out.contains("section \"Report\" (4 characters)") && out.contains("section \"Left\" (7 characters)"), "{out}");
}

#[test]
fn a_claim_that_ran_out_comes_back_with_a_write_unless_it_was_dropped() {
    let t = board();
    let h = t.path();
    ok(h, &["claim", "1", "--sem-checklist", "test"]);
    let late = "2026-12-02T10:00:00-03:00";
    assert!(!at(h, late, &["who"]).0.contains("ana"), "it ran out");
    let (_, err, code) = at(h, late, &["note", "1", "back"]);
    assert!(code == 0 && err.contains("it is yours again"), "{err}");
    assert!(at(h, late, &["who"]).0.contains("ana"));
    assert_eq!(at(h, late, &["release", "1"]).2, 0);
    assert_eq!(at(h, late, &["note", "1", "after"]).2, 0);
    assert!(!at(h, late, &["who"]).0.contains("ana"), "a claim given up stays given up");
}

#[test]
fn an_error_is_the_last_line() {
    let t = board();
    let (_, err, code) = at(t.path(), NOW, &["set", "1", "--nxt", "x"]);
    assert!(code == 2 && err.trim_end().lines().last().unwrap().starts_with("error: "), "{err}");
}

#[test]
fn a_line_goes_on_the_card_like_in_a_file() {
    let t = board();
    let h = t.path();
    ok(h, &["item", "1", "one", "two"]);
    let long = "Plain words. ".repeat(80);
    let out = ok(h, &["text", "1", "--section", "Decisions", "--add", "- one screen, because of X", "--next", "draw it"]);
    assert_eq!(out, "saved · card 1 · added to section \"Decisions\" (26 characters) · next: draw it\n");
    ok(h, &["text", "1", "--section", "decisions", "--add", "- no dates"]);
    let out = ok(h, &["text", "1", "--add", &long]);
    assert!(out.starts_with("saved · card 1 · added to the text (") && out.lines().count() == 1 && !out.contains("summary"), "{out}");
    assert_eq!(ok(h, &["text", "1", "--section", "Decisions"]).lines().take(2).collect::<Vec<_>>(), ["- one screen, because of X", "- no dates"]);
    assert!(ok(h, &["text", "1"]).contains("- [ ] two"));
    ok(h, &["text", "1", "--section", "Rules", "--set", "no dates, ever"]);
    ok(h, &["text", "1", "--section", "Rules", "--replace", "no dates", "--with", "short dates"]);
    let text = ok(h, &["text", "1"]);
    assert!(text.contains("- no dates") && text.contains("short dates, ever"), "{text}");
    assert_eq!(at(h, NOW, &["text", "1", "--add", " "]).2, 2);
    assert_ne!(at(h, NOW, &["text", "1", "--add", "x", "--set", "y"]).2, 0);
}

#[test]
fn a_tick_takes_a_note_in_the_same_call() {
    let t = board();
    let h = t.path();
    ok(h, &["item", "1", "one", "two"]);
    let out = ok(h, &["check", "1", "1", "--note", "kept one tab, because two hide the total"]);
    assert!(out.contains("ticked 1: one") && out.contains("note: kept one tab"), "{out}");
    assert!(ok(h, &["show", "1"]).contains("kept one tab, because two hide the total"));
    assert_eq!(at(h, NOW, &["check", "1", "2", "--note", " "]).2, 2);
    assert!(ok(h, &["show", "1"]).contains("- [ ] #2 two"), "a blank note ticks nothing");
}

#[test]
fn a_missing_summary_and_the_gesture_are_told_once_per_card() {
    let t = board();
    let h = t.path();
    ok(h, &["item", "1", "one", "two", "three"]);
    let long = "Plain words. ".repeat(80);
    assert!(ok(h, &["text", "1", "--section", "Plan", "--set", &long]).contains("has no summary"));
    assert!(!ok(h, &["text", "1", "--section", "Plan", "--set", &format!("{long}more")]).contains("summary"));
    assert!(ok(h, &["check", "1", "1"]).contains("text 1 --section \"Decisions\" --add"));
    assert!(!ok(h, &["check", "1", "2"]).contains("--add"));
}

#[test]
fn finish_says_what_did_takes_and_that_a_done_card_is_closed() {
    let t = board();
    let h = t.path();
    ok(h, &["item", "1", "one"]);
    ok(h, &["claim", "1"]);
    let (_, err, code) = at(h, NOW, &["finish", "1", "--did", "18 steps, all green"]);
    assert!(code == 2 && err.contains("--did 1-4,6") && err.contains("--note"), "{err}");
    ok(h, &["check", "1", "1"]);
    ok(h, &["move", "1", "done"]);
    let out = ok(h, &["finish", "1", "--did", "1", "--proof", "commit abc1234"]);
    assert!(out.contains("card 1 is already closed") && out.contains("nothing to release"), "{out}");
    assert!(ok(h, &["show", "1", "--full"]).contains("abc1234"));
}

#[test]
fn a_card_is_written_in_the_middle_searched_and_opened_as_a_file() {
    let t = board();
    let h = t.path();
    let show = ok(h, &["show", "1"]);
    assert!(show.contains("write decisions, rules and values here") && show.contains("/p/cards/1.md"), "before the claim: {show}");
    assert!(!ok(h, &["show", "1"]).contains("write decisions"), "once per session and card");
    let near = ok(h, &["where", "1"]);
    assert!(near.contains("the card is this file") && !near.contains("write decisions"), "{near}");
    ok(h, &["text", "1", "--section", "Decisions", "--add", "- one screen"]);
    assert!(ok(h, &["text", "1", "--section", "Decisions", "--add", "- no dates"]).contains(", 2 lines there now)"));
    ok(h, &["text", "1", "--add", "- blue, because of contrast", "--after", "one screen"]);
    assert_eq!(ok(h, &["text", "1", "--section", "Decisions"]), "- one screen\n- blue, because of contrast\n- no dates\n");
    let (_, err, code) = at(h, NOW, &["text", "1", "--add", "x", "--before", "- "]);
    assert!(code != 0 && err.contains("3 lines have") && err.contains("[Decisions] - blue"), "{err}");
    let file = h.join("p/cards/1.md");
    std::fs::write(&file, std::fs::read_to_string(&file).unwrap() + "\n## Rules\n\nnever shrink\n").unwrap();
    assert!(ok(h, &["text", "1", "--find", "SHRINK"]).ends_with(" · Rules · never shrink\n"));
}
