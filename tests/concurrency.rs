use serde_json::Value;
use std::path::Path;
use std::process::{Command, Stdio};

/// Returns a devboard command for `home` with notices off and DEVBOARD_SHARED set to `shared`.
fn cmd(home: &Path, shared: &str) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_devboard"));
    c.env("DEVBOARD_HOME", home).env("DEVBOARD_NOTIFY", "0").env_remove("DEVBOARD_ROLLOUTS").env_remove("DEVBOARD_LANG").env_remove("DEVBOARD_TEMPLATE").env_remove("BOARD_ACTOR").env("DEVBOARD_SHARED", shared).env_remove("DEVBOARD_AGENT").current_dir(home.parent().unwrap());
    c
}

/// Spawns 12 processes that each ask a question on card 1 at the same moment and checks that the message numbers are exactly 1..=12 and that every message event was kept.
fn twelve_writers(shared: &str) {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    assert!(cmd(&home, shared).args(["init", "p", "--title", "P"]).status().unwrap().success());
    assert!(cmd(&home, shared).args(["add", "1", "--title", "A", "--board", "p"]).status().unwrap().success());
    let children: Vec<_> = (0..12)
        .map(|i| {
            cmd(&home, shared)
                .args(["ask", "1", &format!("question {i}"), "--board", "p", "--by", &format!("agent-{i}")])
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap()
        })
        .collect();
    for c in children {
        let o = c.wait_with_output().unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    }
    let o = cmd(&home, shared).args(["show", "1", "--board", "p", "--json", "--events", "0"]).output().unwrap();
    let d: Value = serde_json::from_slice(&o.stdout).unwrap();
    let mut ns: Vec<i64> = d["messages"].as_array().unwrap().iter().map(|m| m["n"].as_i64().unwrap()).collect();
    ns.sort();
    assert_eq!(ns, (1..=12).collect::<Vec<_>>());
    let asks = d["events"].as_array().unwrap().iter().filter(|e| e["kind"] == "message").count();
    assert_eq!(asks, 12);
}

#[test]
fn twelve_writers_unique_message_numbers_wal() {
    twelve_writers("0");
}

#[test]
fn twelve_writers_unique_message_numbers_shared() {
    twelve_writers("1");
}

#[test]
fn shared_mode_uses_rollback_journal() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    assert!(cmd(&home, "1").args(["init", "p", "--title", "P"]).status().unwrap().success());
    let conn = rusqlite::Connection::open(home.join("devboard.db")).unwrap();
    let mode: String = conn.query_row("PRAGMA journal_mode", [], |r| r.get(0)).unwrap();
    assert_eq!(mode, "delete");
    assert!(!home.join(".lock").exists(), "the lock is released after the write");
}

#[test]
fn stale_lock_is_broken() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    assert!(cmd(&home, "1").args(["init", "p", "--title", "P"]).status().unwrap().success());
    std::fs::create_dir_all(home.join(".lock")).unwrap();
    let host = devboard::store::lock::hostname();
    let old = chrono::Local::now() - chrono::Duration::seconds(60);
    let owner = serde_json::json!({"host": host, "pid": 999_999_9, "ts": old.timestamp()});
    std::fs::write(home.join(".lock/owner.json"), owner.to_string()).unwrap();
    let o = cmd(&home, "1").args(["add", "1", "--title", "A", "--board", "p"]).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains(&format!("warning: removed a stale devboard lock held by {host}:9999999")), "{err}");
}

#[test]
fn shared_mode_is_sticky() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    assert!(cmd(&home, "1").args(["init", "p", "--title", "P"]).status().unwrap().success());
    let mut c = Command::new(env!("CARGO_BIN_EXE_devboard"));
    c.env("DEVBOARD_HOME", &home).env("DEVBOARD_NOTIFY", "0").env_remove("DEVBOARD_SHARED").current_dir(t.path());
    assert!(c.args(["add", "1", "--title", "A", "--board", "p"]).status().unwrap().success());
    let conn = rusqlite::Connection::open(home.join("devboard.db")).unwrap();
    let mode: String = conn.query_row("PRAGMA journal_mode", [], |r| r.get(0)).unwrap();
    assert_eq!(mode, "delete");
}

#[test]
fn settings_two_programs_change_at_once_all_stay() {
    use devboard::store::{admin, board::Board, bookmarks, db::Db, tags};
    let t = tempfile::tempdir().unwrap();
    let home = t.path().to_path_buf();
    let mut db = Db::open_rw(&home).unwrap();
    let b = Board::init(&mut db, "p", "P", &[], None, &home).unwrap();
    b.add(&mut db, "1", "Um", Default::default(), None, "x", None).unwrap();
    let run = |f: &(dyn Fn(&mut Db, usize) + Sync)| {
        let mut db = Db::open_rw(&home).unwrap();
        (0..60).for_each(|i| f(&mut db, i));
    };
    std::thread::scope(|s| {
        s.spawn(|| run(&|db, i| { tags::set_color(db, "p", &format!("t{i}"), Some("#112233"), "x").unwrap(); }));
        s.spawn(|| run(&|db, i| { bookmarks::put(db, "p", &format!("https://x.test/{i}"), None, None, None, "x").unwrap(); }));
        s.spawn(|| run(&|db, i| { admin::set_board_brief(db, "p", &format!("texto {i}"), "x").unwrap(); }));
        for side in ["a", "b"] {
            let b = b.clone();
            s.spawn(move || run(&|db, i| { b.relate(db, "1", &format!("q:{side}{i}"), true, "x", None).unwrap(); }));
        }
    });
    let meta = Board::open(&db.conn, &home, "p").unwrap().meta;
    let sizes = (meta["tag_colors"].as_object().unwrap().len(), meta["bookmarks"].as_array().unwrap().len(), meta["brief"].as_str().unwrap().to_string());
    assert_eq!(sizes, (60, 60, "texto 59".to_string()));
    assert_eq!(b.read_card(&db.conn, "1").unwrap().0["related"].as_array().unwrap().len(), 120);
}
