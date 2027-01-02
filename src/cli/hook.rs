use crate::cli::context::{self, Focus};
use crate::cli::{notice, remember};
use crate::model::ids::assignee_for;
use crate::store::board::Board;
use crate::store::db::Db;
use crate::store::home::{idle, resolve};
use crate::store::read::messages_of;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

const COMPACTION_SAFE: &str = "What is written on a card is safe: its decisions, rules, next step and open items come back to you, whole, right after this compaction, and its other sections are one command away";

const COMPACTION_KEEP: &str = "So do not copy the card into the summary. Write a short summary, with only:
1. What the person asked, in their own words, and any limit they gave.
2. The step under way, with the data it still needs.
3. Facts, decisions and values that are NOT on the card yet, and the rules the task gave at the start that are not on the card yet, under the words \"not on the card yet\", so that you write them there first.
4. How you have been working: the exact commands, scripts and filters that worked, above all those that keep long output short.
5. Errors, and what fixed them.
Do not list the content of files already written: name the file. Leave out any part that would be empty.";

/// Returns whether plain `devboard` runs the plugin that owns `launcher` in the commands of an agent: its `bin` folder, which Claude Code adds to the PATH of the commands it runs, or that of another installed version of it (a folder beside it named as a version, for a session older than the last update) is in `path`, or `in_plugin` says this is a process of the plugin itself (a hook or an MCP server, whose own PATH may not have it) and the folder has the command.
fn short_name_works(launcher: &str, path: Option<&std::ffi::OsStr>, in_plugin: bool) -> bool {
    let Some(root) = Path::new(launcher).parent().and_then(Path::parent) else { return false };
    let bin = root.join("bin");
    let same = |p: &Path| {
        let text = p.to_string_lossy().replace('\\', "/");
        let text = text.trim_end_matches('/');
        if cfg!(windows) { text.to_lowercase() } else { text.to_string() }
    };
    let version = |p: &Path| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.contains('.') && n.split('.').all(|x| x.parse::<u32>().is_ok()));
    let other = |d: &Path| {
        let Some(at) = d.parent().filter(|at| d.ends_with("bin") && version(at) && version(root)) else { return false };
        at.parent().zip(root.parent()).is_some_and(|(a, b)| same(a) == same(b)) && d.join("devboard").is_file()
    };
    path.is_some_and(|all| std::env::split_paths(all).any(|d| same(&d) == same(&bin) || other(&d))) || (in_plugin && bin.join("devboard").is_file())
}

/// Returns whether a folder of `path` has a `devboard` command, whichever version it runs. Folders that may be slow, on a network or on a Windows drive seen from WSL, are not looked into.
fn on_path(path: Option<&std::ffi::OsStr>) -> bool {
    let slow = |d: &Path| d.starts_with("/mnt") || d.to_string_lossy().starts_with("\\\\");
    path.is_some_and(|all| std::env::split_paths(all).any(|d| !d.as_os_str().is_empty() && !slow(&d) && ["devboard", "devboard.exe", "devboard.cmd"].iter().any(|n| d.join(n).is_file())))
}

/// Returns the command people and agents should type to run devboard: `devboard` when a PATH folder has that command (see `on_path`), so what is printed carries no version and outlives an update; else, when started through the plugin launcher (DEVBOARD_LAUNCHER), `devboard` when that is enough (see `short_name_works`; CLAUDE_PLUGIN_ROOT marks a process of the plugin) and else `bash <launcher>`, quoted when it has spaces; started otherwise, `devboard` when this program is a `devboard` binary sitting in a PATH folder, else this program's own path. The PATH is looked into once per process.
pub fn cli_invocation() -> String {
    static FOUND: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *FOUND.get_or_init(|| on_path(std::env::var_os("PATH").as_deref())) {
        return "devboard".into();
    }
    let quote = |p: &str| if p.chars().any(char::is_whitespace) { format!("\"{p}\"") } else { p.to_string() };
    if let Some(l) = std::env::var("DEVBOARD_LAUNCHER").ok().filter(|l| !l.is_empty()) {
        let in_plugin = std::env::var_os("CLAUDE_PLUGIN_ROOT").is_some_and(|r| !r.is_empty());
        if short_name_works(&l, std::env::var_os("PATH").as_deref(), in_plugin) {
            return "devboard".into();
        }
        return format!("bash {}", quote(&l));
    }
    let exe = std::env::current_exe().unwrap_or_default();
    let named = exe.file_stem().is_some_and(|n| n == "devboard");
    let in_path = exe.parent().is_some_and(|dir| std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d == dir)));
    if named && in_path {
        return "devboard".into();
    }
    let path = exe.to_string_lossy();
    quote(&if cfg!(windows) { path.replace('\\', "/") } else { path.into_owned() })
}

/// Opens the data for the hook and hint without writing anything: the database read-only with a 150 ms busy timeout, or, for a data root that only devboard 0.x wrote (no database, or one still without boards), an in-memory copy of its files.
fn open_quiet(home: &Path) -> crate::error::Result<Option<Db>> {
    if let Some(db) = Db::open_quick(home)? {
        let boards: i64 = db.conn.query_row("SELECT count(*) FROM boards", [], |r| r.get(0)).map_err(crate::store::db::sql_err)?;
        if boards > 0 || !crate::migrate::import::has_legacy(home) {
            return Ok(Some(db));
        }
    }
    if crate::migrate::import::has_legacy(home) {
        return Ok(Some(crate::migrate::import::read_legacy(home)?));
    }
    Ok(None)
}

/// Returns whether card `c` is for agent `agent` working in `cwd` (see `assignee_for`), a card for any agent that others hold and `agent` does not being theirs while they hold it.
fn for_me(c: &Map<String, Value>, cwd: &Path, agent: Option<&str>) -> bool {
    let who = c.get("assignee").and_then(Value::as_str);
    let on = crate::store::read::agents_on(c);
    assignee_for(who, cwd, agent) && (who.is_some_and(|w| w.starts_with("agent:")) || on.is_empty() || agent.is_some_and(|a| on.contains(&a)))
}

/// Returns the one-line board summary of the hint and of SessionStart: `Board <id>: <N> cards (<doing+final> in progress, <blocked> blocked)` plus, when non-zero, messages for the agent, cards assigned to agents here, cards waiting for the user, with one of them (see `asked_first`), and cards claimed by agents, then the commands to start with: `where`, `today` and `search`.
pub fn hint_line(db: &Db, b: &Board, cs: &[Map<String, Value>], cwd: &Path) -> String {
    let bid = &b.id;
    let col = |c: &Map<String, Value>| crate::store::read::state_of(c).unwrap_or("").to_string();
    let [for_user, doing, behind, blocked] = crate::special::today::tally(&b.lanes(), cs);
    let late = if behind > 0 { format!(", {behind} behind") } else { String::new() };
    let waiting: i64 = cs.iter().filter_map(|c| c.get("messages_open").and_then(Value::as_i64)).sum();
    let claimed = cs.iter().filter(|c| c.get("claimed_by").is_some_and(|v| !v.is_null())).count();
    let agent = std::env::var("DEVBOARD_AGENT").ok().filter(|a| !a.is_empty());
    let mine = cs.iter().filter(|c| col(c) != "done" && for_me(c, cwd, agent.as_deref())).count();
    let mut s = format!("Board {bid}: {} cards ({doing} in progress{late}, {blocked} blocked)", cs.len());
    if waiting > 0 {
        s.push_str(&format!(" · {waiting} messages for the agent (devboard inbox; answer them before moving on)"));
    }
    if mine > 0 {
        s.push_str(&format!(" · {mine} assigned to agents here"));
    }
    if for_user > 0 {
        s.push_str(&format!(" · {for_user} waiting for the user{} (devboard requests)", asked_first(db, b, cs, for_user)));
    }
    if claimed > 0 {
        s.push_str(&format!(" · {claimed} claimed by agents (devboard who)"));
    }
    s.push_str(&format!(" — run: {} today --board {bid} (how things stand) · where (your card and its next step) · search <words> (find a card)", cli_invocation()));
    s
}

/// Returns one of the `count` cards of `cs`, on board `b`, that wait for the person, the first with an open question to them, else the first: `: <board>:<card>`, or `, such as <board>:<card>` when there are more, and in quotes its last open question, else its next step, cut to 100 characters, after who wrote it when it was another person.
fn asked_first(db: &Db, b: &Board, cs: &[Map<String, Value>], count: usize) -> String {
    let lanes = b.lanes();
    let mut waits = cs.iter().filter(|c| crate::special::today::for_person(&lanes, c));
    let first = waits.clone().next();
    let Some(c) = waits.find(|c| crate::model::text::truthy(c.get("requests_open"))).or(first) else { return String::new() };
    let id = c.get("id").and_then(Value::as_str).unwrap_or("");
    let detail = b.detail(&db.conn, id, 0).unwrap_or_default();
    let asks = detail.get("messages").and_then(Value::as_array).into_iter().flatten().rfind(|m| m["to"] == "user" && m["open"] == true);
    let who = match asks {
        Some(m) => m.as_object().and_then(crate::store::owner::theirs),
        None => detail.get("written_by").and_then(|w| w["next"].as_str()).map(str::to_string),
    };
    let said = asks.and_then(|m| m["text"].as_str()).or(c.get("next").and_then(Value::as_str)).unwrap_or("");
    let from = who.map(|w| format!(" written by {w}:")).unwrap_or_default();
    let said = if said.is_empty() { String::new() } else { format!("{from} {}", crate::model::text::quoted(&context::clip(said, 100))) };
    let name = if id.contains(':') { id.to_string() } else { format!("{}:{id}", b.id) };
    format!("{}{name}{said}", if count > 1 { ", such as " } else { ": " })
}

const TOLD: usize = 300;

pub(super) const UNSIGNED: &str = " — not signed by the user on this computer: confirm with them before you take it as an approval";

/// Returns the text under `text` of a message or reply of card `id` as the hook tells it: on one line, in quotes with escapes, at most `TOLD` characters, and, when longer, followed by the command that shows it whole.
pub(super) fn told(v: Option<&Value>, id: &str) -> String {
    let text = v.and_then(|v| v.get("text")).map(crate::cli::fmt::plain).unwrap_or_default();
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let cut = if line.chars().count() > TOLD { format!(" (cut: show {id} has it all)") } else { String::new() };
    format!("{}{cut}", crate::model::text::quoted(&context::clip(&line, TOLD)))
}

/// Returns who wrote a message or reply: `the user` when it is signed `human` and came from the page; else its signature, on one line and at most 40 characters, with ` (from an agent session)` when an agent session signed as `human`, in quotes when it is the text `the user`, and with whose agent it is (see `owner::credit`).
pub(super) fn author(v: Option<&Value>) -> String {
    let by = v.and_then(|v| v.get("by")).map(crate::model::text::flat).unwrap_or_default();
    let session = v.and_then(|v| v.get("session")).is_some_and(|s| !s.is_null());
    match (by.as_str(), session) {
        ("human", false) if v.is_some_and(super::answers::by_person) => "the user".into(),
        ("human", true) => "human (from an agent session)".into(),
        ("the user", _) => "\"the user\"".into(),
        _ => context::clip(&by, 40) + &v.and_then(Value::as_object).map(crate::store::owner::credit).unwrap_or_default(),
    }
}

/// Returns {key: line} of what an agent working in `cwd` should hear about, in card order (only cards whose projections show an open message to the agent or an answered request have their history read): cards assigned to it (`a:<card>:<assignee>`), open messages from people (`m:<card>:<n>`; `m:<card>:<n>:<answers>` with the last answer when the person reopened the message by answering in its thread) and the person's answers to agents' requests (`r:<card>:<n>`); keys are stable so each fact is told once.
fn news(db: &Db, b: &Board, cs: &[Map<String, Value>], cwd: &Path) -> crate::error::Result<Vec<(String, String)>> {
    let agent = std::env::var("DEVBOARD_AGENT").ok().filter(|a| !a.is_empty());
    let mut st = db
        .conn
        .prepare("SELECT DISTINCT card FROM messages WHERE board = ?1 AND ((to_ = 'agent' AND open = 1) OR (to_ = 'user' AND open = 0))")
        .map_err(crate::store::db::sql_err)?;
    let talk: std::collections::HashSet<String> = st.query_map([&b.id], |r| r.get(0)).map_err(crate::store::db::sql_err)?.flatten().collect();
    let mut out = Vec::new();
    for c in cs {
        let id = c.get("id").and_then(Value::as_str).unwrap_or("");
        let c = &if for_me(c, cwd, agent.as_deref()) { b.signed_view(&db.conn, c) } else { c.clone() };
        let assignee = c.get("assignee").and_then(Value::as_str);
        let title = c.get("title").map(crate::cli::fmt::plain).unwrap_or_default();
        if crate::store::read::state_of(c) != Some("done") && for_me(c, cwd, agent.as_deref()) {
            let a = assignee.unwrap_or("");
            out.push((format!("a:{id}:{a}"), format!("card {id} is assigned to {a}: {}", context::clip(&title, 120))));
        }
        if !talk.contains(id) {
            continue;
        }
        for m in messages_of(&b.events(&db.conn, id)?) {
            let n = m.get("n").and_then(Value::as_i64).unwrap_or(0);
            let whole = Value::Object(m.clone());
            let (by, text) = (author(Some(&whole)), told(Some(&whole), id));
            let open = m.get("open").and_then(Value::as_bool).unwrap_or(false);
            match m.get("to").and_then(Value::as_str) {
                Some("agent") if open => match m.get("replies").and_then(Value::as_array).filter(|r| !r.is_empty()) {
                    Some(r) => {
                        let last = format!("{id}#{n} {} replied on {by}'s message ({text}): {}", author(r.last()), told(r.last(), id));
                        out.push((format!("m:{id}:{n}:{}", r.len()), last));
                    }
                    None => out.push((format!("m:{id}:{n}"), format!("{id}#{n} {by} asks {}: {text}", m.get("for").map_or("the agent".into(), |f| format!("agent {}", crate::cli::fmt::plain(f)))))),
                },
                Some("user") if !open => {
                    let who = author(m.get("reply"));
                    let sure = if m.get("reply").is_some_and(super::answers::by_person) { "" } else { UNSIGNED };
                    out.push((format!("r:{id}:{n}"), format!("{id}#{n} {who} answered {by}'s request ({text}): {}{sure}", told(m.get("reply"), id))));
                }
                _ => {}
            }
        }
    }
    Ok(out)
}

/// Returns {key: line} for the questions agent session `session` left the person that are still open, on every board, ordered by board and card: key `q:<board>:<card>:<n>`, line `<board>:<card>#<n> you asked the person and they have not answered yet; repeat it in the chat: <question>` (the question on one line).
fn asked(db: &Db, session: &str) -> crate::error::Result<Vec<(String, String)>> {
    let mut st = db
        .conn
        .prepare("SELECT DISTINCT board, card FROM messages WHERE to_ = 'user' AND open = 1 ORDER BY board, card")
        .map_err(crate::store::db::sql_err)?;
    let rows: Vec<(String, String)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).map_err(crate::store::db::sql_err)?.flatten().collect();
    let mut out = Vec::new();
    for (bid, cid) in rows {
        let b = Board::open(&db.conn, &db.home, &bid)?;
        for m in messages_of(&b.events(&db.conn, &cid)?) {
            let open = m.get("open").and_then(Value::as_bool) == Some(true) && m.get("to").and_then(Value::as_str) == Some("user");
            if open && m.get("session").and_then(Value::as_str) == Some(session) {
                let n = m.get("n").and_then(Value::as_i64).unwrap_or(0);
                let text = context::clip(&m.get("text").map(crate::cli::fmt::plain).unwrap_or_default(), TOLD);
                out.push((format!("q:{bid}:{cid}:{n}"), format!("{bid}:{cid}#{n} you asked the person and they have not answered yet; repeat it in the chat: {text}")));
            }
        }
    }
    Ok(out)
}

/// Returns a session id without characters outside `[A-Za-z0-9_-]`, cut to 80.
pub fn clean_session(session: &str) -> String {
    session.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-').take(80).collect()
}

/// Returns the seen-file of a session: `<home>/.seen/<name>.json` where name is the cleaned session id (see `clean_session`); None for an empty name.
pub fn seen_file(home: &Path, session: &str) -> Option<PathBuf> {
    let name = clean_session(session);
    (!name.is_empty()).then(|| home.join(".seen").join(format!("{name}.json")))
}

/// Returns whether `path` is a binary the plugin launcher downloaded: `devboard-<version>` in the plugin's data folder, `.../plugins/data/devboard*/`. Any other path was chosen by someone. scripts/devboard and skills/devboard/scripts/devboard.py follow the same rule.
fn downloaded(path: &str) -> bool {
    let parts: Vec<&str> = path.rsplitn(5, '/').collect();
    let [name, folder, "data", "plugins", _] = parts[..] else { return false };
    folder.starts_with("devboard") && name.strip_prefix("devboard-").is_some_and(|v| v.starts_with(|c: char| c.is_ascii_digit()))
}

/// Returns the line that tells a session, once per version, that this binary, one the plugin launcher downloaded (see `downloaded`), is older than another in the same folder, as happens in a session opened before an update; None when it is the newest, when someone chose it or when `seen` has the line already, which it records.
fn outdated(seen: &mut Vec<String>) -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    if !downloaded(exe.to_string_lossy().replace('\\', "/").trim_start_matches("//?/")) {
        return None;
    }
    let names = std::fs::read_dir(exe.parent()?).ok()?.flatten().map(|f| f.file_name().to_string_lossy().into_owned());
    let new = crate::release::beside(names, env!("CARGO_PKG_VERSION"))?;
    let key = format!("s:old:{new}");
    if seen.contains(&key) {
        return None;
    }
    seen.push(key);
    Some(format!("This session runs AnyBoard {}, and {new} is installed: tell the person that it changes when the session is opened again.", env!("CARGO_PKG_VERSION")))
}

const DIRECT: &str = r#"devboard() {
  [ -x "${DEVBOARD_BINARY:-}" ] || { command devboard "$@"; return; }
  case "$*" in
    set\ *agent@*|set\ *--ref*) "$DEVBOARD_BINARY" "$@" ;;
    note\ *|reply\ *|ask\ *|finish\ *|release\ *|claim\ *|diverge\ *|brief\ *|text\ *|search\ *|set\ *) MSYS_NO_PATHCONV=1 "$DEVBOARD_BINARY" "$@" ;;
    *) "$DEVBOARD_BINARY" "$@" ;;
  esac
}
"#;

/// Appends `export DEVBOARD_SESSION=<session>` and, when DEVBOARD_AGENT is unset, `export DEVBOARD_AGENT=claude-<first 8 characters of the session>` to the file named by CLAUDE_ENV_FILE, and, when DEVBOARD_BINARY is unset or names another binary the plugin downloaded (see `downloaded`), which an earlier version of this hook wrote, `export DEVBOARD_BINARY='<this binary, with forward slashes>'` so the launcher runs it without looking it up, so the session's commands sign as its agent and hold the cards they write. Adds `DIRECT` too, so that `devboard` starts the binary without the launcher. Does nothing without that variable.
fn name_session(session: &str) {
    let Some(file) = std::env::var_os("CLAUDE_ENV_FILE").filter(|f| !f.is_empty()) else { return };
    let mut lines = format!("export DEVBOARD_SESSION={session}
");
    if std::env::var("DEVBOARD_AGENT").map_or(true, |a| a.is_empty()) {
        lines.push_str(&format!("export DEVBOARD_AGENT=claude-{}
", session.chars().take(8).collect::<String>()));
    }
    if let Some(exe) = std::env::current_exe().ok().and_then(|p| p.canonicalize().ok()) {
        let exe = exe.to_string_lossy().replace('\\', "/");
        let exe = exe.trim_start_matches("//?/");
        let set = std::env::var("DEVBOARD_BINARY").unwrap_or_default();
        if set.is_empty() || (set != exe && downloaded(&set)) {
            lines.push_str(&format!("export DEVBOARD_BINARY='{exe}'
"));
        }
    }
    lines.push_str(DIRECT);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(file) {
        let _ = std::io::Write::write_all(&mut f, lines.as_bytes());
    }
}

const RENEW_WITHIN: f64 = 2.0 * 3600.0;

/// Renews (see `Board::hold`) the active claims agent session `session` made, on any board, or, with `end`, drops them. A claim is renewed only when the session worked on the card, or claimed it, in the last `RENEW_WITHIN` seconds (see `home::idle`); the others run out on their own. The database is opened for writing only when there is a claim to renew or drop.
fn tend(home: &Path, session: &str, end: bool) -> crate::error::Result<()> {
    let Some(ro) = Db::open_quick(home)? else { return Ok(()) };
    let mut st = ro.conn.prepare("SELECT board, card, agent FROM holds WHERE session = ?1 AND until_ts > ?2").map_err(crate::store::db::sql_err)?;
    let mut mine: Vec<(String, String, String)> = st
        .query_map(rusqlite::params![session, crate::model::time::now_ts()], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .map_err(crate::store::db::sql_err)?
        .flatten()
        .collect();
    drop(st);
    if !end {
        mine.retain(|(bid, cid, _)| !idle(&ro, bid, cid, session, RENEW_WITHIN).unwrap_or(false));
    }
    drop(ro);
    if mine.is_empty() {
        return Ok(());
    }
    let mut db = Db::open_rw(home)?;
    for (bid, cid, agent) in mine {
        let b = Board::open(&db.conn, &db.home, &bid)?;
        if end {
            b.release(&mut db, &cid, &agent, Some("session ended"), None)?;
        } else {
            b.hold(&mut db, &cid, &agent, session)?;
        }
    }
    Ok(())
}

/// Returns whether `prompt` is a message Claude Code brings from another session, a subagent or a background task, and not a request of the person: one of their tags opens its first line, or the second one, after the line that says who wrote; the report of a session this one started, which the desktop app brings in a `<system-reminder>`, counts too, with any other notice that opens with that tag, and so do its side-session and CI events.
fn relayed(prompt: &str) -> bool {
    prompt.trim_start().lines().take(2).any(|l| ["<cross-session-message", "<agent-message", "<task-notification", "<system-reminder", "<side-sessions-event", "<ci-monitor-event"].iter().any(|t| l.starts_with(t)))
}

/// Answers a request `prompt` that names a card (see `remember::named`) agent session `session` is not on. When the session has written on no board yet, or worked on that card before and is on no card now, it is marked as present there for 2 h, signed as the session's agent (see `name_session`), beside whoever is there. Returns the line that says so, with the others on the card and what a file took out of it (see `notice::lost`), and true: it goes before what `start_text` gives of the card. A session with other work, and any session when the prompt is a message from elsewhere (see `relayed`), which never puts it on the card, gets, once for each card, a line with who is there and the command that takes it, and false.
fn adopt(home: &Path, session: &str, prompt: &str) -> crate::error::Result<Option<(String, bool)>> {
    let Some(ro) = Db::open_quick(home)? else { return Ok(None) };
    let Some((bid, cid)) = remember::named(&ro, prompt)? else { return Ok(None) };
    let on = crate::store::home::held_by(&ro, session)?;
    if on.iter().any(|(b, c)| *b == bid && *c == cid) {
        return Ok(None);
    }
    let touched = crate::store::home::touched_by(&ro, session)?;
    let agent = std::env::var("DEVBOARD_AGENT").ok().filter(|a| !a.is_empty()).unwrap_or_else(|| format!("claude-{}", session.chars().take(8).collect::<String>()));
    let with = |b: &Board, db: &Db| Ok::<_, crate::error::BoardError>(crate::cli::crew::others(&b.view(&db.conn, &cid)?, &agent).map(|who| format!(", beside {who}")).unwrap_or_default());
    let relayed = relayed(prompt);
    if relayed || !touched.is_empty() && !(on.is_empty() && touched.iter().any(|t| t.0 == bid && t.1 == cid)) {
        let (key, who) = if relayed { ("relayed", "A message from another session or agent") } else { ("named", "Your request") };
        if notice::once_by(home, session, &format!("{key}:{bid}:{cid}")) == Some(false) {
            return Ok(None);
        }
        let with = with(&Board::open(&ro.conn, &ro.home, &bid)?, &ro)?;
        return Ok(Some((format!("{who} names card {bid}:{cid}; to work on it{with}: {} claim {cid} --board {bid}", cli_invocation()), false)));
    }
    drop(ro);
    let mut db = Db::open_rw(home)?;
    let b = Board::open(&db.conn, &db.home, &bid)?;
    b.hold(&mut db, &cid, &agent, session)?;
    let with = with(&b, &db)?;
    let lost = Some(notice::lost(&db, &b, &cid, session, &agent)?).filter(|l| !l.is_empty()).map(|l| format!("\n{l}")).unwrap_or_default();
    Ok(Some((format!("Your request names card {bid}:{cid}: you now show as working on it{with}. Not your work? {} release {cid} --board {bid}{lost}", cli_invocation()), true)))
}

/// Returns what the Stop hook of session `session` in folder `cwd` reminds it to record (see `remember::ask`), and `transcript` is the file with its conversation, keeping the count in its seen-file; in a session with no person (see `attended`), whose only output is the last answer, the reminder asks for that answer again. None without a seen-file, a turn it keeps or a board.
fn unrecorded(home: &Path, session: &str, cwd: &Path, transcript: &Path) -> crate::error::Result<Option<String>> {
    let Some(mark) = seen_file(home, session).filter(|m| load_seen(m).iter().any(|k| k.starts_with("turn:"))) else { return Ok(None) };
    let Some(db) = open_quiet(home)? else { return Ok(None) };
    let folder = resolve(Some(&db), cwd)?;
    let f = place(&db, session, folder.as_deref());
    let _lock = notice::lock(&mark);
    let mut seen = load_seen(&mark);
    let text = match remember::left(&db, session, &f, cwd, transcript, &mut seen)? {
        Some(text) => Some(text),
        None => remember::ask(&db, session, &f, &mut seen, crate::model::time::now_ts() as i64)?,
    };
    notice::save(&mark, seen)?;
    let alone = !attended(std::env::var("CLAUDE_CODE_SESSION_ATTENDED").ok().as_deref());
    Ok(text.map(|t| if alone { t + "\nThen give your whole answer again: only the last one is printed." } else { t }))
}

/// Returns the set of keys stored in a seen-file (empty when missing or unreadable).
pub fn load_seen(path: &Path) -> Vec<String> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str::<Vec<String>>(&t).ok())
        .unwrap_or_default()
}

/// Returns the hint line of the board that holds `cwd`, or None when there is none; never writes.
pub fn hint(home: &Path, cwd: &Path) -> crate::error::Result<Option<String>> {
    let Some(db) = open_quiet(home)? else { return Ok(None) };
    let Some(bid) = resolve(Some(&db), cwd)? else { return Ok(None) };
    let b = Board::open(&db.conn, &db.home, &bid)?;
    Ok(Some(hint_line(&db, &b, &b.cards_with(&db.conn, false)?, cwd)))
}

/// Returns the boards a hook call speaks about and the cards of the session: where the session works (see `context::focus`), else, for a session that wrote nowhere or whose work cannot be read, the board named by `folder`; both empty when there is neither.
fn place(db: &Db, session: &str, folder: Option<&str>) -> Focus {
    let mut f = context::focus(db, session, context::MAX_CARDS).unwrap_or_default();
    if f.boards.is_empty() {
        f.boards.extend(folder.and_then(|bid| Board::open(&db.conn, &db.home, bid).ok()));
    }
    f
}

/// Returns the text of a prompt, or None when there is nothing new, and adds to `seen` everything true now. Each board of `f` gives one block: `New on board <id> since your last turn:` and one `- <line>` per news not in `seen` (see `news`). A board the session has just started to work on, one `seen` does not know while it knows another, gives only the news of the session's cards, the rest counting as seen; so does every board while the session has a card. The first block also carries the open questions the session asked the person (see `asked`) one line for each stale card it holds (see `context::stale_line`) and one for each item it holds that left the checklist (see `crew::lost`), each told once. `seen` keeps `b:<board>` for each board told and `<board>/<key>` for its news; on the board of the folder it also honors the bare keys of older versions. `started` says the session already had a seen-file.
fn prompt_text(db: &Db, f: &Focus, session: &str, cwd: &Path, folder: Option<&str>, seen: &mut Vec<String>, started: bool) -> crate::error::Result<Option<String>> {
    let marked = seen.iter().any(|k| k.starts_with("b:"));
    let mut blocks: Vec<(String, Vec<String>)> = Vec::new();
    for b in &f.boards {
        let cs = b.cards_with(&db.conn, false)?;
        let home_board = folder == Some(b.id.as_str());
        let arrived = started && !seen.contains(&format!("b:{}", b.id)) && (marked || !home_board);
        let mut facts = Vec::new();
        for (k, line) in news(db, b, &cs, cwd)? {
            let own = f.cards.iter().any(|c| c.board == b.id && k.split(':').nth(1) == Some(c.id()));
            let known = (home_board && seen.contains(&k)) || (!own && (arrived || !f.cards.is_empty()));
            let key = format!("{}/{k}", b.id);
            if known && !seen.contains(&key) {
                seen.push(key.clone());
            }
            facts.push((key, line));
        }
        let lines = context::untold(seen, facts);
        seen.push(format!("b:{}", b.id));
        blocks.push((if lines.is_empty() { String::new() } else { format!("New on board {} since your last turn:", b.id) }, lines));
    }
    let mut own = if session.is_empty() { Vec::new() } else { asked(db, session)? };
    if f.held {
        own.extend(f.cards.iter().filter_map(|c| context::stale_line(&c.board, &c.view)));
        own.extend(f.cards.iter().flat_map(|c| crate::cli::crew::lost(&c.board, &c.view, session)));
    }
    let own = context::untold(seen, own);
    if let (Some(first), Some(b), false) = (blocks.first_mut(), f.boards.first(), own.is_empty()) {
        if first.0.is_empty() {
            first.0 = format!("New on board {} since your last turn:", b.id);
        }
        first.1.extend(own);
    }
    let told: Vec<String> = blocks
        .into_iter()
        .filter(|(head, _)| !head.is_empty())
        .map(|(head, lines)| std::iter::once(head).chain(lines.into_iter().map(|l| format!("- {l}"))).collect::<Vec<_>>().join("\n"))
        .collect();
    Ok((!told.is_empty()).then(|| told.join("\n")))
}

const BESIDE: usize = 6;

/// Returns the boards a session with no card may belong to when board `bid` covers a folder of many projects (see `home::beside`): the `BESIDE` written last, each as `<id> (<title>)`, and how many more there are; None for any other board.
pub fn several(db: &Db, bid: &str) -> crate::error::Result<Option<String>> {
    let all = crate::store::home::beside(db, bid)?;
    let name = |b: &Board| format!("{} ({})", b.id, context::clip(b.meta.get("title").and_then(Value::as_str).unwrap_or(""), 40));
    let more = if all.len() > BESIDE { format!(" · +{} more: {} boards", all.len() - BESIDE, cli_invocation()) } else { String::new() };
    Ok((!all.is_empty()).then(|| all.iter().take(BESIDE).map(name).collect::<Vec<_>>().join(" · ") + &more))
}

/// Returns the line that opens a session with no card, on the board `b` of its folder: how many messages wait for an agent there and how many open cards are assigned to agents in `cwd`, with the command that shows them, at most 125 characters so the block has 150 (the command goes when it does not fit); None when there is neither.
fn waits_line(b: &Board, cs: &[Map<String, Value>], cwd: &Path) -> Option<String> {
    let agent = std::env::var("DEVBOARD_AGENT").ok().filter(|a| !a.is_empty());
    let messages: i64 = cs.iter().filter_map(|c| c.get("messages_open").and_then(Value::as_i64)).sum();
    let mine = cs.iter().filter(|c| crate::store::read::state_of(c) != Some("done") && for_me(c, cwd, agent.as_deref())).count() as i64;
    let parts: Vec<String> = [(messages, "message(s) for the agent"), (mine, "card(s) assigned here")].into_iter().filter(|p| p.0 > 0).map(|(n, what)| format!("{n} {what}")).collect();
    let line = format!("Board {}: {}", b.id, parts.join(", "));
    let whole = format!("{line} — devboard today --board {}", b.id);
    (!parts.is_empty()).then(|| if whole.chars().count() <= 125 { whole } else { line })
}

/// Returns the cards of `cs` that another session left, the one changed last first: those started and not done that nobody holds. A card that is blocked or waiting, has subcards (they are the work), waits for the person, or for their approval (see `Board::mark_candidates`), or is for another agent does not count.
pub fn left_cards<'a>(cs: &'a [Map<String, Value>], cwd: &Path) -> Vec<&'a Map<String, Value>> {
    let agent = std::env::var("DEVBOARD_AGENT").ok().filter(|a| !a.is_empty());
    let get = |c: &Map<String, Value>, k: &str| c.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let mut left: Vec<&Map<String, Value>> = cs
        .iter()
        .filter(|c| matches!(crate::store::read::state_of(c), Some("doing" | "final")))
        .filter(|c| !["claims", "claimed_by", "blocked", "waiting", "children", "kind", "requests_open", "candidate"].iter().any(|k| crate::model::text::truthy(c.get(*k))))
        .filter(|c| get(c, "assignee").is_empty() || assignee_for(Some(&get(c, "assignee")), cwd, agent.as_deref()))
        .collect();
    left.sort_by(|x, y| {
        let at = |c: &Map<String, Value>| crate::model::time::parse_ts(&get(c, "updated")).unwrap_or(0.0);
        at(y).total_cmp(&at(x))
    });
    left
}

pub const CLAIM_IT: &str = "If your task continues this work, claim it first: that is part of the task, no need to ask";

/// Returns the line about the cards `left` of board `b` (see `left_cards`): the first one with its code, title and next step, how many more there are, the command that takes it, with the words that taking it needs no leave, and, when there is room, the one that writes a note on it, at most `room` characters: the title and the next step are cut to fit; None without any, and when the rest does not fit in `room`.
fn left_line(db: &Db, b: &Board, left: &[&Map<String, Value>], room: usize) -> Option<String> {
    let c = b.signed_view(&db.conn, left.first()?);
    let get = |k: &str| c.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let (id, next) = (get("id"), get("next"));
    let head = format!("Started, and nobody is on it: {}:{id} — ", b.id);
    let more = if left.len() > 1 { format!(" · +{} more", left.len() - 1) } else { String::new() };
    let cid = crate::cli::navigate::arg(&id);
    let take = format!("{more}. {CLAIM_IT}: devboard claim {cid} --board {}", b.id);
    let noted = format!("{take} · notes go on it: text {cid} --add \"...\"");
    let left_by = |tail: &str| room.checked_sub(head.chars().count() + tail.chars().count());
    let tail = if left_by(&noted).is_some_and(|n| n >= 60) { noted } else { take };
    let free = left_by(&tail).filter(|n| *n >= 20)?;
    let next = if next.is_empty() || free < 50 { String::new() } else { format!(" · next: {next}") };
    let title = context::clip(&get("title"), if next.is_empty() { free } else { free / 2 });
    let next = if next.is_empty() { next } else { format!(" {}", context::clip(&next, free - title.chars().count() - 1)) };
    Some(format!("{head}{title}{next}{tail}"))
}

/// Returns what a session without a card reads of `c`, the only card another session left on board `b` (see `left_cards`), in at most `room` characters: its code and title, that taking it needs no leave with the command, its file (see `handoff::path`), and what `Sheet::left` gives of it, whose decisions hold for who does not take it too.
fn left_card(db: &Db, b: &Board, c: &Map<String, Value>, room: usize) -> crate::error::Result<String> {
    let get = |k: &str| c.get(k).and_then(Value::as_str).unwrap_or("");
    let id = get("id");
    let detail = b.detail(&db.conn, id, 0)?;
    let told = b.signed_view(&db.conn, c);
    let title = told.get("title").and_then(Value::as_str).unwrap_or("");
    let head = format!("Started, and nobody is on it: {}:{id} — {}\n{CLAIM_IT}: {} claim {} --board {}.", b.id, context::clip(title, 120), cli_invocation(), crate::cli::navigate::arg(id), crate::cli::navigate::arg(&b.id));
    let file = format!("\nfile (edit it like any .md): {}\n", crate::cli::handoff::path(b, id));
    let hold = " These rules hold either way.";
    let used = [head.as_str(), hold, &file].iter().map(|s| s.chars().count()).sum::<usize>();
    let (text, rules) = crate::cli::screen::Sheet::new(db, b, id, &detail).left(room.saturating_sub(used));
    Ok(format!("{head}{}{file}{}", if rules { hold } else { "" }, text.trim_end()))
}

/// Returns the lines about the card `next` gives on board `b` (see `Ready::first`) for a session with none, `pick` being that card with, when only a part of it is free, the number and text of the item: its code, title, priority and the command that takes it, and, for a whole card, what comes next on it in a line of its own (see `screen::upcoming`); then, in one line, the first of the cards `left` (see `left_cards`), how many more there are, how many decisions and limits it has (see `screen::rules_on`) and the command to go on with it, with what comes next on it too; then the description of the board, whole up to `ORDER` characters, else only the command that shows it.
fn next_here(db: &Db, b: &Board, pick: (&Map<String, Value>, Option<(i64, &str)>), left: &[&Map<String, Value>]) -> String {
    let (card, item) = pick;
    let title = |c: &Map<String, Value>| {
        let c = b.signed_view(&db.conn, c);
        let get = |k: &str| c.get(k).and_then(Value::as_str).unwrap_or("");
        format!("{}:{} — {}", b.id, get("id"), context::clip(get("title"), 120))
    };
    let hands = item.and_then(|_| b.hands(&db.conn, card.get("id").and_then(Value::as_str).unwrap_or("")).ok().flatten());
    let part = item.map(|(n, text)| format!(" · free item {n}: {}", crate::store::hands::item(hands.as_ref(), text, &context::clip(text, 120)))).unwrap_or_default();
    let priority = card.get("priority").and_then(Value::as_i64).map(|p| format!(" (priority {p})")).unwrap_or_default();
    let of = item.map(|(n, _)| format!(" --item {n}")).unwrap_or_default();
    let (cli, board) = (cli_invocation(), crate::cli::navigate::arg(&b.id));
    let mut s = format!("next here: {}{priority}{part} · take it: {cli} claim {}{of} --board {board}", title(card), crate::cli::navigate::arg(card.get("id").and_then(Value::as_str).unwrap_or("")));
    let ahead = |id: &str| Some(crate::cli::screen::upcoming(db, b, id)).filter(|l| !l.is_empty()).map(|l| format!("\n{}", l.trim_end())).unwrap_or_default();
    if item.is_none() {
        s.push_str(&ahead(card.get("id").and_then(Value::as_str).unwrap_or("")));
    }
    if let Some(c) = left.first() {
        let more = if left.len() > 1 { format!(" · +{} more", left.len() - 1) } else { String::new() };
        let id = c.get("id").and_then(Value::as_str).unwrap_or("");
        let rules = match crate::cli::screen::rules_on(db, b, id) {
            0 => String::new(),
            n => format!(" · {n} decision(s) and rule(s) on it"),
        };
        s.push_str(&format!("\nalso started, nobody on it: {}{more}{rules} · to continue it: {cli} claim {} --board {board}{}", title(c), crate::cli::navigate::arg(id), ahead(id)));
    }
    if let Some(brief) = b.signed_brief(&db.conn).ok().flatten() {
        let brief = brief.trim();
        let size = brief.chars().count();
        s.push_str(&if size <= ORDER { format!("\nboard: {brief}") } else { format!("\nwhat the board is for, in {size} characters: {cli} brief --board {board}") });
    }
    s
}

const ORDER: usize = 300;

const LEFT: usize = 1200;

const SEVERAL: usize = 400;

const NEWS: &str = "a claim only says who is on a card, and no command refuses because of it; a card is also named `<board>:<card>` in every command; the records after the next step come under it.";

/// Returns the text that opens a session, or None when `f` has no board or there is nothing for the session: with no card, one line about what waits for it on the board of the folder (see `waits_line`) and the card `next` gives there (see `next_here`), or, when it gives none, what another session left there: the only card, in up to `LEFT` characters with the marks of the block (see `left_card`), or one line about several, in up to `SEVERAL` (see `left_line`); with cards, only the capsule of those (see `context::capsule`), whose room is `context::LIMIT` characters without the `taken` of what goes before it. `seen` becomes everything true now on the boards of `f`, except the comments on the session's held cards it was not told yet (see `notice::waiting_keys`), its own questions and the stale cards the text names; the lines about stale cards and comments it was told already stay in `seen`. A session with cards whose `seen` is from an earlier version of AnyBoard also gets one line with what changed for agents (`NEWS`), once per version.
fn start_text(db: &Db, f: &Focus, session: &str, cwd: &Path, seen: &mut Vec<String>, taken: usize) -> crate::error::Result<Option<String>> {
    let mut waits = None;
    let waiting = if session.is_empty() { Vec::new() } else { notice::waiting_keys(db, session, seen).unwrap_or_default() };
    let version = format!("v:{}", env!("CARGO_PKG_VERSION"));
    let fresh = seen.iter().any(|k| k.starts_with("b:")) && !seen.contains(&version);
    seen.retain(|k| k.starts_with("s:") || k.starts_with("sum:") || notice::is_talk(k) || remember::is_clock(k) || k == remember::LEFT);
    for (i, b) in f.boards.iter().enumerate() {
        seen.push(format!("b:{}", b.id));
        let cs = b.cards_with(&db.conn, false)?;
        if i == 0 {
            waits = waits_line(b, &cs, cwd);
            let left = left_cards(&cs, cwd);
            let room = if left.len() == 1 { LEFT } else { SEVERAL } - wrapped("").chars().count();
            let brief = waits.as_ref().map(|w| w.split(" — devboard today").next().unwrap_or(w).to_string());
            let used = brief.as_ref().map_or(0, |w| w.chars().count() + 1);
            let agent = std::env::var("DEVBOARD_AGENT").ok().filter(|a| !a.is_empty());
            let ready = if f.cards.is_empty() { Some(b.ready_among(&db.conn, cs.clone(), agent.as_deref(), cwd)?) } else { None };
            let found = match (ready.as_ref().and_then(|r| r.first(|_| true)), left.as_slice()) {
                (Some(pick), _) => Some(next_here(db, b, pick, &left)),
                (None, [one]) => Some(left_card(db, b, one, room - used)?),
                (None, _) => left_line(db, b, &left, room - used),
            };
            if let Some(l) = found {
                waits = Some(brief.into_iter().chain([l]).collect::<Vec<_>>().join("\n"));
            }
        }
        seen.extend(news(db, b, &cs, cwd)?.into_iter().map(|(k, _)| format!("{}/{k}", b.id)).filter(|k| !waiting.contains(k)));
    }
    if !session.is_empty() {
        seen.extend(asked(db, session)?.into_iter().map(|(k, _)| k));
    }
    if !f.boards.is_empty() {
        seen.push(version);
    }
    if f.cards.is_empty() {
        return Ok(waits);
    }
    let text = context::capsule(db, &f.cards, f.held, (context::LIMIT - wrapped("").chars().count()).saturating_sub(taken))?;
    let text = if fresh { format!("{text}\nNew in AnyBoard {}: {NEWS}", env!("CARGO_PKG_VERSION")) } else { text };
    seen.extend(f.cards.iter().filter_map(|c| context::stale_line(&c.board, &c.view)).filter(|(_, l)| text.contains(l.as_str())).map(|(k, _)| k));
    Ok(Some(text))
}

/// Returns `text` between the `<devboard>` marks the agent reads it in. A `<` of the text that opens one of those marks, in any case, becomes `‹`, so nothing written on a card can end the block.
fn wrapped(text: &str) -> String {
    let mark = |rest: &str| rest.trim_start_matches(|c: char| c == '/' || c.is_whitespace()).get(..8).is_some_and(|w| w.eq_ignore_ascii_case("devboard"));
    let safe: String = text.char_indices().map(|(i, c)| if c == '<' && mark(&text[i + 1..]) { '‹' } else { c }).collect();
    format!("<devboard>\n{safe}\n</devboard>")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_on_the_path_is_taught_by_its_name() {
        let dir = tempfile::tempdir().unwrap();
        let path = std::env::join_paths([Path::new("other"), dir.path()]).unwrap();
        assert!(!on_path(Some(&path)) && !on_path(None));
        std::fs::write(dir.path().join("devboard"), "").unwrap();
        assert!(on_path(Some(&path)));
    }

    #[test]
    fn the_short_name_is_taught_only_where_it_runs_the_plugin() {
        let dir = tempfile::tempdir().unwrap();
        let launcher = dir.path().join("scripts/devboard").to_string_lossy().into_owned();
        let bin = dir.path().join("bin");
        let path = |last: &Path| std::env::join_paths([Path::new("other"), last]).unwrap();
        assert!(short_name_works(&launcher, Some(&path(&bin)), false));
        assert!(!short_name_works(&launcher, Some(&path(dir.path())), false) && !short_name_works(&launcher, None, true));
        std::fs::create_dir(&bin).unwrap();
        std::fs::write(bin.join("devboard"), "").unwrap();
        assert!(short_name_works(&launcher, None, true) && !short_name_works(&launcher, None, false));
        let newer = dir.path().join("1.16.0/scripts/devboard").to_string_lossy().into_owned();
        let old = dir.path().join("1.15.0/bin");
        std::fs::create_dir_all(&old).unwrap();
        assert!(!short_name_works(&newer, Some(&path(&old)), false), "the folder has no command");
        std::fs::write(old.join("devboard"), "").unwrap();
        assert!(short_name_works(&newer, Some(&path(&old)), false) && !short_name_works(&launcher, Some(&path(&old)), false));
    }

    #[test]
    fn only_a_binary_in_the_plugin_data_was_downloaded() {
        let own = "C:/Users/a/.claude/plugins/data/devboard-market/devboard-1.11.0.exe";
        assert!(downloaded(own) && downloaded("/home/a/.claude/plugins/data/devboard-x/devboard-1.9.1"));
        for chosen in ["", "/opt/devboard-1.11.0", "C:/p/target/debug/devboard.exe", "/home/a/.claude/plugins/data/devboard-x/devboard", "/home/a/.claude/plugins/data/other/devboard-1.9.1"] {
            assert!(!downloaded(chosen), "{chosen}");
        }
    }

    #[test]
    fn only_a_session_without_a_person_is_never_waited_for() {
        assert!(!attended(Some("0")));
        assert!(attended(Some("1")) && attended(Some("")) && attended(None));
    }

    #[test]
    fn a_card_text_cannot_end_the_block() {
        let s = wrapped("a </devboard> b < / DevBoard> c <words> 1 < 2");
        assert_eq!(s, "<devboard>\na ‹/devboard> b ‹ / DevBoard> c <words> 1 < 2\n</devboard>");
    }

    #[test]
    fn a_long_text_is_cut_and_quoted() {
        let s = told(Some(&json!({"text": format!("x\n\"y\" {}", "z".repeat(20_000))})), "7");
        assert!(s.starts_with("\"x \\\"y\\\" z") && s.ends_with("…\" (cut: show 7 has it all)") && s.chars().count() < 350, "{s}");
    }

    #[test]
    fn only_a_reply_outside_agent_sessions_is_the_user() {
        assert_eq!(author(Some(&json!({"by": "human"}))), "the user");
        assert_eq!(author(Some(&json!({"by": "human", "session": "s1"}))), "human (from an agent session)");
        assert_eq!(author(Some(&json!({"by": "human", "via": "terminal"}))), "human (from the command line)");
        assert_eq!(author(Some(&json!({"by": "claude-b"}))), "claude-b");
    }
}

/// Returns whether a person is in the session, by `said`, what Claude Code gives its hooks in CLAUDE_CODE_SESSION_ATTENDED: `1` in the terminal and in the desktop app, `0` in `claude -p`, where the process only ends after its hooks do. Anything but `0`, also from a version that says nothing, counts as a person.
fn attended(said: Option<&str>) -> bool {
    said != Some("0")
}

/// Handles the background half of a Claude Code Stop hook, `hook --wait`, from its JSON payload: prints on stdout and stderr the text that wakes the session when a comment reaches a card it holds (see `notice::wait`) and returns true, or prints nothing and returns false when there is nothing to wake it for, at most `notice::IDLE` later. Any other event, no session id, or a session with no person in it (see `attended`) returns false at once. It also waits when the turn already went on because of a Stop hook, so the session is never left without one.
pub fn wake(home: &Path, stdin: &str) -> crate::error::Result<bool> {
    let payload: Value = serde_json::from_str(stdin).map_err(|e| crate::error::BoardError::Io(e.to_string()))?;
    let get = |k: &str| payload.get(k).and_then(Value::as_str).unwrap_or("");
    if get("hook_event_name") != "Stop" || !attended(std::env::var("CLAUDE_CODE_SESSION_ATTENDED").ok().as_deref()) {
        return Ok(false);
    }
    notice::wait(home, &clean_session(get("session_id")), notice::IDLE, &mut |text| {
        crate::cli::fmt::say(text)?;
        let _ = std::io::Write::write_all(&mut std::io::stderr(), text.as_bytes());
        Ok(())
    })
}

/// Returns what a compaction of `session` is told to keep in its summary, as plain text, which Claude Code takes as instructions when a PreCompact hook ends with 0: the card holds what is written on it and comes back when the session goes on, so the summary has only the rest. It names each card the session holds, with the command that reads one of its sections; None when it holds none.
fn compaction(home: &Path, session: &str) -> crate::error::Result<Option<String>> {
    let Some(db) = open_quiet(home)? else { return Ok(None) };
    let f = context::focus(&db, session, context::MAX_CARDS)?;
    if !f.held {
        return Ok(None);
    }
    let cards = f.cards.iter().map(|c| format!("{}:{}", c.board, c.id())).collect::<Vec<_>>().join(", ");
    let read = f.cards.iter().map(|c| format!("{} text {} --section \"<name>\" --board {}", cli_invocation(), crate::cli::navigate::arg(c.id()), crate::cli::navigate::arg(&c.board))).collect::<Vec<_>>().join("; ");
    Ok(Some(format!("You hold on AnyBoard: {cards}. {COMPACTION_SAFE} ({read}). {COMPACTION_KEEP}")))
}

/// Handles one Claude Code hook call from its JSON payload and returns the line to print, or None to print nothing. PostToolUse and SubagentStop go to `track::on_event` when they name a session, its failure ignored, and print nothing. PreCompact prints plain text, not JSON, and only for a session that holds a card (see `compaction`). With a session id, SessionStart names the session for its commands (see `name_session`), UserPromptSubmit renews the claims the session still works on, keeps the marks of what the person typed, not of a message from elsewhere nor in a session with no person (see `heard::keep`), and SessionEnd drops them, ends the session's watch and wait and prints nothing (see `tend` and `notice::end_watch`). Stop answers only with the comments not told yet and, after a long stretch of work with nothing written on a board, the reminder to record it (see `notice::on_stop` and `unrecorded`). The first request of a session that names a card puts it on that card and answers like SessionStart; a message from another session or agent only gets the command that takes the card (see `adopt`). The call speaks about the boards and cards the session works on, else about the board of the folder (see `place`). SessionStart (and any other event) answers with `start_text`; UserPromptSubmit answers with `prompt_text`; both record in the session's seen-file, under its lock (see `notice::lock`), what was told. No board, no session id on a prompt, or nothing new prints nothing. The output is `{"hookSpecificOutput": {"hookEventName": <event>, "additionalContext": "<devboard>\n<text>\n</devboard>"}}` with non-ASCII escaped. Linked cards are not considered. What the person answered or did to the cards of the session comes first, from whatever folder (see `answers::untold`).
pub fn hook(home: &Path, stdin: &str, process_cwd: &Path) -> crate::error::Result<Option<String>> {
    let payload: Value = if stdin.trim().is_empty() { json!({}) } else { serde_json::from_str(stdin).map_err(|e| crate::error::BoardError::Io(e.to_string()))? };
    let event = payload.get("hook_event_name").and_then(Value::as_str).filter(|e| !e.is_empty()).unwrap_or("SessionStart").to_string();
    let session = clean_session(payload.get("session_id").and_then(Value::as_str).unwrap_or(""));
    if matches!(event.as_str(), "PostToolUse" | "SubagentStop") {
        if !session.is_empty() {
            let _ = crate::cli::track::on_event(home, &event, &payload, &session);
        }
        return Ok(None);
    }
    if event == "PreCompact" {
        return compaction(home, &session);
    }
    if !session.is_empty() {
        match event.as_str() {
            "SessionStart" => name_session(&session),
            "UserPromptSubmit" => {
                let _ = tend(home, &session, false);
            }
            "SessionEnd" => {
                let _ = tend(home, &session, true);
                notice::end_watch(home, &session);
            }
            _ => {}
        }
    }
    if event == "SessionEnd" {
        return Ok(None);
    }
    let cwd = payload.get("cwd").and_then(Value::as_str).filter(|c| !c.is_empty()).map(PathBuf::from).unwrap_or_else(|| process_cwd.to_path_buf());
    if event == "Stop" {
        let again = payload.get("stop_hook_active").and_then(Value::as_bool) == Some(true);
        let remind = if again { None } else { unrecorded(home, &session, &cwd, Path::new(payload["transcript_path"].as_str().unwrap_or(""))).unwrap_or_default() };
        return notice::on_stop(home, &session, again, remind);
    }
    let prompt = payload.get("prompt").and_then(Value::as_str).filter(|_| event == "UserPromptSubmit" && !session.is_empty());
    if let Some(p) = prompt.filter(|p| !relayed(p) && attended(std::env::var("CLAUDE_CODE_SESSION_ATTENDED").ok().as_deref())) {
        let _ = crate::cli::heard::keep(home, &session, p);
    }
    let adopted = prompt.and_then(|p| adopt(home, &session, p).unwrap_or_default());
    let Some(db) = open_quiet(home)? else { return Ok(None) };
    let folder = resolve(Some(&db), &cwd)?;
    let f = place(&db, &session, folder.as_deref());
    let seen_path = seen_file(home, &session);
    let _lock = seen_path.as_deref().and_then(notice::lock);
    let mut seen = seen_path.as_deref().map(load_seen).unwrap_or_default();
    let started = seen_path.as_ref().is_some_and(|p| p.exists()) && (seen.is_empty() || seen.iter().any(|k| !notice::is_told(k)));
    let (own, left) = crate::cli::answers::untold(&db, &session, &mut seen).unwrap_or_default();
    if f.boards.is_empty() && own.is_empty() && adopted.is_none() {
        return Ok(None);
    }
    let own = own.iter().map(|l| format!("- {l}\n")).collect::<String>();
    let taken = own.chars().count();
    let text = if event == "UserPromptSubmit" {
        if seen_path.is_none() {
            return Ok(None);
        }
        let text = match adopted {
            Some((line, true)) => start_text(&db, &f, &session, &cwd, &mut seen, taken)?.map(|t| format!("{line}\n{t}")).or(Some(line)),
            Some((line, false)) => prompt_text(&db, &f, &session, &cwd, folder.as_deref(), &mut seen, started)?.map(|t| format!("{line}\n{t}")).or(Some(line)),
            None => prompt_text(&db, &f, &session, &cwd, folder.as_deref(), &mut seen, started)?,
        };
        remember::began(&mut seen, crate::model::time::now_ts() as i64);
        text
    } else {
        start_text(&db, &f, &session, &cwd, &mut seen, taken)?
    };
    seen.retain(|k| !left.contains(k));
    let text = match if seen_path.is_some() { outdated(&mut seen) } else { None } {
        Some(l) => Some(text.map(|t| format!("{l}\n{t}")).unwrap_or(l)),
        None => text,
    };
    let text = if own.is_empty() { text } else { Some(own + text.as_deref().unwrap_or("")).map(|t| t.trim_end().to_string()) };
    if let Some(path) = seen_path {
        notice::save(&path, seen)?;
    }
    let Some(text) = text else { return Ok(None) };
    let out = json!({"hookSpecificOutput": {"hookEventName": event, "additionalContext": wrapped(&text)}});
    Ok(Some(crate::model::text::ascii_json(&out)))
}
