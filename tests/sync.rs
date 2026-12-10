use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Command, Output, Stdio};

struct Srv(Child);

impl Drop for Srv {
    /// Stops the server process.
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Runs the devboard CLI on data root `home` with the Cloud at `url` and returns its output.
fn dev(home: &Path, url: &str, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_devboard"))
        .args(args)
        .env_remove("DEVBOARD_ROLLOUTS")
        .env_remove("DEVBOARD_CLOUD_BOARDS")
        .env("DEVBOARD_HOME", home)
        .env("DEVBOARD_NOTIFY", "0")
        .env("DEVBOARD_CLOUD_URL", url)
        .env("DEVBOARD_CLOUD_KEY", "ab_live_test")
        .output()
        .unwrap()
}

/// Runs the devboard CLI and returns its stdout, failing the test when the command fails.
fn ok(home: &Path, url: &str, args: &[&str]) -> String {
    let o = dev(home, url, args);
    assert!(o.status.success(), "{args:?}: {}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).into_owned()
}

/// Starts `devboard serve --port 0` on data root `home` and returns it with its address.
fn serve(home: &Path) -> (Srv, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_devboard"))
        .args(["serve", "--port", "0"])
        .env_remove("DEVBOARD_ROLLOUTS")
        .env_remove("DEVBOARD_CLOUD_URL")
        .env("DEVBOARD_HOME", home)
        .env("DEVBOARD_NOTIFY", "0")
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();
    let port = line.split("127.0.0.1:").nth(1).unwrap().split('/').next().unwrap().to_string();
    (Srv(child), format!("http://127.0.0.1:{port}"))
}

#[test]
fn two_machines_meet_through_the_cloud_and_offline_work_waits() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a, b) = (t.path().join("cloud"), t.path().join("a"), t.path().join("b"));
    let (_srv, url) = serve(&cloud);
    ok(&a, &url, &["init", "s", "--title", "Site"]);
    ok(&a, &url, &["add", "1", "--title", "Hero", "--board", "s"]);
    assert!(ok(&a, &url, &["sync", "--board", "s"]).contains("s: sent 1 cards"));
    assert!(ok(&b, &url, &["sync", "--board", "s"]).contains("got"));
    assert!(ok(&b, &url, &["summary", "--board", "s"]).contains("Hero"));

    ok(&b, &url, &["note", "1", "nota da maquina b", "--board", "s"]);
    ok(&a, &url, &["add", "2", "--title", "Rodape", "--board", "s"]);
    let off = dev(&a, "http://127.0.0.1:9", &["sync", "--board", "s"]);
    assert!(!off.status.success());
    assert!(String::from_utf8_lossy(&off.stdout).contains("offline"));

    ok(&a, &url, &["sync", "--board", "s"]);
    ok(&b, &url, &["sync", "--board", "s"]);
    ok(&a, &url, &["sync", "--board", "s"]);
    assert!(ok(&a, &url, &["show", "1", "--board", "s", "--events", "0"]).contains("nota da maquina b"));
    assert!(ok(&b, &url, &["summary", "--board", "s"]).contains("Rodape"));
    let once = ok(&b, &url, &["show", "1", "--board", "s", "--events", "0"]);
    assert_eq!(once.matches("nota da maquina b").count(), 1, "{once}");
    ok(&b, &url, &["sync", "--board", "s"]);
    assert!(ok(&b, &url, &["sync", "--board", "s"]).contains("sent 0 cards, got 0 events"));
}

/// Runs the devboard CLI on data root `home` with no Cloud settings in the environment, failing the test when the command fails.
fn bare(home: &Path, args: &[&str]) -> String {
    let o = Command::new(env!("CARGO_BIN_EXE_devboard"))
        .args(args)
        .env_remove("DEVBOARD_ROLLOUTS")
        .env_remove("DEVBOARD_CLOUD_BOARDS")
        .env_remove("DEVBOARD_CLOUD_URL")
        .env_remove("DEVBOARD_CLOUD_KEY")
        .env("DEVBOARD_HOME", home)
        .env("DEVBOARD_NOTIFY", "0")
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).into_owned()
}

#[test]
fn status_counts_what_waits_offline_and_flags_replace_the_environment() {
    let t = tempfile::tempdir().unwrap();
    let (cloud, a) = (t.path().join("cloud"), t.path().join("a"));
    let (_srv, url) = serve(&cloud);
    bare(&a, &["init", "s", "--title", "Site"]);
    bare(&a, &["add", "1", "--title", "Hero", "--board", "s"]);
    bare(&a, &["note", "1", "offline", "--board", "s"]);
    assert!(bare(&a, &["sync", "--board", "s", "--status"]).contains("s: 2 events pending"));
    let off = dev(&a, "http://127.0.0.1:9", &["sync", "--board", "s"]);
    assert!(!off.status.success());
    assert!(bare(&a, &["sync", "--board", "s", "--status"]).contains("s: 2 events pending"));
    assert!(bare(&a, &["sync", "--board", "s", "--cloud", &url, "--key", "ab_live_test"]).contains("s: sent 1 cards"));
    assert!(bare(&a, &["sync", "--board", "s", "--status"]).contains("s: 0 events pending"), "received events are not pending");
    let none = Command::new(env!("CARGO_BIN_EXE_devboard")).args(["sync", "--board", "s"]).env_remove("DEVBOARD_CLOUD_URL").env_remove("DEVBOARD_CLOUD_KEY").env("DEVBOARD_HOME", &a).output().unwrap();
    assert!(String::from_utf8_lossy(&none.stderr).contains("--cloud and --key"));
}
