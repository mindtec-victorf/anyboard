#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const BIN: &str = env!("CARGO_BIN_EXE_devboard");

/// Returns the repository root.
fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// Returns the version pinned in scripts/devboard (its `VERSION=` line).
fn pinned() -> String {
    let text = std::fs::read_to_string(root().join("scripts/devboard")).unwrap();
    text.lines().find_map(|l| l.strip_prefix("VERSION=")).unwrap().trim().to_string()
}

/// Runs `prog` with `args`, the extra environment `envs` and `stdin` as input, and returns (stdout, stderr, exit code).
fn run(prog: &str, args: &[&str], envs: &[(&str, &str)], stdin: &str) -> (String, String, i32) {
    let mut c = Command::new(prog);
    c.args(args).env_remove("DEVBOARD_BINARY").env_remove("DEVBOARD_SESSION").env_remove("CLAUDE_PLUGIN_DATA");
    for (k, v) in envs {
        c.env(k, v);
    }
    let mut child = c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    std::io::Write::write_all(&mut child.stdin.take().unwrap(), stdin.as_bytes()).unwrap();
    let o = child.wait_with_output().unwrap();
    (String::from_utf8_lossy(&o.stdout).trim_end().to_string(), String::from_utf8_lossy(&o.stderr).into_owned(), o.status.code().unwrap_or(-1))
}

/// Returns the Rust target triple the launcher downloads for this machine.
fn target() -> String {
    let os = if cfg!(target_os = "macos") { "apple-darwin" } else { "unknown-linux-musl" };
    let arch = if cfg!(target_arch = "x86_64") { "x86_64" } else { "aarch64" };
    format!("{arch}-{os}")
}

/// Writes a copy of scripts/devboard at `to` whose checksum for this machine's target is `sha`.
fn launcher_with_sha(to: &Path, sha: &str) {
    let var = format!("SHA256_{}=", target().replace('-', "_"));
    let text = std::fs::read_to_string(root().join("scripts/devboard")).unwrap();
    let out: Vec<String> = text.lines().map(|l| if l.starts_with(&var) { format!("{var}{sha}") } else { l.to_string() }).collect();
    std::fs::write(to, out.join("\n") + "\n").unwrap();
}

/// Returns whether `dir` holds the cached binary of `version` (with or without `.exe`).
fn cached(dir: &Path, version: &str) -> bool {
    [format!("devboard-{version}"), format!("devboard-{version}.exe")].iter().any(|n| dir.join(n).is_file())
}

/// Checks the plugin launcher and the Python entry point: help and version through DEVBOARD_BINARY, the shim's error passthrough, a refused download on a wrong checksum (nothing cached), a verified download that is cached and run, the hook downloading in the background while printing nothing, and the shim preferring a cached binary over bash.
#[test]
fn launcher_downloads_verifies_and_runs_the_binary() {
    let w = tempfile::tempdir().unwrap();
    let w = w.path();
    let launcher = root().join("scripts/devboard");
    let launcher = launcher.to_str().unwrap();
    let shim = root().join("skills/devboard/scripts/devboard.py");
    let shim = shim.to_str().unwrap();
    let crate_version = format!("devboard {}", env!("CARGO_PKG_VERSION"));
    let version = pinned();

    let (out, _, code) = run("bash", &[launcher, "--help"], &[("DEVBOARD_BINARY", BIN)], "");
    assert_eq!(code, 0);
    assert!(out.contains("devboard — local project board"), "{out}");

    let h1 = w.join("h1");
    let (_, err, code) = run("python3", &[shim, "summary", "--board", "x"], &[("DEVBOARD_HOME", h1.to_str().unwrap()), ("DEVBOARD_BINARY", BIN)], "");
    assert_ne!(code, 0);
    assert!(err.contains("board \"x\" not found"), "{err}");

    assert_eq!(run("bash", &[launcher, "version"], &[("DEVBOARD_BINARY", BIN)], "").0, crate_version);

    let releases = w.join("releases");
    std::fs::create_dir_all(releases.join(format!("v{version}"))).unwrap();
    std::fs::copy(BIN, releases.join(format!("v{version}/devboard-{version}-{}", target()))).unwrap();
    let url = format!("file://{}", releases.display());
    let good = run("sha256sum", &[BIN], &[], "").0.split(' ').next().unwrap().to_string();

    let bad = w.join("bad-launcher");
    launcher_with_sha(&bad, &"0".repeat(64));
    let cache_bad = w.join("cache-bad");
    let (_, err, code) = run("bash", &[bad.to_str().unwrap(), "version"], &[("DEVBOARD_RELEASES", &url), ("CLAUDE_PLUGIN_DATA", cache_bad.to_str().unwrap())], "");
    assert_ne!(code, 0, "a wrong hash must refuse");
    assert!(err.contains("checksum"), "{err}");
    assert!(std::fs::read_dir(&cache_bad).map_or(true, |mut d| d.next().is_none()), "nothing may be cached after a wrong hash");

    let good_launcher = w.join("good-launcher");
    launcher_with_sha(&good_launcher, &good);
    let cache = w.join("cache");
    let (out, err, code) = run("bash", &[good_launcher.to_str().unwrap(), "version"], &[("DEVBOARD_RELEASES", &url), ("CLAUDE_PLUGIN_DATA", cache.to_str().unwrap())], "");
    assert_eq!((out.as_str(), code), (crate_version.as_str(), 0), "{err}");
    assert!(cached(&cache, &version), "binary not cached");

    let cache2 = w.join("cache2");
    let (out, _, code) = run(
        "bash",
        &[good_launcher.to_str().unwrap(), "hook"],
        &[("DEVBOARD_RELEASES", &url), ("CLAUDE_PLUGIN_DATA", cache2.to_str().unwrap())],
        r#"{"hook_event_name": "SessionStart", "cwd": "/"}"#,
    );
    assert_eq!((out.as_str(), code), ("", 0), "the hook with no binary exits 0 and prints nothing");
    let mut tries = 0;
    while !cached(&cache2, &version) && tries < 100 {
        std::thread::sleep(std::time::Duration::from_millis(100));
        tries += 1;
    }
    assert!(cached(&cache2, &version), "the hook must download the binary in the background");

    let fakebin = w.join("fakebin");
    std::fs::create_dir_all(&fakebin).unwrap();
    std::fs::write(fakebin.join("bash"), "#!/bin/sh\nexit 99\n").unwrap();
    Command::new("chmod").args(["+x", fakebin.join("bash").to_str().unwrap()]).status().unwrap();
    let h2 = w.join("h2");
    std::fs::create_dir_all(h2.join("bin")).unwrap();
    std::fs::copy(BIN, h2.join(format!("bin/devboard-{version}"))).unwrap();
    let path = format!("{}:{}", fakebin.display(), std::env::var("PATH").unwrap());
    let (out, err, code) = run("python3", &[shim, "version"], &[("PATH", &path), ("DEVBOARD_HOME", h2.to_str().unwrap())], "");
    assert_eq!((out.as_str(), code), (crate_version.as_str(), 0), "the shim prefers a cached binary over bash: {err}");
}
