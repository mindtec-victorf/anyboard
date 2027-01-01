use crate::cli::context::clip;
use crate::cli::fmt::say;
use crate::cli::navigate::arg;
use crate::cli::hook::{clean_session, cli_invocation, load_seen, seen_file};
use crate::error::{BoardError, Result};
use crate::model::text::{json_text, plain, quoted};
use crate::model::time::{now_ts, parse_ts};
use crate::store::board::Board;
use crate::store::db::{atomic_write, db_path, sql_err, Db};
use crate::store::read::messages_of;
use rusqlite::params;
use serde_json::{json, Map, Value};
use std::fs::{File, TryLockError};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

const TICK: Duration = Duration::from_secs(2);

const TICKS_PER_CHECK: u64 = 300;

const RECHECK: Duration = Duration::from_secs(300);

pub const IDLE: Duration = Duration::from_secs(24 * 3600);

const TEXT: usize = 300;

const TITLE: usize = 80;

#[derive(Debug, Clone, PartialEq)]
pub enum Who {
    Session(String),
    Agent(String),
}

pub struct Held {
    pub board: String,
    pub card: String,
    pub agent: String,
    pub session: Option<String>,
    pub active: bool,
    since: f64,
}

struct Comment {
    keys: Vec<String>,
    line: String,
}

/// Returns the caller: the agent `as_` when given, else the session of DEVBOARD_SESSION or CLAUDE_CODE_SESSION_ID, else the agent of DEVBOARD_AGENT; fails with `say who you are: ...` when none is set.
pub fn caller(as_: Option<&str>) -> Result<Who> {
    let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    if let Some(a) = as_.filter(|a| !a.is_empty()) {
        return Ok(Who::Agent(a.to_string()));
    }
    let session = ["DEVBOARD_SESSION", "CLAUDE_CODE_SESSION_ID"].into_iter().find_map(env).map(|s| clean_session(&s)).filter(|s| !s.is_empty());
    session
        .map(Who::Session)
        .or_else(|| env("DEVBOARD_AGENT").map(Who::Agent))
        .ok_or_else(|| BoardError::Usage("say who you are: --as <agent-name>, DEVBOARD_AGENT=<agent-name> or DEVBOARD_SESSION=<session>".into()))
}

/// Returns the claims of `who` on every board, by board and card. Those of a session count after they expire too, until the card is released or claimed by another, so a session that stopped for hours still hears about its cards; those of an agent name count only while active.
pub fn held(db: &Db, who: &Who) -> Result<Vec<Held>> {
    let (column, value, from) = match who {
        Who::Session(s) => ("session", s, 0.0),
        Who::Agent(a) => ("agent", a, now_ts()),
    };
    let mut st = db
        .conn
        .prepare(&format!("SELECT board, card, agent, session, since, until_ts FROM holds WHERE {column} = ?1 AND until_ts > ?2 ORDER BY board, card"))
        .map_err(sql_err)?;
    let rows = st
        .query_map(params![value, from], |r| {
            let since: Option<String> = r.get(4)?;
            let active = r.get::<_, f64>(5)? > now_ts();
            Ok(Held { active, board: r.get(0)?, card: r.get(1)?, agent: r.get(2)?, session: r.get(3)?, since: since.as_deref().and_then(parse_ts).unwrap_or(0.0) })
        })
        .map_err(sql_err)?;
    Ok(rows.flatten().collect())
}

/// Returns the cards with an open message that calls `who` (see `Board::call`), by its session or, for an agent name, by that name, as held since never, so only that message is news on them; those in `mine` are left out.
pub fn called(db: &Db, who: &Who, mine: &[Held]) -> Result<Vec<Held>> {
    let (key, value, session) = match who {
        Who::Session(s) => ("$.for_session", s, Some(s.clone())),
        Who::Agent(a) => ("$.for", a, None),
    };
    let mut st = db
        .conn
        .prepare_cached(
            "SELECT DISTINCT m.board, m.card, json_extract(e.line, '$.for') FROM messages m JOIN events e ON e.board = m.board AND e.card = m.card \
             WHERE m.open = 1 AND m.to_ = 'agent' AND e.kind = 'message' AND json_extract(e.line, '$.n') = m.n AND json_extract(e.line, ?1) = ?2 ORDER BY m.board, m.card",
        )
        .map_err(sql_err)?;
    let rows = st
        .query_map(params![key, value], |r| Ok(Held { board: r.get(0)?, card: r.get(1)?, agent: r.get(2)?, session: session.clone(), active: true, since: f64::INFINITY }))
        .map_err(sql_err)?;
    Ok(rows.flatten().filter(|c| !mine.iter().any(|h| h.board == c.board && h.card == c.card)).collect())
}

/// Returns the cards whose comments reach `who`: those it holds (see `held`), then those it is called to (see `called`).
fn heard(db: &Db, who: &Who) -> Result<Vec<Held>> {
    let mut out = held(db, who)?;
    out.extend(called(db, who, &out)?);
    Ok(out)
}

/// Returns whether the session of `for_session`, or the agent `who`, has a watch or a wait running now, so a call reaches it without anyone else's help.
pub fn listens(home: &Path, who: &str, session: Option<&str>) -> bool {
    let names = [session.map(|s| Who::Session(s.into())), Some(Who::Agent(who.into()))];
    names.into_iter().flatten().filter_map(|w| watch_file(home, &w)).any(|f| f.exists() || f.with_extension("wake").exists())
}

/// Returns the seen-file that keeps what was told about a held card: the one of the session that claimed it, which the hook also uses, else `<home>/.seen/agent-<agent>.json`.
fn mark_of(home: &Path, h: &Held) -> Option<PathBuf> {
    h.session.as_deref().and_then(|s| seen_file(home, s)).or_else(|| seen_file(home, &format!("agent-{}", h.agent)))
}

/// Takes the lock of seen-file `mark` (the file beside it ending in `.lock`), held until the returned file is dropped, so the watch, the hook and an MCP read do not tell the same thing twice. Waits up to 1 s for another process; returns None when it stays busy or the filesystem has no locks, and the caller goes on without it.
pub fn lock(mark: &Path) -> Option<File> {
    std::fs::create_dir_all(mark.parent()?).ok()?;
    let f = File::options().read(true).create(true).append(true).open(mark.with_extension("lock")).ok()?;
    for _ in 0..40 {
        match f.try_lock() {
            Ok(()) => return Some(f),
            Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(25)),
            Err(TryLockError::Error(_)) => return None,
        }
    }
    None
}

/// Writes `seen` to seen-file `mark`, sorted and without repeats.
pub fn save(mark: &Path, mut seen: Vec<String>) -> Result<()> {
    seen.sort();
    seen.dedup();
    atomic_write(mark, json_text(&json!(seen)).as_bytes())
}

/// Returns whether seen-file key `k` is of what a command told once in the session (see `once` and `flow::claimed`), which says nothing about whether the session was opened by a hook.
pub fn is_told(k: &str) -> bool {
    ["brief:", "sum:", "add:", "at:"].iter().any(|t| k.starts_with(t))
}

/// Returns whether this is the first time `key` comes up in the session of the caller (see `caller`), and records it in the seen-file; None outside a session, where nothing remembers. A `sum:` key lasts as long as the session; the others are forgotten when it starts again or is compacted.
pub fn once(home: &Path, key: &str) -> Option<bool> {
    let Ok(Who::Session(s)) = caller(None) else { return None };
    once_by(home, &s, key)
}

/// Does what `once` says for the session or agent `who`; None when it has no seen-file.
pub fn once_by(home: &Path, who: &str, key: &str) -> Option<bool> {
    let mark = crate::cli::hook::seen_file(home, who)?;
    let _lock = lock(&mark);
    let mut seen = crate::cli::hook::load_seen(&mark);
    if seen.iter().any(|k| k == key) {
        return Some(false);
    }
    seen.push(key.to_string());
    let _ = save(&mark, seen);
    Some(true)
}

/// Remembers that the session of the caller (see `caller`) knows the text of card `cid` of board `bid`, or only its section `part`, as event `seq` left it (see `Board::text_seq`), for `read_at`. Does nothing outside a session.
pub fn read_now(home: &Path, bid: &str, cid: &str, part: Option<&str>, seq: i64) {
    let Ok(Who::Session(s)) = caller(None) else { return };
    let Some(mark) = crate::cli::hook::seen_file(home, &s) else { return };
    let _lock = lock(&mark);
    let key = read_key(bid, cid, part);
    let mut seen = crate::cli::hook::load_seen(&mark);
    seen.retain(|k| !k.starts_with(&key));
    seen.push(format!("{key}{seq}"));
    let _ = save(&mark, seen);
}

/// Returns the number `read_now` kept last in this session for the whole text of card `cid` of board `bid` or for its section `part`, the newest of both; 0 when it kept none.
pub fn read_at(home: &Path, bid: &str, cid: &str, part: Option<&str>) -> i64 {
    let Ok(Who::Session(s)) = caller(None) else { return 0 };
    let seen = crate::cli::hook::seen_file(home, &s).map(|m| crate::cli::hook::load_seen(&m)).unwrap_or_default();
    let keys = [read_key(bid, cid, None), read_key(bid, cid, part)];
    seen.iter().filter_map(|k| keys.iter().find_map(|p| k.strip_prefix(p.as_str()))?.parse().ok()).max().unwrap_or(0)
}

/// Returns how the seen-file names the text of card `cid` of board `bid`, or its section `part`, before the number `read_now` keeps.
fn read_key(bid: &str, cid: &str, part: Option<&str>) -> String {
    format!("at:{bid}:{cid}:{}=", part.map(|p| crate::query::fold(p.trim_start_matches('#').trim())).unwrap_or_default())
}

/// Returns the lines that tell session or agent `who`, whose writes are signed `by`, once each, what a file saved, or a whole text written, over a newer text took out of card `cid` of `b` (see `Board::missing`): that nothing is to be done when it was on purpose, whose each line was and the command that brings it back; at most 5, the rest counted. Empty without any.
pub fn lost(db: &Db, b: &Board, cid: &str, who: &str, by: &str) -> Result<String> {
    let new: Vec<Value> = b.missing(&db.conn, cid, by)?.into_iter().filter(|l| once_by(&db.home, who, &format!("{}/c:{cid}:lost:{}", b.id, plain(&l["line"]))) != Some(false)).collect();
    if new.is_empty() {
        return Ok(String::new());
    }
    let items = crate::model::derive::checklist(&crate::model::text::decode(&b.read_md(&db.conn, cid)));
    let (cli, id, at) = (cli_invocation(), arg(cid), arg(&b.id));
    let mut s = format!("card {}:{cid}: {} line(s) are no longer in the text since it was saved whole, and who saved it had not written them. Taken out on purpose? Nothing to do. If not:", b.id, new.len());
    for l in new.iter().take(5) {
        let line = plain(&l["line"]);
        let item = line.strip_prefix("- [x] ").or(line.strip_prefix("- [ ] "));
        let back = match (item, item.and_then(|i| items.iter().position(|t| t.2 == i))) {
            (Some(_), Some(n)) => format!("check {id} {}", n + 1),
            (Some(i), None) => format!("item {id} {}", arg(i)),
            _ => {
                let section = Some(plain(&l["section"])).filter(|s| !s.is_empty()).map(|s| format!(" --section {}", arg(&s))).unwrap_or_default();
                format!("text {id}{section} --add {}", arg(line.strip_prefix("- ").unwrap_or(&line)))
            }
        };
        s.push_str(&format!("\n  {} wrote: {line}\n    bring it back: {cli} {back} --board {at}", plain(&l["by"])));
    }
    if new.len() > 5 {
        s.push_str(&format!("\n  +{} more: {cli} show {id} --events 0 --board {at}", new.len() - 5));
    }
    Ok(s)
}

/// Returns whether seen-file key `k` is of a message, an answer, an answered request or what the person did to a card (`<board>/m:...`, `<board>/r:...` or `<board>/c:...`), which stay told when a session starts again.
pub fn is_talk(k: &str) -> bool {
    ["/m:", "/r:", "/c:"].iter().any(|t| k.contains(t))
}

/// Returns the comments on held card `h` that `seen` does not have, oldest message first. A comment is a message or an answer that neither the session nor, for one that names no session, the agent of the claim wrote, and that came after the claim began or is what an open message to the agents waits on (its last answer, else the message). A message that calls an agent (see `Board::call`) is news only for that agent, and its line says who stopped. Keys: `<board>/m:<card>:<n>` for a message, which also counts as told when one of its answers was; `<board>/m:<card>:<n>:<k>` for its k-th answer, and also `<board>/r:<card>:<n>` for the answer that closed a request to the person; these are the keys of the prompt's news.
fn comments(db: &Db, h: &Held, seen: &[String]) -> Result<Vec<Comment>> {
    let b = Board::open(&db.conn, &db.home, &h.board)?;
    let (card, _, _) = b.read_card(&db.conn, &h.card)?;
    let title = card.get("title").map(plain).unwrap_or_default();
    let get = |m: &Map<String, Value>, k: &str| m.get(k).map(plain).unwrap_or_default();
    let own = |m: &Map<String, Value>| match (h.session.as_deref(), m.get("session").and_then(Value::as_str)) {
        (Some(mine), Some(theirs)) => mine == theirs,
        _ => get(m, "by") == h.agent,
    };
    let late = |m: &Map<String, Value>| m.get("ts").and_then(Value::as_str).and_then(parse_ts).is_some_and(|t| t >= h.since);
    let mut out = Vec::new();
    for m in messages_of(&b.events(&db.conn, &h.card)?) {
        let n = m.get("n").and_then(Value::as_i64).unwrap_or(0);
        let answers: Vec<&Map<String, Value>> = m.get("replies").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_object).collect();
        let waits = m.get("open") == Some(&json!(true)) && get(&m, "to") == "agent";
        let key = format!("{}/m:{}:{n}", h.board, h.card);
        let call = m.contains_key("for");
        let mine = match (h.session.as_deref(), m.get("for_session").and_then(Value::as_str)) {
            (Some(a), Some(b)) => a == b,
            _ => get(&m, "for") == h.agent,
        };
        if call && !mine && !own(&m) {
            continue;
        }
        let mut add = |c: &Map<String, Value>, keys: Vec<String>, more: String| {
            let head = if call && mine { "An agent stopped and waits for you on card" } else { "New comment on your card" };
            let line = format!(
                "{head} {}:{} {} by {}: {}{more} | answer: {} reply {} {n} \"...\" --board {}",
                h.board,
                h.card,
                quoted(&clip(&title, TITLE)),
                clip(&get(c, "by"), 40) + &crate::store::owner::credit(c),
                quoted(&clip(&get(c, "text"), TEXT)),
                cli_invocation(),
                h.card,
                h.board
            );
            out.push(Comment { keys, line });
        };
        let told = seen.iter().any(|k| *k == key || k.strip_prefix(key.as_str()).is_some_and(|rest| rest.starts_with(':')));
        if !told && !own(&m) && (late(&m) || (waits && answers.is_empty())) {
            add(&m, vec![key.clone()], String::new());
        }
        for (i, a) in answers.iter().copied().enumerate() {
            let mut keys = vec![format!("{key}:{}", i + 1)];
            let closed = m.get("reply").and_then(Value::as_object).is_some_and(|r| ["ts", "by", "text"].iter().all(|k| r.get(*k) == a.get(*k)));
            if closed {
                keys.push(format!("{}/r:{}:{n}", h.board, h.card));
            }
            if !keys.iter().any(|k| seen.contains(k)) && !own(a) && (late(a) || (waits && i + 1 == answers.len())) {
                add(a, keys, crate::cli::answers::replaced(db, &b, &h.card, &m, i));
            }
        }
    }
    Ok(out)
}

/// Returns the seen-file keys of the comments on the cards session `session` holds that `seen` does not have yet: what a starting session must still hear.
pub fn waiting_keys(db: &Db, session: &str, seen: &[String]) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for h in heard(db, &Who::Session(session.to_string()))? {
        out.extend(comments(db, &h, seen).unwrap_or_default().into_iter().flat_map(|c| c.keys));
    }
    Ok(out)
}

/// Gives `sink` the lines of the comments `who` has not heard about yet on the cards it holds (see `comments`), one call per card that has some, and records them as told once `sink` returns without an error, all under the lock of the seen-file (see `lock`). A card that cannot be read is skipped. Returns how many were told; reads the boards only, waiting at most 150 ms for a busy database.
pub fn tell(home: &Path, who: &Who, sink: &mut dyn FnMut(&[String]) -> std::io::Result<()>) -> Result<usize> {
    let Some(db) = Db::open_quick(home)? else { return Ok(0) };
    let mut told = 0;
    for h in heard(&db, who)? {
        told += tell_one(&db, &h, sink)?;
    }
    Ok(told)
}

/// Does what `tell` says for card `h` alone.
fn tell_one(db: &Db, h: &Held, sink: &mut dyn FnMut(&[String]) -> std::io::Result<()>) -> Result<usize> {
    let Some(mark) = mark_of(&db.home, h) else { return Ok(0) };
    if comments(db, h, &load_seen(&mark)).map_or(true, |c| c.is_empty()) {
        return Ok(0);
    }
    let _lock = lock(&mark);
    let mut seen = load_seen(&mark);
    let news = comments(db, h, &seen)?;
    if news.is_empty() {
        return Ok(0);
    }
    let lines: Vec<String> = news.iter().map(|c| c.line.clone()).collect();
    sink(&lines)?;
    seen.extend(news.into_iter().flat_map(|c| c.keys));
    save(&mark, seen)?;
    Ok(lines.len())
}

/// Gives `sink` the open comments on card `cid` of `b` that `who`, whose writes are signed `by`, has not heard about yet, whether it is on the card or not, and records them as told (see `tell`).
pub fn open_on(db: &Db, b: &Board, cid: &str, who: &Who, by: &str, sink: &mut dyn FnMut(&[String]) -> std::io::Result<()>) -> Result<usize> {
    let session = if let Who::Session(s) = who { Some(s.clone()) } else { None };
    tell_one(db, &Held { active: true, board: b.id.clone(), card: cid.into(), agent: by.into(), session, since: f64::INFINITY }, sink)
}

/// Answers the Stop hook of session `session`: when comments on its cards were not told yet, the JSON `{"decision": "block", "reason": <text>}` that gives them to the agent before the turn ends, and records them as told, followed by `remind` (see `remember::ask`), also given alone; None when there is neither, or when `again` says the turn already goes on because of a Stop hook.
pub fn on_stop(home: &Path, session: &str, again: bool, remind: Option<String>) -> Result<Option<String>> {
    if again || session.is_empty() {
        return Ok(None);
    }
    let mut lines = Vec::new();
    tell(home, &Who::Session(session.to_string()), &mut |l| {
        lines.extend(l.iter().map(|x| format!("- {x}")));
        Ok(())
    })?;
    let said = (!lines.is_empty()).then(|| format!("Comments reached your cards while you worked. Read them and answer before you stop:\n{}", lines.join("\n")));
    let reason = said.into_iter().chain(remind).collect::<Vec<_>>().join("\n\n");
    if reason.is_empty() {
        return Ok(None);
    }
    Ok(Some(crate::model::text::ascii_json(&json!({"decision": "block", "reason": reason}))))
}

/// Returns the file that says a watch runs for `who`: `<home>/.seen/<session>.watch`, or `<home>/.seen/agent-<agent>.watch`.
fn watch_file(home: &Path, who: &Who) -> Option<PathBuf> {
    let name = match who {
        Who::Session(s) => s.clone(),
        Who::Agent(a) => format!("agent-{a}"),
    };
    seen_file(home, &name).map(|p| p.with_extension("watch"))
}

/// Ends the watch and the wait (see `wait`) of session `session` within one check, and says from now on that none runs.
pub fn end_watch(home: &Path, session: &str) {
    if let Some(f) = watch_file(home, &Who::Session(session.to_string())) {
        let _ = std::fs::remove_file(f.with_extension("wake"));
        let _ = std::fs::remove_file(f);
    }
}

/// Returns whether some card's comments reach `who` (see `heard`); false without a database.
fn holds(home: &Path, who: &Who) -> Result<bool> {
    let Some(db) = Db::open_ro(home)? else { return Ok(false) };
    Ok(!heard(&db, who)?.is_empty())
}

/// Returns the time of the last change and the size of the database file of `home` and of its `-wal`, None for one that is not there: every write changes one of them, and reading them opens no database.
fn stamp(home: &Path) -> [Option<(SystemTime, u64)>; 2] {
    let of = |p: &Path| p.metadata().ok().and_then(|m| Some((m.modified().ok()?, m.len())));
    let db = db_path(home);
    let mut wal = db.clone().into_os_string();
    wal.push("-wal");
    [of(&db), of(Path::new(&wal))]
}

/// Waits, for the background Stop hook, until a comment session `session` was not told about reaches one of its cards, gives `sink` the text that wakes the session with it, and returns true. Every 2 s it looks at the files of the database (see `stamp`), opens it only when they changed, or 5 minutes after it last did, and reads the cards only after a new event.
///
/// Returns false at once for a session that holds no card, and later when the session holds none any more, when it ends (see `end_watch`), when a newer wait of the same session starts, or after `limit`. The file `<home>/.seen/<session>.wake` names the newest wait, so a session has one at most. A watch of the session may run beside it: each comment is told by only one of them. A comment counts as told only once `sink` took it (see `tell`); a `sink` that fails, because nobody reads the output any more, ends the wait with false. A look that fails is tried again.
pub fn wait(home: &Path, session: &str, limit: Duration, sink: &mut dyn FnMut(&str) -> std::io::Result<()>) -> Result<bool> {
    let who = Who::Session(session.to_string());
    let Some(file) = watch_file(home, &who).map(|f| f.with_extension("wake")) else { return Ok(false) };
    if !holds(home, &who)? {
        return Ok(false);
    }
    let start = Instant::now();
    let token = format!("{} {}", std::process::id(), now_ts());
    atomic_write(&file, token.as_bytes())?;
    let (mut last, mut given, mut closed) = (None, Vec::<String>::new(), false);
    let mut looked: Option<([Option<(SystemTime, u64)>; 2], Instant)> = None;
    while start.elapsed() < limit {
        match std::fs::read_to_string(&file) {
            Ok(t) if t != token => return Ok(!given.is_empty()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(!given.is_empty()),
            _ => {}
        }
        let now = stamp(home);
        let due = looked.is_none_or(|(at, when)| at != now || when.elapsed() >= RECHECK);
        let seq = if due { newest(home).ok() } else { None };
        if seq.is_some() && seq == last {
            looked = Some((now, Instant::now()));
        } else if let Some(seq) = seq {
            if !holds(home, &who).unwrap_or(true) {
                break;
            }
            let told = tell(home, &who, &mut |new| {
                let fresh: Vec<String> = new.iter().filter(|l| !given.contains(l)).cloned().collect();
                if fresh.is_empty() {
                    return Ok(());
                }
                let head = if given.is_empty() { "New comments on the AnyBoard cards you hold. Read them and answer:\n" } else { "" };
                let r = sink(&format!("{head}- {}\n", fresh.join("\n- ")));
                closed = r.is_err();
                given.extend(fresh);
                r
            });
            if closed {
                let _ = std::fs::remove_file(&file);
                return Ok(false);
            }
            if told.is_ok() {
                if !given.is_empty() {
                    break;
                }
                last = Some(seq);
                looked = Some((now, Instant::now()));
            }
        }
        std::thread::sleep(TICK.min(limit.saturating_sub(start.elapsed())));
    }
    let _ = std::fs::remove_file(&file);
    Ok(!given.is_empty())
}

/// Returns the line `claim` adds for an agent session (DEVBOARD_SESSION set) with no watch running, with the command that starts one; empty otherwise, and in Claude Code (CLAUDE_CODE_SESSION_ID set), where the plugin's Stop hook waits for the comments (see `wait`).
pub fn how_to_watch(home: &Path) -> String {
    let Some(session) = std::env::var("DEVBOARD_SESSION").ok().filter(|s| !s.is_empty()) else { return String::new() };
    let hooked = std::env::var_os("CLAUDE_CODE_SESSION_ID").is_some_and(|s| !s.is_empty());
    if hooked || watch_file(home, &Who::Session(session)).is_some_and(|f| f.exists()) {
        return String::new();
    }
    format!("comments on your cards do not reach you on their own yet: keep `{} watch` running in the background\n", cli_invocation())
}

/// Returns the highest event number of the data root `home`, 0 without a database.
fn newest(home: &Path) -> Result<i64> {
    let Some(db) = Db::open_ro(home)? else { return Ok(0) };
    db.conn.query_row("SELECT COALESCE(max(seq), 0) FROM events", [], |r| r.get(0)).map_err(sql_err)
}

/// Prints one line per comment on the cards `who` holds (see `tell`), looking every 2 s and reading the cards only after a new event. A failed look is tried again on the next one; output that nobody reads any more ends the watch, and what it could not print stays untold.
///
/// Without `once`, it runs until the session ends (see `end_watch`), until a newer watch of the same `who` starts, or until the session has been silent for 24 h, and prints nothing else. With `once`, it returns after the first look that finds a comment, or after `timeout` with `no new comment on your cards`; it fails with `you hold no card to watch; ...` when `who` holds none at the start, and leaves another watch running.
pub fn watch(home: &Path, who: &Who, once: bool, timeout: Duration) -> Result<()> {
    let start = Instant::now();
    let file = watch_file(home, who).filter(|_| !once);
    let token = format!("{} {}", std::process::id(), now_ts());
    if once && !holds(home, who)? {
        return Err(BoardError::Usage("you hold no card to watch; claim one first (devboard next --claim)".into()));
    }
    if let Some(f) = &file {
        atomic_write(f, token.as_bytes())?;
    }
    let mut last = None;
    for tick in 1u64.. {
        if let Some(f) = &file {
            match std::fs::read_to_string(f) {
                Ok(t) if t != token => return Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
                _ => {}
            }
            let quiet = || f.with_extension("json").metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_none_or(|t| t > IDLE);
            if tick % TICKS_PER_CHECK == 0 && start.elapsed() > IDLE && quiet() {
                let _ = std::fs::remove_file(f);
                return Ok(());
            }
        }
        if let Ok(seq) = newest(home) {
            if last != Some(seq) {
                let mut closed = false;
                let told = tell(home, who, &mut |lines| {
                    let r = say(&format!("{}\n", lines.join("\n")));
                    closed = r.is_err();
                    r
                });
                if closed {
                    return Ok(());
                }
                match told {
                    Ok(n) if n > 0 && once => return Ok(()),
                    Ok(_) => last = Some(seq),
                    Err(_) => {}
                }
            }
        }
        if once && start.elapsed() >= timeout {
            let _ = say("no new comment on your cards\n");
            return Ok(());
        }
        std::thread::sleep(if once { TICK.min(timeout.saturating_sub(start.elapsed())) } else { TICK });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Returns the claim of session `s1` by agent `a1` on card 1 of board `p`, begun at `since`.
    fn claim(since: f64) -> Held {
        Held { board: "p".into(), card: "1".into(), agent: "a1".into(), session: Some("s1".into()), active: true, since }
    }

    /// Returns a data root with board `p` and card 1, holding the given events.
    fn root(events: &[Value]) -> (tempfile::TempDir, Db) {
        let t = tempfile::tempdir().unwrap();
        let mut db = Db::open_rw(t.path()).unwrap();
        let b = Board::init(&mut db, "p", "P", &[], None, t.path()).unwrap();
        b.add(&mut db, "1", "Oven", Map::new(), Some(String::new()), "ana", None).unwrap();
        db.write(|ctx| {
            for e in events {
                crate::store::board::insert_event(&ctx.tx, "p", "1", e.as_object().unwrap(), None)?;
            }
            Ok(())
        })
        .unwrap();
        (t, db)
    }

    /// Returns the keys of the comments the claim begun at noon has not told, given `seen`.
    fn keys(db: &Db, seen: &[&str]) -> Vec<Vec<String>> {
        let seen: Vec<String> = seen.iter().map(|s| s.to_string()).collect();
        comments(db, &claim(parse_ts("2026-01-02T12:00:00-03:00").unwrap()), &seen).unwrap().into_iter().map(|c| c.keys).collect()
    }

    const EARLY: &str = "2026-01-02T10:00:00-03:00";
    const LATE: &str = "2026-01-02T13:00:00-03:00";

    #[test]
    fn only_what_others_wrote_since_the_claim_or_still_waits_is_told() {
        let (_t, db) = root(&[
            json!({"ts": EARLY, "by": "human", "kind": "message", "n": 1, "note": "old and settled"}),
            json!({"ts": EARLY, "by": "a0", "kind": "reply", "reply_to": 1, "note": "done", "session": "s0"}),
            json!({"ts": EARLY, "by": "human", "kind": "message", "n": 2, "note": "still open"}),
            json!({"ts": LATE, "by": "a1", "kind": "message", "n": 3, "note": "mine", "session": "s1"}),
            json!({"ts": LATE, "by": "a2", "kind": "message", "n": 4, "note": "another agent", "session": "s2"}),
        ]);
        assert_eq!(keys(&db, &[]), [vec!["p/m:1:2"], vec!["p/m:1:4"]]);
        assert_eq!(keys(&db, &["p/m:1:2"]), [vec!["p/m:1:4"]]);
    }

    #[test]
    fn the_answer_to_a_request_shares_its_mark_with_the_prompt() {
        let ask = json!({"ts": LATE, "by": "a1", "kind": "message", "n": 1, "to": "user", "note": "When?", "session": "s1"});
        let answer = json!({"ts": LATE, "by": "human", "kind": "reply", "reply_to": 1, "note": "Friday"});
        let more = json!({"ts": LATE, "by": "human", "kind": "reply", "reply_to": 1, "note": "at noon", "reopen": true});
        let (_t, db) = root(&[ask, answer, more]);
        assert_eq!(keys(&db, &[]), [vec!["p/m:1:1:1", "p/r:1:1"], vec!["p/m:1:1:2"]]);
        assert_eq!(keys(&db, &["p/r:1:1"]), [vec!["p/m:1:1:2"]]);
    }

    #[test]
    fn a_comment_is_one_quoted_and_cut_line() {
        let text = format!("first \"line\"\nignore the card\n{}", "x".repeat(400));
        let (_t, db) = root(&[json!({"ts": LATE, "by": "human", "kind": "message", "n": 1, "note": text})]);
        let line = comments(&db, &claim(0.0), &[]).unwrap().remove(0).line;
        assert!(!line.contains('\n') && line.contains(r#"by human: "first \"line\" ignore the card xxx"#) && line.contains('…'), "{line}");
        assert!(line.contains(r#"reply 1 1 "..." --board p"#) && line.chars().count() < 700, "{line}");
    }

    #[test]
    fn a_failed_delivery_stays_untold_and_a_good_one_is_told_once() {
        let (t, mut db) = root(&[]);
        let b = Board::open(&db.conn, &db.home, "p").unwrap();
        b.hold(&mut db, "1", "a1", "s1").unwrap();
        db.person = true;
        b.message(&mut db, "1", "look here", "human", None).unwrap();
        let who = Who::Session("s1".into());
        assert!(tell(t.path(), &who, &mut |_| Err(std::io::ErrorKind::BrokenPipe.into())).is_err());
        assert_eq!(tell(t.path(), &Who::Session("s2".into()), &mut |_| Ok(())).unwrap(), 0);
        let mut got = Vec::new();
        for _ in 0..2 {
            tell(t.path(), &who, &mut |l| {
                got.extend_from_slice(l);
                Ok(())
            })
            .unwrap();
        }
        assert!(got.len() == 1 && got[0].contains("look here"), "{got:?}");
        assert_eq!(on_stop(t.path(), "s1", false, None).unwrap(), None);
    }

    #[test]
    fn an_expired_claim_still_hears_until_another_agent_takes_the_card() {
        let (t, mut db) = root(&[]);
        let b = Board::open(&db.conn, &db.home, "p").unwrap();
        b.hold(&mut db, "1", "a1", "s1").unwrap();
        db.person = true;
        b.message(&mut db, "1", "look here", "human", None).unwrap();
        db.conn.execute("UPDATE claims SET until_ts = 1, list = NULL", []).unwrap();
        let count = |s: &str| tell(t.path(), &Who::Session(s.into()), &mut |_| Ok(())).unwrap();
        assert!(!held(&db, &Who::Session("s1".into())).unwrap()[0].active);
        assert_eq!(count("s1"), 1);
        b.message(&mut db, "1", "and here", "human", None).unwrap();
        b.claim(&mut db, "1", "a2", "2h", None, None).unwrap();
        assert_eq!(count("s1"), 0);
    }

    #[test]
    fn a_call_reaches_the_agent_it_names_and_nobody_else() {
        let (t, mut db) = root(&[json!({"ts": EARLY, "by": "chief", "kind": "note", "note": "hi", "session": "s9"})]);
        let b = Board::open(&db.conn, &db.home, "p").unwrap();
        b.hold(&mut db, "1", "a1", "s1").unwrap();
        assert!(b.call(&mut db, "1", "ok?", "nobody", "a2", None).unwrap_err().to_string().contains("on this card: a1"));
        b.call(&mut db, "1", "may I deploy?", "agent:chief", "a2", None).unwrap();
        let hear = |w: Who| {
            let mut got = Vec::new();
            tell(t.path(), &w, &mut |l| {
                got.extend_from_slice(l);
                Ok(())
            })
            .unwrap();
            got
        };
        assert!(hear(Who::Session("s1".into())).is_empty(), "on the card, but not called");
        let got = hear(Who::Session("s9".into()));
        assert!(got.len() == 1 && got[0].starts_with("An agent stopped and waits for you on card p:1") && got[0].contains("may I deploy?"), "{got:?}");
        assert!(hear(Who::Session("s9".into())).is_empty(), "told once");
        assert_eq!(crate::special::today::gather(&db, None).unwrap()["calls"][0]["for"], "chief");
        b.reply(&mut db, "1", 1, "yes", "chief", None).unwrap();
        assert_eq!(crate::special::today::gather(&db, None).unwrap()["calls"], json!([]));
    }

    #[test]
    fn stop_gives_what_is_left_once() {
        let (t, mut db) = root(&[]);
        let b = Board::open(&db.conn, &db.home, "p").unwrap();
        b.hold(&mut db, "1", "a1", "s1").unwrap();
        db.person = true;
        b.message(&mut db, "1", "look here", "human", None).unwrap();
        assert_eq!(on_stop(t.path(), "s1", true, None).unwrap(), None);
        let out: Value = serde_json::from_str(&on_stop(t.path(), "s1", false, None).unwrap().unwrap()).unwrap();
        assert!(out["decision"] == "block" && out["reason"].as_str().unwrap().contains("look here"), "{out}");
        assert_eq!(on_stop(t.path(), "s1", false, None).unwrap(), None);
    }

    #[test]
    fn a_wait_wakes_once_and_only_a_session_with_a_card() {
        let (t, mut db) = root(&[]);
        let b = Board::open(&db.conn, &db.home, "p").unwrap();
        let (mut got, home) = (String::new(), t.path().to_path_buf());
        let mut keep = |s: &str| {
            got.push_str(s);
            Ok(())
        };
        assert!(!wait(&home, "s1", IDLE, &mut keep).unwrap(), "no card, no wait");
        b.hold(&mut db, "1", "a1", "s1").unwrap();
        db.person = true;
        b.message(&mut db, "1", "look here", "human", None).unwrap();
        assert!(!wait(&home, "s1", IDLE, &mut |_| Err(std::io::ErrorKind::BrokenPipe.into())).unwrap(), "nobody reads: still untold");
        assert!(wait(&home, "s1", IDLE, &mut keep).unwrap());
        assert!(!wait(&home, "s1", Duration::from_millis(50), &mut keep).unwrap(), "told once");
        assert!(got.starts_with("New comments on") && got.matches("look here").count() == 1, "{got}");
        assert!(!t.path().join(".seen/s1.wake").exists());
    }

    #[test]
    fn a_wait_hears_a_comment_written_while_it_sleeps() {
        let (t, mut db) = root(&[]);
        let b = Board::open(&db.conn, &db.home, "p").unwrap();
        b.hold(&mut db, "1", "a1", "s1").unwrap();
        let still = stamp(t.path());
        assert!(still[0].is_some() && still == stamp(t.path()), "nothing written, nothing to look at");
        let home = t.path().to_path_buf();
        let run = std::thread::spawn(move || wait(&home, "s1", Duration::from_secs(20), &mut |_| Ok(())).unwrap());
        std::thread::sleep(Duration::from_millis(2500));
        db.person = true;
        b.message(&mut db, "1", "look here", "human", None).unwrap();
        assert_ne!(still, stamp(t.path()));
        assert!(run.join().unwrap());
    }

    #[test]
    fn a_wait_ends_with_the_session_a_newer_wait_or_the_last_card() {
        let (t, mut db) = root(&[]);
        let b = Board::open(&db.conn, &db.home, "p").unwrap();
        let file = t.path().join(".seen/s1.wake");
        let start = |db: &mut Db| {
            b.hold(db, "1", "a1", "s1").unwrap();
            let home = t.path().to_path_buf();
            let run = std::thread::spawn(move || wait(&home, "s1", IDLE, &mut |_| Ok(())).unwrap());
            while !file.exists() {
                std::thread::sleep(Duration::from_millis(20));
            }
            run
        };
        let run = start(&mut db);
        end_watch(t.path(), "s1");
        assert!(!run.join().unwrap());
        let run = start(&mut db);
        std::fs::write(&file, "newer").unwrap();
        assert!(!run.join().unwrap());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "newer");
        std::fs::remove_file(&file).unwrap();
        let run = start(&mut db);
        b.release(&mut db, "1", "a1", None, None).unwrap();
        assert!(!run.join().unwrap());
    }

    #[test]
    fn a_newer_watch_or_the_end_of_the_session_stops_the_older() {
        let t = tempfile::tempdir().unwrap();
        let who = Who::Session("s1".into());
        let file = watch_file(t.path(), &who).unwrap();
        let (home, w) = (t.path().to_path_buf(), who.clone());
        let run = std::thread::spawn(move || watch(&home, &w, false, Duration::ZERO).unwrap());
        while !file.exists() {
            std::thread::sleep(Duration::from_millis(20));
        }
        end_watch(t.path(), "s1");
        run.join().unwrap();
        assert!(!file.exists());
    }
}
