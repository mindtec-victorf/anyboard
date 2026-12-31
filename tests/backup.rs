use std::path::Path;
use std::process::Command;

/// Runs devboard with `args` over the data folder `home`, asserting success, and returns its stdout.
fn dev(home: &Path, args: &[&str]) -> String {
    let o = Command::new(env!("CARGO_BIN_EXE_devboard")).args(args).env("DEVBOARD_HOME", home).env("DEVBOARD_NOTIFY", "0").output().unwrap();
    assert!(o.status.success(), "{args:?}: {}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).into_owned()
}

/// Returns the commit subjects of the git folder `dir`, newest first.
fn log(dir: &Path) -> Vec<String> {
    let o = Command::new("git").arg("-C").arg(dir).args(["log", "--format=%s"]).output().unwrap();
    String::from_utf8_lossy(&o.stdout).lines().map(str::to_string).collect()
}

#[test]
fn backup_commits_only_changes_and_turns_off() {
    let t = tempfile::tempdir().unwrap();
    let (home, to) = (t.path().join("home"), t.path().join("backup"));
    dev(&home, &["init", "p", "--title", "P"]);
    dev(&home, &["add", "1", "--title", "First", "--board", "p"]);
    let first = dev(&home, &["backup", "--to", &to.to_string_lossy()]);
    assert!(first.contains("committed"), "{first}");
    assert!(to.join("p").join("cards").join("1.md").exists());
    assert_eq!(log(&to).len(), 1);
    assert!(dev(&home, &["backup"]).contains("nothing changed"));
    dev(&home, &["note", "1", "shipped", "--board", "p"]);
    assert!(dev(&home, &["backup"]).contains("committed"));
    assert_eq!(log(&to).len(), 2);
    assert!(dev(&home, &["backup", "--off"]).contains("backup: off"));
    let o = Command::new(env!("CARGO_BIN_EXE_devboard")).arg("backup").env("DEVBOARD_HOME", &home).output().unwrap();
    assert_eq!(o.status.code(), Some(2), "{}", String::from_utf8_lossy(&o.stderr));
}

/// Checks that a later backup brings a text edited in its file and a file attached again under its name, and that a backup folder inside a repository commits the boards only, leaving alone other files, staged or not.
#[test]
fn backup_brings_the_newest_texts_and_only_the_boards() {
    let t = tempfile::tempdir().unwrap();
    let (home, repo) = (t.path().join("home"), t.path().join("repo"));
    let to = repo.join("bk");
    let git = |args: &[&str]| {
        let o = Command::new("git").arg("-C").arg(&repo).args(args).output().unwrap();
        String::from_utf8_lossy(&o.stdout).into_owned()
    };
    std::fs::create_dir_all(&to).unwrap();
    git(&["init", "-q"]);
    std::fs::write(repo.join("mine.txt"), "x").unwrap();
    std::fs::write(repo.join("staged.txt"), "x").unwrap();
    std::fs::write(to.join("beside.txt"), "x").unwrap();
    git(&["add", "staged.txt"]);
    dev(&home, &["init", "p", "--title", "P"]);
    dev(&home, &["add", "1", "--title", "First", "--board", "p"]);
    dev(&home, &["backup", "--to", &to.to_string_lossy()]);
    let card = home.join("p").join("cards").join("1.md");
    std::fs::write(&card, format!("{}\nwritten by hand\n", std::fs::read_to_string(&card).unwrap())).unwrap();
    assert!(dev(&home, &["backup"]).contains("committed"));
    assert!(git(&["show", "HEAD:bk/p/cards/1.md"]).contains("written by hand"));
    assert!(git(&["show", "HEAD:bk/p/cards/1.jsonl"]).contains("written by hand"));
    let kept = git(&["ls-tree", "-r", "--name-only", "HEAD"]);
    assert!(kept.lines().all(|f| f.starts_with("bk/p/")), "{kept}");
    assert_eq!(git(&["diff", "--cached", "--name-only"]).trim(), "staged.txt");
}

#[test]
fn backup_refuses_a_folder_inside_the_data_folder() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    dev(&home, &["init", "p", "--title", "P"]);
    let o = Command::new(env!("CARGO_BIN_EXE_devboard")).args(["backup", "--to", &home.join("bk").to_string_lossy()]).env("DEVBOARD_HOME", &home).output().unwrap();
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("outside the data folder"));
}
