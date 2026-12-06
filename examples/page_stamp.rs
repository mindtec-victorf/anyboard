use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

/// Returns the stamp of the page sources under `root`: the SHA-256, in lowercase hex, of page/Cargo.toml, page/Cargo.lock, page/agent-icons.json and every `.rs` file under page/src in byte order of its path, each written as its slash path, a newline and its text with carriage returns removed. The committed `skills/devboard/web/pkg/source.sha` holds this stamp plus a newline.
pub fn stamp(root: &Path) -> String {
    let mut files: Vec<String> = vec!["page/Cargo.toml".into(), "page/Cargo.lock".into(), "page/agent-icons.json".into()];
    let mut rs = Vec::new();
    collect_rs(&root.join("page/src"), "page/src", &mut rs);
    rs.sort();
    files.extend(rs);
    let mut h = Sha256::new();
    for f in &files {
        let text = std::fs::read(root.join(f)).unwrap_or_else(|e| panic!("{f}: {e}"));
        h.update(f.as_bytes());
        h.update(b"\n");
        h.update(text.iter().copied().filter(|&b| b != b'\r').collect::<Vec<u8>>());
    }
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// Appends the slash path (prefixed by `rel`) of every `.rs` file under `dir`, recursively, to `out`.
fn collect_rs(dir: &Path, rel: &str, out: &mut Vec<String>) {
    for entry in std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())).flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let path: PathBuf = entry.path();
        if path.is_dir() {
            collect_rs(&path, &format!("{rel}/{name}"), out);
        } else if name.ends_with(".rs") {
            out.push(format!("{rel}/{name}"));
        }
    }
}

/// Prints the stamp of the page sources of this repository followed by a newline.
#[allow(dead_code)]
fn main() {
    println!("{}", stamp(Path::new(env!("CARGO_MANIFEST_DIR"))));
}
