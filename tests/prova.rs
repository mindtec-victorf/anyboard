use std::path::Path;
use std::process::Command;

/// Runs the devboard binary with DEVBOARD_HOME = `home` and board `p`, notices off; returns (stdout, stderr, exit code).
fn dev(home: &Path, args: &[&str]) -> (String, String, i32) {
    let mut c = Command::new(env!("CARGO_BIN_EXE_devboard"));
    c.args(args).args(["--board", "p"]).env("DEVBOARD_HOME", home).env("DEVBOARD_NOTIFY", "0");
    for k in ["DEVBOARD_ROLLOUTS", "DEVBOARD_LANG", "DEVBOARD_TEMPLATE", "BOARD_ACTOR", "DEVBOARD_AGENT", "DEVBOARD_NOW", "DEVBOARD_SESSION"] {
        c.env_remove(k);
    }
    let o = c.output().unwrap();
    (String::from_utf8_lossy(&o.stdout).into(), String::from_utf8_lossy(&o.stderr).into(), o.status.code().unwrap_or(-1))
}

/// Returns a home with board `p` holding cards 1 and 2.
fn board() -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    let mut c = Command::new(env!("CARGO_BIN_EXE_devboard"));
    c.args(["init", "p", "--title", "P"]).env("DEVBOARD_HOME", t.path()).env("DEVBOARD_NOTIFY", "0").env_remove("DEVBOARD_TEMPLATE").env_remove("DEVBOARD_LANG");
    assert!(c.output().unwrap().status.success());
    assert_eq!(dev(t.path(), &["add", "1", "--title", "Login"]).2, 0);
    assert_eq!(dev(t.path(), &["add", "2", "--title", "Free"]).2, 0);
    t
}

#[test]
fn a_card_without_refs_is_done_as_before() {
    let t = board();
    assert_eq!(dev(t.path(), &["move", "2", "done"]).2, 0);
}

#[test]
fn done_waits_for_a_passing_verification_newer_than_the_last_change() {
    let t = board();
    let h = t.path();
    assert_eq!(dev(h, &["set", "1", "--ref", "check:exit 0"]).2, 0);
    let (_, err, code) = dev(h, &["move", "1", "done"]);
    assert_ne!(code, 0);
    assert!(err.contains("check:exit 0") && err.contains("devboard verify 1"), "{err}");
    let (out, err, code) = dev(h, &["verify", "1"]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains("ok  check:exit 0"), "{out}");
    assert_eq!(dev(h, &["set", "1", "--next", "ship it"]).2, 0);
    assert_ne!(dev(h, &["move", "1", "final"]).2, 0, "a change after the proof asks for a new one");
    assert_eq!(dev(h, &["verify", "1"]).2, 0);
    let (_, err, code) = dev(h, &["move", "1", "done"]);
    assert_eq!(code, 0, "{err}");
}

#[test]
fn a_failing_check_keeps_the_card_out_of_done_and_is_attached() {
    let t = board();
    let h = t.path();
    assert_eq!(dev(h, &["set", "1", "--ref", "check:echo proof-text && exit 1"]).2, 0);
    let (out, _, code) = dev(h, &["verify", "1"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("FAIL"), "{out}");
    assert_ne!(dev(h, &["move", "1", "done"]).2, 0);
    let (files, _, _) = dev(h, &["files", "1"]);
    assert!(files.contains("verify-"), "{files}");
}

#[test]
fn an_anyfeedback_proof_passes_only_with_every_divergence_accepted() {
    use devboard::cli::commands::judge_anyfeedback;
    let base = serde_json::json!({"ok": true, "diff": 0.01, "approved_version": 4, "brief": {"artboard": "a", "page": "p", "file": "f"}});
    let (ok, extra) = judge_anyfeedback(&base, true);
    assert!(ok);
    assert!(extra.iter().any(|(k, v)| *k == "brief" && v["page"] == "p"));
    let mut open = base.clone();
    open["divergences"] = serde_json::json!([{"id": "d1", "text": "cor: verde", "state": "accepted"}, {"id": "d2", "text": "margem", "state": "open"}]);
    assert!(!judge_anyfeedback(&open, true).0, "an open divergence keeps it unproven");
    open["divergences"][1]["state"] = serde_json::json!("accepted");
    assert!(judge_anyfeedback(&open, true).0);
    assert!(!judge_anyfeedback(&base, false).0, "a failing exit fails it");
}
