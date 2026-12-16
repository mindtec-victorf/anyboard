use devboard::query::{matches, parse};
use serde_json::{json, Map, Value};
use std::path::Path;
use std::process::Command;

/// Runs the devboard binary in `repo` with DEVBOARD_HOME = `home` and notices off; returns (stdout, stderr, exit code).
fn dev(home: &Path, repo: &Path, args: &[&str]) -> (String, String, i32) {
    let o = Command::new(env!("CARGO_BIN_EXE_devboard"))
        .args(args)
        .current_dir(repo)
        .env("DEVBOARD_HOME", home)
        .env("DEVBOARD_NOTIFY", "0")
        .env_remove("DEVBOARD_ROLLOUTS")
        .env_remove("DEVBOARD_LANG")
        .env_remove("DEVBOARD_TEMPLATE")
        .env_remove("BOARD_ACTOR")
        .env_remove("DEVBOARD_AGENT")
        .env_remove("DEVBOARD_NOW")
        .output()
        .unwrap();
    (String::from_utf8_lossy(&o.stdout).into(), String::from_utf8_lossy(&o.stderr).into(), o.status.code().unwrap_or(-1))
}

/// Returns the titles of the cards of board h that the search `q` finds, in the order the CLI prints them.
fn found(home: &Path, repo: &Path, q: &str) -> Vec<String> {
    let (out, err, code) = dev(home, repo, &["search", q, "--board", "h"]);
    assert_eq!(code, 0, "{q}: {err}");
    let mut t: Vec<String> = ["Sem hora", "Manhã", "Tarde", "Ontem"].iter().filter(|w| out.contains(*w)).map(|w| w.to_string()).collect();
    t.sort();
    t
}

/// Checks that `--due` takes a date or a local date and time, keeps each as written, and refuses every other shape without writing.
#[test]
fn due_takes_a_date_or_a_date_and_time_and_refuses_the_rest() {
    let t = tempfile::tempdir().unwrap();
    let (home, repo) = (t.path().join("home"), t.path().to_path_buf());
    assert_eq!(dev(&home, &repo, &["init", "h", "--title", "H", "--repo", "."]).2, 0);
    assert_eq!(dev(&home, &repo, &["add", "1", "--title", "Sem hora", "--due", "2026-12-15"]).2, 0);
    assert_eq!(dev(&home, &repo, &["add", "2", "--title", "Tarde", "--due", "2026-12-15T18:00"]).2, 0);
    let (out, _, _) = dev(&home, &repo, &["show", "2"]);
    assert!(out.contains("due: 2026-12-15T18:00"), "{out}");
    let (out, _, _) = dev(&home, &repo, &["show", "1"]);
    assert!(out.contains("  due: 2026-12-15\n"), "{out}");
    for bad in ["2026-12-15 18:00", "2026-12-15T18", "2026-12-15T18:00:00", "2026-12-15T1800", "2026-12-15T24:00", "2026-12-15T18:60", "2026-02-30T10:00", "15/12/2026", "2026-12-15t18:00", "2026-12-15T18:00Z"] {
        let (_, err, code) = dev(&home, &repo, &["set", "2", "--due", bad]);
        assert_ne!(code, 0, "{bad}");
        assert!(err.contains("due must be a date YYYY-MM-DD or a local date and time YYYY-MM-DDTHH:MM"), "{bad}: {err}");
    }
    let (out, _, _) = dev(&home, &repo, &["show", "2"]);
    assert!(out.contains("due: 2026-12-15T18:00"), "{out}");
}

/// Checks the due comparisons with a time: a date alone lasts to the end of its day, so at 14:00 the 10:00 deadline is late and the bare date and the 18:00 one are not; a bare date in the query compares days.
#[test]
fn a_deadline_with_a_time_is_late_once_its_time_has_passed() {
    let t = tempfile::tempdir().unwrap();
    let (home, repo) = (t.path().join("home"), t.path().to_path_buf());
    dev(&home, &repo, &["init", "h", "--title", "H", "--repo", "."]);
    for (id, title, due) in [("1", "Sem hora", "2026-12-15"), ("2", "Manhã", "2026-12-15T10:00"), ("3", "Tarde", "2026-12-15T18:00"), ("4", "Ontem", "2026-12-14T23:30")] {
        assert_eq!(dev(&home, &repo, &["add", id, "--title", title, "--due", due]).2, 0, "{id}");
    }
    assert_eq!(found(&home, &repo, "due:<2026-12-15T14:00"), ["Manhã", "Ontem"]);
    assert_eq!(found(&home, &repo, "due:>=2026-12-15T14:00"), ["Sem hora", "Tarde"]);
    assert_eq!(found(&home, &repo, "due:<2026-12-15"), ["Ontem"]);
    assert_eq!(found(&home, &repo, "due:2026-12-15"), ["Manhã", "Sem hora", "Tarde"]);
    assert_eq!(found(&home, &repo, "due:<=2026-12-15T23:59"), ["Manhã", "Ontem", "Tarde"]);
}

/// Returns a card view with id `id` due `due`.
fn card(id: &str, due: &str) -> Map<String, Value> {
    json!({"id": id, "title": id, "column": "todo", "due": due}).as_object().cloned().unwrap()
}

/// Checks the same comparisons through the query library, as the page's filters send them.
#[test]
fn query_compares_due_with_its_time() {
    let cards = [card("a", "2026-12-15"), card("b", "2026-12-15T10:00"), card("c", "2026-12-16T00:00")];
    let hits = |q: &str| -> Vec<String> {
        let q = parse(q).unwrap();
        cards.iter().filter(|c| matches(&q, "p", c, "")).map(|c| c["id"].as_str().unwrap().to_string()).collect()
    };
    assert_eq!(hits("due:<2026-12-15T10:01"), ["b"]);
    assert_eq!(hits("due:>2026-12-15T23:59"), ["a", "c"]);
    assert_eq!(hits("due:<=2026-12-15"), ["a", "b"]);
    assert_eq!(hits("due:>2026-12-15"), ["c"]);
}
