use serde_json::{json, Value};
use std::path::Path;
use std::process::Command;

/// Runs the devboard binary as agent `claude-t` with DEVBOARD_HOME = `home` and board `p`, notices off; returns (stdout, stderr, exit code).
fn dev(home: &Path, args: &[&str]) -> (String, String, i32) {
    let mut c = Command::new(env!("CARGO_BIN_EXE_devboard"));
    c.args(args).args(["--board", "p"]).env("DEVBOARD_HOME", home).env("DEVBOARD_NOTIFY", "0").env("DEVBOARD_AGENT", "claude-t");
    for k in ["DEVBOARD_ROLLOUTS", "DEVBOARD_LANG", "DEVBOARD_TEMPLATE", "BOARD_ACTOR", "DEVBOARD_NOW", "DEVBOARD_SESSION", "CLAUDE_CODE_HOST_SESSION_ID", "CLAUDE_CODE_REMOTE_SESSION_ID"] {
        c.env_remove(k);
    }
    let o = c.output().unwrap();
    (String::from_utf8_lossy(&o.stdout).into(), String::from_utf8_lossy(&o.stderr).into(), o.status.code().unwrap_or(-1))
}

/// Returns a home with board `p` holding card 1 with two attachments, `capa.png` and `notas.txt`.
fn board() -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    let mut c = Command::new(env!("CARGO_BIN_EXE_devboard"));
    c.args(["init", "p", "--title", "P"]).env("DEVBOARD_HOME", t.path()).env("DEVBOARD_NOTIFY", "0").env_remove("DEVBOARD_TEMPLATE").env_remove("DEVBOARD_LANG");
    assert!(c.output().unwrap().status.success());
    assert_eq!(dev(t.path(), &["add", "1", "--title", "Roteiro"]).2, 0);
    for (name, bytes) in [("capa.png", &b"\x89PNG\r\n\x1a\n"[..]), ("notas.txt", &b"oi"[..])] {
        let f = t.path().join(name);
        std::fs::write(&f, bytes).unwrap();
        let (_, err, code) = dev(t.path(), &["attach", "1", f.to_str().unwrap()]);
        assert_eq!(code, 0, "{err}");
    }
    t
}

/// Runs a `set` op on card 1 with `changes` through `devboard apply`; returns (stderr, exit code).
fn set(home: &Path, changes: Value) -> (String, i32) {
    let f = home.join("ops.json");
    std::fs::write(&f, json!({"board": "p", "ops": [{"op": "set", "card": "1", "changes": changes}]}).to_string()).unwrap();
    let (_, err, code) = dev(home, &["apply", f.to_str().unwrap()]);
    (err, code)
}

/// Returns card 1 as `show --json` reads it.
fn card(home: &Path) -> Value {
    let (out, err, code) = dev(home, &["show", "1", "--json"]);
    assert_eq!(code, 0, "{err}");
    serde_json::from_str(&out).unwrap()
}

/// Returns the `cover` of a card read by `show --json`, null when it has none.
fn cover(v: &Value) -> Value {
    v.get("cover").cloned().unwrap_or(Value::Null)
}

#[test]
fn set_cover_takes_an_image_attached_to_the_card() {
    let t = board();
    let (err, code) = set(t.path(), json!({"cover": "capa.png"}));
    assert_eq!(code, 0, "{err}");
    assert_eq!(cover(&card(t.path())), json!("capa.png"));
}

#[test]
fn set_cover_refuses_a_name_that_is_not_an_image_attachment_of_the_card() {
    let t = board();
    for name in ["notas.txt", "outra.png"] {
        let (err, code) = set(t.path(), json!({"cover": name}));
        assert_ne!(code, 0, "{name} is refused");
        assert!(err.contains("cover must be an image attached to card"), "{err}");
    }
    assert_eq!(cover(&card(t.path())), Value::Null, "nothing was written");
}

#[test]
fn set_cover_null_removes_it() {
    let t = board();
    assert_eq!(set(t.path(), json!({"cover": "capa.png"})).1, 0);
    let (err, code) = set(t.path(), json!({"cover": null}));
    assert_eq!(code, 0, "{err}");
    assert_eq!(cover(&card(t.path())), Value::Null);
}
