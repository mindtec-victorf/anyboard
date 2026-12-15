#![cfg(unix)]

use devboard::notify;

/// Runs the notifier with DEVBOARD_NOTIFY_CMD writing title|body into a file and returns that file's content.
fn capture(f: impl FnOnce()) -> String {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out");
    std::env::set_var("DEVBOARD_NOTIFY", "1");
    std::env::set_var("DEVBOARD_NOTIFY_CMD", format!("printf '%s|%s' \"$DEVBOARD_NOTIFY_TITLE\" \"$DEVBOARD_NOTIFY_BODY\" > '{}'", out.display()));
    f();
    for _ in 0..100 {
        if let Ok(s) = std::fs::read_to_string(&out) {
            if !s.is_empty() {
                return s;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    String::new()
}

#[test]
fn notice_text_and_switches() {
    assert_eq!(capture(|| assert!(notify::tell_user("Board", "b", "1", "Login", None, "codex"))), "devboard · Board|#1 Login");
    assert_eq!(capture(|| assert!(notify::tell_user("Project", "p", "2", "Deploy", Some("please test on staging"), "codex"))), "devboard · Project|#2 Deploy: please test on staging");
    std::env::set_var("DEVBOARD_NOTIFY", " OFF ");
    assert!(!notify::user("x", "y"));
    std::env::set_var("DEVBOARD_NOTIFY", "1");
    assert!(!notify::tell_user("x", "x", "1", "t", None, "human"));
}

#[test]
fn an_agent_answer_that_mentions_a_person_tells_the_person() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out");
    let dev = |args: &[&str]| {
        let o = std::process::Command::new(env!("CARGO_BIN_EXE_devboard"))
            .args(args)
            .env_remove("DEVBOARD_ROLLOUTS")
            .env_remove("DEVBOARD_AGENT")
            .env("DEVBOARD_HOME", dir.path().join("home"))
            .env("DEVBOARD_NOTIFY", "1")
            .env("DEVBOARD_NOTIFY_CMD", format!("printf '%s|%s' \"$DEVBOARD_NOTIFY_TITLE\" \"$DEVBOARD_NOTIFY_BODY\" >> '{}'", out.display()))
            .output()
            .unwrap();
        assert!(o.status.success(), "{args:?}: {}", String::from_utf8_lossy(&o.stderr));
    };
    let seen = || {
        std::thread::sleep(std::time::Duration::from_millis(300));
        std::fs::read_to_string(&out).unwrap_or_default()
    };
    dev(&["init", "p", "--title", "P"]);
    dev(&["add", "1", "--title", "Forno", "--board", "p"]);
    dev(&["ask", "1", "a luz?", "--board", "p", "--by", "human"]);
    dev(&["reply", "1", "1", "sem menção", "--board", "p", "--by", "claude-main"]);
    assert_eq!(seen(), "");
    dev(&["reply", "1", "1", "@[Victor](user:victor) pode olhar?", "--board", "p", "--by", "claude-main"]);
    assert_eq!(seen(), "devboard · P|#1 Forno: @[Victor](user:victor) pode olhar?");
}
