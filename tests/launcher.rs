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

/// Runs `prog` with `args` (DEVBOARD_WSL=native unless `envs` says otherwise, so a WSL machine keeps the Linux binary), the extra environment `envs` and `stdin` as input, and returns (stdout, stderr, exit code).
fn run(prog: &str, args: &[&str], envs: &[(&str, &str)], stdin: &str) -> (String, String, i32) {
    let mut c = Command::new(prog);
    c.args(args).env_remove("DEVBOARD_BINARY").env_remove("DEVBOARD_SESSION").env_remove("CLAUDE_PLUGIN_DATA").env_remove("DEVBOARD_HOME").env("DEVBOARD_WSL", "native");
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

/// Checks that `devboard`, found in a PATH that has the plugin's `bin` folder as Claude Code sets it, runs the launcher with its arguments, and that the commands it teaches are as short.
#[test]
fn the_plugin_bin_folder_makes_devboard_a_command() {
    let w = tempfile::tempdir().unwrap();
    let path = format!("{}:{}", std::env::var("PATH").unwrap(), root().join("bin").display());
    let envs = [("PATH", path.as_str()), ("DEVBOARD_BINARY", BIN), ("DEVBOARD_HOME", w.path().to_str().unwrap())];
    let sh = |cmd: &str| run("bash", &["-c", cmd], &envs, "");
    let (out, err, code) = sh("\"$(type -ap devboard | tail -1)\" version");
    assert_eq!((out, code), (format!("devboard {}", env!("CARGO_PKG_VERSION")), 0), "{err}");
    let (out, err, code) = sh("d=$(type -ap devboard | tail -1); \"$d\" init p --title P >/dev/null && \"$d\" where --board p");
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("Go to (devboard ...)"), "{out}");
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

    let blank = w.join("blank-launcher");
    launcher_with_sha(&blank, "");
    let cache_blank = w.join("cache-blank");
    let (_, err, code) = run("bash", &[blank.to_str().unwrap(), "version"], &[("DEVBOARD_RELEASES", &url), ("CLAUDE_PLUGIN_DATA", cache_blank.to_str().unwrap())], "");
    assert_ne!(code, 0, "a missing hash must refuse");
    assert!(err.contains("has no checksum for") && err.contains("nothing was downloaded"), "{err}");
    assert!(!cache_blank.exists(), "nothing may be downloaded without a hash");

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

/// Writes an executable shell script `body` at `to`.
fn script(to: &Path, body: &str) {
    std::fs::create_dir_all(to.parent().unwrap()).unwrap();
    std::fs::write(to, format!("#!/bin/sh\n{body}\n")).unwrap();
    Command::new("chmod").args(["+x", to.to_str().unwrap()]).status().unwrap();
}

/// Returns the PATH of this process without the folders that hold a `cmd.exe`, as on a WSL with interop turned off.
fn path_without_cmd() -> String {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let dirs: Vec<PathBuf> = std::env::split_paths(&path).filter(|d| !d.join("cmd.exe").exists()).collect();
    std::env::join_paths(dirs).unwrap().to_string_lossy().into_owned()
}

/// Builds a fake Windows side under `w`: a `cmd.exe` that prints the folder `w/win` (with the CRLF of Windows), a `wslpath` that prints its argument, and a `devboard-<version>.exe` in `w/win/.devboard/bin` that prints `windows`, its WSLENV, its DEVBOARD_WSL_DISTRO and its DEVBOARD_HOME. Returns the PATH with the fake tools first.
fn fake_windows(w: &Path) -> String {
    let win = w.join("win");
    script(&win.join(format!(".devboard/bin/devboard-{}.exe", pinned())), "echo \"windows WSLENV=$WSLENV DISTRO=${DEVBOARD_WSL_DISTRO:-} HOME=${DEVBOARD_HOME:-}\"");
    let fakebin = w.join("fakebin");
    script(&fakebin.join("cmd.exe"), &format!("printf '%s\\r\\n' '{}'", win.display()));
    script(&fakebin.join("wslpath"), "[ \"$1\" = -u ] && shift; echo \"$1\"");
    format!("{}:{}", fakebin.display(), path_without_cmd())
}

/// Puts a copy of the devboard binary where the launcher keeps the Linux binary (`<w>/data/devboard-<version>`) and returns that folder, for CLAUDE_PLUGIN_DATA.
fn linux_binary(w: &Path) -> String {
    let data = w.join("data");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::copy(BIN, data.join(format!("devboard-{}", pinned()))).unwrap();
    data.to_string_lossy().into_owned()
}

/// Checks that on WSL (WSL_DISTRO_NAME set, a cmd.exe on the PATH) the launcher runs the Windows binary in `<USERPROFILE>/.devboard/bin`, caches the Windows home folder, and hands DEVBOARD_WSL_DISTRO across through WSLENV without DEVBOARD_HOME; the Python entry point takes the same road.
#[test]
fn wsl_runs_the_windows_binary() {
    let w = tempfile::tempdir().unwrap();
    let w = w.path();
    let path = fake_windows(w);
    let cache = w.join("cache");
    let data = linux_binary(w);
    let home = w.join("home");
    let envs = [
        ("PATH", path.as_str()),
        ("WSL_DISTRO_NAME", "Ubuntu"),
        ("DEVBOARD_WSL", ""),
        ("WSLENV", "WT_SESSION"),
        ("XDG_CACHE_HOME", cache.to_str().unwrap()),
        ("HOME", home.to_str().unwrap()),
        ("CLAUDE_PLUGIN_DATA", data.as_str()),
    ];
    let launcher = root().join("scripts/devboard");
    let (out, err, code) = run("bash", &[launcher.to_str().unwrap(), "version"], &envs, "");
    assert_eq!(code, 0, "{err}");
    assert!(out.starts_with("windows "), "the launcher must run the Windows binary: {out} {err}");
    assert!(out.contains("DISTRO=Ubuntu"), "{out}");
    let wslenv = out.split(' ').find_map(|p| p.strip_prefix("WSLENV=")).unwrap_or_default();
    let names: Vec<&str> = wslenv.split(':').map(|v| v.split('/').next().unwrap()).collect();
    assert!(names.contains(&"DEVBOARD_WSL_DISTRO") && names.contains(&"WT_SESSION"), "{wslenv}");
    assert!(!names.contains(&"DEVBOARD_HOME"), "DEVBOARD_HOME must not cross to Windows: {wslenv}");
    let cached = std::fs::read_to_string(cache.join("devboard/winhome")).unwrap_or_default();
    assert_eq!(cached.trim_end(), w.join("win").to_str().unwrap(), "the Windows home folder is cached");

    let shim = root().join("skills/devboard/scripts/devboard.py");
    let (out, err, code) = run("python3", &[shim.to_str().unwrap(), "version"], &envs, "");
    assert_eq!(code, 0, "{err}");
    assert!(out.starts_with("windows "), "the Python entry point leaves the choice to the launcher: {out} {err}");
}

/// Checks that on WSL without interop (no cmd.exe on the PATH) the launcher keeps the Linux binary and says so in one line on stderr.
#[test]
fn wsl_without_interop_keeps_the_linux_binary() {
    let w = tempfile::tempdir().unwrap();
    let w = w.path();
    let path = path_without_cmd();
    let cache = w.join("cache");
    let data = linux_binary(w);
    let launcher = root().join("scripts/devboard");
    let (out, err, code) = run(
        "bash",
        &[launcher.to_str().unwrap(), "version"],
        &[("PATH", &path), ("WSL_DISTRO_NAME", "Ubuntu"), ("DEVBOARD_WSL", ""), ("XDG_CACHE_HOME", cache.to_str().unwrap()), ("CLAUDE_PLUGIN_DATA", &data)],
        "",
    );
    assert_eq!((out.as_str(), code), (format!("devboard {}", env!("CARGO_PKG_VERSION")).as_str(), 0), "{err}");
    assert!(err.lines().any(|l| l == "devboard: WSL without interop; using the data of Linux"), "{err}");
}

/// Checks that DEVBOARD_WSL=native keeps the Linux binary on WSL even with the Windows side reachable, without any warning.
#[test]
fn devboard_wsl_native_keeps_the_linux_binary() {
    let w = tempfile::tempdir().unwrap();
    let w = w.path();
    let path = fake_windows(w);
    let cache = w.join("cache");
    let data = linux_binary(w);
    let launcher = root().join("scripts/devboard");
    let (out, err, code) = run(
        "bash",
        &[launcher.to_str().unwrap(), "version"],
        &[("PATH", &path), ("WSL_DISTRO_NAME", "Ubuntu"), ("DEVBOARD_WSL", "native"), ("XDG_CACHE_HOME", cache.to_str().unwrap()), ("CLAUDE_PLUGIN_DATA", &data)],
        "",
    );
    assert_eq!((out.as_str(), code), (format!("devboard {}", env!("CARGO_PKG_VERSION")).as_str(), 0), "{err}");
    assert!(!err.contains("WSL"), "{err}");
}

/// Checks that install.sh, run in an empty HOME from this checkout, leaves an executable `anyboard` next to `devboard` that runs the launcher.
#[test]
fn install_puts_a_short_command_on_the_path() {
    let w = tempfile::tempdir().unwrap();
    let w = w.path();
    let bin = w.join("bin");
    let (src, app) = (root(), w.join("app"));
    let envs = [
        ("HOME", w.to_str().unwrap()),
        ("DEVBOARD_SRC", src.to_str().unwrap()),
        ("DEVBOARD_INSTALL_DIR", app.to_str().unwrap()),
        ("DEVBOARD_BIN", bin.to_str().unwrap()),
        ("DEVBOARD_BINARY", BIN),
    ];
    let (_, err, code) = run("sh", &[src.join("install.sh").to_str().unwrap()], &envs, "");
    assert_eq!(code, 0, "{err}");
    let short = bin.join("anyboard");
    assert!(short.is_file(), "no anyboard command in {}", bin.display());
    let (out, err, code) = run(short.to_str().unwrap(), &["version"], &envs, "");
    assert_eq!((out.as_str(), code), (format!("devboard {}", env!("CARGO_PKG_VERSION")).as_str(), 0), "{err}");
}

/// Checks DEVBOARD_HOME and DEVBOARD_BINARY on WSL with the Windows side reachable: DEVBOARD_BINARY is run as is; a Linux DEVBOARD_HOME keeps the Linux binary and warns once that the data was not moved to Windows (with the copy command), through the launcher and the Python entry point; a DEVBOARD_HOME under /mnt/<drive> goes to the Windows binary and crosses with WSLENV's `/p`.
#[test]
fn wsl_keeps_the_data_named_by_devboard_home_or_binary() {
    let w = tempfile::tempdir().unwrap();
    let w = w.path();
    let path = fake_windows(w);
    let data = linux_binary(w);
    let crate_version = format!("devboard {}", env!("CARGO_PKG_VERSION"));
    let launcher = root().join("scripts/devboard");
    let launcher = launcher.to_str().unwrap();
    let shim = root().join("skills/devboard/scripts/devboard.py");
    let shim = shim.to_str().unwrap();
    let cache = w.join("cache");
    let base = [("PATH", path.as_str()), ("WSL_DISTRO_NAME", "Ubuntu"), ("DEVBOARD_WSL", ""), ("XDG_CACHE_HOME", cache.to_str().unwrap()), ("CLAUDE_PLUGIN_DATA", data.as_str())];
    let with = |extra: (&'static str, &str)| -> Vec<(&str, String)> {
        base.iter().map(|(k, v)| (*k, v.to_string())).chain([(extra.0, extra.1.to_string())]).collect()
    };
    let call = |prog: &str, script: &str, envs: &[(&str, String)]| {
        let e: Vec<(&str, &str)> = envs.iter().map(|(k, v)| (*k, v.as_str())).collect();
        run(prog, &[script, "version"], &e, "")
    };

    let (out, err, code) = call("bash", launcher, &with(("DEVBOARD_BINARY", BIN)));
    assert_eq!((out.as_str(), code), (crate_version.as_str(), 0), "DEVBOARD_BINARY wins: {err}");
    let (out, err, code) = call("python3", shim, &with(("DEVBOARD_BINARY", BIN)));
    assert_eq!((out.as_str(), code), (crate_version.as_str(), 0), "DEVBOARD_BINARY wins in the Python entry point: {err}");

    let linux_home = w.join("francis/state/devboard");
    let envs = with(("DEVBOARD_HOME", linux_home.to_str().unwrap()));
    let (out, err, code) = call("bash", launcher, &envs);
    assert_eq!((out.as_str(), code), (crate_version.as_str(), 0), "a Linux DEVBOARD_HOME keeps the Linux binary: {err}");
    assert_eq!(err.lines().filter(|l| l.contains("has not moved to Windows yet")).count(), 1, "{err}");
    assert!(err.contains("cp -r") && err.contains(linux_home.to_str().unwrap()), "the warning carries the copy command: {err}");
    let (out, err, code) = call("python3", shim, &envs);
    assert_eq!((out.as_str(), code), (crate_version.as_str(), 0), "{err}");
    assert!(!err.contains("has not moved to Windows yet"), "the warning comes once: {err}");

    let (out, err, code) = call("bash", launcher, &with(("DEVBOARD_HOME", "/mnt/c/Users/Ana/boards")));
    assert_eq!(code, 0, "{err}");
    assert!(out.starts_with("windows ") && out.contains("HOME=/mnt/c/Users/Ana/boards"), "a Windows DEVBOARD_HOME goes to the Windows binary: {out}");
    let wslenv = out.split(' ').find_map(|p| p.strip_prefix("WSLENV=")).unwrap_or_default();
    assert!(wslenv.split(':').any(|v| v == "DEVBOARD_HOME/p"), "{wslenv}");
}

/// Checks which binary the launcher runs, under plain `sh`, for each DEVBOARD_BINARY: the version of the launcher when the variable names another version the plugin downloaded, with or without CLAUDE_PLUGIN_DATA; the one of the variable when it names the launcher's own version or a path outside the plugin's data folder. The variable of an older version does not reach the binary, so the hook writes the right one.
#[test]
fn a_binary_of_an_older_plugin_gives_way_to_the_launcher_version() {
    let w = tempfile::tempdir().unwrap();
    let data = w.path().join("plugins/data/devboard-market");
    let say = "echo \"$0 ${DEVBOARD_BINARY:-none}\"";
    let (old, own, chosen) = (data.join("devboard-1.0.0"), data.join(format!("devboard-{}", pinned())), w.path().join("bin/devboard-1.0.0"));
    for p in [&old, &own, &chosen] {
        script(p, say);
    }
    let launcher = root().join("scripts/devboard");
    let runs = |binary: &Path, envs: &[(&str, &str)]| {
        let mut all = vec![("DEVBOARD_BINARY", binary.to_str().unwrap())];
        all.extend(envs);
        run("sh", &[launcher.to_str().unwrap(), "version"], &all, "").0
    };
    let fresh = format!("{} none", own.display());
    assert_eq!(runs(&old, &[]), fresh);
    assert_eq!(runs(&old, &[("CLAUDE_PLUGIN_DATA", data.to_str().unwrap())]), fresh);
    assert_eq!(runs(&own, &[]), format!("{0} {0}", own.display()));
    assert_eq!(runs(&chosen, &[]), format!("{0} {0}", chosen.display()));
}

/// Puts in place of the Windows binary of `fake_windows` one that counts its starts in `w/tries` and, in the first `FAIL` of them, ends as WSL does when it cannot start a Windows program; in the others it adds its arguments to `w/ran`, and its input too for `text`, prints its session and agent, warns on stderr and ends with `CODE`. Returns a function that runs `<launcher> <args>` under `sh` with that Windows side, extra environment and input, `joined` sending stderr to stdout, and gives what `run` returns plus how many times the binary started and what `ran` holds.
fn flaky_windows(w: &Path) -> impl Fn(&[&str], &[(&str, &str)], &str, bool) -> (String, String, i32, usize, String) {
    let path = fake_windows(w);
    let (tries, ran) = (w.join("tries"), w.join("ran"));
    script(
        &w.join(format!("win/.devboard/bin/devboard-{}.exe", pinned())),
        &format!(
            "echo x >> '{tries}'\nif [ \"$(wc -l < '{tries}')\" -le \"${{FAIL:-0}}\" ]; then echo '<3>WSL (1 - ) ERROR: UtilAcceptVsock:271: accept4 failed 110' >&2; exit 1; fi\necho \"$*\" >> '{ran}'\nif [ \"$1\" = text ]; then cat >> '{ran}'; fi\necho \"session=${{DEVBOARD_SESSION:-}} agent=${{DEVBOARD_AGENT:-}}\"\necho warned >&2\necho last\nexit \"${{CODE:-0}}\"",
            tries = tries.display(),
            ran = ran.display()
        ),
    );
    let cache = w.join("cache").to_string_lossy().into_owned();
    move |args, envs, stdin, joined| {
        let _ = (std::fs::remove_file(&tries), std::fs::remove_file(&ran));
        let launcher = root().join("scripts/devboard");
        let line = if joined { "exec sh \"$0\" \"$@\" 2>&1" } else { "exec sh \"$0\" \"$@\"" };
        let all: Vec<&str> = ["-c", line, launcher.to_str().unwrap()].into_iter().chain(args.iter().copied()).collect();
        let base = [("PATH", path.as_str()), ("WSL_DISTRO_NAME", "Ubuntu"), ("DEVBOARD_WSL", ""), ("XDG_CACHE_HOME", cache.as_str()), ("DEVBOARD_AGENT", ""), ("CLAUDE_CODE_SESSION_ID", "")];
        let envs: Vec<(&str, &str)> = base.into_iter().chain(envs.iter().copied()).collect();
        let (out, err, code) = run("sh", &all, &envs, stdin);
        let read = |p: &Path| std::fs::read_to_string(p).unwrap_or_default();
        (out, err, code, read(&tries).lines().count(), read(&ran))
    }
}

/// Checks that on WSL a command whose Windows binary did not start runs again and writes once, with the same input, output, order and exit code; that an error of the command itself is not repeated; that three failures end with an error; and that a hook or a command that keeps running gets no second try.
#[test]
fn wsl_repeats_a_command_only_when_windows_did_not_start_it() {
    let w = tempfile::tempdir().unwrap();
    let call = flaky_windows(w.path());
    let (out, err, code, tries, ran) = call(&["note", "1", "two words"], &[("FAIL", "1")], "", false);
    assert_eq!((out.as_str(), err.as_str(), code, tries, ran.as_str()), ("session= agent=\nlast", "warned\n", 0, 2, "note 1 two words\n"));
    let (_, err, code, tries, ran) = call(&["text", "1", "--set", "-"], &[("FAIL", "1")], "a line\nanother\n", false);
    assert_eq!((code, tries, ran.as_str()), (0, 2, "text 1 --set -\na line\nanother\n"), "{err}");
    let (out, _, code, tries, _) = call(&["note", "1", "x"], &[("FAIL", "1"), ("CODE", "3")], "", true);
    assert_eq!((out.as_str(), code, tries), ("session= agent=\nwarned\nlast", 3, 2), "one stream keeps its order");
    let (_, err, code, tries, _) = call(&["note", "1", "x"], &[("CODE", "2")], "", false);
    assert_eq!((err.as_str(), code, tries), ("warned\n", 2, 1), "an error of the command is not repeated");
    let (out, err, code, tries, ran) = call(&["note", "1", "x"], &[("FAIL", "9")], "", false);
    assert!(out.is_empty() && err.contains("after 3 tries") && code == 1 && tries == 3 && ran.is_empty(), "{out} {err} {code} {tries}");
    for direct in [&["hook"][..], &["watch"][..], &["--board", "p", "serve"][..], &["inbox", "--watch"][..]] {
        let (_, _, code, tries, _) = call(direct, &[("FAIL", "9")], "", false);
        assert_eq!((code, tries), (1, 1), "{direct:?}");
    }
}

/// Checks that on WSL the Windows binary gets the session of Claude Code and the agent name the hook gives it when nobody set them, that a name the person gave wins, and that the hook gets neither.
#[test]
fn wsl_hands_the_session_and_the_agent_to_windows() {
    let w = tempfile::tempdir().unwrap();
    let call = flaky_windows(w.path());
    let id = ("CLAUDE_CODE_SESSION_ID", "0f3a9c1e-77b2-4d1a");
    let says = |args: &[&str], envs: &[(&str, &str)]| call(args, envs, "", false).0;
    assert_eq!(says(&["where"], &[id]), "session=0f3a9c1e-77b2-4d1a agent=claude-0f3a9c1e\nlast");
    assert_eq!(says(&["where"], &[id, ("DEVBOARD_AGENT", "ana")]), "session=0f3a9c1e-77b2-4d1a agent=ana\nlast");
    assert_eq!(says(&["where"], &[id, ("DEVBOARD_SESSION", "s1")]), "session=s1 agent=claude-s1\nlast");
    assert_eq!(says(&["hook"], &[id]), "session= agent=\nlast");
}
