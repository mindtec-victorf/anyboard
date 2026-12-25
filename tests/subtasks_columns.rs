use serde_json::Value;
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

/// Returns the JSON view of card `id` (with detail) on board `p`.
fn card(home: &Path, id: &str) -> Value {
    serde_json::from_str(&dev(home, &["show", id, "--json"]).0).unwrap()
}

/// Returns a home with board `p` (no --board on init) holding card 1.
fn board() -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    let mut c = Command::new(env!("CARGO_BIN_EXE_devboard"));
    c.args(["init", "p", "--title", "P"]).env("DEVBOARD_HOME", t.path()).env("DEVBOARD_NOTIFY", "0").env_remove("DEVBOARD_TEMPLATE").env_remove("DEVBOARD_LANG");
    assert!(c.output().unwrap().status.success());
    assert_eq!(dev(t.path(), &["add", "1", "--title", "Module"]).2, 0);
    t
}

#[test]
fn subtasks_sum_into_the_parent() {
    let t = board();
    let h = t.path();
    dev(h, &["add", "2", "--title", "A", "--parent", "1"]);
    dev(h, &["add", "3", "--title", "B", "--parent", "1", "--progress", "50"]);
    let p = card(h, "1");
    assert_eq!((p["progress"].as_i64(), p["progress_source"].as_str()), (Some(25), Some("subtasks")));
    assert_eq!(p["children"], serde_json::json!([2, 0]));
    assert_eq!(p["subtasks"].as_array().unwrap().len(), 2);
    dev(h, &["move", "2", "done"]);
    let p = card(h, "1");
    assert_eq!((p["progress"].as_i64(), p["children"].clone()), (Some(75), serde_json::json!([2, 1])));
    assert_eq!(p.get("to_check"), None);
    dev(h, &["set", "3", "--situation", "commit 1a2b3c4: fix B"]);
    assert_eq!(card(h, "1")["to_check"], 1);
    assert!(dev(h, &["show", "1"]).0.contains("subtasks: 1/2 done, 1 delivered and to be checked"));
    assert_eq!(dev(h, &["search", "parent:1"]).0.matches(" · doing").count(), 1);
    assert_eq!(dev(h, &["search", "parent:1 is:done"]).0.matches(" · done").count(), 1);
}

#[test]
fn an_archived_subtask_waits_for_nobody_and_a_done_one_still_counts() {
    let t = board();
    let h = t.path();
    for id in ["2", "3", "4"] {
        dev(h, &["add", id, "--title", id, "--parent", "1"]);
    }
    dev(h, &["move", "2", "done"]);
    dev(h, &["archive", "--card", "2"]);
    dev(h, &["archive", "--card", "3"]);
    let p = card(h, "1");
    assert_eq!((p["progress"].as_i64(), p["children"].clone()), (Some(50), serde_json::json!([2, 1])));
    assert!(p["subtasks"].as_array().unwrap().iter().all(|k| k["id"] != "3"), "{p}");
    dev(h, &["restore", "--card", "3"]);
    assert_eq!(card(h, "1")["children"], serde_json::json!([3, 1]));
    dev(h, &["add", "9", "--title", "Other"]);
    dev(h, &["add", "10", "--title", "Dropped", "--parent", "9"]);
    dev(h, &["archive", "--card", "10"]);
    assert_eq!(dev(h, &["set", "9", "--progress", "40"]).2, 0, "no subtask counts any more");
    assert_eq!((card(h, "9")["progress"].as_i64(), card(h, "9").get("children")), (Some(40), None));
}

#[test]
fn a_parent_waits_for_a_subtask_that_is_only_in_final() {
    let t = board();
    let h = t.path();
    dev(h, &["add", "2", "--title", "A", "--parent", "1"]);
    dev(h, &["set", "2", "--item", "a"]);
    assert_eq!(dev(h, &["check", "2", "1"]).2, 0);
    let p = card(h, "1");
    assert_eq!((p["progress"].as_i64(), p["column"].as_str()), (Some(99), Some("final")));
    assert_eq!(dev(h, &["move", "2", "done"]).2, 0);
    let p = card(h, "1");
    assert_eq!((p["progress"].as_i64(), p["column"].as_str()), (Some(100), Some("done")));
}

#[test]
fn subtasks_nest_and_progress_climbs_the_tree() {
    let t = board();
    let h = t.path();
    dev(h, &["add", "2", "--title", "A", "--parent", "1"]);
    assert_eq!(dev(h, &["add", "3", "--title", "A1", "--parent", "2", "--progress", "50"]).2, 0);
    assert_eq!(dev(h, &["add", "4", "--title", "A2", "--parent", "2"]).2, 0);
    dev(h, &["add", "5", "--title", "B", "--parent", "1"]);
    assert_eq!(card(h, "2")["progress"].as_i64(), Some(25));
    assert_eq!(card(h, "1")["progress"].as_i64(), Some(12));
    dev(h, &["move", "4", "done"]);
    assert_eq!(card(h, "1")["progress"].as_i64(), Some(38));
    let depths: Vec<(String, i64)> = card(h, "1")["subtasks"].as_array().unwrap().iter().map(|k| (k["id"].as_str().unwrap().to_string(), k["depth"].as_i64().unwrap())).collect();
    assert_eq!(depths, [("2".into(), 0), ("3".into(), 1), ("4".into(), 1), ("5".into(), 0)]);
    assert!(dev(h, &["show", "1"]).0.contains("    subtask 3 [doing 50%]: A1"));
    assert!(dev(h, &["set", "1", "--parent", "3"]).1.contains("card \"3\" is inside the subtasks of \"1\", so it cannot be its parent"));
    assert!(dev(h, &["set", "1", "--parent", "1"]).1.contains("a card cannot be its own parent"));
    assert!(dev(h, &["add", "6", "--title", "Z", "--parent", "9"]).1.contains("parent card \"9\" not found in board \"p\""));
    assert!(dev(h, &["set", "2", "--progress", "10"]).1.contains("progress comes from the subtasks"));
    assert_eq!(dev(h, &["set", "3", "--parent", "5"]).2, 0);
    assert_eq!(card(h, "5")["children"], serde_json::json!([1, 0]));
}

#[test]
fn columns_map_statuses_and_advance() {
    let t = board();
    let h = t.path();
    assert_eq!(dev(h, &["column", "pos-mvp", "--title", "Depois do MVP", "--status", "todo", "--first"]).2, 0);
    assert_eq!(dev(h, &["column", "review", "--status", "final", "--default", "--after", "doing", "--next", "done", "--when", "Victor approved"]).2, 0);
    assert_eq!(dev(h, &["column", "doing", "--next", "review", "--when", "PR open"]).2, 0);
    let (out, _, _) = dev(h, &["columns"]);
    let keys: Vec<&str> = out.lines().map(|l| l.split(' ').next().unwrap()).collect();
    assert_eq!(keys, ["pos-mvp", "todo", "blocked", "doing", "review", "final", "done"]);
    assert_eq!(card(h, "1")["column"], "todo");
    dev(h, &["move", "1", "pos-mvp"]);
    let c = card(h, "1");
    assert_eq!((c["column"].as_str(), c["state"].as_str()), (Some("pos-mvp"), Some("todo")));
    assert_eq!(dev(h, &["search", "col:todo"]).0.matches(" · pos-mvp").count(), 1);
    dev(h, &["move", "1", "doing"]);
    assert_eq!(card(h, "1")["advance"], serde_json::json!({"to": "review", "when": "PR open"}));
    let (out, _, code) = dev(h, &["advance", "1"]);
    assert_eq!(code, 0);
    assert!(out.contains("review") && out.contains("condition to advance: PR open"), "{out}");
    dev(h, &["add", "2", "--title", "Auto", "--progress", "95"]);
    assert_eq!(card(h, "2")["column"], "review");
    dev(h, &["advance", "1"]);
    assert_eq!(card(h, "1")["column"], "done");
    assert!(dev(h, &["advance", "1"]).1.contains("column done has no next column"));
    assert!(dev(h, &["move", "1", "nowhere"]).1.contains("status must be one of pos-mvp, todo, blocked, doing, review, final, done"));
}

#[test]
fn free_columns_and_removal() {
    let t = board();
    let h = t.path();
    assert!(dev(h, &["column", "ideas", "--default"]).1.contains("default needs a status"));
    dev(h, &["column", "ideas", "--free"]);
    dev(h, &["move", "1", "ideas"]);
    let c = card(h, "1");
    assert_eq!((c["column"].as_str(), c["state"].is_null()), (Some("ideas"), true));
    assert!(dev(h, &["column", "ideas", "--remove"]).1.contains("column ideas has 1 card(s); move them first"));
    assert!(dev(h, &["column", "todo", "--remove"]).1.contains("cannot remove a base column while no other column is default for todo"));
    dev(h, &["column", "backlog", "--status", "todo", "--default"]);
    assert_eq!(dev(h, &["column", "todo", "--remove"]).2, 0);
    dev(h, &["move", "1", "todo"]);
    assert_eq!(card(h, "1")["column"], "backlog");
    assert!(dev(h, &["column", "backlog", "--status", "doing", "--next", "backlog"]).1.contains("a column cannot lead to itself"));
}

#[test]
fn archived_cards_and_columns_leave_the_board_and_come_back() {
    let t = board();
    let h = t.path();
    dev(h, &["add", "2", "--title", "Two"]);
    dev(h, &["add", "3", "--title", "Three"]);
    assert!(dev(h, &["archive", "--card", "2"]).0.contains("archived: true"));
    assert!(!dev(h, &["summary", "--all"]).0.contains("Two"));
    assert!(!dev(h, &["search", "Two"]).0.contains("Two"));
    assert!(dev(h, &["search", "Two is:archived"]).0.contains("Two"));
    assert_eq!(card(h, "2")["archived"], true);
    assert!(dev(h, &["show", "2", "--events", "0"]).0.contains("archived: — → true"));
    assert_eq!(dev(h, &["restore", "--card", "2"]).2, 0);
    assert!(dev(h, &["summary", "--all"]).0.contains("Two"));
    assert_eq!(dev(h, &["column", "later", "--status", "todo"]).2, 0);
    dev(h, &["move", "3", "later"]);
    let (out, _, code) = dev(h, &["archive", "--column", "later"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("later [todo, manual] archived · 1 card(s)"), "{out}");
    assert!(!dev(h, &["summary", "--all"]).0.contains("Three"));
    let page: Value = serde_json::from_str(&dev(h, &["summary", "--all", "--json"]).0).unwrap();
    assert!(page["board"]["lanes"].as_array().unwrap().iter().all(|l| l["key"] != "later"));
    assert_eq!(dev(h, &["restore", "--column", "later"]).2, 0);
    assert_eq!(card(h, "3")["column"], "later");
    assert!(card(h, "3").get("archived").is_none());
    assert!(dev(h, &["summary", "--all"]).0.contains("Three"));
}
