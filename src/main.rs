use devboard::cli::{args, commands};
use std::io::Write;

/// Parses the command line (help exits 0, usage errors exit 2) and runs the command on a thread with a 32 MiB stack; an error is printed to stderr as `error: …` or `conflict: …` and becomes the exit code (1 findings, 2 errors, 3 conflicts).
fn main() {
    let run = || {
        let cli = args::parse();
        if let Err(e) = commands::run(cli) {
            let msg = e.render();
            if !msg.is_empty() {
                let _ = writeln!(std::io::stderr(), "{msg}");
            }
            std::process::exit(e.exit_code());
        }
    };
    let done = std::thread::Builder::new().stack_size(32 << 20).spawn(run).map(|t| t.join());
    if !matches!(done, Ok(Ok(()))) {
        std::process::exit(101);
    }
}
