use crate::cli::context::{clip, Focus};
use crate::cli::hook::cli_invocation;
use crate::cli::navigate::arg;
use crate::error::Result;
use crate::model::text::plain;
use crate::model::time::parse_ts;
use crate::store::board::Board;
use crate::store::db::{sql_err, Db};
use crate::store::home::{list_boards, archived, resolve, session_mark};
use crate::store::read::state_of;
use regex::Regex;
use rusqlite::{params, OptionalExtension};
use serde_json::{Map, Value};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

const UNTOLD: i64 = 30 * 60;

const NEXT_EVERY: usize = 3;

static NAMED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:^|[^\w:/.\-])([a-z0-9][a-z0-9_-]*):([A-Za-z0-9](?:[\w.-]*[A-Za-z0-9])?)").expect("card name pattern"));

/// Returns the first card of `all_named`, or None when `text` names no card.
pub fn named(db: &Db, text: &str) -> Result<Option<(String, String)>> {
    Ok(all_named(db, text)?.into_iter().next())
}

/// Returns the cards that `text` names as `<board>:<card>`, as (board, card), in order: the board exists here and is not archived, and the card exists and is neither done nor archived.
pub fn all_named(db: &Db, text: &str) -> Result<Vec<(String, String)>> {
    let hidden = archived(Some(db))?;
    let boards: Vec<String> = list_boards(Some(db))?.into_iter().filter(|(b, kind)| kind == "board" && !hidden.contains(b)).map(|(b, _)| b).collect();
    Ok(NAMED.captures_iter(text).map(|m| (m[1].to_string(), m[2].to_string())).filter(|(bid, cid)| {
        let view = boards.contains(bid).then(|| Board::open(&db.conn, &db.home, bid).ok()?.view(&db.conn, cid).ok()).flatten();
        view.is_some_and(|v| state_of(&v) != Some("done") && !crate::model::text::truthy(v.get("archived")))
    }).collect())
}

/// Returns when agent session `session` last wrote something itself, on any board, in epoch seconds: events an automatic record made (`auto`) do not count. None when it wrote nothing.
fn last_write(db: &Db, session: &str) -> Result<Option<f64>> {
    let ts: Option<Option<String>> = db
        .conn
        .query_row(
            "SELECT ts FROM events WHERE seq > (SELECT COALESCE(max(seq), 0) FROM events) - 20000 AND instr(line, ?1) > 0 AND instr(line, '\"auto\":') = 0 ORDER BY seq DESC LIMIT 1",
            params![session_mark(session)],
            |r| r.get(0),
        )
        .optional()
        .map_err(sql_err)?;
    Ok(ts.flatten().as_deref().and_then(parse_ts))
}

/// Returns the number a seen-file keeps under `<name>:`, removing it from `seen`.
fn take(seen: &mut Vec<String>, name: &str) -> Option<i64> {
    let at = seen.iter().position(|k| k.strip_prefix(name).is_some_and(|r| r.starts_with(':')))?;
    seen.remove(at)[name.len() + 1..].parse().ok()
}

/// Returns whether seen-file key `k` counts the time worked since the last write (see `began` and `worked`).
pub fn is_clock(k: &str) -> bool {
    k.starts_with("turn:") || k.starts_with("work:")
}

/// Notes in `seen` that a turn began at `now` (epoch seconds), in place of an earlier one.
pub fn began(seen: &mut Vec<String>, now: i64) {
    take(seen, "turn");
    seen.push(format!("turn:{now}"));
}

/// Ends the turn `seen` keeps at `now` and returns the seconds the session has worked without writing on a board when they reach `UNTOLD`, starting the count again; else None. The count adds the length of each turn, so the time between turns stays out, and starts again at `wrote`, the last time the session wrote.
fn worked(seen: &mut Vec<String>, wrote: Option<f64>, now: i64) -> Option<i64> {
    let began = take(seen, "turn")?;
    let before = take(seen, "work").unwrap_or(0);
    let wrote = wrote.map_or(0, |t| t as i64);
    let total = if wrote >= began { now - wrote } else { before + now - began }.max(0);
    if total >= UNTOLD {
        return Some(total);
    }
    seen.push(format!("work:{total}"));
    None
}

pub const LEFT: &str = "left-card";

const TAIL: u64 = 8 << 20;

/// Returns the files the tool calls Edit, Write, MultiEdit and NotebookEdit name in `talk`, the lines of a Claude Code conversation, the last one first and each folder once. Lines that cannot be read count for nothing.
fn edited(talk: &str) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for l in talk.lines().rev().filter(|l| l.contains("\"tool_use\"") && l.contains("_path\"")) {
        let Ok(v) = serde_json::from_str::<Value>(l) else { continue };
        for t in v["message"]["content"].as_array().into_iter().flatten() {
            if t["type"] != "tool_use" || !matches!(t["name"].as_str(), Some("Edit" | "Write" | "MultiEdit" | "NotebookEdit")) {
                continue;
            }
            let file = ["file_path", "notebook_path"].iter().find_map(|k| t["input"][*k].as_str()).map(PathBuf::from);
            out.extend(file.filter(|f| !out.iter().any(|o| o.parent() == f.parent())));
        }
    }
    out
}

/// Returns the last `TAIL` bytes of the file `transcript` as text, empty when it cannot be read.
fn talk(transcript: &Path) -> String {
    let mut bytes = Vec::new();
    if let Ok(mut f) = std::fs::File::open(transcript) {
        let from = f.metadata().map_or(0, |m| m.len().saturating_sub(TAIL));
        let _ = f.seek(SeekFrom::Start(from)).and_then(|_| f.read_to_end(&mut bytes));
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Returns the text that tells agent session `session` of folder `cwd`, once, about the only card of the board of `f` that another session left (see `hook::left_cards`), with the command that writes on it and the one that takes it, when the session wrote on no board and its conversation, the file `transcript`, says it edited files of that board (see `edited`); it leaves `LEFT` in `seen` and starts the count of `ask` again. None in any other case, such as a session that only read.
pub fn left(db: &Db, session: &str, f: &Focus, cwd: &Path, transcript: &Path, seen: &mut Vec<String>) -> Result<Option<String>> {
    let Some(b) = f.boards.first().filter(|_| f.cards.is_empty() && !seen.iter().any(|k| k == LEFT)) else { return Ok(None) };
    if last_write(db, session)?.is_some() {
        return Ok(None);
    }
    let cards = b.cards_with(&db.conn, false)?;
    let [c] = crate::cli::hook::left_cards(&cards, cwd)[..] else { return Ok(None) };
    let here = |file: &PathBuf| file.parent().is_some_and(|p| matches!(resolve(Some(db), &cwd.join(p)), Ok(Some(bid)) if bid == b.id));
    if !edited(&talk(transcript)).iter().any(here) {
        return Ok(None);
    }
    seen.push(LEFT.to_string());
    take(seen, "turn");
    take(seen, "work");
    let get = |k: &str| c.get(k).map(plain).unwrap_or_default();
    let (cli, id, at) = (cli_invocation(), arg(&get("id")), arg(&b.id));
    Ok(Some(format!(
        "You changed files here and wrote on no card. {}:{} — {} is started, and nobody is on it.\n- if your work goes on with it, leave what the next session needs, each rule with its why: {cli} text {id} --section \"Decisions\" --add \"<rule>, because <why>\" --board {at}\n- {}: {cli} claim {id} --board {at}\n- if it does not, go on: nothing to record",
        b.id,
        get("id"),
        clip(&get("title"), 120),
        crate::cli::hook::CLAIM_IT
    )))
}

/// Returns the text that asks agent session `session` to record its work before it stops, or None while it has worked less than `UNTOLD` seconds since it last wrote on a board (see `worked`): for each card of `f` it holds, one command that saves the state, the next step and a note, or, when every item of the card is ticked, that adds an item for the new work; for a session on no card, the commands that update the card it last wrote on, when there is one (see `context::wrote_on`), and how to find or create the one of this work on the board of `f`, how to leave in the inbox what has no board, with leave to go on when the work belongs to none; in a folder of many projects it lists their boards (see `hook::several`).
pub fn ask(db: &Db, session: &str, f: &Focus, seen: &mut Vec<String>, now: i64) -> Result<Option<String>> {
    let Some(board) = f.boards.first() else { return Ok(None) };
    let Some(seconds) = worked(seen, last_write(db, session)?, now) else { return Ok(None) };
    let cli = cli_invocation();
    let mut s = format!("You worked about {} min without writing on the board. Before you stop, leave it as things are now:", seconds / 60);
    if !f.held {
        let many = crate::cli::hook::several(db, &board.id)?;
        let at = if many.is_some() { "<board>".to_string() } else { arg(&board.id) };
        let search = if many.is_some() { String::new() } else { format!(" --board {at}") };
        if let Some((b, id)) = crate::cli::context::wrote_on(db, session)? {
            let (b, id) = (arg(&b), arg(&id));
            s.push_str(&format!("\n- you last wrote on {b}:{id}; what is true now goes in a section of its text, in place of the old one: {cli} text {id} --section \"<heading>\" --set \"...\" --board {b}\n  a milestone goes in a note: {cli} note {id} \"...\" --board {b}\n- only waited for others and nothing changed: nothing to record"));
        }
        s.push_str(&many.map_or(String::new(), |list| format!("\n- the board of your subject, one of: {list}")));
        s.push_str(&format!(
            "\n- find the card of this work: {cli} search \"<words>\"{search}, then {cli} claim <card> --board {at}\n- no card yet: {cli} add <id> --title \"<deliverable>\" --next \"<next step>\" --board {at}\n- something for the user that has no board: {cli} todo \"<what it is>\"; no need to ask first\n- if this work belongs on no card, go on: nothing to record"
        ));
        return Ok(Some(s));
    }
    for c in &f.cards {
        let (id, at) = (arg(c.id()), arg(&c.board));
        let next = c.view.get("next").filter(|n| !n.is_null()).map(|n| format!(" (next step on it now: {})", clip(&plain(n), 160))).unwrap_or_default();
        let item = if full(&c.view) { " --item \"<what this new work delivers>\"" } else { "" };
        let who = c.view.get("claimed_by").and_then(|v| v.get("agent")).and_then(Value::as_str).unwrap_or("");
        let unticked = match f.boards.iter().find(|b| b.id == c.board) {
            Some(b) => unticked(b, db, c.id(), who)?.map(|t| format!("; {t}: {cli} check {id} <n> <n> --board {at}")).unwrap_or_default(),
            None => String::new(),
        };
        s.push_str(&format!("\n- {}:{}{next}: {cli} set {id} --situation \"<where it stands>\" --next \"<next step>\" --note \"<what you did>\"{item} --board {at}{unticked}", c.board, c.id()));
    }
    Ok(Some(s))
}

/// Returns whether a card view has a checklist with every item ticked.
fn full(view: &Map<String, Value>) -> bool {
    view.get("checklist").and_then(Value::as_array).is_some_and(|c| c.len() == 2 && c[0] == c[1] && c[1].as_i64() != Some(0))
}

/// Returns what `check` says of the next step of a card view of board `bid` that still has open items: the step as it stands, once per session and step (see `notice::once`); None for a card without a next step or with every item ticked.
pub fn step(home: &Path, bid: &str, view: &Map<String, Value>) -> Option<String> {
    let next = view.get("next").filter(|n| !n.is_null() && !full(view)).map(plain);
    let first = |n: &String| crate::cli::notice::once(home, &format!("add:next:{bid}:{}:{}", view.get("id").map(plain).unwrap_or_default(), clip(n, 40))) != Some(false);
    next.filter(first).map(|n| format!("next step is still \"{}\"", clip(&n, 60)))
}

/// Returns what got old on card `cid`, as parts of a one-line answer (none for a card that is done or up to date). Counting its notes, ticks and attachments, automatic records left out: when those written after the next step last changed are a multiple of `NEXT_EVERY`, one part asks whether the step still holds, and a second one says when the text of the card, if it hands something over, was not written since then either; when the items are open and the entries since the last tick (or since the card began) are a multiple of `NEXT_EVERY`, one part says how many are ticked and how to tick more.
pub fn old_next(b: &Board, db: &Db, cid: &str) -> Result<Vec<String>> {
    let view = b.view(&db.conn, cid)?;
    if state_of(&view) == Some("done") {
        return Ok(Vec::new());
    }
    let events = b.events(&db.conn, cid)?;
    let kind = |e: &Map<String, Value>| e.get("kind").and_then(Value::as_str).unwrap_or("").to_string();
    let due = |since: Option<usize>| {
        let after = events[since.map_or(0, |i| i + 1)..].iter().filter(|e| !e.contains_key("auto") && matches!(kind(e).as_str(), "note" | "check" | "attach")).count();
        (after > 0 && after % NEXT_EVERY == 0).then_some(after)
    };
    let (id, at) = (arg(cid), arg(&b.id));
    let mut s = Vec::new();
    if let Some(next) = view.get("next").filter(|n| !n.is_null()) {
        let set = events.iter().rposition(|e| e.get("changes").and_then(|c| c.get("next")).is_some());
        if let Some(after) = due(set) {
            s.push(format!("the next step is older than the last {after} entries: \"{}\"; still right? set {id} --next \"...\" --board {at}", clip(&plain(next), 60)));
            let (_, md, _) = b.read_card(&db.conn, cid)?;
            let title = view.get("title").and_then(Value::as_str).unwrap_or("");
            if events.iter().rposition(|e| kind(e) == "text") <= set && crate::cli::handoff::size(&md, &b.render_template(title)) > 0 {
                s.push(format!("the text of the card is as old: text {id} --section \"<heading>\" --set \"...\""));
            }
        }
    }
    if let Some([all, done]) = view.get("checklist").and_then(Value::as_array).map(Vec::as_slice).filter(|c| c.len() == 2 && c[0] != c[1]) {
        if let Some(after) = due(events.iter().rposition(|e| kind(e) == "check")) {
            s.push(format!("{} of {} items ticked, none in the last {after} entries: check {id} <n> <n> --board {at}", plain(done), plain(all)));
        }
    }
    Ok(s)
}

/// Returns how many items of card `cid` are ticked and that none was since `agent` took it, when it wrote in the text of the card in that time and items are open; None in any other case. The time starts at the first claim of `agent` after its last release.
pub fn unticked(b: &Board, db: &Db, cid: &str, agent: &str) -> Result<Option<String>> {
    let items = crate::model::derive::checklist(&b.read_card(&db.conn, cid)?.1);
    let done = items.iter().filter(|i| i.1).count();
    let events = b.events(&db.conn, cid)?;
    let own = |e: &Map<String, Value>, kind: &str, key: &str| e.get("kind").and_then(Value::as_str) == Some(kind) && e.get(key).and_then(Value::as_str) == Some(agent);
    let since = &events[events.iter().rposition(|e| own(e, "release", "agent")).map_or(0, |i| i + 1)..];
    let since = since.iter().position(|e| own(e, "claim", "agent")).map_or(&[][..], |i| &since[i..]);
    let wrote = since.iter().any(|e| own(e, "text", "by")) && !since.iter().any(|e| own(e, "check", "by"));
    Ok((wrote && done < items.len()).then(|| format!("{done} of {} items ticked, none since you took it", items.len())))
}

/// Returns what `note` answers with, as the parts of one line: the size of the text as it was saved; for a card with every item ticked, how to add an item for new work; and that the next step got old, when it did (see `old_next`).
pub fn noted(b: &Board, db: &Db, cid: &str, text: &str) -> Result<Vec<String>> {
    let text = text.trim();
    let mut s = vec![format!("note, {} characters", text.chars().count())];
    if full(&b.view(&db.conn, cid)?) {
        s.push(format!("every item is ticked; for new work, add an item: item {} \"...\" --board {}", arg(cid), arg(&b.id)));
    }
    s.extend(old_next(b, db, cid)?);
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_time_inside_turns_since_the_last_write_counts() {
        let mut seen = vec!["b:p".to_string()];
        assert_eq!(worked(&mut seen, None, 10_000), None);
        began(&mut seen, 10_000);
        assert_eq!(worked(&mut seen, None, 11_000), None);
        began(&mut seen, 90_000);
        assert_eq!(worked(&mut seen, None, 90_700), None);
        began(&mut seen, 95_000);
        assert_eq!(worked(&mut seen, Some(95_500.0), 95_600), None, "a write starts the count again");
        began(&mut seen, 96_000);
        assert_eq!(worked(&mut seen, Some(95_500.0), 97_699), None);
        began(&mut seen, 98_000);
        assert_eq!(worked(&mut seen, Some(95_500.0), 98_001), Some(1800));
        assert_eq!(seen, ["b:p"], "told once, then counted from zero");
    }

    #[test]
    fn only_a_tool_that_writes_counts_as_an_edit() {
        let call = |name: &str, key: &str, file: &str| serde_json::json!({"type": "assistant", "message": {"content": [{"type": "text", "text": "x"}, {"type": "tool_use", "name": name, "input": {key: file}}]}}).to_string();
        assert!(edited(&call("Read", "file_path", "/r/a.rs")).is_empty());
        assert!(edited("half a line \"tool_use\" \"file_path\"\n").is_empty());
        let talk = [call("Edit", "file_path", "/r/a.rs"), call("Write", "file_path", "/r/b.rs"), call("NotebookEdit", "notebook_path", "/n/c.ipynb")].join("\n");
        assert_eq!(edited(&talk), [PathBuf::from("/n/c.ipynb"), PathBuf::from("/r/b.rs")]);
    }

    #[test]
    fn a_card_is_named_by_board_and_id() {
        let all = |t: &str| NAMED.captures_iter(t).map(|m| format!("{}:{}", &m[1], &m[2])).collect::<Vec<_>>();
        assert_eq!(all("Your card is `pay:12`. See q:login-page, too."), ["pay:12", "q:login-page"]);
        assert!(all("see https://x.y:80/a and D:/projetos src/a.rs:42").iter().all(|n| !n.starts_with("a.rs")));
    }
}
