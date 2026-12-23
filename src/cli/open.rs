use crate::cli::fmt::out;
use crate::error::{BoardError, Result};
use crate::special::AnyBoard;
use crate::store::board::USER_BOARD;
use crate::store::db::Db;
use crate::store::home::pick;
use std::path::Path;
use std::process::{Command, Stdio};

/// The scheme of the links that open the desktop app, registered by its installer: `anyboard://<route>`.
pub const SCHEME: &str = "anyboard://";

/// Returns the window hash of a page route (`hoje`, `b/<board>/c/<card>`), `#/<route>`, or None when the route holds anything besides ASCII letters, digits, `/`, `-`, `_` and `.`.
pub fn hash_of(route: &str) -> Option<String> {
    route.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '-' | '_' | '.')).then(|| format!("#/{route}"))
}

/// Returns the page route the app was asked to open in `args` (the program name first), read only from its first argument, so a link cannot smuggle other options in: `--open <route>`, or an `anyboard://<route>` link, with the slashes a browser adds at its end removed. None when the app was started for something else; a route is not checked here (see `hash_of`).
pub fn asked(args: &[String]) -> Option<&str> {
    match args.get(1)?.as_str() {
        "--open" => args.get(2).map(String::as_str),
        a => a.strip_prefix(SCHEME).map(|r| r.trim_end_matches('/')),
    }
}

/// Returns the page route of what `devboard open` names: Today for `hoje` or `today`, and without a name when no `board` is given; else that board; a card (`<card>` of `board`, or of the board of folder `cwd`, or `<board>:<card>`) opens over its board. Fails for an unknown board or card, like the reads, and for one whose id does not fit a route (see `hash_of`).
pub fn route(db: &Db, board: Option<&str>, cwd: &Path, what: Option<&str>) -> Result<String> {
    let base = |b: &AnyBoard| if b.id() == USER_BOARD { "for-you".to_string() } else { format!("b/{}", b.id()) };
    let to = match what {
        Some("hoje" | "today") => "hoje".into(),
        None if board.is_none() => "hoje".into(),
        None => base(&pick(Some(db), board, cwd)?),
        Some(x) => {
            let (b, card) = match x.split_once(':') {
                Some((b, card)) => (crate::special::open(db, b)?, card),
                None => (pick(Some(db), board, cwd)?, x),
            };
            b.view(db, card)?;
            format!("{}/c/{card}", base(&b))
        }
    };
    match hash_of(&to) {
        Some(_) => Ok(to),
        None => Err(BoardError::Usage(format!("cannot open {to}: its id does not fit a link"))),
    }
}

/// Starts the installed desktop app on `route` (`--open <route>`) without waiting for it: an app already open brings its window forward there. Returns false when no app is found (see `notify::app`) or it does not start.
fn in_app(route: &str) -> bool {
    let Some(app) = crate::notify::app() else { return false };
    let mut c = Command::new(app);
    c.args(["--open", route]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    crate::notify::own_std_handles();
    c.spawn().is_ok()
}

/// Opens `route` for the person: in the desktop app when it is installed; else in the browser, on the page already served from data folder `home` on `port`, or, when there is none, on a page this command serves until it is stopped, which only happens in a terminal, so an agent never waits on it: elsewhere it fails and says to serve the page first (on a free port when another program uses `port`).
pub fn run(home: &Path, port: u16, route: &str) -> Result<()> {
    if in_app(route) {
        out(&format!("opened {SCHEME}{route} in the AnyBoard app\n"));
        return Ok(());
    }
    let hash = hash_of(route).unwrap_or_default();
    if crate::server::answers(home, port) {
        let url = format!("http://127.0.0.1:{port}/{hash}");
        crate::server::open_browser(&url);
        out(&format!("opened {url}\n"));
        return Ok(());
    }
    if !std::io::IsTerminal::is_terminal(&std::io::stdout()) {
        return Err(BoardError::Usage("no AnyBoard app and no page being served here: start the page with devboard serve in the background, then open again".into()));
    }
    let free = std::net::TcpListener::bind(("127.0.0.1", port)).is_ok();
    crate::server::serve(home.to_path_buf(), if free { port } else { 0 }, Some(&hash), None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::board::Board;
    use serde_json::Map;

    #[test]
    fn only_the_first_argument_asks_for_a_route() {
        let args = |a: &[&str]| std::iter::once("app").chain(a.iter().copied()).map(String::from).collect::<Vec<_>>();
        assert_eq!(asked(&args(&["--open", "b/site/c/7"])), Some("b/site/c/7"));
        assert_eq!(asked(&args(&["anyboard://hoje/", "--notice", "x"])), Some("hoje"));
        assert_eq!(asked(&args(&["--hidden", "--notice", "b/a/c/1", "T", "anyboard://hoje"])), None);
        assert_eq!((asked(&args(&["--open"])), asked(&args(&[]))), (None, None));
    }

    #[test]
    fn a_route_takes_no_script() {
        assert_eq!(hash_of("b/site/c/7").as_deref(), Some("#/b/site/c/7"));
        assert_eq!(hash_of("hoje").as_deref(), Some("#/hoje"));
        assert_eq!((hash_of("b/x';alert(1)//"), hash_of("b/a%27")), (None, None));
    }

    #[test]
    fn names_become_routes() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Db::open_rw(dir.path()).unwrap();
        let a = Board::init(&mut db, "a", "A", &[], None, dir.path()).unwrap();
        a.add(&mut db, "1", "Work", Map::new(), None, "claude", None).unwrap();
        let at = |board: Option<&str>, what: Option<&str>| route(&db, board, dir.path(), what);
        assert_eq!(at(None, None).unwrap(), "hoje");
        assert_eq!(at(Some("a"), Some("hoje")).unwrap(), "hoje");
        assert_eq!(at(Some("a"), None).unwrap(), "b/a");
        assert_eq!(at(Some("a"), Some("1")).unwrap(), "b/a/c/1");
        assert_eq!(at(None, Some("a:1")).unwrap(), "b/a/c/1");
        assert_eq!(at(Some("user"), None).unwrap(), "for-you");
        assert!(at(Some("a"), Some("nope")).is_err() && at(None, Some("nope:1")).is_err());
    }
}
