#[path = "page_stamp.rs"]
mod page_stamp;

use std::path::Path;
use std::process::Command;

/// Runs `program` with `args` in `dir` and exits with its code when it fails or cannot start.
fn run(dir: &Path, program: &str, args: &[&str]) {
    let status = Command::new(program).args(args).current_dir(dir).status().unwrap_or_else(|e| {
        eprintln!("{program}: {e}");
        std::process::exit(1)
    });
    if !status.success() {
        std::process::exit(status.code().unwrap_or(1));
    }
}

/// Rebuilds the page in skills/devboard/web/pkg from page/: compiles page/ to wasm32-unknown-unknown in release, runs wasm-bindgen (web target, weak refs, no TypeScript, no name or producers section) into page.js and page_bg.wasm, drops the lines of page.js that start with `//`, writes the source stamp to source.sha and prints the size of the wasm file. Needs the wasm32-unknown-unknown target and wasm-bindgen-cli 0.2.130; stops with the exit code of the first step that fails.
fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let out = root.join("skills/devboard/web/pkg");
    run(root, "cargo", &["build", "--manifest-path", "page/Cargo.toml", "--release", "--target", "wasm32-unknown-unknown"]);
    let out_s = out.to_string_lossy().into_owned();
    run(root, "wasm-bindgen", &["--target", "web", "--weak-refs", "--no-typescript", "--remove-name-section", "--remove-producers-section", "--out-dir", &out_s, "--out-name", "page", "page/target/wasm32-unknown-unknown/release/page.wasm"]);
    let js = out.join("page.js");
    let text = std::fs::read_to_string(&js).expect("page.js");
    let kept: String = text.split_inclusive('\n').filter(|l| !l.trim_start().starts_with("//")).collect();
    std::fs::write(&js, kept).expect("page.js");
    std::fs::write(out.join("source.sha"), page_stamp::stamp(root) + "\n").expect("source.sha");
    let size = std::fs::metadata(out.join("page_bg.wasm")).map(|m| m.len()).unwrap_or(0);
    println!("page built: {} KiB wasm", size / 1024);
}
