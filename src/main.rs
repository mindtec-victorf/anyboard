use devboard::cli::{args, commands};
use std::io::Write;

/// Parses the command line (help exits 0, usage errors exit 2) and runs the command on a thread with a stack of `args::STACK` bytes (in a debug build the clap commands take 2.1 MiB to build, more than the 1 MiB Windows gives the main thread); after a command that succeeds, other than `hook`, `hint`, `sync` and `logout`, the data folder is marked as of the person (see `server::mark_used`) and what waits on a synced board is handed to the one sender of the data folder without waiting for the network (see `sync::nudge`). An error is printed to stderr as `error: …` or `conflict: …` and becomes the exit code (1 findings, 2 errors, 3 conflicts).
fn main() {
    let run = || {
        let cli = args::parse();
        let nudges = !matches!(cli.cmd, args::Cmd::Hook { .. } | args::Cmd::Hint { .. } | args::Cmd::Sync { .. } | args::Cmd::Logout { .. });
        if let Err(e) = commands::run(cli) {
            let msg = devboard::cli::fmt::error_text(&e);
            if !msg.is_empty() {
                let _ = writeln!(std::io::stderr(), "{msg}");
            }
            std::process::exit(e.exit_code());
        }
        if nudges {
            devboard::server::mark_used(&devboard::store::db::home());
            devboard::sync::nudge(&devboard::store::db::home());
        }
    };
    let done = std::thread::Builder::new().stack_size(args::STACK).spawn(run).map(|t| t.join());
    if !matches!(done, Ok(Ok(()))) {
        std::process::exit(101);
    }
}
