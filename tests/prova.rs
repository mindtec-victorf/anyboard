use std::path::Path;
use std::process::Command;

const SCREEN: &str = "anyfeedback:c/a@http://127.0.0.1:1/x";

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

/// Writes the picture of a comparison in `home` and returns its path.
fn proof(home: &Path) -> String {
    let path = home.join("side-by-side.png");
    std::fs::write(&path, b"png").unwrap();
    path.to_string_lossy().into()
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
    let proof = proof(h);
    assert_eq!(dev(h, &["set", "1", "--ref", SCREEN]).2, 0);
    let (_, err, code) = dev(h, &["move", "1", "done"]);
    assert_ne!(code, 0);
    assert!(err.contains(SCREEN) && err.contains("devboard verify 1"), "{err}");
    let (out, err, code) = dev(h, &["verify", "1", "--proof", &proof, "--with", "anyfeedback"]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains(&format!("ok  {SCREEN}")), "{out}");
    assert_eq!(dev(h, &["set", "1", "--next", "ship it"]).2, 0);
    assert_ne!(dev(h, &["move", "1", "final"]).2, 0, "a change after the proof asks for a new one");
    assert_eq!(dev(h, &["verify", "1", "--proof", &proof]).2, 0);
    let (_, err, code) = dev(h, &["move", "1", "done"]);
    assert_eq!(code, 0, "{err}");
}

#[test]
fn a_screen_that_differs_keeps_the_card_out_of_done_and_is_attached() {
    let t = board();
    let h = t.path();
    let proof = proof(h);
    assert_eq!(dev(h, &["set", "1", "--ref", SCREEN]).2, 0);
    let (out, _, code) = dev(h, &["verify", "1", "--proof", &proof, "--failed"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("FAIL"), "{out}");
    assert_ne!(dev(h, &["move", "1", "done"]).2, 0);
    let (files, _, _) = dev(h, &["files", "1"]);
    assert!(files.contains("side-by-side.png"), "{files}");
}

#[test]
fn a_command_is_no_reference() {
    let t = board();
    let (_, err, code) = dev(t.path(), &["set", "1", "--ref", "check:exit 0"]);
    assert!(code == 2 && err.contains("approved screen"), "{err}");
}

#[test]
fn a_command_left_on_a_card_never_runs_nor_holds_it_back() {
    let t = board();
    let ran = t.path().join("ran");
    let conn = rusqlite::Connection::open(t.path().join("devboard.db")).unwrap();
    conn.execute("UPDATE cards SET json = json_set(json, '$.refs', json_array(?1)) WHERE id = '1'", [format!("check:mkdir {}", ran.display())]).unwrap();
    drop(conn);
    assert_eq!(dev(t.path(), &["verify", "1"]).2, 2);
    let (_, err, code) = dev(t.path(), &["move", "1", "done"]);
    assert_eq!(code, 0, "{err}");
    assert!(!ran.exists());
}

#[test]
fn verify_without_a_proof_records_nothing() {
    let t = board();
    assert_eq!(dev(t.path(), &["set", "1", "--ref", SCREEN]).2, 0);
    let (_, err, code) = dev(t.path(), &["verify", "1"]);
    assert!(code == 2 && err.contains(SCREEN) && err.contains("--proof"), "{err}");
    assert_ne!(dev(t.path(), &["move", "1", "done"]).2, 0);
}
