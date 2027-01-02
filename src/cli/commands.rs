use crate::cli::args::{default_by, Cli, Cmd, Common, Fields};
use crate::cli::context::clip;
use crate::model::text::{decode, flat};
use crate::cli::fmt::{either, ev_line, ev_short, fmt_value, json_out, line, out, plain, warn};
use crate::cli::navigate;
use crate::cli::screen::{Sheet, ABOVE, READING, SHOWN};
use crate::error::{BoardError, Result};
use crate::model::derive::round_half_even;
use crate::store::board::Board;
use crate::store::db::{home, Db};
use crate::store::flow::Step;
use crate::special::{link_view, AnyBoard};
use crate::store::home::pick;
use crate::store::outside;
use crate::store::owner::Caller;
use crate::store::read::agents_on;
use serde_json::{json, Map, Value};
use std::path::PathBuf;

pub struct Ctx {
    pub home: PathBuf,
    pub cwd: PathBuf,
    pub only: Option<Caller>,
}

impl Ctx {
    /// Returns the context of this process: the data root and the current folder.
    pub fn from_env() -> Ctx {
        Ctx { home: home(), cwd: std::env::current_dir().unwrap_or_default(), only: None }
    }

    /// Opens the database read-only, limited to the boards of `only` (see `Db::only`); a data root without a database reads as an empty one.
    pub fn ro(&self) -> Result<Option<Db>> {
        let mut db = match Db::open_ro(&self.home)? {
            Some(d) => d,
            None => Db::empty(&self.home)?,
        };
        crate::store::owner::admit(&mut db, self.only.as_ref())?;
        Ok(Some(db))
    }

    /// Opens the database for writing, creating it when missing, limited to the boards of `only` (see `Db::only`).
    pub fn rw(&self) -> Result<Db> {
        let mut db = Db::open_rw(&self.home)?;
        crate::store::owner::admit(&mut db, self.only.as_ref())?;
        Ok(db)
    }
}

/// Returns the writer name of a command: `--by` when given, else the default (`DEVBOARD_AGENT`, `BOARD_ACTOR`, `agent`).
pub(super) fn by_of(c: &Common) -> String {
    c.by.clone().unwrap_or_else(default_by)
}

/// Returns an I/O error on `path` as `BoardError::Io` with the text `<path>: <message>`.
pub(super) fn os_error(e: &std::io::Error, path: &str) -> BoardError {
    BoardError::Io(crate::model::text::io_text(e, path))
}

/// Builds the field changes of `add`/`set` from the flags, in the same order as devboard 0.7: title (set only), status (`auto` = null), progress, started, blocked, waiting, assignee, priority, tags (current tags plus `--tag`, minus `--untag`, de-duplicated in order), estimate, due, situation and next.
fn changes_from(title: Option<&str>, f: &Fields, current_tags: &[String], current_refs: &[String]) -> Map<String, Value> {
    let mut ch = Map::new();
    if let Some(t) = title {
        ch.insert("title".into(), json!(t));
    }
    if let Some(s) = &f.status {
        ch.insert("status".into(), if s == "auto" { Value::Null } else { json!(s) });
    }
    if let Some(p) = f.progress {
        ch.insert("progress".into(), json!(p));
    }
    if f.start {
        ch.insert("started".into(), json!(true));
    }
    if let Some(b) = &f.block {
        ch.insert("blocked".into(), json!(b));
    }
    if f.unblock {
        ch.insert("blocked".into(), Value::Null);
    }
    if let Some(w) = &f.wait {
        ch.insert("waiting".into(), json!(w));
    }
    if f.unwait {
        ch.insert("waiting".into(), Value::Null);
    }
    if let Some(a) = &f.assignee {
        ch.insert("assignee".into(), json!(a));
    }
    if f.unassign {
        ch.insert("assignee".into(), Value::Null);
    }
    if let Some(p) = f.priority {
        ch.insert("priority".into(), json!(p));
    }
    if f.no_priority {
        ch.insert("priority".into(), Value::Null);
    }
    if !f.tag.is_empty() || !f.untag.is_empty() {
        let mut tags: Vec<String> = Vec::new();
        for t in current_tags.iter().chain(f.tag.iter()) {
            if !tags.contains(t) {
                tags.push(t.clone());
            }
        }
        tags.retain(|t| !f.untag.contains(t));
        ch.insert("tags".into(), json!(tags));
    }
    if !f.add_ref.is_empty() || !f.unref.is_empty() {
        let mut refs: Vec<String> = current_refs.iter().chain(f.add_ref.iter()).fold(Vec::new(), |mut v, r| {
            if !v.contains(r) {
                v.push(r.clone());
            }
            v
        });
        refs.retain(|r| !f.unref.contains(r));
        ch.insert("refs".into(), json!(refs));
    }
    if let Some(p) = &f.parent {
        ch.insert("parent".into(), json!(p));
    }
    if f.no_parent {
        ch.insert("parent".into(), Value::Null);
    }
    for (k, v) in [("estimate", &f.estimate), ("spent", &f.spent), ("due", &f.due), ("situation", &f.situation), ("next", &f.next), ("color", &f.color), ("kind", &f.kind), ("url", &f.url), ("brief", &f.brief)] {
        if let Some(v) = v {
            ch.insert(k.into(), json!(v));
        }
    }
    ch
}

/// Prints to stderr `warning: the brief has <n> characters; keep it near 800 (what delivery means and the points that matter)` when `brief` is longer than 800 characters; never refuses it.
fn warn_long_brief(brief: Option<&str>) {
    let n = brief.map(|b| b.trim().chars().count()).unwrap_or(0);
    if n > 800 {
        warn(&format!("warning: the brief has {n} characters; keep it near 800 (what delivery means and the points that matter)"));
    }
}

/// Returns the briefs an agent works from for card `cid` of `tb` (see `brief_levels`) as one text, empty when there is none.
pub(super) fn brief_chain(tb: &Board, db: &Db, cid: &str) -> Result<String> {
    Ok(brief_levels(tb, db, cid)?.into_iter().map(|l| l.1).collect())
}

/// Returns the briefs an agent works from for card `cid` of `tb` as (level, line), from the widest: `board` with `board: <brief>`, then each ancestor and the card, `#<id>` with `#<id> <title>: <brief>`; levels without a brief are left out, and what another person wrote names them (see `credited`).
pub(super) fn brief_levels(tb: &Board, db: &Db, cid: &str) -> Result<Vec<(String, String)>> {
    let mut levels: Vec<(String, String)> = Vec::new();
    let mut next = Some(cid.to_string());
    let mut seen: Vec<String> = Vec::new();
    while let Some(id) = next.filter(|i| !seen.contains(i)) {
        let v = tb.signed_view(&db.conn, &tb.view(&db.conn, &id)?);
        if let Some(b) = v.get("brief").and_then(Value::as_str).filter(|b| !b.is_empty()) {
            levels.push((format!("#{id}"), format!("#{id} {}: {b}\n", v.get("title").and_then(Value::as_str).unwrap_or(""))));
        }
        next = v.get("parent").and_then(Value::as_str).map(str::to_string);
        seen.push(id);
    }
    if let Some(b) = tb.signed_brief(&db.conn)? {
        levels.push(("board".into(), format!("board: {b}\n")));
    }
    levels.reverse();
    Ok(levels)
}

/// Fails when card `cid` of `tb` (`card` as typed) is in a column that stands for done, saying that it is done and the command that reopens it.
pub(super) fn require_open(tb: &Board, db: &Db, cid: &str, card: &str) -> Result<()> {
    if crate::store::read::state_of(&tb.view(&db.conn, cid)?) != Some("done") {
        return Ok(());
    }
    Err(BoardError::Usage(format!(
        "card {card} is done; nothing was claimed. If there is more to do on it, reopen it first: devboard move {} doing --board {}",
        navigate::arg(cid),
        navigate::arg(&tb.id)
    )))
}

/// Lets agent `agent` start work on card `cid` of `tb` (a claim, or `set --start`; `card` is the id as typed) only with a plan: passes when the card text has a checklist item, the card has subtasks, `agent` already holds its claim, or a `no_checklist` event is already in its history. Otherwise, with `reason`, logs a `no_checklist` event with the reason as its note and passes; without one, fails with `card <card> has no checklist: ...`, which shows how to write one (`devboard set <card> --item "..."`) and how to go on without (`--sem-checklist "<reason>"`).
pub(super) fn require_checklist(tb: &Board, db: &mut Db, cid: &str, card: &str, agent: &str, reason: Option<&str>) -> Result<()> {
    let view = tb.view(&db.conn, cid)?;
    let (_, md, _) = tb.read_card(&db.conn, cid)?;
    let held = agents_on(&view).contains(&agent);
    let excused = tb.events(&db.conn, cid)?.iter().any(|e| e.get("kind").and_then(Value::as_str) == Some("no_checklist"));
    if !crate::model::derive::checklist(&md).is_empty() || held || excused || !tb.children_ids(&db.conn, cid)?.is_empty() {
        return Ok(());
    }
    match reason.map(str::trim).filter(|r| !r.is_empty()) {
        Some(r) => tb.log(db, cid, "no_checklist", agent, vec![("note", json!(r))]),
        None => Err(BoardError::Usage(format!(
            "card {card} has no checklist: before you work, write what delivery means as items, each with how to check it (a command, a screenshot or a criterion):\n  devboard set {card} --item \"login refuses a wrong password (cargo test --test login)\" --item \"...\"\nor say why this card needs none: --sem-checklist \"<reason>\""
        ))),
    }
}

/// Returns the line that closes the output of every question to the person (`ask`, `diverge`, an `ask` op): `Repeat in the chat: <question>`, in Portuguese when `DEVBOARD_LANG` asks for it (see `fmt::portuguese`), the question trimmed with its line breaks as spaces, so the agent also asks it in its chat answer.
fn repeat_line(question: &str) -> String {
    let head = if crate::cli::fmt::portuguese() { "Repita no chat" } else { "Repeat in the chat" };
    format!("{head}: {}\n", question.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// Returns the checklist of card text as `checklist:` and one `  <n> [ ] <item>` line per item (`[x]` when ticked), or an empty text when there is none.
pub(super) fn checklist_text(md: &str) -> String {
    let items = crate::model::derive::checklist(md);
    if items.is_empty() {
        return String::new();
    }
    let mut s = "checklist:\n".to_string();
    for (i, (_, done, text)) in items.iter().enumerate() {
        s.push_str(&format!("  {} [{}] {text}\n", i + 1, if *done { 'x' } else { ' ' }));
    }
    s
}

/// Returns the brief `brief` writes over `cur`, the brief of `whose` (`card <id>` or `board <id>`): `set` whole, or `cur` with the old text of `part` changed for its new one; None when neither is given. Fails with `the brief of <whose> has <n> copies of <old>; --replace needs exactly one` unless `cur` has the old text exactly once.
fn rebrief(cur: &str, whose: &str, set: Option<String>, part: Option<(String, String)>) -> Result<Option<String>> {
    let Some((old, new)) = part.filter(|_| set.is_none()) else { return Ok(set) };
    let n = if old.is_empty() { 0 } else { cur.matches(old.as_str()).count() };
    if n != 1 {
        return Err(BoardError::Usage(format!("the brief of {whose} has {n} copies of {old:?}; --replace needs exactly one")));
    }
    Ok(Some(cur.replacen(old.as_str(), &new, 1)))
}

/// Returns the open questions of card `cid` of `tb` to the person, one `  #<n> <question>` line each with the `reply` that records their answer, under a line that says the approval did not answer them; empty when there is none.
fn unanswered(tb: &Board, db: &Db, cid: &str) -> Result<String> {
    let open: String = crate::store::read::messages_of(&tb.events(&db.conn, cid)?)
        .iter()
        .filter(|m| m.get("to").and_then(Value::as_str) == Some("user") && m.get("open").and_then(Value::as_bool) == Some(true))
        .map(|m| format!("  #{n} {}\n    devboard reply {} {n} \"<their answer>\" --board {}\n", clip(&plain(&m["text"]), 200), navigate::arg(cid), navigate::arg(&tb.id), n = plain(&m["n"])))
        .collect();
    Ok(if open.is_empty() { open } else { format!("still open: the approval does not answer what was asked; record each answer the person gave\n{open}") })
}

/// Returns the agent name of claim/release: `--as`, else `DEVBOARD_AGENT`; fails with `say who you are: --as <agent-name> or DEVBOARD_AGENT=<agent-name> (e.g. codex-1)`.
pub(super) fn agent_name(as_: Option<&str>) -> Result<String> {
    as_.filter(|a| !a.is_empty())
        .map(str::to_string)
        .or_else(|| std::env::var("DEVBOARD_AGENT").ok().filter(|a| !a.is_empty()))
        .ok_or_else(|| BoardError::Usage("say who you are: --as <agent-name> or DEVBOARD_AGENT=<agent-name> (e.g. codex-1)".into()))
}

/// Prints `also on card <id>: <agent>[ (<item>)], ...[ — <note>]` to stderr, with the note of the first claim, when other agents are on the card and neither `by` nor another name of this agent session (`DEVBOARD_SESSION`) is; a missing card prints nothing. Claims say who is there and never block a write.
fn warn_claim(b: &AnyBoard, db: &Db, cid: &str, by: &str) {
    let Ok(view) = b.view(db, cid) else { return };
    let session = std::env::var("DEVBOARD_SESSION").ok().filter(|s| !s.is_empty());
    let one = view.get("claimed_by").map(std::slice::from_ref).unwrap_or_default();
    let claims = view.get("claims").and_then(Value::as_array).map_or(one, Vec::as_slice);
    if session.is_some() && claims.iter().any(|c| c.get("session").and_then(Value::as_str) == session.as_deref()) || agents_on(&view).contains(&by) {
        return;
    }
    if let Some(who) = crate::cli::crew::others(&view, by) {
        let why = claims[0].get("note").filter(|n| !n.is_null()).map(flat).filter(|n| !n.is_empty()).map(|n| format!(" — {n}")).unwrap_or_default();
        warn(&format!("{} {cid}: {who}{why}", either("also on card", "também no card")));
    }
}

/// Keeps the writer's claim in step with a write made from an agent session (`DEVBOARD_SESSION` set, `by` as the agent): a card now in Done drops `by`'s claim; any other card is held for `by` as `Board::hold` does when `work` is true, the write being work on the card (a checklist tick, a start, progress, a block or a wait), and left as it is when the write only talks about it or plans it (a note, an attachment, a new checklist item, a next step). Any write gives back a claim of this session that ran out with nobody on the card since (see `Board::renew`), and says so on stderr. A card this write has just put `by` on, which stays free for others to claim, is told on stderr, with the command that leaves it. Does nothing outside a session and never fails the write.
pub(super) fn auto_claim(tb: &Board, db: &mut Db, cid: &str, by: &str, work: bool) {
    let Some(session) = std::env::var("DEVBOARD_SESSION").ok().filter(|s| !s.is_empty()) else { return };
    let Ok(view) = tb.view(&db.conn, cid) else { return };
    if crate::store::read::state_of(&view) == Some("done") {
        if agents_on(&view).contains(&by) {
            let _ = tb.release(db, cid, by, None, None);
        }
    } else if tb.renew(db, cid, by, &session).unwrap_or(false) {
        warn(&format!("your claim on card {cid} had run out and nobody took it: it is yours again"));
    } else if work {
        let free = view.get("claimed_by").is_none_or(Value::is_null);
        if tb.hold(db, cid, by, &session).unwrap_or(false) && free {
            warn(&format!("you ({by}) now show as working on card {cid}; it stays free to claim. To leave it: release {cid} --board {}", tb.id));
        }
    }
}

/// Returns what the person must know to judge a waiting card without opening it, as one indented line, or nothing when the card has none of it: since when it waits (only when `since`, from its last change), its first two open checklist items with how many there are, and the last note written on it with its day (neither the one a closing session leaves nor a question to the person counts). What another person wrote comes after their name. Items are cut to 70 characters and the note to 200.
fn waiting_detail(db: &Db, bid: &str, c: &Map<String, Value>, since: bool) -> Result<String> {
    let cid = c.get("id").and_then(Value::as_str).unwrap_or("");
    let b = Board::open(&db.conn, &db.home, bid)?;
    let d = b.detail(&db.conn, cid, 0)?;
    let day = |v: &Value| v.as_str().unwrap_or("").chars().take(10).collect::<String>();
    let hands = b.hands(&db.conn, cid)?;
    let mut parts = Vec::new();
    if since {
        parts.extend(d.get("updated").map(|u| format!("since {}", day(u))));
    }
    let items = crate::model::derive::checklist(d.get("md").and_then(Value::as_str).unwrap_or(""));
    let open: Vec<&str> = items.iter().filter(|i| !i.1).map(|i| i.2.as_ref()).collect();
    if !open.is_empty() {
        let first: Vec<String> = open.iter().take(2).map(|t| crate::store::hands::item(hands.as_ref(), t, &crate::cli::today::clip(t, 70))).collect();
        parts.push(format!("{} open: {}", open.len(), first.join("; ")));
    }
    let evs = d.get("events").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    if let Some(e) = evs.iter().rev().filter(|e| e["to"] != "user").find(|e| e["note"].as_str().is_some_and(|n| !matches!(n.trim(), "" | "session ended"))) {
        parts.push(format!("last news {}: {}", day(&e["ts"]), crate::store::hands::credited(&crate::cli::today::clip(e["note"].as_str().unwrap_or(""), 200), e.as_object().and_then(crate::store::owner::theirs).as_deref())));
    }
    Ok(if parts.is_empty() { String::new() } else { format!("    {}\n", parts.join(" · ")) })
}

/// Returns the cards of board `b` that wait for the person (see `special::today::waiting`), of every board for For you, as (id on `b`, board id, card view); none on a rollout.
fn waiting_cards(db: &Db, b: &AnyBoard) -> Result<Vec<(String, String, Map<String, Value>)>> {
    let id = |c: &Map<String, Value>| c.get("id").map(plain).unwrap_or_default();
    Ok(match b {
        AnyBoard::User => crate::special::today::waiting(db, None)?.into_iter().map(|(bid, c)| (format!("{bid}:{}", id(&c)), bid, c)).collect(),
        AnyBoard::Board(b) => crate::special::today::waiting(db, Some(&b.id))?.into_iter().map(|(bid, c)| (id(&c), bid, c)).collect(),
        AnyBoard::Rollout(_) => Vec::new(),
    })
}

/// Returns what `requests --json` prints: every open request in `msgs`, then each card that waits for the person with no request, as {card, title, next, updated, assigned: true}.
fn requests_json(db: &Db, b: &AnyBoard, msgs: Vec<Map<String, Value>>) -> Result<String> {
    let asked: std::collections::HashSet<String> = msgs.iter().filter_map(|m| m.get("card")).map(plain).collect();
    let bare = waiting_cards(db, b)?.into_iter().filter(|(k, ..)| !asked.contains(k));
    let rows: Vec<Value> = bare.map(|(k, _, c)| json!({"card": k, "title": c.get("title"), "next": c.get("next"), "updated": c.get("updated"), "assigned": true})).collect();
    Ok(json_out(&Value::Array(msgs.into_iter().map(Value::Object).chain(rows).collect())))
}

/// Returns what `requests` prints for board `b`, whose open requests are `msgs`: the requests on cards that wait for the person (see `special::today::waiting`) and on linked cards, one line each (see `message_line`), then the cards that wait with no request, as `<card> assigned to the user: <next>  (<title>)`, then how many cards wait (linked ones apart) and how many requests were left out for being on finished cards or ideas for later.
fn requests_text(db: &Db, b: &AnyBoard, msgs: &[Map<String, Value>]) -> Result<String> {
    let (every, at) = match b {
        AnyBoard::User => (true, " --board user".to_string()),
        AnyBoard::Board(b) => (false, format!(" --board {}", navigate::arg(&b.id))),
        AnyBoard::Rollout(_) => return Ok("nothing waiting for the user\n".into()),
    };
    let field = |c: &Map<String, Value>, k: &str| c.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let cards = waiting_cards(db, b)?;
    let mut told = false;
    let (mut s, mut left) = (String::new(), 0);
    let mut linked = std::collections::BTreeSet::new();
    for (i, m) in msgs.iter().enumerate() {
        let card = field(m, "card");
        let own = cards.iter().find(|(k, ..)| *k == card);
        if own.is_none() {
            if every || !card.contains(':') {
                left += 1;
                continue;
            }
            linked.insert(card.clone());
        }
        s.push_str(&(message_line(&titled(db, b, m), &at) + "\n"));
        if let Some((_, bid, c)) = own.filter(|_| !msgs[i + 1..].iter().any(|n| field(n, "card") == card)) {
            let detail = waiting_detail(db, bid, c, false)?;
            told |= !detail.is_empty();
            s.push_str(&detail);
        }
    }
    for (k, bid, c) in cards.iter().filter(|(k, ..)| !msgs.iter().any(|m| field(m, "card") == *k)) {
        let c = &Board::open(&db.conn, &db.home, bid)?.signed_view(&db.conn, c);
        let next = c.get("next").filter(|n| crate::model::text::truthy(Some(n))).map(|n| format!(": {}", flat(n))).unwrap_or_default();
        s.push_str(&format!("{k} assigned to the user{next}  ({})\n", c.get("title").map(flat).unwrap_or_default()));
        s.push_str(&waiting_detail(db, bid, c, true)?);
        told = true;
    }
    if cards.is_empty() && linked.is_empty() {
        s.push_str("nothing waiting for the user\n");
    } else {
        let more = if linked.is_empty() { String::new() } else { format!(", plus {} linked from other boards", linked.len()) };
        s.push_str(&format!("{} card(s) waiting for the user{more}\n", cards.len()));
        if told {
            s.push_str("this is enough to tell the user what waits; ask them about one whose news say it is settled, and open a card only to work on it\n");
        }
    }
    if left > 0 {
        s.push_str(&format!("{left} request(s) on finished cards or ideas for later left out (requests --json has them)\n"));
    }
    Ok(s)
}

/// Returns message `m` of board `b` with the title of its card by who wrote it (see `hands::signed_rows`).
fn titled(db: &Db, b: &AnyBoard, m: &Map<String, Value>) -> Map<String, Value> {
    let row = json!({"id": m.get("card"), "title": m.get("title")});
    let mut m = m.clone();
    m.insert("title".into(), crate::store::hands::signed_rows(db, Some(&b.id()), &[row])[0]["title"].clone());
    m
}

/// Returns one inbox or requests line: `<card>#<n> <time to the minute> <by>: <text>  (<title>)`, `<by> to <agent>` when it calls one agent by name, with the time, writer and text of the message's last answer when its thread has any, and then how many entries came before it and the command that shows them, `at` being its ` --board <id>` or nothing.
fn message_line(m: &Map<String, Value>, at: &str) -> String {
    let replies = m.get("replies").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    let last = replies.last().and_then(Value::as_object).unwrap_or(m);
    let before = if replies.is_empty() { String::new() } else { format!("  +{} before it: show {} --events 0{at}", replies.len(), navigate::arg(&plain(&m["card"]))) };
    let ts: String = last.get("ts").and_then(Value::as_str).unwrap_or("").chars().take(16).collect::<String>().replace('T', " ");
    format!(
        "{}#{} {ts} {}{}: {}  ({}){before}",
        plain(&m["card"]),
        plain(&m["n"]),
        crate::store::owner::signed(last, "by"),
        m.get("for").map(|f| format!(" to {}", flat(f))).unwrap_or_default(),
        last.get("text").map(flat).unwrap_or_default(),
        m.get("title").map(flat).unwrap_or_default()
    )
}

/// Opens the board of a command (from `--board` or the current folder) on an open database.
pub(super) fn board_of(ctx: &Ctx, db: Option<&Db>, c: &Common) -> Result<AnyBoard> {
    pick(db, c.board.as_deref(), &ctx.cwd)
}

/// Returns what `--proof`, `--unproven` and `--proves` say of a step, and the files to attach: with `here`, a proof that is the path of a file of this machine counts by its name; without it, for a remote caller, every proof is only text and no file is read.
pub(super) fn step_of(here: bool, proof: Vec<String>, unproven: Vec<String>, proves: Option<&str>) -> Result<(Step, Vec<String>)> {
    let files: Vec<String> = proof.iter().filter(|p| here && crate::model::paths::expand_user(p).is_file()).cloned().collect();
    let name = |p: String| if files.contains(&p) { crate::model::paths::expand_user(&p).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or(p) } else { p };
    let proves = match proves {
        Some(p) => crate::cli::args::numbers(&[p.to_string()])?,
        None => Vec::new(),
    };
    Ok((Step { proof: proof.into_iter().map(name).collect(), unproven, proves }, files))
}

/// Returns what a write tells of `step`, as parts of a one-line answer, once it is logged on card `cid`: how many points it proved and, when it proved or left some, how many are still not proven. The proof itself is not repeated.
pub(super) fn step_told(step: &Step, b: &Board, db: &Db, cid: &str) -> Result<Vec<String>> {
    if step.proves.is_empty() && step.unproven.is_empty() {
        return Ok(Vec::new());
    }
    let mut parts = Vec::new();
    if !step.proves.is_empty() {
        parts.push(format!("{} point(s) now proven", step.proves.len()));
    }
    let left = crate::store::read::doubts(&b.events(&db.conn, cid)?);
    if !left.is_empty() {
        parts.push(format!("{} not proven yet", left.len()));
    }
    Ok(parts)
}

/// Returns `parts` as a one-line answer lists them: all of them up to 5, else the first 4 and how many more there are.
pub(super) fn some(mut parts: Vec<String>) -> Vec<String> {
    let more = parts.len().saturating_sub(4);
    if more > 1 {
        parts.truncate(4);
        parts.push(format!("+{more} more"));
    }
    parts
}

/// Returns a written card's view as the board of the command shows it: linked cards keep their `<board>:<card>` id.
pub(super) fn shown(src: &Board, linked: bool, view: Map<String, Value>) -> Map<String, Value> {
    if linked { link_view(src, view) } else { view }
}

/// Returns the one line a write on a card answers with: what changed from the view `was` to `now` (see `fmt::told`), or the card line with `--json`, as scripts read it.
fn answer(c: &Common, was: &Map<String, Value>, now: &Map<String, Value>, more: &[String]) -> String {
    if c.json { format!("{}\n", line(now)) } else { format!("{}\n", crate::cli::fmt::told(was, now, more)) }
}

/// Returns the lines about the cards that waited for card `cid` of `tb` (see `flow::freed`) when a write took it from the view `was` into Done; empty for any other write and with `--json`.
fn freed(c: &Common, db: &Db, tb: &Board, cid: &str, was: &Map<String, Value>) -> Result<String> {
    if c.json || crate::store::read::state_of(was) == Some("done") { Ok(String::new()) } else { crate::cli::flow::freed(db, tb, cid) }
}

/// Imports files written by devboard 0.x before a command runs: the whole data root on first use (no database yet), else any 0.x file written since; prints the one-line report on stderr. Reading the data root is the only cost when there is nothing to import.
fn prepare(ctx: &Ctx) -> Result<()> {
    if !crate::migrate::import::has_legacy(&ctx.home) {
        return Ok(());
    }
    let fresh = !crate::store::db::db_path(&ctx.home).exists();
    let mut db = ctx.rw()?;
    if let Some(msg) = crate::migrate::import::import_home(&mut db, fresh)? {
        warn(&msg);
    }
    Ok(())
}

/// Prints `render`'s text; with `watch`, keeps checking every 500 ms for events and every 5 s for card texts and, after each change, prints one empty line and the text again, until the process is stopped.
fn print_watching(ctx: &Ctx, watch: bool, render: impl Fn(&Db) -> Result<String>) -> Result<()> {
    let db = ctx.ro()?.expect("ro always opens");
    out(&render(&db)?);
    if !watch {
        return Ok(());
    }
    let mut w = crate::server::live::Watch::new(&db, None)?;
    w.poll(&db)?;
    loop {
        std::thread::sleep(std::time::Duration::from_millis(500));
        let db = ctx.ro()?.expect("ro always opens");
        let c = w.poll(&db)?;
        if c.reset || !c.events.is_empty() || !c.md.is_empty() {
            out(&format!("\n{}", render(&db)?));
        }
    }
}

/// Relates card `card` to each of `refs` (`<board>/<card>`, which must exist on a board this caller may open), or removes those relations with `on` false, and prints the card and its related list.
fn relate(ctx: &Ctx, c: &Common, card: &str, refs: &[String], on: bool) -> Result<()> {
    let mut db = ctx.rw()?;
    let b = board_of(ctx, Some(&db), c)?;
    let (tb, tc, linked) = b.target(&db, card)?;
    let mut view = Map::new();
    for r in refs {
        if on {
            let r = crate::special::parse_ref(r)?;
            let (rb, rc) = r.split_once(':').unwrap_or_default();
            if db.only.as_ref().is_some_and(|o| !o.iter().any(|b| b == rb)) {
                return Err(BoardError::NotFound(format!("board {} not found (devboard boards lists them)", crate::model::text::quoted(rb))));
            }
            Board::open(&db.conn, &db.home, rb)?.read_card(&db.conn, rc)?;
        }
        view = tb.relate(&mut db, &tc, r, on, &by_of(c), None)?;
    }
    let list = view.get("related").and_then(Value::as_array).map(|a| a.iter().map(plain).collect::<Vec<_>>().join(", ")).filter(|l| !l.is_empty()).unwrap_or_else(|| "—".into());
    out(&if c.json { format!("{}\n  related: {list}\n", line(&shown(&tb, linked, view))) } else { format!("saved · related: {list}\n") });
    Ok(())
}

/// Runs one parsed command and prints its output.
pub fn run(cli: Cli) -> Result<()> {
    run_as(cli, None)
}

/// Runs one parsed command like `run`, seeing only the boards of `only` when set: a remote MCP caller behind AnyBoard Cloud (see `Db::only`). When the card it names is not on its board but is on others, the command may go to the board that has it, saying so on the first line, and anything else fails naming those boards (see `navigate::elsewhere`).
pub fn run_as(mut cli: Cli, only: Option<Caller>) -> Result<()> {
    navigate::addressed(&mut cli.cmd);
    if navigate::board_first(&mut cli.cmd, |b| Ok(Ctx { only: only.clone(), ..Ctx::from_env() }.ro()?.is_some_and(|db| Board::open(&db.conn, &db.home, b).is_ok())))? {
        let Cmd::Show { at, .. } = &cli.cmd else { return Ok(()) };
        for card in at {
            let mut one = cli.clone();
            if let Cmd::Show { at, .. } = &mut one.cmd {
                *at = vec![card.clone()];
            }
            run_as(one, only.clone())?;
        }
        return Ok(());
    }
    if let Cmd::Move { at, under, to: None, .. } = &cli.cmd {
        if under.is_some() || at.len() != 2 {
            return move_many(cli, only);
        }
    }
    let Some(asked) = navigate::asked(&cli.cmd) else { return execute(cli, only) };
    if !asked.read && only.is_none() {
        navigate::sign(&mut cli.cmd, &asked)?;
    }
    let piped = matches!(&cli.cmd, Cmd::Text { set: Some(s), .. } | Cmd::Text { add: Some(s), .. } if s == "-");
    let again = (!piped).then(|| cli.clone());
    let by = cli.cmd.clone();
    let Err(e) = execute(cli, only.clone()) else {
        if only.is_none() {
            let _ = tell_lost(&asked, asked.board.as_deref(), navigate::signer(by));
        }
        return Ok(());
    };
    let ctx = Ctx { only: only.clone(), ..Ctx::from_env() };
    let asked = navigate::Asked { fixed: again.is_none() || only.is_some(), ..asked };
    let board = navigate::elsewhere(ctx.ro()?.as_ref().expect("db"), &ctx.cwd, &asked, e)?;
    let Some(mut again) = again else { return Ok(()) };
    out(&format!("on another board: {board}\n"));
    navigate::on_board(&mut again.cmd, &board);
    let (by, own) = (navigate::signer(again.cmd.clone()), only.is_none());
    execute(again, only)?;
    if own {
        let _ = tell_lost(&asked, Some(&board), by);
    }
    Ok(())
}

/// Prints to stderr, after a write, the open comments on the card of `asked` the caller has not heard about (see `notice::open_on`; `claim` already prints them), and after any command what a file saved over a newer text took out of it, on `board` or the board of the folder, that the caller was not told yet (see `notice::lost`); `by` signs the caller's writes.
fn tell_lost(asked: &navigate::Asked, board: Option<&str>, by: String) -> Result<()> {
    let ctx = Ctx::from_env();
    let Some(db) = ctx.ro()? else { return Ok(()) };
    let (b, id, _) = pick(Some(&db), board, &ctx.cwd)?.target(&db, &asked.card)?;
    let caller = crate::cli::notice::caller(None).ok();
    if let Some(who) = caller.as_ref().filter(|_| !asked.read && asked.verb != "claim") {
        crate::cli::notice::open_on(&db, &b, &id, who, &by, &mut |lines| {
            lines.iter().for_each(|l| warn(l));
            Ok(())
        })?;
    }
    let who = match caller {
        Some(crate::cli::notice::Who::Session(s) | crate::cli::notice::Who::Agent(s)) => s,
        None => "person".into(),
    };
    let told = crate::cli::notice::lost(&db, &b, &id, &who, &by)?;
    if !told.is_empty() {
        warn(&told);
    }
    Ok(())
}

/// Runs a `move` of several cards, or with `--under` of the subcards of a card that are neither archived nor in the column yet, as one `move` per card, each with its own answer; a card that is refused does not stop the others. Fails with how many were refused, each told above, and with a usage error when no card or no column is named or a `--rank` comes with several cards.
fn move_many(cli: Cli, only: Option<Caller>) -> Result<()> {
    let Cmd::Move { mut c, mut at, under, rank, .. } = cli.cmd else { return Ok(()) };
    let status = at.pop().unwrap_or_default();
    if at.is_empty() == under.is_none() {
        return Err(BoardError::Usage("name the cards, then the column: move <card>... <column>, or move --under <card> <column>".into()));
    }
    if rank.is_some() {
        return Err(BoardError::Usage("--rank places one card; move them one by one".into()));
    }
    if let Some(parent) = under {
        let ctx = Ctx { only: only.clone(), ..Ctx::from_env() };
        prepare(&ctx)?;
        let db = ctx.ro()?.expect("ro always opens");
        let (tb, tc, _) = board_of(&ctx, Some(&db), &c)?.target(&db, &parent)?;
        tb.read_card(&db.conn, &tc)?;
        for id in tb.children_ids(&db.conn, &tc)? {
            let v = tb.view(&db.conn, &id)?;
            if !v.contains_key("archived") && v.get("column").and_then(Value::as_str) != Some(status.as_str()) {
                at.push(id);
            }
        }
        if at.is_empty() {
            out(&format!("no subcard of {parent} to move to {status}\n"));
            return Ok(());
        }
        c.board = Some(tb.id.clone());
    }
    let (all, mut refused) = (at.len(), 0);
    for card in at {
        let one = Cli { cmd: Cmd::Move { c: c.clone(), at: vec![card.clone(), status.clone()], under: None, rank: None, to: None, dry_run: false } };
        if let Err(e) = run_as(one, only.clone()) {
            refused += 1;
            warn(&format!("{}: {}", either(format!("card {card} not moved"), format!("o card {card} não mudou de coluna")), crate::cli::fmt::error_text(&e)));
        }
    }
    if refused > 0 {
        return Err(BoardError::Usage(format!("{refused} of {all} card(s) not moved")));
    }
    Ok(())
}

/// Runs one parsed command and prints its output, seeing only the boards of `only` when set. A command that reads or writes boards first records the card texts edited without devboard (see `outside::record`), in an agent session only those at least `outside::SETTLE` old; a failure to record them does not stop the command.
fn execute(cli: Cli, only: Option<Caller>) -> Result<()> {
    let ctx = Ctx { only, ..Ctx::from_env() };
    if !matches!(cli.cmd, Cmd::Hook { .. } | Cmd::Hint { .. } | Cmd::Migrate { .. } | Cmd::Version { .. } | Cmd::Commands { .. }) {
        prepare(&ctx)?;
        let in_session = ["DEVBOARD_SESSION", "CLAUDE_CODE_SESSION_ID"].iter().any(|k| std::env::var_os(k).is_some_and(|v| !v.is_empty()));
        let _ = outside::record(&ctx.home, if in_session { outside::SETTLE } else { std::time::Duration::ZERO });
    }
    match cli.cmd {
        Cmd::Init { c: _, id, title, repo, template } => {
            let mut db = ctx.rw()?;
            let b = Board::init(&mut db, &id, &title, &repo, template.as_deref(), &ctx.cwd)?;
            out(&format!("board {} created at {}\n", b.id, ctx.home.join(&b.id).display()));
        }
        Cmd::Add { c, card, said, title, md_file, items, no_checklist, f } => {
            let title = title.or(said).unwrap_or_default();
            let mut db = ctx.rw()?;
            let b = board_of(&ctx, Some(&db), &c)?;
            let md = match md_file {
                Some(p) => Some(std::fs::read_to_string(&p).map_err(|e| os_error(&e, &p))?),
                None => None,
            };
            let md = match md {
                md if items.is_empty() => md,
                Some(text) => Some(crate::model::derive::add_items(&text, &items)),
                None => Some(crate::model::derive::add_items(&b.writable()?.render_template(&title), &items)),
            };
            let reason = no_checklist.as_deref().map(str::trim).filter(|r| !r.is_empty());
            if f.start && reason.is_none() {
                let text = md.clone().unwrap_or_else(|| b.writable().map(|w| w.render_template(&title)).unwrap_or_default());
                if crate::model::derive::checklist(&text).is_empty() {
                    return Err(BoardError::Usage(format!(
                        "card {card} has no checklist: a card created started needs items with what delivery means, each with how to check it (a command, a screenshot or a criterion):\n  devboard add {card} --title \"...\" --start --md-file <card.md with - [ ] items>\nor say why this card needs none: --sem-checklist \"<reason>\""
                    )));
                }
            }
            warn_long_brief(f.brief.as_deref());
            if f.brief.is_none() && std::env::var("DEVBOARD_SESSION").is_ok_and(|s| !s.is_empty()) {
                warn(&format!("card {card} has no brief: add --brief with what delivery means (devboard brief {card} --set ...)"));
            }
            let tb = b.writable()?;
            let loose = crate::cli::handoff::unlisted("", &format!("{}\n{}", md.as_deref().unwrap_or(""), f.brief.as_deref().unwrap_or("")), &card, &tb.id);
            let view = tb.add(&mut db, &card, &title, changes_from(None, &f, &[], &[]), md, &by_of(&c), None)?;
            if let Some(r) = reason.filter(|_| f.start) {
                tb.log(&mut db, &card, "no_checklist", &by_of(&c), vec![("note", json!(r))])?;
            }
            out(&if c.json { format!("{}\n", line(&view)) } else { format!("card {card} {} {}\n{loose}", either("created in", "criado em"), plain(&view["column"])) });
        }
        Cmd::Set { c, card, title, note, items, item_text, no_checklist, summary, f } => {
            if summary.as_deref().is_some_and(|s| s.trim().is_empty()) {
                return Err(BoardError::Usage("the summary is blank".into()));
            }
            crate::cli::handoff::check_summary(summary.as_deref())?;
            let texts = item_text
                .chunks(2)
                .map(|p| p[0].parse::<i64>().map(|n| (n, p[1].clone())).map_err(|_| BoardError::Usage(format!("--item-text needs the number of the item (1 = the first) and its new text; got {:?}", p[0]))))
                .collect::<Result<Vec<(i64, String)>>>()?;
            let mut db = ctx.rw()?;
            let b = board_of(&ctx, Some(&db), &c)?;
            warn_claim(&b, &db, &card, &by_of(&c));
            let cur = b.view(&db, &card)?;
            let list = |k: &str| -> Vec<String> { cur.get(k).and_then(Value::as_array).map(|a| a.iter().filter_map(|t| t.as_str().map(str::to_string)).collect()).unwrap_or_default() };
            warn_long_brief(f.brief.as_deref());
            let refs: Vec<String> = list("refs").into_iter().filter(|r| crate::model::card::is_ref(r)).collect();
            let ch = changes_from(title.as_deref(), &f, &list("tags"), &refs);
            if ch.is_empty() && note.as_deref().unwrap_or("").is_empty() && items.is_empty() && texts.is_empty() && summary.is_none() {
                return Err(BoardError::Usage("nothing to change (see devboard set --help)".into()));
            }
            let (tb, tc, linked) = b.target(&db, &card)?;
            let old = shown(&tb, linked, tb.view(&db.conn, &tc)?);
            let items_of = |db: &Db| crate::model::derive::checklist(&decode(&tb.read_md(&db.conn, &tc)));
            let before = if texts.is_empty() { Vec::new() } else { items_of(&db) };
            let work = ["progress", "started", "blocked", "waiting"].iter().any(|k| ch.contains_key(*k));
            let (view, had) = db.batch(|db| {
                let mut view = if texts.is_empty() { tb.view(&db.conn, &tc)? } else { tb.set_items(db, &tc, &texts, &by_of(&c), None)? };
                let had = items_of(db).len();
                if !items.is_empty() {
                    view = tb.add_items(db, &tc, &items, &by_of(&c), None)?;
                }
                if f.start {
                    require_checklist(&tb, db, &tc, &card, &by_of(&c), no_checklist.as_deref())?;
                }
                if let Some(s) = &summary {
                    crate::cli::handoff::summarize(&tb, db, &tc, &by_of(&c), s)?;
                    view = tb.view(&db.conn, &tc)?;
                }
                if !ch.is_empty() || note.is_some() {
                    view = tb.set(db, &tc, ch, note.as_deref(), &by_of(&c), None, None)?.0;
                }
                Ok((view, had))
            })?;
            auto_claim(&tb, &mut db, &tc, &by_of(&c), work);
            let now = items_of(&db);
            let mut more: Vec<String> = before.iter().zip(&now).enumerate().filter(|(_, (was, now))| was.2 != now.2).map(|(i, _)| format!("item {} {}", i + 1, either("changed", "mudou"))).collect();
            let new: Vec<i64> = (had as i64 + 1..=now.len() as i64).collect();
            if !new.is_empty() {
                more.push(format!("{} {}", either("new item", "item novo"), crate::cli::flow::spans(&new)));
            }
            more.extend(note.as_deref().filter(|n| !n.trim().is_empty()).map(|_| either("note saved", "nota salva")));
            more.extend(summary.map(|_| either("summary saved", "resumo salvo")));
            let view = shown(&tb, linked, view);
            out(&(answer(&c, &old, &view, &more) + &freed(&c, &db, &tb, &tc, &old)?));
        }
        Cmd::Todo { board, by, json, text, note } => {
            let c = Common { board, by, json };
            if let Some(b) = c.board.as_deref().filter(|b| !b.is_empty() && *b != crate::cli::inbox::BOARD) {
                warn(&format!("todo always goes to the inbox; a card of board {b} is made with: {} add <card> --title \"...\" --board {}", crate::cli::hook::cli_invocation(), navigate::arg(b)));
            }
            let mut db = ctx.rw()?;
            let (id, view) = crate::cli::inbox::keep(&mut db, &text, note.as_deref(), &by_of(&c), &ctx.cwd)?;
            let id = format!("{}:{id}", crate::cli::inbox::BOARD);
            out(&if c.json { json_out(&Value::Object(view)) } else { format!("in the inbox of the user as {id}; see it all: {} list --board {}\n", crate::cli::hook::cli_invocation(), crate::cli::inbox::BOARD) });
        }
        Cmd::Item { c, card, remove, .. } if !remove.is_empty() => {
            let ns = crate::cli::args::numbers(&remove)?;
            let mut db = ctx.rw()?;
            let b = board_of(&ctx, Some(&db), &c)?;
            warn_claim(&b, &db, &card, &by_of(&c));
            let (tb, tc, _) = b.target(&db, &card)?;
            let items = crate::model::derive::checklist(&decode(&tb.read_md(&db.conn, &tc)));
            let now = tb.remove_items(&mut db, &tc, &ns, &by_of(&c), None)?;
            auto_claim(&tb, &mut db, &tc, &by_of(&c), false);
            let gone = ns.iter().filter_map(|n| items.get(*n as usize - 1).map(|i| format!("{} {n}: {}", either("removed item", "removido o item"), clip(&i.2, 60)))).collect();
            let left = plain(&now["checklist"][0]);
            out(&format!("{} · {} · {}\n", either("saved", "salvo"), some(gone).join(" · "), either(format!("{left} item(s) left, numbered again"), format!("{left} item(ns) no checklist, com números novos"))));
        }
        Cmd::Item { c, card, items, .. } => {
            let cmd = Cmd::Set { c, card, title: None, note: None, items, item_text: Vec::new(), no_checklist: None, summary: None, f: Default::default() };
            return execute(Cli { cmd }, ctx.only.clone());
        }
        Cmd::Note { c, card, text, said, instead } => {
            let text = text.or(said).unwrap_or_default();
            let mut db = ctx.rw()?;
            let b = board_of(&ctx, Some(&db), &c)?;
            let (tb, tc, linked) = b.target(&db, &card)?;
            if let Some(part) = instead {
                let session = std::env::var("DEVBOARD_SESSION").ok().filter(|s| !s.is_empty());
                let was = tb.renote(&mut db, &tc, part.trim(), &text, &by_of(&c), session.as_deref(), None)?;
                auto_claim(&tb, &mut db, &tc, &by_of(&c), false);
                let was = clip(&was, 40);
                out(&either(format!("saved · note corrected, it was \"{was}\"; the history keeps both\n"), format!("salvo · nota corrigida, antes era \"{was}\"; o histórico guarda as duas\n")));
                return Ok(());
            }
            let view = shown(&tb, linked, tb.note(&mut db, &tc, &text, &by_of(&c), None)?);
            auto_claim(&tb, &mut db, &tc, &by_of(&c), false);
            out(&if c.json { format!("{}\n", line(&view)) } else { format!("{} · {}\n", either("saved", "salvo"), crate::cli::remember::noted(&tb, &db, &tc, &text)?.join(" · ")) });
        }
        Cmd::Check { c, card, items, undo, next, note, proof, unproven, proves } => {
            if note.as_deref().is_some_and(|n| n.trim().is_empty()) {
                return Err(BoardError::Usage("the note is blank".into()));
            }
            let mut db = ctx.rw()?;
            let b = board_of(&ctx, Some(&db), &c)?;
            warn_claim(&b, &db, &card, &by_of(&c));
            let (tb, tc, linked) = b.target(&db, &card)?;
            let read = |db: &Db| decode(&tb.read_md(&db.conn, &tc));
            let (was, old) = (read(&db), shown(&tb, linked, tb.view(&db.conn, &tc)?));
            let items = crate::cli::flow::items(&items, &was)?;
            let (step, files) = step_of(ctx.only.is_none(), proof, unproven, proves.as_deref())?;
            tb.step_note(&db.conn, &tc, &step)?;
            let view = shown(&tb, linked, tb.check_all(&mut db, &tc, &items, !undo, &by_of(&c), None, None)?);
            auto_claim(&tb, &mut db, &tc, &by_of(&c), true);
            let view = match &next {
                Some(n) => shown(&tb, linked, tb.set(&mut db, &tc, Map::from_iter([("next".to_string(), json!(n))]), None, &by_of(&c), None, None)?.0),
                None => view,
            };
            if let Some(n) = &note {
                tb.note(&mut db, &tc, n, &by_of(&c), None)?;
            }
            tb.log_step(&mut db, &tc, &by_of(&c), &step, None)?;
            if !files.is_empty() {
                tb.attach_all(&mut db, &tc, &files, false, &by_of(&c), None, &ctx.cwd)?;
            }
            let mut more = crate::cli::flow::ticked(&was, &read(&db), &items, !undo);
            more.extend(step_told(&step, &tb, &db, &tc)?);
            more.extend(note.as_deref().map(|_| either("note saved", "nota salva")));
            let old_next = crate::cli::remember::old_next(&tb, &db, &tc)?;
            if old_next.is_empty() && !undo && next.is_none() {
                more.extend(crate::cli::remember::step(&ctx.home, &tb.id, &view));
            }
            more.extend(old_next);
            let close = crate::cli::flow::to_close(&tb, &db, &tc)?;
            if close.is_empty() && !undo && !crate::model::derive::sections(&was).iter().any(|(n, body)| crate::cli::screen::decides(n) && !body.trim().is_empty()) && crate::cli::notice::once(&ctx.home, &format!("add:{}:{tc}", tb.id)) == Some(true) {
                more.push(format!("new fact or decision, with why: text {} --section \"Decisions\" --add \"...\"; one changed: edit its line", crate::cli::navigate::arg(&card)));
            }
            out(&format!("{}{close}", answer(&c, &old, &view, &more)));
        }
        Cmd::Move { c, at, to: Some(to), dry_run, .. } => {
            let mut db = ctx.rw()?;
            if db.only.is_some() {
                return Err(BoardError::Usage("cards move to another board only on the machine that keeps both".into()));
            }
            let b = board_of(&ctx, Some(&db), &c)?;
            let mut from: Vec<(Board, Vec<String>)> = Vec::new();
            for card in &at {
                let (tb, tc, _) = b.target(&db, card)?;
                match from.iter_mut().find(|f| f.0.id == tb.id) {
                    Some(f) => f.1.push(tc),
                    None => from.push((tb, vec![tc])),
                }
            }
            for (tb, cards) in from {
                for card in &cards {
                    warn_claim(&AnyBoard::Board(tb.clone()), &db, card, &by_of(&c));
                }
                let moved = if dry_run { crate::cli::move_card::plan(&db, &tb, &cards, &to)? } else { crate::cli::move_card::move_cards(&mut db, &tb, &cards, &to, &by_of(&c))? };
                if c.json {
                    let list: Vec<Value> = moved.iter().map(|(a, z)| json!({"from": format!("{}:{a}", tb.id), "to": format!("{to}:{z}")})).collect();
                    out(&json_out(&json!({"moved": !dry_run, "cards": list})));
                    continue;
                }
                let (head, pt) = if dry_run { ("would move", "moveria") } else { ("saved · moved", "salvo · movidos") };
                let (n, from) = (moved.len(), &tb.id);
                out(&either(format!("{head} {n} card(s), subcards included, from {from} to {to}\n"), format!("{pt} {n} card(s), com os subcards, de {from} para {to}\n")));
                out(&moved.iter().map(|(a, z)| format!("- {}:{a} → {to}:{z}{}\n", tb.id, if a == z { "" } else { " (new id: the old one is taken there)" })).collect::<String>());
            }
        }
        Cmd::Move { c, mut at, rank, .. } => {
            let status = at.pop().unwrap_or_default();
            let card = at.pop().unwrap_or_default();
            let mut db = ctx.rw()?;
            let b = board_of(&ctx, Some(&db), &c)?;
            warn_claim(&b, &db, &card, &by_of(&c));
            let (tb, tc, linked) = b.target(&db, &card)?;
            let old = shown(&tb, linked, tb.view(&db.conn, &tc)?);
            let stay = rank.is_none().then(|| old.get("column").cloned()).flatten();
            let rank = if linked { None } else { rank.map(|r| json!(r)) };
            let view = shown(&tb, linked, tb.move_(&mut db, &tc, &status, &by_of(&c), None, None, rank)?);
            auto_claim(&tb, &mut db, &tc, &by_of(&c), false);
            if stay.is_some() && stay.as_ref() == view.get("column") {
                let at = plain(&view["column"]);
                warn(&either(format!("card {card} was already in {at}; it did not move"), format!("o card {card} já estava em {at}; nada mudou de lugar")));
            }
            let told = answer(&c, &old, &view, &[]);
            out(&if c.json { told } else { told.replacen(" · ", &format!(" · card {card} · "), 1) + &freed(&c, &db, &tb, &tc, &old)? });
        }
        Cmd::Advance { c, card } => {
            let mut db = ctx.rw()?;
            let b = board_of(&ctx, Some(&db), &c)?;
            warn_claim(&b, &db, &card, &by_of(&c));
            let (tb, tc, linked) = b.target(&db, &card)?;
            let old = shown(&tb, linked, tb.view(&db.conn, &tc)?);
            let (view, when) = tb.advance(&mut db, &tc, &by_of(&c), None)?;
            auto_claim(&tb, &mut db, &tc, &by_of(&c), false);
            let left = old.get("column").and_then(Value::as_str).unwrap_or("");
            let more: Vec<String> = when.map(|w| format!("condition to advance: {}", tb.signed_when(&db.conn, left, &w))).into_iter().collect();
            out(&(answer(&c, &old, &shown(&tb, linked, view), &more) + &freed(&c, &db, &tb, &tc, &old)?));
        }
        Cmd::Columns { c } => {
            let db = ctx.ro()?;
            let b = board_of(&ctx, db.as_ref(), &c)?;
            let cs = b.cards_with(db.as_ref().expect("db"), false)?;
            let tb = b.writable()?;
            let conn = &db.as_ref().expect("db").conn;
            let mut ls = tb.lanes();
            for l in ls.iter_mut().filter(|_| !c.json) {
                l.when = l.when.as_ref().map(|w| tb.signed_when(conn, &l.key, w));
            }
            out(&columns_text(&ls, &cs, &crate::store::approvals::gates(conn, tb)?, c.json));
        }
        Cmd::Bookmarks { c, add, name, icon, pin } => {
            let mut db = ctx.rw()?;
            let b = board_of(&ctx, Some(&db), &c)?;
            let id = b.writable()?.id.clone();
            let links = match add {
                Some(url) => crate::store::bookmarks::put(&mut db, &id, &url, name.as_deref(), icon.as_deref(), pin.then_some(true), &by_of(&c))?,
                None => crate::store::bookmarks::list(&b.meta(&db)),
            };
            if c.json {
                out(&json_out(&Value::Array(links)));
            } else if links.is_empty() {
                out("(no links)\n");
            } else {
                let line = |l: &Value| format!("{} {}  {}  [{}]\n", if l["pinned"] == true { "*" } else { "-" }, l["name"].as_str().unwrap_or(""), l["url"].as_str().unwrap_or(""), l["icon"].as_str().unwrap_or(""));
                out(&links.iter().map(line).collect::<String>());
            }
        }
        Cmd::Column { c, key, title, status, free, default, no_default, after, first, next, no_next, when, color, later, no_later, approval, no_approval, remove } => {
            let mut db = ctx.rw()?;
            let b = board_of(&ctx, Some(&db), &c)?;
            let mut tb = b.writable()?.clone();
            let opt = |v: Option<String>| v.map(|s| Some(s.trim().to_string()).filter(|s| !s.is_empty()));
            let change = crate::model::lanes::Change {
                title: opt(title),
                status: if free { Some(None) } else { status.map(Some) },
                default: if default { Some(true) } else if no_default { Some(false) } else { None },
                next: if no_next { Some(None) } else { next.map(Some) },
                when: opt(when),
                after: if first { Some(None) } else { after.map(Some) },
                color: opt(color),
                archived: None,
                remove,
            };
            let mut ls = tb.set_lane(&mut db, &key, change, &by_of(&c))?;
            if later || no_later {
                ls = crate::special::today::set_later(&mut db, &mut tb, &key, later, &by_of(&c))?;
            }
            if approval || no_approval {
                crate::store::approvals::set_gate(&mut db, &mut tb, &key, approval, &by_of(&c))?;
            }
            let gates = crate::store::approvals::gates(&db.conn, &tb)?;
            let cs = AnyBoard::Board(tb).cards_with(&db, false)?;
            out(&columns_text(&ls, &cs, &gates, c.json));
        }
        Cmd::Tags { c } => {
            let db = ctx.ro()?;
            let b = board_of(&ctx, db.as_ref(), &c)?;
            let tb = b.writable()?;
            let rows = crate::store::tags::list(&tb.meta, &tb.all_cards(&db.as_ref().expect("db").conn, false)?);
            out(&if c.json { json_out(&Value::Array(rows)) } else { crate::store::tags::text(&rows) });
        }
        Cmd::Tag { c, tag, color } => {
            let mut db = ctx.rw()?;
            let b = board_of(&ctx, Some(&db), &c)?;
            let tb = b.writable()?.clone();
            let meta = crate::store::tags::set_color(&mut db, &tb.id, &tag, Some(&color), &by_of(&c))?;
            let rows = crate::store::tags::list(&meta, &tb.all_cards(&db.conn, false)?);
            let row = rows.into_iter().find(|r| r["tag"] == tag.trim()).unwrap_or_else(|| json!({"tag": tag.trim(), "color": crate::store::tags::auto_color(tag.trim()), "chosen": false, "cards": 0}));
            out(&if c.json { json_out(&row) } else { crate::store::tags::text(&[row]) });
        }
        Cmd::Templates { c } => {
            let db = ctx.ro()?.expect("db");
            let list = crate::cli::column_templates::list(&db, &|_| true)?;
            out(&if c.json { json_out(&json!(list)) } else { crate::cli::column_templates::text(&list) });
        }
        Cmd::Template { c, name, from, title, save, content } => {
            let mut db = ctx.rw()?;
            let b = board_of(&ctx, Some(&db), &c)?;
            if let Some(col) = save {
                let t = crate::cli::column_templates::save(&mut db, &b, &col, &name, content, &by_of(&c))?;
                let n = t["cards"].as_array().map_or(0, Vec::len);
                out(&format!("saved column {col} of board {} as template {}: {n} card(s)\n", b.id(), crate::model::text::quoted(name.trim())));
            } else {
                let fb = match from {
                    Some(f) => f,
                    None => crate::cli::column_templates::owner(&db, &b.id(), &name, &|_| true)?,
                };
                let (key, n, files) = crate::cli::column_templates::add_column(&mut db, &b, title.as_deref(), Some((&fb, &name)), &by_of(&c))?;
                out(&format!("added column {key} to board {} from template {} of board {fb}: {n} card(s), {files} attachment(s)\n", b.id(), crate::model::text::quoted(&name)));
            }
        }
        Cmd::Summary { c, column, all, watch } => {
            let render = |db: &Db| -> Result<String> {
                let b = board_of(&ctx, Some(db), &c)?;
                let mut cs = b.cards_with(db, c.json)?;
                if let Some(col) = column.as_deref().filter(|c| !c.is_empty()) {
                    cs.retain(|c| c.get("column").and_then(Value::as_str) == Some(col) || crate::store::read::state_of(c) == Some(col));
                }
                if c.json {
                    let cs = crate::store::hands::named_rows(db, Some(&b.id()), &cs.into_iter().map(Value::Object).collect::<Vec<_>>());
                    return Ok(json_out(&json!({"board": b.meta(db), "cards": cs})));
                }
                let cs: Vec<Value> = crate::store::hands::signed_rows(db, Some(&b.id()), &cs.into_iter().map(Value::Object).collect::<Vec<_>>());
                let cs: Vec<Map<String, Value>> = cs.into_iter().filter_map(|c| if let Value::Object(c) = c { Some(c) } else { None }).collect();
                Ok(summary_text(&b, db, &cs, all || column.is_some()))
            };
            print_watching(&ctx, watch, render)?;
        }
        Cmd::Show { c, mut at, events, full, mine } => {
            let card = at.pop().unwrap_or_default();
            let chosen = events.is_some();
            let events = events.unwrap_or(if c.json { 0 } else { 5 });
            let db = ctx.ro()?;
            let b = board_of(&ctx, db.as_ref(), &c)?;
            if c.json {
                out(&json_out(&Value::Object(b.detail(db.as_ref().expect("db"), &card, events)?)));
                return Ok(());
            }
            let mut d = b.detail(db.as_ref().expect("db"), &card, 0)?;
            let at = c.board.as_deref().filter(|b| !b.is_empty()).map(|b| format!(" --board {}", navigate::arg(b))).unwrap_or_default();
            if mine {
                out(&mine_text(&d, &crate::cli::notice::caller(None)?, &format!("show {}{at}", navigate::arg(&card))));
                return Ok(());
            }
            let evs = d.get("events").and_then(Value::as_array).cloned().unwrap_or_default();
            let all = evs.len();
            let commit = evs.iter().rev().find(|e| e["auto"] == "commit").and_then(|e| e["note"].as_str()).map(|t| format!("last {t}\n")).unwrap_or_default();
            let news: Vec<Value> = if b.kind() == "rollout" || events <= 0 {
                evs
            } else {
                let own = evs.into_iter().filter(|e| !on_items(e)).filter_map(|e| if let Value::Object(e) = e { Some(e) } else { None }).collect();
                crate::store::read::with_fixes(own).into_iter().map(Value::Object).filter(|e| all as i64 <= events || !routine(e)).collect()
            };
            let shown = if b.kind() == "rollout" { news.clone() } else { crate::store::read::tail_of(&news, events) };
            let db = db.as_ref().expect("db");
            let own = match &b {
                AnyBoard::Board(_) => Some(b.target(db, &card)?).map(|t| (t.0, t.1)),
                AnyBoard::User => card.split_once(':').and_then(|(bid, cid)| Some((Board::open(&db.conn, &db.home, bid).ok()?, cid.to_string()))),
                AnyBoard::Rollout(_) => None,
            };
            let sheet = d.clone();
            let (since, above) = own.as_ref().map(|(b, id)| Sheet::new(db, b, id, &sheet)).map(|s| (s.since(""), s.above(ABOVE))).unwrap_or_default();
            let hands = own.as_ref().map(|(b, id)| b.hands(&db.conn, id)).transpose()?.flatten();
            let shown = if chosen || since.is_empty() { shown } else { Vec::new() };
            let above = format!("{since}{above}");
            let left = all - shown.len().max(since.lines().count().saturating_sub(1));
            let said = |e: &Value| matches!(e["kind"].as_str(), Some("note" | "message" | "reply"));
            let shown = shown.into_iter().map(|mut e| {
                if chosen && events <= 0 && said(&e) {
                    e["whole"] = json!(true);
                }
                e
            });
            d.insert("events".into(), Value::Array(shown.collect()));
            if let (AnyBoard::Board(own), Some(md)) = (&b, d.get("md").and_then(Value::as_str).filter(|md| !crate::model::derive::checklist(md).is_empty())) {
                let title = d.get("title").and_then(Value::as_str).unwrap_or("");
                d.insert("md".into(), json!(crate::cli::handoff::tidy(md, &own.render_template(title))));
            }
            if let Some((raw, md)) = d.get("md").and_then(Value::as_str).map(|md| (md, crate::cli::handoff::numbered(&crate::cli::crew::marked(md, &d)))) {
                let md = hands.as_ref().map_or(md.clone(), |h| h.text(raw, &md));
                d.insert("md".into(), json!(md));
            }
            for (k, who) in hands.as_ref().map(|h| h.told(&d)).unwrap_or_default() {
                let text = d.get(&k).map(plain).unwrap_or_default();
                d.insert(k, json!(crate::store::hands::credited(&text, who.as_str())));
            }
            if let Some((own, _)) = &own {
                for k in d.get_mut("subtasks").and_then(Value::as_array_mut).into_iter().flatten().filter(|k| !settled(k)).take(SUBTASKS_TOLD) {
                    let kid = own.signed_view(&db.conn, &own.view(&db.conn, k["id"].as_str().unwrap_or(""))?);
                    let next = kid.get("next").and_then(Value::as_str).unwrap_or("").to_string();
                    k["title"] = kid.get("title").cloned().unwrap_or(Value::Null);
                    k["next"] = json!(crate::cli::today::clip(&next, 120));
                }
            }
            let whole = format!("show {} --full{at}", navigate::arg(&card));
            let more = navigate::left_out(left, &format!("show {} --events 0{at}", navigate::arg(&card)));
            let told = show_text(&d, &at);
            let size = told.chars().count() - if chosen { events_text(&d, &at).chars().count() } else { 0 };
            let long = !full && size > SHOWN;
            let hint = own.as_ref().map(|(b, id)| crate::cli::handoff::hint(db, b, id, long)).unwrap_or_default();
            let Some((own, tc)) = own.filter(|_| long) else {
                out(&format!("{told}{above}{commit}{more}{hint}"));
                return Ok(());
            };
            let mut head = d.clone();
            for k in ["next", "md", "messages", "events", "unproven"] {
                head.remove(k);
            }
            let (head, events) = (show_text(&head, &at), events_text(&d, &at));
            let tail = format!("{commit}{events}{more}{hint}");
            let (body, out_of) = Sheet::new(db, &own, &tc, &sheet).short(SHOWN.saturating_sub(head.chars().count() + tail.chars().count() + 200), true, false);
            if body.chars().count() + head.chars().count() + events.chars().count() >= told.chars().count() + above.chars().count() {
                out(&format!("{told}{above}{commit}{more}{hint}"));
                return Ok(());
            }
            let out_of = if out_of.is_empty() { String::new() } else { format!("left out: {}; ", out_of.join(", ")) };
            out(&format!("{head}---\n{body}{tail}{out_of}the whole card: {whole}\n"));
        }
        Cmd::History { c, card: Some(card), limit } => {
            let db = ctx.ro()?.expect("ro always opens");
            let (tb, tc, _) = board_of(&ctx, Some(&db), &c)?.target(&db, &card)?;
            tb.read_card(&db.conn, &tc)?;
            let mut evs = tb.events(&db.conn, &tc)?;
            evs.reverse();
            let left = if limit > 0 { evs.len().saturating_sub(limit as usize) } else { 0 };
            evs.truncate(evs.len() - left);
            if c.json {
                out(&json_out(&Value::Array(evs.into_iter().map(Value::Object).collect())));
                return Ok(());
            }
            let more = navigate::left_out(left, &format!("history {} --limit 0 --board {}", navigate::arg(&tc), navigate::arg(&tb.id)));
            out(&(evs.iter().map(|e| ev_line(e) + "\n").collect::<String>() + &more));
        }
        Cmd::History { c, limit, .. } => {
            let db = ctx.ro()?;
            let b = board_of(&ctx, db.as_ref(), &c)?;
            let evs = b.history(db.as_ref().expect("db"), limit)?;
            if c.json {
                out(&json_out(&Value::Array(evs.into_iter().map(Value::Object).collect())));
                return Ok(());
            }
            let cut = limit < 0 || (limit > 0 && evs.len() as i64 == limit);
            let left = if cut { b.history(db.as_ref().expect("db"), 0)?.len() - evs.len() } else { 0 };
            let at = c.board.as_deref().filter(|b| !b.is_empty()).map(|b| format!(" --board {}", navigate::arg(b))).unwrap_or_default();
            out(&(evs.iter().map(|e| ev_line(e) + "\n").collect::<String>() + &navigate::left_out(left, &format!("history --limit 0{at}"))));
        }
        Cmd::Brief { c, card, set, replace, with } => {
            let mut db = ctx.rw()?;
            let b = board_of(&ctx, Some(&db), &c)?;
            let Some(card) = card else {
                let cur = b.meta(&db).get("brief").and_then(Value::as_str).map(str::to_string);
                match rebrief(cur.as_deref().unwrap_or(""), &format!("board {}", b.id()), set, replace.zip(with))? {
                    Some(t) => {
                        warn_long_brief(Some(&t));
                        crate::store::admin::set_board_brief(&mut db, &b.id(), &t, &by_of(&c))?;
                        out("board brief saved\n");
                    }
                    None => out(&format!("{}\n", b.writable().ok().map(|t| t.signed_brief(&db.conn)).transpose()?.flatten().or(cur).as_deref().unwrap_or("(no board brief)"))),
                }
                return Ok(());
            };
            let (tb, tc, _) = b.target(&db, &card)?;
            let cur = tb.view(&db.conn, &tc)?.get("brief").and_then(Value::as_str).unwrap_or("").to_string();
            let new = rebrief(&cur, &format!("card {card}"), set, replace.zip(with))?;
            match new {
                Some(t) => {
                    warn_long_brief(Some(&t));
                    let mut ch = Map::new();
                    ch.insert("brief".into(), json!(t));
                    tb.set(&mut db, &tc, ch, None, &by_of(&c), None, None)?;
                    auto_claim(&tb, &mut db, &tc, &by_of(&c), false);
                    out("saved · brief\n");
                }
                None => out(&brief_chain(&tb, &db, &tc)?),
            }
        }
        Cmd::Text { c, card, section: Some(name), move_to: Some(to), .. } => crate::cli::handoff::shed(&ctx, &c, &card, &name, &to)?,
        Cmd::Text { c, card, set, add, after, before, find, section, replace, with, next, tree, summary, move_to: _ } => crate::cli::handoff::text(&ctx, &c, &card, set, add, after.map(|t| (true, t)).or(before.map(|t| (false, t))), replace.zip(with), section.as_deref(), next.as_deref(), tree, summary.as_deref(), find.as_deref())?,
        Cmd::Approve { c, card, quote, covers, not, withdraw } => {
            let mut db = ctx.rw()?;
            let b = board_of(&ctx, Some(&db), &c)?;
            let (tb, tc, _) = b.target(&db, &card)?;
            let place = format!("{}:{tc}", tb.id);
            let gated = !crate::store::approvals::gates(&db.conn, &tb)?.is_empty();
            let heard = if withdraw || ctx.only.is_some() || gated || crate::store::talk::refuses(&quote) { None } else { crate::cli::heard::heard(&ctx.home, &quote, &place, tb.asked_at(&db.conn, &tc, false)?, tb.asked_at(&db.conn, &tc, true)?) };
            let asked = tb.approve(&mut db, &tc, &quote, covers.as_deref().unwrap_or(""), not.as_deref().unwrap_or(""), withdraw, heard, &by_of(&c))?;
            let mut a = tb.approval(&db.conn, &tc)?.map(|a| crate::cli::screen::approval_line(&a)).unwrap_or_default();
            if !withdraw && heard.is_none() {
                a.push_str(&match asked {
                    Some(n) => format!("  only the Approve button of the card, in the AnyBoard app or on the page of AnyBoard Cloud, gives the yes; #{n} tells them so there, and an answer to it opens nothing\n"),
                    None if gated => "  on this board only the Approve button of the card, in the AnyBoard app or on the page of AnyBoard Cloud, gives the yes; the card shows it when it waits for one\n".to_string(),
                    None => "  quote word for word what they typed after you asked; a short answer counts for one card, when it is their whole last message\n".to_string(),
                });
            }
            let open = if withdraw { String::new() } else { unanswered(&tb, &db, &tc)? };
            out(&format!("saved · card {card} · {a}{open}"));
        }
        Cmd::Me { c: _, name } => match name {
            Some(n) => {
                let n = crate::store::owner::set(&mut ctx.rw()?, &n)?;
                out(&format!("this computer is {n}'s: what its agents write from now on is signed as {n}'s agent\n"));
            }
            None => match ctx.ro()?.and_then(|db| crate::store::owner::me(&db.conn)) {
                Some(n) => out(&format!("{n}\n")),
                None => out("no name yet: devboard me <your name>\n"),
            },
        },
        Cmd::Approvals { c, open } => {
            let db = ctx.ro()?.expect("ro always opens");
            let b = board_of(&ctx, Some(&db), &c)?;
            let b = b.writable()?;
            let mut list = b.approvals(&db.conn)?;
            if open {
                let mut left = Vec::new();
                for (id, title, a) in list.into_iter().rev().filter(|r| r.2.holds() || (r.2.to_confirm && !r.2.withdrawn)) {
                    if !matches!(crate::store::read::state_of(&b.view(&db.conn, &id)?), Some("final" | "done")) {
                        left.push((id, title, a));
                    }
                }
                list = left;
            }
            if c.json {
                let mut rows: Vec<Value> = list.iter().map(|(id, title, a)| json!({"card": id, "title": title, "ts": a.ts, "by": a.by, "quote": a.quote, "covers": a.covers, "not": a.not, "withdrawn": a.withdrawn, "changed": a.changed, "holds": a.holds(), "to_confirm": a.to_confirm, "counts": a.counts})).collect();
                for (row, (_, _, a)) in rows.iter_mut().zip(&list).filter(|(_, r)| r.2.other.is_some()) {
                    row["other"] = json!(a.other);
                }
                out(&json_out(&Value::Array(rows)));
            } else if list.is_empty() {
                out(if open { "everything the person approved here is delivered\n" } else { "the person approved no card here\n" });
            } else {
                let title = |id: &str, title: &str| b.signed_view(&db.conn, json!({"id": id, "title": title}).as_object().expect("object"))["title"].as_str().unwrap_or("").to_string();
                out(&list.iter().map(|(id, t, a)| format!("{id} · {}\n  {}", title(id, t), crate::cli::screen::approval_line(a))).collect::<String>());
            }
        }
        Cmd::Diverge { c, card, text, item } => {
            let mut db = ctx.rw()?;
            let b = board_of(&ctx, Some(&db), &c)?;
            let (tb, tc, _) = b.target(&db, &card)?;
            let mut extra = vec![("text", json!(text.trim()))];
            if let Some(n) = item {
                let (_, md, _) = tb.read_card(&db.conn, &tc)?;
                let total = crate::model::derive::checklist(&md).len();
                if n < 1 || n as usize > total {
                    return Err(BoardError::Usage(format!("checklist has {total} item(s); got {n}")));
                }
                extra.push(("item", json!(n)));
            }
            let said = format!("{}: {}", if crate::cli::fmt::portuguese() { "Divergência" } else { "Divergence" }, text.trim());
            let m = tb.ask(&mut db, &tc, &said, vec![], &by_of(&c), None)?;
            extra.insert(0, ("n", m["n"].clone()));
            extra.push(("of", crate::store::talk::named(&m)));
            tb.log(&mut db, &tc, "diverged", &by_of(&c), extra)?;
            auto_claim(&tb, &mut db, &tc, &by_of(&c), false);
            out(&format!("{card}#{} asked the person to accept or refuse the divergence; Final and Done wait for their answer\n{}", plain(&m["n"]), repeat_line(&said)));
        }
        Cmd::Verify { c, card, proof, with, failed } => {
            let mut db = ctx.rw()?;
            let b = board_of(&ctx, Some(&db), &c)?;
            let (tb, tc, _) = b.target(&db, &card)?;
            let refs: Vec<String> = tb.view(&db.conn, &tc)?.get("refs").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).filter(|r| crate::model::card::is_ref(r)).map(str::to_string).collect()).unwrap_or_default();
            if refs.is_empty() {
                return Err(BoardError::Usage(format!("card {card} has no approved screen to compare with (devboard set {card} --ref <kind>:<approved screen>@<url>)")));
            }
            if proof.is_empty() {
                return Err(BoardError::Usage(format!(
                    "compare each page with its approved screen in the tool you choose, then record it: devboard verify {card} --proof <image or report> [--with <tool>] [--failed]\n  {}",
                    refs.join("\n  ")
                )));
            }
            let with = with.as_deref().map(str::trim).filter(|w| !w.is_empty());
            for f in &proof {
                tb.attach(&mut db, &tc, f, false, &by_of(&c), None, &ctx.cwd)?;
            }
            let mut s = brief_chain(&tb, &db, &tc)?;
            if !s.is_empty() {
                s = format!("deliver against:\n{s}");
            }
            for r in &refs {
                tb.verified(&mut db, &tc, r, !failed, &by_of(&c), with.map(|w| ("with", json!(w))).into_iter().collect())?;
                s.push_str(&format!("{}  {r}\n", if failed { "FAIL" } else { "ok" }));
            }
            out(&s);
            if failed {
                return Err(BoardError::Findings);
            }
        }
        Cmd::Timeline { c } => {
            let db = ctx.ro()?;
            let b = board_of(&ctx, db.as_ref(), &c)?;
            let rows = b.timeline(db.as_ref().expect("db"))?;
            if c.json {
                out(&json_out(&Value::Array(rows.into_iter().map(Value::Object).collect())));
                return Ok(());
            }
            out(&rows
                .iter()
                .map(|r| format!("{} {} → {}{}  {}\n", format!("{:>4}", plain(&r["id"])), plain(&r["start"]), plain(&r["end"]), if r["started"] == json!(true) { "" } else { " (created)" }, plain(&r["title"])))
                .collect::<String>());
        }
        Cmd::Pending { c } => {
            let db = ctx.ro()?;
            let b = board_of(&ctx, db.as_ref(), &c)?;
            let cs = b.pending(db.as_ref().expect("db"))?;
            if c.json {
                out(&json_out(&Value::Array(cs.into_iter().map(Value::Object).collect())));
                return Ok(());
            }
            let rows: Vec<Value> = cs.iter().cloned().map(Value::Object).collect();
            let mut s: String = crate::store::hands::signed_rows(db.as_ref().expect("db"), Some(&b.id()), &rows).iter().filter_map(Value::as_object).map(|c| line(c) + "\n").collect();
            if cs.is_empty() {
                s.push_str("nothing blocked or waiting\n");
            }
            out(&s);
        }
        Cmd::Claim { c, card, as_, ttl, note, item, no_checklist, .. } => {
            let mut db = ctx.rw()?;
            let b = board_of(&ctx, Some(&db), &c)?;
            let (tb, tc, linked) = b.target(&db, &card)?;
            let agent = crate::model::ids::check_agent(&agent_name(as_.as_deref())?)?;
            require_open(&tb, &db, &tc, &card)?;
            require_checklist(&tb, &mut db, &tc, &card, &agent, no_checklist.as_deref())?;
            let view = match item {
                Some(n) => tb.claim_item(&mut db, &tc, &agent, &ttl, note.as_deref(), n, None)?,
                None => tb.claim(&mut db, &tc, &agent, &ttl, note.as_deref(), None)?,
            };
            out(&crate::cli::flow::claimed(&ctx, &tb, &db, &tc, view, linked, &agent)?);
        }
        Cmd::Time { what } => crate::cli::worktime::run(&ctx, what)?,
        Cmd::Finish { c, card, did, next, test, proof, unproven, proves, note, then, as_, as_text } => crate::cli::flow::finish(&ctx, &c, card, did.as_slice(), next.as_deref(), test.as_deref(), step_of(ctx.only.is_none() && !as_text, proof, unproven, proves.as_deref())?, note.as_deref(), then.as_deref(), as_.as_deref())?,
        Cmd::Next { c, claim, as_ } => crate::cli::flow::next(&ctx, &c, claim, as_.as_deref())?,
        Cmd::Watch { c: _, once, timeout, as_ } => crate::cli::notice::watch(&ctx.home, &crate::cli::notice::caller(as_.as_deref())?, once, std::time::Duration::from_secs(timeout))?,
        Cmd::Release { c, card, as_, note } => {
            let mut db = ctx.rw()?;
            let b = board_of(&ctx, Some(&db), &c)?;
            let (tb, tc, linked) = b.target(&db, &card)?;
            let me = agent_name(as_.as_deref())?;
            let view = tb.view(&db.conn, &tc)?;
            let on = agents_on(&view);
            if !on.contains(&me.as_str()) {
                let note = note.as_deref().filter(|n| !n.trim().is_empty());
                if let Some(n) = note {
                    tb.note(&mut db, &tc, n, &me, None)?;
                }
                let was = if on.is_empty() { either(format!("card {card} was already free"), format!("o card {card} já estava livre")) } else { either(format!("you were not on card {card}"), format!("você não estava no card {card}")) };
                out(&format!("{was}{}\n", if note.is_some() { either("; note saved", "; nota salva") } else { String::new() }));
                return Ok(());
            }
            let old = shown(&tb, linked, tb.view(&db.conn, &tc)?);
            let unticked = crate::cli::remember::unticked(&tb, &db, &tc, &me)?;
            let view = shown(&tb, linked, tb.release(&mut db, &tc, &me, note.as_deref(), None)?);
            let mut more = vec![either("released", "liberado")];
            more.extend(note.as_deref().filter(|n| !n.trim().is_empty()).map(|_| either("note saved", "nota salva")));
            more.extend(crate::cli::crew::others(&view, &me).map(|who| format!("{}: {who}", either("still on the card", "ainda no card"))));
            more.extend(unticked.map(|t| format!("{t}; what is done: check {} <n> <n>", navigate::arg(&tc))));
            out(&answer(&c, &old, &view, &more));
        }
        Cmd::Who { c } => {
            let db = ctx.ro()?;
            let b = board_of(&ctx, db.as_ref(), &c)?;
            let cs = b.claims(db.as_ref().expect("db"))?;
            if c.json {
                out(&json_out(&Value::Array(cs.into_iter().map(Value::Object).collect())));
                return Ok(());
            }
            let mut s = String::new();
            for cl in &cs {
                let wrote = crate::cli::crew::wrote(cl).unwrap_or_default();
                let why = cl.get("note").filter(|n| !n.is_null()).map(flat).filter(|n| !n.is_empty()).map(|n| format!(" — {n}")).unwrap_or_default();
                let id = plain(&cl["card"]);
                let at = cl.get("n").and_then(Value::as_i64).map(|n| format!(" item {n}")).unwrap_or_default();
                s.push_str(&format!("{}{id} {}{at} {wrote}{why}  ({})\n", " ".repeat(4usize.saturating_sub(id.chars().count())), crate::store::owner::signed(cl, "agent"), flat(&cl["title"])));
            }
            if cs.is_empty() {
                s.push_str("nobody has claimed a card\n");
            }
            out(&s);
        }
        Cmd::Search { c, query, deep, page } => {
            let query = query.join(" ");
            let board = c.board.as_deref().filter(|b| !b.is_empty());
            out(&crate::cli::find::run(ctx.ro()?.expect("ro always opens"), &crate::cli::find::Ask { query: &query, board, deep, page, json: c.json })?);
        }
        Cmd::Where { c, card: Some(card), .. } => {
            let db = ctx.ro()?.expect("ro always opens");
            let b = board_of(&ctx, Some(&db), &c)?;
            let hint = b.target(&db, &card).ok().filter(|_| !c.json).map(|(tb, tc, _)| crate::cli::screen::above(&db, &tb, &tc) + &crate::cli::handoff::hint(&db, &tb, &tc, true)).unwrap_or_default();
            out(&(navigate::surroundings(&db, &b, &card, c.json)? + &hint));
        }
        Cmd::Where { c, as_, card: None } => {
            let board = c.board.as_deref().filter(|b| !b.is_empty());
            out(&navigate::whereabouts(ctx.ro()?.as_ref().expect("db"), board, &ctx.cwd, c.json, as_.as_deref())?);
        }
        Cmd::List { c, what, column, card, page } => {
            let db = ctx.ro()?;
            let b = board_of(&ctx, db.as_ref(), &c)?;
            let board = c.board.as_deref().filter(|b| !b.is_empty());
            out(&match what {
                Some(what) => navigate::list(db.as_ref().expect("db"), &b, &navigate::Listing { what: &what, column, card, page, json: c.json, board })?,
                None if column || card || page != 1 => return Err(BoardError::Usage("name a column or a card for --column, --card and --page".into())),
                None => navigate::overview(db.as_ref().expect("db"), &b, c.json, board)?,
            });
        }
        Cmd::Inbox { c, watch } => {
            let render = |db: &Db| -> Result<String> {
                let b = board_of(&ctx, Some(db), &c)?;
                let msgs = b.inbox(db, "agent")?;
                let at = c.board.as_deref().filter(|b| !b.is_empty()).map(|b| format!(" --board {}", navigate::arg(b))).unwrap_or_default();
                if c.json {
                    return Ok(json_out(&Value::Array(msgs.into_iter().map(Value::Object).collect())));
                }
                let mut s: String = msgs.iter().map(|m| message_line(&titled(db, &b, m), &at) + "\n").collect();
                if msgs.is_empty() {
                    s.push_str("nothing waiting for the agent\n");
                } else {
                    s.push_str(&format!("{} message(s) waiting; answer with devboard reply <card> <n> \"...\"\n", msgs.len()));
                }
                Ok(s)
            };
            print_watching(&ctx, watch, render)?;
        }
        Cmd::Ask { c, card, text, to: Some(who), .. } => {
            let mut db = ctx.rw()?;
            let b = board_of(&ctx, Some(&db), &c)?;
            let (tb, tc, _) = b.target(&db, &card)?;
            let m = tb.call(&mut db, &tc, &text, &who, &by_of(&c), None)?;
            auto_claim(&tb, &mut db, &tc, &by_of(&c), true);
            let name = plain(&m["for"]);
            let heard = if crate::cli::notice::listens(&ctx.home, &name, m.get("for_session").and_then(Value::as_str)) {
                format!("{name} is told now")
            } else {
                format!("{name} is not listening now and reads it on its next turn: send it a message too, when you can")
            };
            out(&format!("{card}#{} waits for {name}; {heard}. The answer reaches you here; today shows the wait until then\n", plain(&m["n"])));
        }
        Cmd::Ask { c, card, text, to: None, instead, options, suggest, meanwhile } => {
            let extra = crate::store::talk::choices(&options, suggest, meanwhile.as_deref())?;
            let mut db = ctx.rw()?;
            let b = board_of(&ctx, Some(&db), &c)?;
            let (tb, tc, _) = b.target(&db, &card)?;
            if let Some(n) = instead {
                let open = tb.inbox(&db.conn, "user")?;
                let mine = |m: &Map<String, Value>| m["card"] == json!(tc) && m["n"] == json!(n) && m["by"] == json!(by_of(&c));
                if !open.iter().any(mine) {
                    return Err(BoardError::Usage(format!("question {n} of card {card} is not an open question of {}; requests lists the open ones", by_of(&c))));
                }
                if tb.open_divergences(&db.conn, &tc)?.contains(&n) {
                    return Err(BoardError::Usage(format!("question {n} of card {card} is a divergence waiting for the person: it stays until they answer it; ask the other question without --instead")));
                }
            }
            let m = tb.ask(&mut db, &tc, &text, extra, &by_of(&c), None)?;
            if let Some(n) = instead {
                tb.unsay(&mut db, &tc, n, &by_of(&c), None)?;
            }
            auto_claim(&tb, &mut db, &tc, &by_of(&c), false);
            out(&format!("{card}#{} asked the user; the card is assigned to user until they answer (devboard requests shows what is open)\n{}", plain(&m["n"]), repeat_line(&text)));
        }
        Cmd::Requests { c, all } => {
            let db = ctx.ro()?;
            let b = if all { pick(db.as_ref(), Some("user"), &ctx.cwd)? } else { board_of(&ctx, db.as_ref(), &c)? };
            let msgs = b.inbox(db.as_ref().expect("db"), "user")?;
            if c.json {
                out(&requests_json(db.as_ref().expect("db"), &b, msgs)?);
                return Ok(());
            }
            out(&requests_text(db.as_ref().expect("db"), &b, &msgs)?);
        }
        Cmd::Today { c } => {
            let db = ctx.ro()?.expect("ro always opens");
            let mut day = crate::special::today::gather(&db, c.board.as_deref().filter(|b| !b.is_empty()))?;
            for rows in day.as_object_mut().into_iter().filter(|_| !c.json).flat_map(|d| d.values_mut()).filter_map(Value::as_array_mut) {
                *rows = crate::store::hands::signed_rows(&db, None, rows);
            }
            let swaps = crate::cli::today::swaps(&db, c.board.as_deref().filter(|b| !b.is_empty()));
            if c.json && !swaps.is_empty() {
                day["swaps"] = Value::Array(swaps.clone());
            }
            out(&if c.json { json_out(&day) } else { crate::cli::today::text(&day, &crate::cli::hook::cli_invocation()) + &crate::cli::today::swapped(&swaps) });
        }
        Cmd::Activity { c, who, since } => {
            let did = crate::cli::activity::gather(ctx.ro()?.as_ref().expect("db"), c.board.as_deref().filter(|b| !b.is_empty()), who.as_deref(), &since)?;
            out(&if c.json { json_out(&did) } else { crate::cli::activity::text(&did, &crate::cli::hook::cli_invocation()) });
        }
        Cmd::Open { c, what, port } => {
            let to = crate::cli::open::route(ctx.ro()?.as_ref().expect("db"), c.board.as_deref(), &ctx.cwd, what.as_deref())?;
            crate::cli::open::run(&ctx.home, port, &to)?;
        }
        Cmd::Reply { c, card, n, text, ask } => {
            let ask = ask.map(|q| if q.trim().is_empty() { text.clone().unwrap_or_default() } else { q });
            let text = text.or_else(|| ask.clone()).unwrap_or_default();
            let mut db = ctx.rw()?;
            let b = board_of(&ctx, Some(&db), &c)?;
            let (tb, tc, _) = b.target(&db, &card)?;
            let since = tb.asked_of(&db.conn, &tc, n)?;
            let gated = !crate::store::approvals::gates(&db.conn, &tb)?.is_empty();
            let heard = since.filter(|_| ctx.only.is_none() && !gated).and_then(|t| crate::cli::heard::heard(&ctx.home, &text, &format!("{}:{tc}#{n}", tb.id), t, t));
            let m = tb.answer(&mut db, &tc, n, &text, &by_of(&c), heard, false, None)?;
            auto_claim(&tb, &mut db, &tc, &by_of(&c), false);
            let kept = m["replies"].as_array().and_then(|l| l.last()).is_some_and(|r| r["to_confirm"] == true);
            let more = if kept && ask.is_none() && gated {
                ". It stays open: on this board only the person settles it, on the card, in the AnyBoard app or on the page of AnyBoard Cloud".to_string()
            } else if kept && ask.is_none() {
                ", to confirm: only the person's word settles this question, and these words were not found in what they typed here after it. It stays open: they answer on the card, or you quote them word for word".to_string()
            } else if let Some(q) = ask {
                let q = tb.ask(&mut db, &tc, &q, Vec::new(), &by_of(&c), None)?;
                format!("; #{} asks the user, and the card is theirs until they answer", plain(&q["n"]))
            } else if by_of(&c) != "human" && (m["by"] == "human" || m["replies"].as_array().is_some_and(|l| l.iter().any(|r| r["by"] == "human"))) {
                format!(" and closed. Does your answer ask the person something? Nothing waits for them yet: {} ask {} \"<question>\" --board {} (next time: reply ... --ask)", crate::cli::hook::cli_invocation(), navigate::arg(&tc), navigate::arg(&tb.id))
            } else {
                String::new()
            };
            out(&format!("saved · {card}#{} answered{more}\n", plain(&m["n"])));
        }
        Cmd::Reword { c, card, n, text, answer } => {
            let mut db = ctx.rw()?;
            let b = board_of(&ctx, Some(&db), &c)?;
            let (tb, tc, _) = b.target(&db, &card)?;
            let of = match answer {
                Some(k) => {
                    let msgs = crate::store::read::messages_of(&tb.events(&db.conn, &tc)?);
                    let r = msgs.iter().find(|m| m["n"] == n).and_then(|m| m["replies"].get(k.checked_sub(1)?)).ok_or_else(|| BoardError::NotFound(format!("answer {k} of message {n} not found on card {}", crate::model::text::quoted(&card))))?;
                    Some((r["by"].as_str().unwrap_or_default().to_string(), r["ts"].as_str().unwrap_or_default().to_string()))
                }
                None => None,
            };
            tb.reword(&mut db, &tc, n, of.as_ref().map(|(b, t)| (b.as_str(), t.as_str())), &text, &by_of(&c), None)?;
            out(&format!("saved · {card}#{n} corrected\n"));
        }
        Cmd::Attach { c, card, paths, link } => {
            let mut db = ctx.rw()?;
            let b = board_of(&ctx, Some(&db), &c)?;
            warn_claim(&b, &db, &card, &by_of(&c));
            let (tb, tc, _) = b.target(&db, &card)?;
            let files = tb.attach_all(&mut db, &tc, &paths, link, &by_of(&c), None, &ctx.cwd)?;
            auto_claim(&tb, &mut db, &tc, &by_of(&c), false);
            let told = files.iter().map(|f| {
                let sha: String = f.get("sha1").and_then(Value::as_str).unwrap_or("").chars().take(12).collect();
                format!("{} ({}, {} B, sha1 {sha})", plain(&f["name"]), plain(&f["mode"]), plain(&f["size"]))
            });
            out(&format!("{} · {card}: {} {}\n", either("saved", "salvo"), either("attached", "anexado"), told.collect::<Vec<_>>().join(", ")));
        }
        Cmd::Detach { c, card, name } => {
            let mut db = ctx.rw()?;
            let b = board_of(&ctx, Some(&db), &c)?;
            warn_claim(&b, &db, &card, &by_of(&c));
            let (tb, tc, _) = b.target(&db, &card)?;
            tb.detach(&mut db, &tc, &name, &by_of(&c), None)?;
            out(&format!("{} · {card}: {} {name}\n", either("saved", "salvo"), either("detached", "removido o anexo")));
        }
        Cmd::Files { c, card } => {
            let db = ctx.ro()?;
            let b = board_of(&ctx, db.as_ref(), &c)?;
            let fs = b.files(db.as_ref().expect("db"), &card)?;
            let (at, of) = b.target(db.as_ref().expect("db"), &card).map_or_else(|_| (b.id().to_string(), card.clone()), |(src, id, _)| (src.id, id));
            for name in fs.iter().filter_map(|f| f["name"].as_str()) {
                if let Err(e) = crate::sync::fetch(&ctx.home, &at, &of, name) {
                    warn(&format!("{name} is not on this machine: {}", e.message()));
                }
            }
            if c.json {
                out(&json_out(&Value::Array(fs.into_iter().map(Value::Object).collect())));
                return Ok(());
            }
            let mut s = String::new();
            for f in &fs {
                let path = ["url", "path"].iter().find_map(|k| f.get(*k).filter(|p| !p.is_null())).map(plain).unwrap_or_default();
                s.push_str(&format!("{}  {}  {} B  {path}\n", plain(&f["name"]), plain(&f["mode"]), plain(&f["size"])));
            }
            if fs.is_empty() {
                s.push_str("no attachments\n");
            }
            out(&s);
        }
        Cmd::Boards { c, all } => {
            let db = ctx.ro()?;
            let rows: Vec<Map<String, Value>> = crate::store::admin::overview(db.as_ref())?
                .into_iter()
                .filter(|r| all || !r.get("archived").and_then(Value::as_bool).unwrap_or(false))
                .collect();
            if c.json {
                out(&json_out(&Value::Array(rows.into_iter().map(Value::Object).collect())));
                return Ok(());
            }
            let mut s = String::new();
            for r in &rows {
                let (id, kind, title) = (plain(&r["id"]), plain(&r["kind"]), plain(&r["title"]));
                if r.get("archived").and_then(Value::as_bool).unwrap_or(false) {
                    s.push_str(&format!("{id}  {kind}  archived — {title}\n"));
                } else if let Some(e) = r.get("error").filter(|e| crate::model::text::truthy(Some(e))) {
                    s.push_str(&format!("{id}  {kind}  error: {}\n", plain(e)));
                } else {
                    s.push_str(&format!("{id}  {kind}  {} cards, {} done — {title}\n", plain(&r["cards"]), plain(&r["done"])));
                }
            }
            if rows.is_empty() {
                s.push_str("no boards yet (devboard init <id> --title ... --repo <folder>)\n");
            }
            out(&s);
        }
        Cmd::Archive { c, id: Some(id), .. } => {
            let mut db = ctx.rw()?;
            crate::store::admin::set_archived(&mut db, &id, true, &by_of(&c))?;
            out(&format!("board {id} archived (devboard unarchive {id} brings it back)\n"));
        }
        Cmd::Archive { c, card, column, .. } => archive_part(&ctx, &c, card, column, true)?,
        Cmd::Restore { c, card, column } => archive_part(&ctx, &c, card, column, false)?,
        Cmd::Unarchive { c, id } => {
            let mut db = ctx.rw()?;
            crate::store::admin::set_archived(&mut db, &id, false, &by_of(&c))?;
            out(&format!("board {id} is active again\n"));
        }
        Cmd::Validate { c } => {
            let db = ctx.ro()?;
            let b = board_of(&ctx, db.as_ref(), &c)?;
            let probs = b.validate(db.as_ref().expect("db"))?;
            let mut s: String = probs.iter().map(|p| format!("{p}\n")).collect();
            s.push_str(&if probs.is_empty() { "ok\n".to_string() } else { format!("{} problem(s)\n", probs.len()) });
            out(&s);
            if !probs.is_empty() {
                return Err(BoardError::Findings);
            }
        }
        Cmd::Audit { c } => {
            let db = ctx.ro()?;
            let b = board_of(&ctx, db.as_ref(), &c)?;
            let drift = b.audit(db.as_ref().expect("db"))?;
            let mut s: String = drift.iter().map(|(k, v)| format!("{k}: {}\n", v.join(", "))).collect();
            s.push_str(&if drift.is_empty() { "ok: every card matches its history\n".to_string() } else { format!("{} card(s) edited outside devboard\n", drift.len()) });
            out(&s);
            if !drift.is_empty() {
                return Err(BoardError::Findings);
            }
        }
        Cmd::LinkCard { c, refs } => {
            let mut db = ctx.rw()?;
            let bid = board_of(&ctx, Some(&db), &c)?.id();
            let mut n = 0;
            for r in &refs {
                n = crate::special::link(&mut db, &bid, r, &by_of(&c))?;
            }
            out(&format!("board {bid}: {n} linked card(s); a write on one goes to its source board\n"));
        }
        Cmd::UnlinkCard { c, refs } => {
            let mut db = ctx.rw()?;
            let bid = board_of(&ctx, Some(&db), &c)?.id();
            let mut n = 0;
            for r in &refs {
                n = crate::special::unlink(&mut db, &bid, r, &by_of(&c))?;
            }
            out(&format!("board {bid}: {n} linked card(s)\n"));
        }
        Cmd::Relate { c, card, refs } => relate(&ctx, &c, &card, &refs, true)?,
        Cmd::Unrelate { c, card, refs } => relate(&ctx, &c, &card, &refs, false)?,
        Cmd::LinkRollout { c: _, path } => {
            let id = crate::special::rollout::link(&ctx.home, &path, &ctx.cwd)?;
            out(&format!("linked as {id}\n"));
        }
        Cmd::Import { c, file, parent, section, column } => {
            let raw = std::fs::read(&file).map_err(|e| os_error(&e, &file))?;
            let mut db = ctx.rw()?;
            let b = board_of(&ctx, Some(&db), &c)?;
            if file.to_lowercase().ends_with(".md") {
                let found = crate::cli::records::parse(&decode(&raw), section.as_deref()).map_err(|e| BoardError::Usage(format!("{file}: {e}")))?;
                let n = crate::cli::records::bring(&mut db, &b, found, parent.as_deref(), column.as_deref(), &by_of(&c))?;
                let gone = if n.gone.is_empty() { String::new() } else { format!("  no longer in the file, left as they are: {}\n", n.gone.join(", ")) };
                out(&format!("imported into {}: {} new card(s), {} updated, {} the same\n{gone}", b.id(), n.new, n.changed, n.same));
                return Ok(());
            }
            if section.is_some() || column.is_some() {
                return Err(BoardError::Usage("--section and --column are for a .md file".into()));
            }
            let doc: Value = serde_json::from_slice(&raw).map_err(|e| BoardError::Usage(format!("{file}: invalid JSON ({e})")))?;
            let (cols, cards, notes) = crate::cli::import::import(&mut db, &b, &doc, parent.as_deref(), &by_of(&c))?;
            out(&format!("imported into {}: {cols} column(s), {cards} card(s), {notes} comment(s)\n", b.id()));
        }
        Cmd::Apply { c, file, dry_run } => {
            let (spec, src) = crate::cli::apply::load(&file)?;
            let named = spec.get("board").and_then(Value::as_str).filter(|b| !b.is_empty());
            let asked = c.board.as_deref().filter(|b| !b.is_empty());
            if let (Some(n), Some(a)) = (named, asked) {
                if n != a {
                    return Err(BoardError::Usage(format!("{file} is for board {n:?} but --board says {a:?}; nothing was written: drop --board, or change \"board\" in the file")));
                }
            }
            let mut db = ctx.rw()?;
            let bid = match asked.or(named).map(str::to_string) {
                Some(b) => b,
                None => crate::store::home::resolve(Some(&db), &ctx.cwd)?
                    .ok_or_else(|| BoardError::Usage("no board: set \"board\" in the file or pass --board".into()))?,
            };
            let b = crate::store::home::open_any(&db, &bid)?;
            let ops_json = spec.get("ops").and_then(Value::as_array).cloned().unwrap_or_default();
            let ops = crate::cli::apply::plan(&db, &b, &ops_json, crate::cli::apply::OpSet::Apply07)?;
            if dry_run {
                out(&format!("ok: {} op(s) valid for board {} (dry run, nothing written)\n", ops.len(), b.id()));
                return Ok(());
            }
            let asked: String = ops.iter().filter_map(|o| match o { crate::cli::apply::Op::Ask { text, .. } => Some(repeat_line(text)), _ => None }).collect();
            let ticked: std::collections::BTreeSet<String> = ops.iter().filter(|o| matches!(o, crate::cli::apply::Op::Check { done: true, .. } | crate::cli::apply::Op::Text { .. })).filter_map(|o| o.card()).map(str::to_string).collect();
            let named: std::collections::BTreeSet<String> = ops.iter().filter(|o| !matches!(o, crate::cli::apply::Op::Add { .. })).filter_map(|o| o.card()).map(str::to_string).collect();
            let open: Vec<(Board, String, Map<String, Value>)> = named.iter().filter_map(|card| b.target(&db, card).ok()).filter_map(|(tb, tc, _)| tb.view(&db.conn, &tc).ok().map(|v| (tb, tc, v))).collect();
            let n = crate::cli::apply::run(&mut db, &b, ops, Some(&src), &by_of(&c))?;
            let mut left = String::new();
            for (tb, tc, old) in open {
                left.push_str(&freed(&c, &db, &tb, &tc, &old)?);
            }
            for card in ticked {
                let (tb, tc, _) = b.target(&db, &card)?;
                left.push_str(&crate::cli::flow::to_close(&tb, &db, &tc)?);
            }
            out(&format!("applied {n} op(s) to board {} (src {src})\n{left}{asked}", b.id()));
        }
        Cmd::Migrate { c: _, dry_run } => {
            if dry_run {
                out(&format!("{}\n", crate::migrate::import::dry_run(&ctx.home)?));
                return Ok(());
            }
            if !crate::migrate::import::has_legacy(&ctx.home) {
                out("nothing to migrate\n");
                return Ok(());
            }
            prepare(&ctx)?;
        }
        Cmd::Export { c: _, format: _, to, yes } => {
            let db = ctx.rw()?;
            match to {
                Some(dir) => {
                    let n = crate::migrate::export::export_files(&db, std::path::Path::new(&dir), true)?;
                    out(&format!("exported {n} boards to {dir}\n"));
                }
                None => {
                    if !yes {
                        eprint!("write devboard 0.7 files into {} and move devboard.db aside? [y/N] ", ctx.home.display());
                        let mut answer = String::new();
                        let _ = std::io::stdin().read_line(&mut answer);
                        if !answer.trim().eq_ignore_ascii_case("y") {
                            return Err(BoardError::Usage("export cancelled".into()));
                        }
                    }
                    crate::migrate::export::export_files(&db, &ctx.home, false)?;
                    db.conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(())).ok();
                    drop(db);
                    let path = crate::store::db::db_path(&ctx.home);
                    let aside = ctx.home.join(format!("devboard.db.exported-{}", chrono::Local::now().format("%Y%m%dT%H%M%S")));
                    std::fs::rename(&path, &aside)?;
                    for ext in ["-wal", "-shm"] {
                        let _ = std::fs::remove_file(ctx.home.join(format!("devboard.db{ext}")));
                    }
                    let mut kept = Db::empty(&ctx.home)?;
                    kept.conn = rusqlite::Connection::open(&aside).map_err(crate::store::db::sql_err)?;
                    let n = crate::migrate::export::export_files(&kept, &ctx.home, false)?;
                    out(&format!("exported {n} boards into {}; devboard 0.7 can read it now (database moved to {})\n", ctx.home.display(), aside.display()));
                }
            }
        }
        Cmd::Rebuild { c: _ } => {
            let mut db = ctx.rw()?;
            let n = crate::migrate::export::rebuild(&mut db)?;
            out(&format!("rebuilt messages, claims and attachments from {n} events\n"));
        }
        Cmd::Hint { c: _, cwd } => {
            let here = cwd.map(PathBuf::from).unwrap_or_else(|| ctx.cwd.clone());
            if let Ok(Some(line)) = crate::cli::hook::hint(&ctx.home, &here) {
                out(&format!("{line}\n"));
            }
        }
        Cmd::Hook { c: _, wait } => {
            let mut stdin = String::new();
            let _ = std::io::Read::read_to_string(&mut std::io::stdin(), &mut stdin);
            if wait {
                if crate::cli::hook::wake(&ctx.home, &stdin).unwrap_or(false) {
                    std::process::exit(2);
                }
            } else if let Ok(Some(line)) = crate::cli::hook::hook(&ctx.home, &stdin, &ctx.cwd) {
                out(&format!("{line}\n"));
            }
        }
        Cmd::SetupAgent { c: _, agent, project, print } => {
            let cli = crate::cli::hook::cli_invocation();
            if print {
                out(&format!("{}\n", crate::cli::setup_agent::snippet(&cli)));
                return Ok(());
            }
            let home = crate::model::paths::home_dir().unwrap_or_default();
            let project = project.map(PathBuf::from).unwrap_or_else(|| ctx.cwd.clone());
            let path = crate::cli::setup_agent::setup(&agent, &home, &project, &cli)?;
            out(&format!("devboard instructions written to {}\n", path.display()));
        }
        Cmd::Mcp { c: _ } => crate::mcp::stdio()?,
        Cmd::Login { c: _, cloud, status } => {
            if status {
                match crate::login::saved(&ctx.home)? {
                    None => out("not signed in to AnyBoard Cloud: run devboard login\n"),
                    Some(v) => {
                        let exp = v["expires_at"].as_i64().unwrap_or(0);
                        let access = if exp > chrono::Utc::now().timestamp() { format!("valid until {}", crate::model::time::iso(exp as f64)) } else { "expired".into() };
                        out(&format!("signed in to {} · access token {access} · renewed with the refresh token when needed\n", v["url"].as_str().unwrap_or_default()));
                    }
                }
                return Ok(());
            }
            let url = cloud.or_else(|| std::env::var("DEVBOARD_CLOUD_URL").ok().filter(|v| !v.trim().is_empty())).unwrap_or_else(|| crate::login::DEFAULT_CLOUD.into());
            crate::login::login(&ctx.home, &url, &|start| {
                out(&format!("opening the browser to sign in to {url}; if it does not open, visit {start}\n"));
                crate::server::open_browser(start);
            })?;
            out(&format!("signed in to {}\n", url.trim_end_matches('/')));
        }
        Cmd::Logout { c: _ } => match crate::login::logout(&ctx.home)? {
            Some((url, true)) => out(&format!("signed out of {url}\n")),
            Some((url, false)) => out(&format!("signed out of {url}; to end this access on the Cloud too, revoke devboard in Minha conta > Computadores e plataformas\n")),
            None => out("not signed in to AnyBoard Cloud\n"),
        },
        Cmd::Sync { c, cloud, key, status, every, drain, include_archived } => {
            if drain {
                crate::sync::drain(&ctx.home);
                return Ok(());
            }
            let get = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty());
            let mut boards = match c.board.clone() {
                Some(b) => vec![b],
                None => match crate::store::home::resolve(ctx.ro()?.as_ref(), &ctx.cwd)? {
                    Some(b) => vec![b],
                    None => crate::sync::settings(&ctx.home).map(|s| s.2).unwrap_or_default(),
                },
            };
            if boards.is_empty() {
                return Err(BoardError::Usage("say which board: --board, a board folder, or DEVBOARD_CLOUD_BOARDS".into()));
            }
            if status {
                let db = Db::open_rw(&ctx.home)?;
                for b in &boards {
                    let (pending, local, remote) = crate::sync::status(&db, b)?;
                    out(&format!("{b}: {pending} events pending, synced up to local seq {local} and cloud seq {remote}
"));
                    if crate::sync::error(&db, b)?.as_deref() == Some("account") {
                        out(&format!("{b}: {}\n", crate::sync::HELD));
                    }
                    if crate::sync::error(&db, b)?.as_deref() == Some("deleted") {
                        out(&format!("{b}: {}\n", crate::sync::DELETED));
                    }
                }
                return Ok(());
            }
            if !include_archived {
                let held = ctx.ro()?.as_ref().map(crate::sync::held_back).transpose()?.unwrap_or_default();
                boards.retain(|b| {
                    if held.contains(b) {
                        out(&format!("{b}: archived and not on the Cloud yet, skipped (--include-archived sends it)\n"));
                    }
                    !held.contains(b)
                });
                if boards.is_empty() {
                    return Ok(());
                }
            }
            let login = crate::login::saved(&ctx.home)?;
            let Some(url) = cloud.or_else(|| get("DEVBOARD_CLOUD_URL")).or_else(|| login.as_ref().and_then(|v| v["url"].as_str().map(str::to_string))) else {
                return Err(BoardError::Usage("sync needs --cloud (or DEVBOARD_CLOUD_URL, or devboard login)".into()));
            };
            let key = key.or_else(|| get("DEVBOARD_CLOUD_KEY"));
            if key.is_none() {
                if let Err(e @ BoardError::Usage(_)) = crate::login::access(&ctx.home, &url, false) {
                    let ids: Vec<&str> = boards.iter().map(String::as_str).collect();
                    crate::sync::record(&ctx.home, &ids, &url, &e);
                    return Err(e);
                }
            }
            let mut asked = c.board.is_some();
            loop {
                let mut failed = None;
                for b in &boards {
                    match crate::sync::run(&ctx.home, b, &url, key.as_deref(), asked) {
                        Ok((sent, got)) => {
                            out(&format!("{b}: sent {sent} cards, got {got} events\n"));
                            let n = ctx.rw().map_or(0, |mut db| crate::store::conflicts::unsaid(&mut db, b));
                            if n > 0 {
                                out(&format!("{b}: {n} of your changes lost to a newer one, see them with {} today --board {}\n", crate::cli::hook::cli_invocation(), navigate::arg(b)));
                            }
                        }
                        Err(e) => {
                            let told = if e.message() == crate::sync::HELD { e.message() } else { crate::cli::fmt::error_text(&e) };
                            warn(&format!("{b}: {told}"));
                            failed = Some(BoardError::Told(e.exit_code()));
                        }
                    }
                }
                asked = false;
                match (every, failed) {
                    (Some(n), _) => std::thread::sleep(std::time::Duration::from_secs(n.max(1))),
                    (None, Some(e)) => return Err(e),
                    (None, None) => break,
                }
            }
        }
        Cmd::Backup { c: _, to, off } => {
            if off {
                let was = crate::backup::off(&ctx.home)?;
                out(if was { "backup: off
" } else { "backup: was already off
" });
            } else {
                if let Some(to) = to {
                    let dir = crate::backup::set(&ctx.home, &ctx.cwd.join(to))?;
                    out(&format!("backup: boards go to {} (kept current while the page or the app runs)
", dir.display()));
                }
                out(&format!("{}
", crate::backup::run(&ctx.home)?));
            }
        }
        Cmd::Commands { c: _ } => out(&crate::cli::args::every_command()),
        Cmd::Version { c: _ } => out(&format!("devboard {}\n", env!("CARGO_PKG_VERSION"))),
        Cmd::Serve { c: _, port, open, behind } => {
            let token = if behind {
                if crate::server::is_of_person(&ctx.home) {
                    return Err(BoardError::Usage("--behind serves the data of AnyBoard Cloud, not the boards of this person: set DEVBOARD_HOME".into()));
                }
                let t = std::env::var("DEVBOARD_BEHIND_TOKEN").unwrap_or_default();
                if t.trim().chars().count() < 24 {
                    return Err(BoardError::Usage("--behind needs DEVBOARD_BEHIND_TOKEN with at least 24 characters".into()));
                }
                Some(t.trim().to_string())
            } else {
                None
            };
            crate::server::serve(ctx.home.clone(), port, open.then_some(""), token)?;
        }
    }
    Ok(())
}

/// Archives (`on`) or restores card `card` or column `column` of the board of `c`: a card through `set archived`, printing what changed; a column through `set_lane`, printing the columns. Fails like `set` and `lanes::apply`.
fn archive_part(ctx: &Ctx, c: &Common, card: Option<String>, column: Option<String>, on: bool) -> Result<()> {
    let mut db = ctx.rw()?;
    let b = board_of(ctx, Some(&db), c)?;
    let by = by_of(c);
    if let Some(card) = card {
        let (tb, tc, linked) = b.target(&db, &card)?;
        let mut ch = Map::new();
        ch.insert("archived".into(), json!(on));
        let old = shown(&tb, linked, tb.view(&db.conn, &tc)?);
        let (view, _) = tb.set(&mut db, &tc, ch, None, &by, None, None)?;
        out(&answer(c, &old, &shown(&tb, linked, view), &[]));
        return Ok(());
    }
    let key = column.unwrap_or_default();
    let mut tb = b.writable()?.clone();
    crate::model::lanes::find(&tb.lanes(), &key)?;
    let change = crate::model::lanes::Change { title: None, status: None, default: None, next: None, when: None, after: None, color: None, archived: Some(on), remove: false };
    let ls = tb.set_lane(&mut db, &key, change, &by)?;
    let cs = tb.all_cards(&db.conn, false)?;
    out(&columns_text(&ls, &cs, &crate::store::approvals::gates(&db.conn, &tb)?, c.json));
    Ok(())
}

const ROW: usize = 240;

/// Returns the summary text: the header `<id> — <title> · <N> cards · avg <A> · <column> <n> ...` (plus ` · inbox <M> (devboard inbox)` when messages wait) and one line per card. Unless `whole`, a regular board shows only the cards in progress (Doing and Final), each cut to `ROW` characters, up to `READING` characters in all, and ends with how many cards of each kind are left out and the commands that show them.
pub fn summary_text(b: &AnyBoard, db: &Db, cs: &[Map<String, Value>], whole: bool) -> String {
    let meta = b.meta(db);
    let known: Vec<i64> = cs.iter().filter_map(|c| c.get("progress").and_then(Value::as_i64)).collect();
    let avg = if known.is_empty() {
        "—".to_string()
    } else {
        format!("{}%", round_half_even(known.iter().sum::<i64>() as f64 / known.len() as f64))
    };
    let counts: Vec<String> = crate::model::lanes::keys(&meta)
        .iter()
        .map(|k| format!("{k} {}", cs.iter().filter(|c| c.get("column").and_then(Value::as_str) == Some(k.as_str())).count()))
        .collect();
    let waiting: i64 = cs.iter().filter_map(|c| c.get("messages_open").and_then(Value::as_i64)).sum();
    let title = meta.get("title").map(plain).unwrap_or_default();
    let mut s = format!("{} — {title} · {} cards · avg {avg} · {}", b.id(), cs.len(), counts.join(" · "));
    if waiting > 0 {
        s.push_str(&format!(" · inbox {waiting} (devboard inbox)"));
    }
    s.push('\n');
    let whole = whole || b.kind() != "board";
    let state = |c: &Map<String, Value>| crate::store::read::state_of(c).unwrap_or("").to_string();
    let mut left: Vec<(&str, usize)> = [("in progress", 0), ("todo", 0), ("blocked", 0), ("done", 0)].to_vec();
    for c in cs {
        let at = match state(c).as_str() {
            "doing" | "final" => 0,
            "blocked" => 2,
            "done" => 3,
            _ => 1,
        };
        let row = if whole { line(c) } else { clip_line(&line(c), ROW) };
        if whole || (at == 0 && left[0].1 == 0 && s.chars().count() + row.chars().count() < READING) {
            s.push_str(&row);
            s.push('\n');
        } else {
            left[at].1 += 1;
        }
    }
    left.retain(|l| l.1 > 0);
    if !left.is_empty() {
        let told: Vec<String> = left.iter().map(|(k, n)| format!("{n} {k}")).collect();
        s.push_str(&format!("left out: {}; all of them: summary --all --board {}, or one column: list <column> --board {}\n", told.join(", "), b.id(), b.id()));
    }
    s
}

/// Returns the columns text, one line per column: key, name when set, the status it stands for (`free` for none, `default` when cards of that status land there), `→ <next>`, `when: <condition>`, `color: <#rrggbb>`, `archived` and `later` when set, `needs approval` for a column of `gates` (see `approvals::set_gate`), and how many of `cs` are in it; with `json`, the columns as JSON objects with `cards` added.
pub fn columns_text(ls: &[crate::model::lanes::Lane], cs: &[Map<String, Value>], gates: &[String], json: bool) -> String {
    let count = |k: &str| cs.iter().filter(|c| c.get("column").and_then(Value::as_str) == Some(k)).count();
    if json {
        let mut list = crate::model::lanes::to_meta(ls);
        for (o, l) in list.as_array_mut().into_iter().flatten().zip(ls) {
            if let Some(o) = o.as_object_mut() {
                o.insert("status".into(), json!(l.status));
                o.insert("cards".into(), json!(count(&l.key)));
                if gates.contains(&l.key) {
                    o.insert("approval".into(), json!(true));
                }
            }
        }
        return json_out(&list);
    }
    let mut s = String::new();
    for l in ls {
        let mut row = l.key.clone();
        if let Some(t) = &l.title {
            row.push_str(&format!(" \"{t}\""));
        }
        let st = match (&l.status, l.default) {
            (None, _) => "free".to_string(),
            (Some(x), true) => format!("{x}, default"),
            (Some(x), false) if *x == l.key => x.clone(),
            (Some(x), false) => format!("{x}, manual"),
        };
        row.push_str(&format!(" [{st}]"));
        if let Some(n) = &l.next {
            row.push_str(&format!(" → {n}"));
        }
        if let Some(w) = &l.when {
            row.push_str(&format!(" when: {w}"));
        }
        if let Some(c) = &l.color {
            row.push_str(&format!(" color: {c}"));
        }
        if l.archived {
            row.push_str(" archived");
        }
        if l.later {
            row.push_str(" later");
        }
        if gates.contains(&l.key) {
            row.push_str(" needs approval");
        }
        row.push_str(&format!(" · {} card(s)\n", count(&l.key)));
        s.push_str(&row);
    }
    s
}

const SUBTASKS_TOLD: usize = 12;

const SUBTASKS_LISTED: usize = 8;

/// Returns whether event `e` is about the checklist, which the card text already shows: an item ticked, added, corrected or taken out.
fn on_items(e: &Value) -> bool {
    matches!(e["kind"].as_str(), Some("check" | "items"))
}

/// Returns the checklist items of card detail `d` that `who`, a session or an agent name, or the agent `DEVBOARD_AGENT` names, holds, added, corrected or ticked, each as `  - [x] #<n> <text>` under a line with the card and how many they are; an item someone reworded later still counts. `all` is the command that shows the whole card.
fn mine_text(d: &Map<String, Value>, who: &crate::cli::notice::Who, all: &str) -> String {
    use crate::cli::notice::Who;
    let me = std::env::var("DEVBOARD_AGENT").ok().filter(|a| !a.is_empty());
    let is = |e: &Value, name: &str| match who {
        Who::Session(s) => e["session"].as_str() == Some(s) || (me.is_some() && e[name].as_str() == me.as_deref()),
        Who::Agent(a) => e[name].as_str() == Some(a),
    };
    let mut mine: Vec<String> = Vec::new();
    for e in d.get("events").and_then(Value::as_array).into_iter().flatten().filter(|e| on_items(e)) {
        let own = is(e, "by");
        if let (Some(old), Some(new)) = (e["text"][0].as_str(), e["text"][1].as_str()) {
            if own || mine.iter().any(|m| m == old) {
                mine.push(new.to_string());
            }
        } else if own && e["kind"] == "check" {
            mine.extend(e["note"].as_str().and_then(|n| n.get(4..)).map(str::to_string));
        } else if own {
            mine.extend(e["items"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string));
        }
    }
    let one = d.get("claimed_by").map(std::slice::from_ref).unwrap_or_default();
    let claims = d.get("claims").and_then(Value::as_array).map_or(one, Vec::as_slice);
    let held: Vec<i64> = claims.iter().filter(|c| is(c, "agent")).filter_map(|c| c["n"].as_i64()).collect();
    let items = crate::model::derive::checklist(d.get("md").and_then(Value::as_str).unwrap_or(""));
    let rows: Vec<String> = items
        .iter()
        .enumerate()
        .filter(|(i, x)| held.contains(&(*i as i64 + 1)) || mine.contains(&x.2))
        .map(|(i, x)| format!("  - [{}] #{} {}\n", if x.1 { 'x' } else { ' ' }, i + 1, x.2))
        .collect();
    let get = |k: &str| d.get(k).map(plain).unwrap_or_default();
    format!("{} · {} · {} of {} item(s) yours; all: {all}\n{}", get("id"), get("title"), rows.len(), items.len(), rows.concat())
}

/// Returns whether event `e` is routine: it only takes or drops a card, with no note, or it is the record of a subagent that ended.
fn routine(e: &Value) -> bool {
    e["auto"] == "subagent" || (matches!(e["kind"].as_str(), Some("claim" | "release")) && e["note"].as_str().is_none_or(|n| n.trim().is_empty()))
}

/// Returns `text` cut to `max` characters with `…` as the last one when longer, keeping its spaces.
fn clip_line(text: &str, max: usize) -> String {
    if text.chars().count() <= max { text.to_string() } else { text.chars().take(max - 1).chain(['…']).collect() }
}

/// Returns whether subtask `k` of a card's detail needs no more work: it is in Done or at 100%.
fn settled(k: &Value) -> bool {
    k["column"] == "done" || k["progress"].as_i64() == Some(100)
}

/// Returns the `show` text (of more than `SUBTASKS_LISTED` subtasks, the settled ones are only counted, with the command that lists them, `at` being its ` --board <id>` or nothing): the card line, the source line for linked cards, the set fields among situation/estimate/spent/due/tags/related/color/kind/url/updated/etag, `time:` with what was measured and typed when it has a minute or more, `advance: → <next> when: <condition>` and one line per subtask of the whole tree when present (indented two spaces per level), the card text after `---`, attachments, messages with their state, and the events after `--- events`, each on one line of at most 160 characters (see `fmt::ev_short`), except the newest note, given up to 2,500 characters, with the command that shows them whole when one was cut; a message or event an agent session wrote ends with `(back: <way back to it>)`, given once for events in a row from the same session.
pub fn show_text(d: &Map<String, Value>, at: &str) -> String {
    let mut s = line(d) + "\n";
    if crate::model::text::truthy(d.get("source_board")) {
        s.push_str(&format!(
            "  source: {}/{} ({}); writes go there\n",
            d.get("source_board").map(plain).unwrap_or_default(),
            d.get("source_id").map(plain).unwrap_or_default(),
            d.get("source_title").map(plain).unwrap_or_default()
        ));
    }
    for key in ["situation", "estimate", "spent", "due", "tags", "related", "color", "kind", "url", "updated", "etag"] {
        if crate::model::text::truthy(d.get(key)) {
            s.push_str(&format!("  {key}: {}\n", fmt_value(&d[key])));
        }
    }
    if let Some(t) = crate::cli::worktime::total(d) {
        s.push_str(&format!("  time: {t}\n"));
    }
    if let Some(a) = d.get("advance") {
        let when = a.get("when").and_then(Value::as_str).map(|w| format!(" when: {w}")).unwrap_or_default();
        s.push_str(&format!("  advance: → {}{when}\n", plain(&a["to"])));
    }
    let mut kids = d.get("subtasks").and_then(Value::as_array).cloned().unwrap_or_default();
    let all = kids.len();
    if all > SUBTASKS_LISTED {
        kids.retain(|k| !settled(k));
    }
    let hidden = all - kids.len();
    for k in kids {
        let next = k.get("next").and_then(Value::as_str).filter(|n| !n.is_empty()).map(|n| format!(" · next: {n}")).unwrap_or_default();
        let pct = k.get("progress").and_then(Value::as_i64).map(|p| format!(" {p}%")).unwrap_or_default();
        let pad = "  ".repeat(k.get("depth").and_then(Value::as_u64).unwrap_or(0) as usize);
        s.push_str(&format!("  {pad}subtask {} [{}{pct}]: {}{next}\n", plain(&k["id"]), plain(&k["column"]), flat(&k["title"])));
    }
    if hidden > 0 {
        s.push_str(&format!("  +{hidden} subtask(s) done: list {}{at}\n", navigate::arg(&d.get("id").map(plain).unwrap_or_default())));
    }
    let md = d.get("md").and_then(Value::as_str).unwrap_or("");
    if !md.trim().is_empty() {
        s.push_str("---\n");
        s.push_str(md.trim_end());
        s.push('\n');
    }
    for f in d.get("files").and_then(Value::as_array).cloned().unwrap_or_default() {
        let at = f.get("url").and_then(Value::as_str).map(|u| format!(" {u}")).unwrap_or_default();
        s.push_str(&format!("  file: {} ({}, {} B){at}\n", plain(&f["name"]), plain(&f["mode"]), plain(&f["size"])));
    }
    for m in d.get("messages").and_then(Value::as_array).cloned().unwrap_or_default() {
        let state = if m["open"].as_bool().unwrap_or(false) {
            "OPEN".to_string()
        } else {
            let a = crate::cli::answers::standing(&m);
            let who = a.as_object().filter(|a| crate::store::owner::theirs(a).is_some() || a.contains_key("via")).map(|a| format!(" by {}", crate::store::owner::signed(a, "by"))).unwrap_or_default();
            format!("answered{who}: {}", flat(&a["text"]))
        };
        let back = m.get("back").and_then(Value::as_str).map(|b| format!(" (back: {b})")).unwrap_or_default();
        s.push_str(&format!("  message #{} {}: {} [{state}]{back}\n", plain(&m["n"]), m.as_object().map(|m| crate::store::owner::signed(m, "by")).unwrap_or_default(), flat(&m["text"])));
    }
    if let Some(doubts) = d.get("unproven").and_then(Value::as_array) {
        s.push_str("  not proven yet:\n");
        s.extend(doubts.iter().enumerate().map(|(i, t)| format!("    {}\n", crate::store::read::doubt_line(d, i, t))));
    }
    s + &events_text(d, at)
}

/// Returns the events of card detail `d` as `show` prints them, one line each under `--- events`, an event marked `whole` never cut, with the command that gives them whole when one was cut (`at` being its ` --board <id>` or nothing); empty without any.
fn events_text(d: &Map<String, Value>, at: &str) -> String {
    let mut s = String::new();
    let evs = d.get("events").and_then(Value::as_array).cloned().unwrap_or_default();
    if !evs.is_empty() {
        s.push_str("--- events\n");
        let mut last = Value::Null;
        let mut cut = false;
        let newest = evs.iter().rposition(|e| e["kind"] == "note");
        for (i, mut e) in evs.into_iter().enumerate() {
            if let Some(o) = e.as_object_mut() {
                let back = o.get("back").cloned().unwrap_or(Value::Null);
                if back == last {
                    o.remove("back");
                }
                last = back;
                let (text, short) = ev_short(o, if o.contains_key("whole") { usize::MAX } else if Some(i) == newest { 2500 } else { 158 });
                cut |= short;
                s.push_str(&format!("  {text}\n"));
            }
        }
        if cut {
            s.push_str(&format!("  events cut to one line; whole: show {} --json{at}\n", navigate::arg(&d.get("id").map(plain).unwrap_or_default())));
        }
    }
    s
}
