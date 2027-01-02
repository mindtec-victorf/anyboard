use crate::error::{BoardError, Result};
use crate::model::card::canonical;
use crate::model::derive::{checklist, retitle};
use crate::model::text::decode;
use crate::store::board::{append_board_event, insert_event, retell, same_value, Board};
use crate::store::db::{sql_err, Db};
use crate::store::join::{bare, join, Writers};
use crate::store::outside;
use crate::store::read::same_number;
use crate::store::talk::next_n;
use crate::store::veil::Veil;
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::io::{BufRead, Read};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::{Duration, Instant};

const LIMIT: u64 = 64 << 20;
const RETRY: Duration = Duration::from_secs(30);
const QUIET: Duration = Duration::from_millis(1500);
const MAX_WAIT: Duration = Duration::from_secs(5);
const PULL: Duration = Duration::from_secs(60);
const SILENT: Duration = Duration::from_secs(70);
const TICK: Duration = Duration::from_secs(1);
const LINE: usize = 64 << 10;
pub(crate) const TEXT: &str = "md";
const GONE: usize = 20;
const CONTRACT: i64 = 1;
const AHEAD: f64 = 300.0;
const TURN: Duration = Duration::from_secs(60);
const UPLOAD: u64 = 20 << 20;
pub const ROOM: usize = 4 << 20;
pub(crate) const FAILED: &str = "sync.failed";
pub const REFUSED: &str = "cloud: the Cloud refused the key (401)";
pub const DELETED: &str = "cloud: the board was deleted in the Cloud; the copy on this computer stays whole and no longer syncs";
pub const HELD: &str = "syncs with another account or another Cloud, so nothing goes on its own; devboard sync --board <board> sends all of it to this one";

/// Returns what changed on board `bid` after event `since`: {contract: `CONTRACT`, seq: the newest event number of the data root, board: the board metadata (without `repos`, the folders of this computer, and, with `db.only`, without its links to other boards), board_events: the lines of its board-level events this reader may see (see `shown`), cards: [{id, card: fields, md: text, events: [lines]}] for every card with a later event}. Lines go in order until they, with the fields and the text of each card they bring, pass `room` bytes, always at least one, and `room` is left with what remains of it; the lines of the board itself all go, even past `room`, so the other side can tell which of its settings changed only there; when some stay out, `more` is true and `seq` is the number of the last one in, so asking again from it gives the rest. A connection that acts as a person (see `owner::admit`) also gets `account`, that person, and `from` in each card and `board_from`: beside each line, the person it came in through (see `owner::sent`) or null. What names a board such a reader may not open stays out of the fields and of the lines (see `Veil`), and `hidden` in the card names the fields that had any. Each card also has `born` (see the function of that name), which tells apart two cards made on two machines with the same number.
pub fn changes(db: &Db, bid: &str, since: i64, room: &mut usize) -> Result<Value> {
    let mut seq = max_seq(&db.conn)?;
    let meta: Option<String> = db.conn.query_row("SELECT meta_json FROM boards WHERE id = ?1", [bid], |r| r.get(0)).optional().map_err(sql_err)?;
    let Some(meta) = meta else { return Ok(json!({"contract": CONTRACT, "seq": seq, "cards": []})) };
    let board = Board::open(&db.conn, &db.home, bid)?;
    let (guest, veil) = (db.only.is_some(), Veil::of(db.only.as_deref()));
    let mut st = db.conn.prepare("SELECT card, line, seq FROM events WHERE board = ?1 AND seq > ?2 AND seq <= ?3 ORDER BY seq").map_err(sql_err)?;
    let mut lines: BTreeMap<String, (Vec<String>, Vec<Option<String>>)> = BTreeMap::new();
    let (mut last, mut more) = (None, false);
    let mut weigh = db.conn.prepare("SELECT length(CAST(json AS BLOB)) FROM cards WHERE board = ?1 AND id = ?2").map_err(sql_err)?;
    for row in st.query_map(params![bid, since, seq], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?))).map_err(sql_err)? {
        let (card, line, n) = row.map_err(sql_err)?;
        if card.is_empty() && !shown(&line, db.only.as_deref()) {
            continue;
        }
        let mut size = line.len();
        if !more && !card.is_empty() && !lines.contains_key(&card) {
            let fields = weigh.query_row([bid, &card], |r| r.get::<_, i64>(0)).optional().map_err(sql_err)?.unwrap_or(0);
            size += fields as usize + std::fs::metadata(board.md_path(&card)).map_or(0, |m| m.len() as usize);
        }
        if let Some(last) = last.filter(|_| more || size > *room) {
            if !more {
                (seq, more) = (last, true);
            }
            if !card.is_empty() {
                continue;
            }
        }
        *room = room.saturating_sub(size);
        if !more {
            last = Some(n);
        }
        let of = lines.entry(card).or_default();
        of.1.push(if guest { crate::store::owner::sender(&db.conn, n) } else { None });
        of.0.push(veil.line(&line).unwrap_or(line));
    }
    let (board_events, board_from) = lines.remove("").unwrap_or_default();
    let mut cards = Vec::new();
    for (id, (events, from)) in lines {
        let mut c = json!({"id": id, "events": events, "born": born(&db.conn, bid, &id)?});
        if guest {
            c["from"] = json!(from);
        }
        if let Ok((mut fields, md, _)) = board.read_card(&db.conn, &id) {
            let hidden = veil.card(&mut fields);
            if !hidden.is_empty() {
                c["hidden"] = json!(hidden);
            }
            c["card"] = Value::Object(fields);
            c["md"] = Value::String(md);
        }
        cards.push(c);
    }
    let mut meta: Value = serde_json::from_str(&meta).map_err(|e| BoardError::Io(format!("ValueError: {e}")))?;
    if let (Some(o), Some(links)) = (&db.only, meta.get_mut("links").and_then(Value::as_array_mut)) {
        links.retain(|l| l.as_str().and_then(|l| l.split_once(':')).is_some_and(|(b, _)| o.iter().any(|x| x == b)));
    }
    if let Some(m) = meta.as_object_mut() {
        m.remove("repos");
    }
    let mut out = json!({"contract": CONTRACT, "seq": seq, "board": meta, "board_events": board_events, "cards": cards, "tail": tail(&db.conn, seq)?});
    if more {
        out["more"] = json!(true);
    }
    if guest {
        out["account"] = json!(crate::store::owner::me(&db.conn));
        out["board_from"] = json!(board_from);
    }
    Ok(out)
}

/// Returns whether board event `line` may go to a reader limited to boards `only` (None for the owner of the data root): false for a `conflict` whose `links` name a card of any other board. The line is left out whole, never rewritten, as a history line is known by its exact text.
fn shown(line: &str, only: Option<&[String]>) -> bool {
    let Some(only) = only else { return true };
    let ev: Value = serde_json::from_str(line).unwrap_or_default();
    let open = |v: &Value| v.is_null() || v.as_array().is_some_and(|l| l.iter().all(|r| r.as_str().and_then(|r| r.split_once(':')).is_some_and(|(b, _)| only.iter().any(|x| x == b))));
    let links = &ev["fields"]["links"];
    ev["kind"] != "conflict" || (open(&links["kept"]) && open(&links["lost"]))
}

/// Returns the boards a connection may sync: {contract, boards: [{id, title, archived, cards: how many it has}]} in name order, without For you.
pub fn list(db: &Db) -> Result<Value> {
    let archived = crate::store::home::archived(Some(db))?;
    let boards: Vec<Value> = crate::store::home::list_boards(Some(db))?
        .into_iter()
        .map(|(id, _)| id)
        .filter(|id| id != crate::store::board::USER_BOARD && db.only.as_ref().is_none_or(|o| o.contains(id)))
        .filter_map(|id| {
            let cards = db.conn.query_row("SELECT COUNT(*) FROM cards WHERE board = ?1", [&id], |r| r.get::<_, i64>(0)).ok()?;
            Board::open(&db.conn, &db.home, &id).ok().map(|b| json!({"id": id, "title": b.meta.get("title"), "archived": archived.contains(&id), "cards": cards}))
        })
        .collect();
    Ok(json!({"contract": CONTRACT, "boards": boards}))
}

/// Returns every line in the history of card `cid` (`""` for the board) of board `bid`.
fn known_lines(conn: &rusqlite::Connection, bid: &str, cid: &str) -> Result<HashSet<String>> {
    let mut st = conn.prepare_cached("SELECT line FROM events WHERE board = ?1 AND card = ?2").map_err(sql_err)?;
    let lines = st.query_map([bid, cid], |r| r.get(0)).map_err(sql_err)?.collect::<rusqlite::Result<_>>().map_err(sql_err)?;
    Ok(lines)
}

/// Inserts event `line` of card `cid` (`""` for the board) unless the same line is already in that history, `known` (see `known_lines`, which gets the line), keeping beside it who it came in through, `actor` (see `owner::stranger`); returns whether it was new. Fails when the line is not a JSON object.
fn insert_new(conn: &rusqlite::Connection, bid: &str, cid: &str, line: &str, actor: Option<&str>, known: &mut HashSet<String>) -> Result<bool> {
    let Ok(Value::Object(ev)) = serde_json::from_str::<Value>(line) else { return Err(BoardError::Usage(format!("event of card {cid:?} is not a JSON object"))) };
    if !known.insert(line.to_string()) {
        return Ok(false);
    }
    insert_event(conn, bid, cid, &ev, Some(line))?;
    if let Some(a) = actor {
        conn.execute("UPDATE events SET actor = ?1 WHERE seq = (SELECT max(seq) FROM events)", [a]).map_err(sql_err)?;
    }
    Ok(true)
}

/// Returns the titles card `cid` of board `bid` was created with, one for each time its history has it created; empty for a card without that event.
fn born(conn: &rusqlite::Connection, bid: &str, cid: &str) -> Result<Vec<String>> {
    let mut st = conn.prepare_cached("SELECT DISTINCT trim(json_extract(line, '$.changes.title[1]')) AS t FROM events WHERE board = ?1 AND card = ?2 AND kind = 'create' AND t != ''").map_err(sql_err)?;
    let rows = st.query_map(params![bid, cid], |r| r.get(0)).map_err(sql_err)?;
    rows.map(|r| r.map_err(sql_err)).collect()
}

/// Returns whether card `c` of a push or an answer (see `changes`) is another card than the one with its number on board `bid` here: both say with which title they were created, and no title is the same.
fn another(conn: &rusqlite::Connection, bid: &str, c: &Value) -> Result<bool> {
    let theirs: Vec<&str> = c["born"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let mine = if theirs.is_empty() { Vec::new() } else { born(conn, bid, c["id"].as_str().unwrap_or_default())? };
    Ok(!mine.is_empty() && !mine.iter().any(|t| theirs.contains(&t.as_str())))
}

/// Returns the titles in `now` and every one the history of card `cid` of board `bid` tells it had.
fn titles_of(conn: &rusqlite::Connection, bid: &str, cid: &str, now: &[String]) -> Result<Vec<String>> {
    let mut st = conn.prepare_cached("SELECT DISTINCT trim(t.value) FROM events e, json_each(e.line, '$.changes.title') t WHERE e.board = ?1 AND e.card = ?2 AND e.kind IN ('create', 'set') AND t.value IS NOT NULL").map_err(sql_err)?;
    let had = st.query_map([bid, cid], |r| r.get::<_, String>(0)).map_err(sql_err)?;
    now.iter().cloned().map(Ok).chain(had).collect::<rusqlite::Result<_>>().map_err(sql_err)
}

/// Returns whether event `line` of card `cid` attaches a copy under the name of another file the card has here (another sha1, ignoring ASCII case), or detaches one that this left out before; `left` keeps the names left out.
fn same_name(conn: &rusqlite::Connection, bid: &str, cid: &str, line: &str, left: &mut HashSet<String>) -> Result<bool> {
    let ev: Value = serde_json::from_str(line).unwrap_or_default();
    let name = ev["name"].as_str().unwrap_or_default().to_string();
    match ev["kind"].as_str() {
        Some("detach") => Ok(left.remove(&name)),
        Some("attach") if ev["mode"] == "copy" => {
            let sql = "SELECT EXISTS (SELECT 1 FROM files WHERE board = ?1 AND card = ?2 AND lower(name) = lower(?3) AND json_extract(record, '$.sha1') != ?4) AND NOT EXISTS (SELECT 1 FROM events WHERE board = ?1 AND card = ?2 AND line = ?5)";
            let clash = conn.query_row(sql, params![bid, cid, name, ev["sha1"].as_str(), line], |r| r.get(0)).map_err(sql_err)?;
            if clash {
                left.insert(name);
            }
            Ok(clash)
        }
        _ => Ok(false),
    }
}

/// Returns the attachments of board `bid` still to send (see `pending`, after event `since`) that have the name of another file in answer `back` of the Cloud, which left them out for that (see `same_name`), each as (card, event number, event).
fn clashes(db: &Db, bid: &str, back: &Value, since: i64) -> Result<Vec<(String, i64, Map<String, Value>)>> {
    let mut found = BTreeSet::new();
    for c in back["cards"].as_array().into_iter().flatten() {
        let cid = c["id"].as_str().unwrap_or_default();
        for line in c["events"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|l| l.contains("\"attach\"")) {
            if same_name(&db.conn, bid, cid, line, &mut HashSet::new())? {
                let ev: Value = serde_json::from_str(line).unwrap_or_default();
                found.insert((cid.to_string(), ev["name"].as_str().unwrap_or_default().to_lowercase()));
            }
        }
    }
    let mut out = Vec::new();
    if found.is_empty() {
        return Ok(out);
    }
    let wait: HashSet<i64> = pending(&db.conn, bid, since)?.into_iter().collect();
    for (cid, low) in found {
        let sql = "SELECT seq, line FROM events WHERE board = ?1 AND card = ?2 AND kind = 'attach' ORDER BY seq DESC";
        let rows: Vec<(i64, String)> = db.conn.prepare(sql).and_then(|mut st| st.query_map([bid, &cid], |r| Ok((r.get(0)?, r.get(1)?)))?.collect()).map_err(sql_err)?;
        let mine = rows.into_iter().filter_map(|(n, l)| Some((n, serde_json::from_str::<Map<String, Value>>(&l).ok()?))).find(|(_, e)| e["name"].as_str().is_some_and(|n| n.to_lowercase() == low));
        if let Some((seq, ev)) = mine.filter(|(n, e)| wait.contains(n) && e["mode"] == "copy") {
            out.push((cid, seq, ev));
        }
    }
    Ok(out)
}

/// Gives another name to each of the `clashes` of board `bid` with answer `back`; they go again under the new name. Returns whether any was renamed.
fn rename_files(db: &mut Db, bid: &str, back: &Value, since: i64) -> Result<bool> {
    let found = clashes(db, bid, back, since)?;
    let board = Board::open(&db.conn, &db.home, bid);
    for (cid, seq, ev) in found.iter().cloned() {
        board.as_ref().map_err(|e| BoardError::Io(e.message()))?.rename_attached(db, &cid, seq, ev)?;
    }
    Ok(!found.is_empty())
}

/// Returns whether `merge` left out something of answer `back` that a card or a file written here just before it took the number or the name of: the next exchange, from the same position, makes room for it (see `step_aside` and `rename_files`).
fn left_out(db: &Db, bid: &str, back: &Value, since: i64) -> Result<bool> {
    for c in back["cards"].as_array().into_iter().flatten() {
        if another(&db.conn, bid, c)? {
            return Ok(true);
        }
    }
    Ok(!clashes(db, bid, back, since)?.is_empty())
}

/// Gives a new number to each card of board `bid` that answer `back` of the Cloud has as another card (see `another`), so that both stay: the one here moves whole (see `move_card::renumber`), to a number neither side uses, and goes to the Cloud from there. Returns whether any moved.
fn step_aside(db: &mut Db, bid: &str, back: &Value) -> Result<bool> {
    let empty = Vec::new();
    let cards = back["cards"].as_array().unwrap_or(&empty);
    let mut both = Vec::new();
    for c in cards {
        if another(&db.conn, bid, c)? {
            both.extend(c["id"].as_str().map(str::to_string));
        }
    }
    if both.is_empty() {
        return Ok(false);
    }
    outside::record_board(db, bid)?;
    let board = Board::open(&db.conn, &db.home, bid)?;
    let there = cards.iter().filter_map(|c| c["id"].as_str()?.parse::<i64>().ok()).max().unwrap_or(0);
    for cid in both {
        set_base(&db.conn, bid, &cid, None)?;
        crate::cli::move_card::renumber(db, &board, &cid, there, "sync")?;
    }
    Ok(true)
}

/// Returns whether `url` may be opened as the address of a file that lives on a platform: https, or http on `localhost` with a port, for a platform that runs on this machine; printable ASCII without spaces only.
pub fn opens(url: &str) -> bool {
    let local = url.strip_prefix("http://localhost:").and_then(|r| r.split_once('/')).is_some_and(|(port, _)| !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()));
    url.bytes().all(|b| b.is_ascii_graphic()) && (local || url.starts_with("https://"))
}

/// Returns whether history line `line` means the same on any machine: false for an `attach` that links a path of the sender's machine (`mode: link`), or whose name is not one an attachment gets here (see `safe_name`), such as a path or a Windows drive (`C:x`).
fn portable(line: &&str) -> bool {
    let Ok(ev) = serde_json::from_str::<Value>(line) else { return true };
    let plain = |n: &str| crate::model::names::safe_name(n) == n;
    ev["kind"] != "attach" || (ev["mode"] != "link" && ev["name"].as_str().is_some_and(plain))
}

/// Returns board metadata `meta` (JSON text) to store over board `bid`: unchanged without `only`; with `only`, its `links` keep the stored links that point to boards outside `only`, which the sender can neither see nor remove.
fn keep_hidden_links(conn: &rusqlite::Connection, bid: &str, meta: &str, only: Option<&[String]>) -> Result<String> {
    let Some(only) = only else { return Ok(meta.to_string()) };
    let stored: String = conn.query_row("SELECT meta_json FROM boards WHERE id = ?1", [bid], |r| r.get(0)).map_err(sql_err)?;
    let stored: Value = serde_json::from_str(&stored).unwrap_or_default();
    let hidden: Vec<Value> = stored["links"].as_array().into_iter().flatten().filter(|l| l.as_str().and_then(|l| l.split_once(':')).is_some_and(|(b, _)| !only.iter().any(|x| x == b))).cloned().collect();
    if hidden.is_empty() {
        return Ok(meta.to_string());
    }
    let mut m: Value = serde_json::from_str(meta).unwrap_or_default();
    let mut links = m["links"].as_array().cloned().unwrap_or_default();
    links.extend(hidden);
    m["links"] = Value::Array(links);
    Ok(m.to_string())
}

/// Returns time `v` in seconds, 0 when it is missing, unreadable or more than `AHEAD` seconds in the future, so a date that did not come yet is newer than nothing.
pub(crate) fn past(v: Option<&Value>) -> f64 {
    v.and_then(Value::as_str).and_then(crate::model::time::parse_ts).filter(|t| *t <= crate::model::time::now_ts() + AHEAD).unwrap_or(0.0)
}

/// Returns whether two values of a card field are the same: like `same_value`, with a missing one, null and an empty list all alike.
fn alike(a: Option<&Value>, b: Option<&Value>) -> bool {
    let full = |v: Option<&Value>| v.is_some_and(|v| !v.is_null() && v.as_array().is_none_or(|l| !l.is_empty()));
    same_value(a, b) || (!full(a) && !full(b))
}

/// Returns the lines of card text `md` that `follows` compares, without the spaces around them: all but the blank ones, the heading, the title of the checklist section and the items an `items` event of `evs` names, each item with its tick unless a `check` event names it.
fn bare_lines(md: &str, evs: &[Value], titles: &[String]) -> Vec<String> {
    let notes = |kind: &str| evs.iter().filter(|e| e["kind"] == kind).filter_map(|e| e["note"].as_str()).collect::<Vec<_>>();
    let (items, checks) = (notes("items"), notes("check"));
    let renamed = |t: &str| titles.iter().any(|x| x == t) || evs.iter().any(|e| e["changes"]["title"].as_array().is_some_and(|p| p.iter().any(|x| x == t)));
    let list: BTreeMap<usize, (bool, String)> = checklist(md).into_iter().map(|(i, done, text)| (i, (done, text))).collect();
    let (mut out, mut under) = (Vec::new(), None);
    for (i, line) in md.trim_start_matches('\u{feff}').split('\n').enumerate() {
        let (deep, line) = (line.len() - line.trim_start().len(), line.trim());
        if let Some((done, text)) = list.get(&i) {
            under = items.iter().any(|n| n.contains(text.as_str())).then_some(deep);
            if under.is_none() {
                out.push(format!("{} {text}", *done && !checks.iter().any(|n| n.contains(text.as_str()))));
            }
        } else if line.is_empty() || under.is_some_and(|d| deep > d) || line.eq_ignore_ascii_case("## checklist") || line.strip_prefix("# ").is_some_and(|t| renamed(t.trim())) {
            under = under.filter(|_| !line.is_empty());
        } else {
            under = None;
            out.push(line.to_string());
        }
    }
    out
}

/// Returns whether events `evs` alone turn card text `was` into `now`: apart from blank lines, spaces around a line, the heading (one of `titles`, or of a title change in `evs`) and the title of the checklist section, both have the same lines in the same order once the items an `items` event names (with the lines under them) are left out and the ticks a `check` event names do not count.
fn follows(was: &str, now: &str, evs: &[Value], titles: &[String]) -> bool {
    bare_lines(was, evs, titles) == bare_lines(now, evs, titles)
}

/// Returns whether `steps`, the texts found and left by the `text` events that came (see `texts_after`), go from text `mine` to text `now` without a gap, by `leads` (see `follows`): one that found another text than the last one left hides who wrote the difference. A step that does not say what it found hides nothing, as all it left counts as its own.
fn linked(mine: &str, steps: &[(Option<String>, String)], now: &str, leads: impl Fn(&str, &str) -> bool) -> bool {
    let mut at = mine;
    steps.iter().all(|(was, left)| {
        let on = was.as_deref().is_none_or(|w| leads(at, w));
        at = left;
        on
    }) && leads(at, now)
}

/// Returns whether events `evs` and the texts found and left by the `text` ones, `steps`, tell of every line that tells text `mine` from text `now`: each line that went was taken out by one, as many times as it went, and each that came was brought by one. What `follows` leaves out does not count.
fn accounted(mine: &str, steps: &[(Option<String>, String)], now: &str, evs: &[Value], titles: &[String]) -> bool {
    let count = |of: &mut BTreeMap<String, i64>, md: &str, n: i64| bare_lines(md, evs, titles).into_iter().for_each(|l| *of.entry(l).or_default() += n);
    let mut need = BTreeMap::new();
    count(&mut need, now, 1);
    count(&mut need, mine, -1);
    need.retain(|_, n| *n != 0);
    let (mut brought, mut gone) = (BTreeMap::<String, i64>::new(), BTreeMap::<String, i64>::new());
    for (was, left) in steps {
        let Some(was) = was else { return need.is_empty() };
        let mut step = BTreeMap::new();
        count(&mut step, left, 1);
        count(&mut step, was, -1);
        for (l, n) in step {
            *if n > 0 { &mut brought } else { &mut gone }.entry(l).or_default() += n.abs();
        }
    }
    need.iter().all(|(l, n)| if *n > 0 { &brought } else { &gone }.get(l).is_some_and(|m| *m >= n.abs()))
}

/// Returns the text both copies of card `c` of a payload (see `changes`) were written over: on a computer that gets an answer (`answer`), the one it keeps (see `keep_base`); in the Cloud, the one the sender keeps, which comes as `base`, a cut over its text (see `diff::cut`); from a sender that does not say it, the text its first edit found, when all that `incoming` tells of its text is new here (after event `first`) and starts with a `text` event. None when there is no telling.
fn ancestor(conn: &rusqlite::Connection, bid: &str, cid: &str, c: &Value, incoming: &[&str], first: i64, answer: bool) -> Result<Option<String>> {
    if answer {
        return base_of(conn, bid, cid);
    }
    let md = c["md"].as_str().unwrap_or_default();
    if let Some(cut) = c.get("base") {
        return Ok(crate::store::diff::apply(md, cut));
    }
    let Some(line) = incoming.iter().find(|l| touched(&serde_json::from_str(l).unwrap_or_default()).iter().any(|k| k == TEXT)) else { return Ok(None) };
    let sql = "SELECT 1 FROM events WHERE board = ?1 AND card = ?2 AND kind = 'text' AND line = ?3 AND seq > ?4";
    let fresh: Option<i64> = conn.query_row(sql, params![bid, cid, line, first], |r| r.get(0)).optional().map_err(sql_err)?;
    Ok(if fresh.is_some() { texts_after(conn, bid, cid, first)?.into_iter().next().and_then(|(was, _)| was) } else { None })
}

/// Returns who brought or took out each line of card `cid` last (see `Writers`): first by the events here, then by the ones of `incoming`, which came after event `first`. The texts the sync itself put together do not count.
fn writers(conn: &rusqlite::Connection, bid: &str, cid: &str, incoming: &[&str], first: i64) -> Result<[Writers; 2]> {
    let me = crate::store::owner::me(conn);
    let mut st = conn.prepare_cached("SELECT seq, line, actor FROM events WHERE board = ?1 AND card = ?2 AND kind IN ('text', 'check', 'items') ORDER BY seq").map_err(sql_err)?;
    let rows: Vec<(i64, String, Option<String>)> = st.query_map([bid, cid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map_err(sql_err)?.collect::<rusqlite::Result<_>>().map_err(sql_err)?;
    let came: HashSet<&str> = incoming.iter().copied().collect();
    let theirs: Vec<bool> = rows.iter().map(|(n, l, _)| *n > first || came.contains(l.as_str())).collect();
    let mut evs: Vec<Map<String, Value>> = rows.iter().map(|(_, l, _)| serde_json::from_str(l).unwrap_or_default()).collect();
    crate::store::diff::unpack(&mut evs);
    let mut out = [Writers::new(), Writers::new()];
    for ((ev, theirs), (_, _, actor)) in evs.into_iter().zip(theirs).zip(rows).filter(|((e, _), _)| e.get("by").is_none_or(|b| b != "sync")) {
        let ev = truly(Value::Object(ev), actor.as_deref(), me.as_deref());
        let text = |k: &str| ev[k].as_str().unwrap_or_default();
        let lines: Vec<String> = match text("kind") {
            "text" => {
                let (was, now): (HashSet<&str>, HashSet<&str>) = (text("was").split('\n').collect(), text("md").split('\n').collect());
                was.symmetric_difference(&now).map(|l| bare(l)).collect()
            }
            "check" => vec![bare(&format!("- {}", text("note")))],
            _ => ev["items"].as_array().into_iter().chain(ev["text"].as_array()).flatten().chain([&ev["removed"]]).filter_map(Value::as_str).map(bare).collect(),
        };
        let at = past(ev.get("ts"));
        for l in lines.into_iter().filter(|l| !l.is_empty()).chain([String::new()]) {
            let e = out[usize::from(theirs)].entry(l).or_insert((at, Value::Null));
            if e.1.is_null() || at >= e.0 {
                *e = (at, author(&ev));
            }
        }
    }
    Ok(out)
}

/// Returns texts `[mine, theirs]` of card `cid`, both written over `base`, put together (see `join`) under the heading of the merged title, the last of `titles`; the others are the titles each has. `incoming` and `first` are as in `writers`.
fn joined(conn: &rusqlite::Connection, bid: &str, cid: &str, base: &str, [mine, theirs]: [&str; 2], [my, their, to]: [&String; 3], incoming: &[&str], first: i64) -> Result<Option<crate::store::join::Joined>> {
    let named = |md: &str, from: &[&String]| from.iter().find_map(|t| retitle(md, t, to));
    let (base, mine, theirs) = match (named(mine, &[my]), named(theirs, &[their])) {
        (Some(m), Some(t)) => {
            let old = base.lines().find_map(|l| l.trim_start_matches('\u{feff}').strip_prefix("# ")).map(|t| t.trim().to_string());
            (old.and_then(|o| named(base, &[&o])).unwrap_or_else(|| base.to_string()), m, t)
        }
        _ => (base.to_string(), mine.to_string(), theirs.to_string()),
    };
    let [here, there] = writers(conn, bid, cid, incoming, first)?;
    Ok(join(&base, &mine, &theirs, &here, &there))
}

/// Returns the texts that the `text` events of card `cid` after event `seq` found, when known, and left, in order, without the ones that cannot be put together (see `diff::unpack`).
fn texts_after(conn: &rusqlite::Connection, bid: &str, cid: &str, seq: i64) -> Result<Vec<(Option<String>, String)>> {
    let mut st = conn.prepare_cached("SELECT seq, line FROM events WHERE board = ?1 AND card = ?2 AND kind = 'text' ORDER BY seq").map_err(sql_err)?;
    let rows: Vec<(i64, String)> = st.query_map([bid, cid], |r| Ok((r.get(0)?, r.get(1)?))).map_err(sql_err)?.collect::<rusqlite::Result<_>>().map_err(sql_err)?;
    let (seqs, mut evs): (Vec<i64>, Vec<Map<String, Value>>) = rows.into_iter().filter_map(|(n, l)| Some((n, serde_json::from_str(&l).ok()?))).unzip();
    crate::store::diff::unpack(&mut evs);
    Ok(seqs.into_iter().zip(evs).filter(|(n, _)| *n > seq).filter_map(|(_, e)| Some((e.get("was").and_then(Value::as_str).map(str::to_string), e.get("md")?.as_str()?.to_string()))).collect())
}

/// Returns whether a `conflict` event of card `cid` already keeps `lost`, written at `ts`, as what `key` lost; with `ts` null, when nothing says who wrote it, whenever it was written.
fn told(conn: &rusqlite::Connection, bid: &str, cid: &str, key: &str, lost: Option<&Value>, ts: &Value) -> Result<bool> {
    let mut st = conn.prepare_cached("SELECT line FROM events WHERE board = ?1 AND card = ?2 AND kind = 'conflict'").map_err(sql_err)?;
    let rows: Vec<String> = st.query_map([bid, cid], |r| r.get(0)).map_err(sql_err)?.collect::<rusqlite::Result<_>>().map_err(sql_err)?;
    Ok(rows.iter().filter_map(|l| serde_json::from_str::<Value>(l).ok()).any(|e| e["fields"].get(key).is_some_and(|f| same_value(f.get("lost"), lost) && (ts.is_null() || f["ts"] == *ts))))
}

/// Returns the lines of `incoming`, the history an answer of the Cloud brings of card `cid`, that stay out because this computer knows better: an approval or an answer written here, which the Cloud keeps in its own words, so a yes given here is neither repeated nor taken back; and the note that the card still waits (see `Board::still_waits`) when it did not wait here, or its work was going on, and the answer tells of nothing new that moves it or ticks an item in its text, `lanes` saying whether it brought new columns, since what moved it was done here. `known` has the lines the card has here.
fn echoes(board: &Board, conn: &rusqlite::Connection, cid: &str, incoming: &[&str], known: &HashSet<String>, lanes: bool) -> Result<HashSet<String>> {
    let read = |l: &str| serde_json::from_str::<Map<String, Value>>(l).unwrap_or_default();
    let said = |e: &Map<String, Value>| e.contains_key("approval") || e.get("kind").is_some_and(|k| k == "reply");
    let bare = |mut e: Map<String, Value>| {
        if let Some(a) = e.get_mut("approval").and_then(Value::as_object_mut) {
            a.remove("quote");
        }
        crate::window::vow("", "", &e)
    };
    let new: Vec<(&str, Map<String, Value>)> = incoming.iter().filter(|l| !known.contains(**l)).map(|l| (*l, read(l))).collect();
    let mut out = HashSet::new();
    if new.iter().any(|(_, e)| said(e)) {
        let mine: HashSet<String> = known.iter().map(|l| read(l)).filter(said).map(bare).collect();
        out.extend(new.iter().filter(|(_, e)| said(e) && mine.contains(&bare(e.clone()))).map(|(l, _)| l.to_string()));
    }
    let ticks = || -> Result<bool> {
        let mut evs = board.events(conn, cid)?;
        let here = evs.len();
        evs.extend(new.iter().map(|(_, e)| e.clone()));
        crate::store::diff::unpack(&mut evs);
        Ok(evs[here..].iter().any(|e| e.get("kind").is_some_and(|k| k == "text") && crate::store::approvals::starts(&board.lanes(), e)))
    };
    let moves = |e: &Map<String, Value>| e.get("changes").is_some_and(|c| ["status", "started", "parent", "kind"].iter().any(|k| c.get(k).is_some())) || e.get("kind").is_some_and(|k| k == "check");
    let waits: Vec<String> = new.iter().filter(|(_, e)| e.get("waits") == Some(&json!(true)) && e.get("by") == Some(&json!("sync"))).map(|(l, _)| l.to_string()).collect();
    if !waits.is_empty() && !lanes && !new.iter().any(|(_, e)| moves(e)) && !ticks()? && (board.waits_for_yes(conn, cid)?.is_none() || board.runs(conn, &board.view(conn, cid)?)?) {
        out.extend(waits);
    }
    Ok(out)
}

/// Merges changes from another copy of board `bid` (in the shape `changes` returns), after recording the card texts edited here without devboard (see `outside::record_board`), in one transaction: creates the board from its metadata when it is missing, never taking its `repos`, which name folders of another computer, takes no value a write here would refuse (see `received`), adds every event line it does not have yet (board and card histories, updating messages, claims and attachments, leaving out an attachment that points to a path, see `portable`), merges the board metadata key by key (a key only the other side changed, see `board_key`, comes from it; one both sides changed keeps the value of the newer event, the local one on a tie unless the other side already logged the conflict, and the value left out is logged as a `conflict` board event by `sync` with {key: {kept, lost, by, ts}}, that of `links` in an event of its own, see `shown`; every other key stays), archives or restores the board as the newest `archive` or `unarchive` of either side says (see `settle_archive`; nothing else changes that, so card changes do not bring an archived board back), and merges each card field by field: what is here stays, unless an event new here explains the other value, by changing the field to it (the text: see `follows`, from the text here or from the one a `text` event left) or by being the `conflict` in which the other side already kept the value here as lost; a field changed here too (see `touched`, over the local events after event `since`) comes from the side that changed it last, by the time of the newest event of each that changed that field, the local one on a tie, a date in the future counting as none (see `past`). A text both changed is put together line by line when the text both started from is known (see `ancestor` and `joined`): only the lines both rewrote lose a version, and what neither side had yet is logged as a `text` event by `sync`; otherwise the whole text of one side stays, like a field. What a sender with `db.only` cannot see stays as it is here (see `Veil`). The heading of the text follows the merged title (see `derive::retitle`). The value left out of a field both changed, and one that came with no event to explain it, is logged once as a `conflict` event by `sync` with {field: {kept, lost, by, owner, ts, now: the `author` of the one that stayed}}, `by` null when nobody signed it; that of the text has, instead of `kept`, `gone`, up to `GONE` of the lines that went, and `back`, the cut from `lost` to the text that taking it back gives, when it is not the whole of `lost`. In a payload with `more`, whose cards may be ahead of its events, a field with no event yet waits for the next part, and a text with only some of its events comes in, with the one here kept as lost unless one of those events was written over it. A payload without cards, events or metadata for a missing board changes nothing, and neither does one with `again` whose `since` is after the newest event here: this copy lost events (it was restored from a backup), and the sender starts over with all of its history, which tells apart what changed here since. Returns (how many events were new, the newest event number before the merge, the newest after it). A card that is another one than the card with its number here (see `another`) is left out whole. Of two versions of a field written in the same second the one here stays, unless a conflict over it comes logged: then the other side already chose its own. With `renames` in `p`, an attachment with the name of another file of the card here is left out too (see `same_name`), as its machine sends it again under another name. The copy of an attachment detached there leaves the card's files here as well, so a new one of the same name takes its place. A new card that a pull brings with no event gets one here, of an unknown sender, that creates it.
pub fn merge(db: &mut Db, bid: &str, p: &Value, since: i64) -> Result<(usize, i64, i64)> {
    crate::model::ids::check_id("board", bid)?;
    if p.get("contract").is_some_and(|c| *c != json!(CONTRACT)) {
        return Err(BoardError::Conflict(format!("this AnyBoard speaks contract {CONTRACT} of the sync"), Value::Null));
    }
    let home = db.home.clone();
    let exists: bool = db.conn.query_row("SELECT 1 FROM boards WHERE id = ?1", [bid], |_| Ok(true)).optional().map_err(sql_err)?.unwrap_or(false);
    let meta = p.get("board").and_then(Value::as_object).map(|m| {
        let mut m = m.clone();
        m.insert("id".into(), json!(bid));
        m.insert("repos".into(), json!([]));
        let here = if exists { Board::open(&db.conn, &home, bid).ok() } else { None };
        let mut m = crate::store::received::board(m, here.as_ref().map(|b| &b.meta));
        m.entry("title").or_insert_with(|| json!(bid));
        Value::Object(m).to_string()
    });
    let seq = max_seq(&db.conn)?;
    if (!exists && meta.is_none()) || (p["again"] == json!(true) && since > seq) {
        return Ok((0, seq, seq));
    }
    let empty = Vec::new();
    let list = |v: Option<&Value>| v.and_then(Value::as_array).unwrap_or(&empty).clone();
    let only = db.only.clone();
    let (veil, answer) = (Veil::of(only.as_deref()), p.get("since").is_none());
    let account = p.get("account").filter(|_| only.is_none()).map(|a| a.as_str().unwrap_or_default().to_string());
    let through = |from: &Value, i: usize| account.as_ref().and_then(|a| crate::store::owner::stranger(from[i].as_str(), a));
    outside::record_board(db, bid)?;
    db.write(|ctx| {
        let before = max_seq(&ctx.tx)?;
        let me = crate::store::owner::me(&ctx.tx);
        if !exists {
            ctx.tx.execute("INSERT INTO boards (id, meta_json) VALUES (?1, ?2)", params![bid, meta.as_deref().unwrap_or("{}")]).map_err(sql_err)?;
            std::fs::create_dir_all(home.join(bid).join("cards"))?;
        }
        let held = if exists && crate::store::owner::program(&ctx.tx) { Board::open(&ctx.tx, &home, bid)?.held(&ctx.tx, before, p)? } else { None };
        let (mut added, mut lanes) = (0, false);
        let lines = list(p.get("board_events"));
        let (incoming, came): (Vec<&str>, Vec<Option<String>>) = lines.iter().enumerate().filter_map(|(i, l)| Some((l.as_str().filter(portable)?, through(&p["board_from"], i)))).unzip();
        let (mine_keys, my_last) = local_changes(&ctx.tx, bid, "", since, &incoming)?;
        let (mut their_last, mut logged, mut settled) = (Map::new(), BTreeSet::new(), Vec::new());
        let mut known = known_lines(&ctx.tx, bid, "")?;
        for (line, actor) in incoming.iter().zip(&came) {
            if insert_new(&ctx.tx, bid, "", line, actor.as_deref(), &mut known)? {
                added += 1;
                let ev: Value = serde_json::from_str(line).unwrap_or_default();
                if ev["kind"] == "conflict" {
                    logged.extend(ev["fields"].as_object().into_iter().flat_map(|m| m.keys().cloned()));
                    settled.push((max_seq(&ctx.tx)?, ev["fields"].clone()));
                }
                lanes |= ev["kind"] == "columns" && ev["by"] != "sync";
                let ev = truly(ev, actor.as_deref(), me.as_deref());
                for k in touched(&ev).into_iter().filter(|k| k != "repos") {
                    keep_last(&mut their_last, k, &ev);
                }
            }
        }
        if let Some(m) = meta.as_ref().filter(|_| exists && !their_last.is_empty()) {
            let theirs: Map<String, Value> = serde_json::from_str(&keep_hidden_links(&ctx.tx, bid, m, only.as_deref())?).unwrap_or_default();
            let mut mine = Board::open(&ctx.tx, &home, bid)?.meta;
            for (seq, k, x) in settled.iter().flat_map(|(seq, f)| f.as_object().into_iter().flatten().map(move |(k, x)| (*seq, k, x))) {
                if same_value(x.get("lost"), mine.get(k)) {
                    crate::store::conflicts::held(ctx, bid, seq, k)?;
                }
            }
            let at = |last: &Value| past(last.get("ts"));
            let mut lost = Map::new();
            for (k, their) in &their_last {
                let both = mine_keys.contains(k);
                let stays = both && (at(&my_last[k]) > at(their) || (at(&my_last[k]) == at(their) && !logged.contains(k)));
                if both && !logged.contains(k) && !same_value(mine.get(k), theirs.get(k)) {
                    let (kept, gone, last, now) = if stays { (mine.get(k), theirs.get(k), their, &my_last[k]) } else { (theirs.get(k), mine.get(k), &my_last[k], their) };
                    lost.insert(k.clone(), json!({"kept": kept, "lost": gone, "by": last["by"], "owner": last["owner"], "ts": last["ts"], "now": now}));
                }
                if !stays {
                    match theirs.get(k) {
                        Some(v) => mine.insert(k.clone(), v.clone()),
                        None => mine.remove(k),
                    };
                }
            }
            ctx.tx.execute("UPDATE boards SET meta_json = ?2 WHERE id = ?1", params![bid, Value::Object(mine).to_string()]).map_err(sql_err)?;
            let links: Map<String, Value> = lost.remove("links").map(|v| ("links".to_string(), v)).into_iter().collect();
            for fields in [lost, links].into_iter().filter(|f| !f.is_empty()) {
                append_board_event(ctx, bid, "conflict", Map::from_iter([("fields".to_string(), Value::Object(fields))]), "sync")?;
            }
        }
        crate::store::home::settle_archive(ctx, bid)?;
        let board = Board::open(&ctx.tx, &home, bid)?;
        for c in list(p.get("cards")) {
            let cid = c.get("id").and_then(Value::as_str).unwrap_or_default().to_string();
            crate::model::ids::check_id("card", &cid)?;
            if another(&ctx.tx, bid, &c)? {
                continue;
            }
            let mine: Option<String> = ctx.tx.query_row("SELECT json FROM cards WHERE board = ?1 AND id = ?2", params![bid, cid], |r| r.get(0)).optional().map_err(sql_err)?;
            let mine = mine.and_then(|j| serde_json::from_str::<Value>(&j).ok()).and_then(|v| v.as_object().cloned());
            let mut known = known_lines(&ctx.tx, bid, &cid)?;
            let lines = veil.lines(list(c.get("events")), &known, mine.as_ref());
            let (incoming, came): (Vec<&str>, Vec<Option<String>>) = lines.iter().enumerate().filter_map(|(i, l)| Some((l.as_str().filter(portable)?, through(&c["from"], i)))).unzip();
            let (mine_keys, my_last) = local_changes(&ctx.tx, bid, &cid, since, &incoming)?;
            let (mut their_keys, mut their_last, mut logged, mut talk) = (BTreeSet::new(), Map::new(), BTreeSet::new(), false);
            let (mut left, mut gone, mut fresh, mut settled) = (HashSet::new(), BTreeSet::new(), Vec::new(), Vec::new());
            let first = max_seq(&ctx.tx)?;
            let out = if answer && mine.is_some() { echoes(&board, &ctx.tx, &cid, &incoming, &known, lanes)? } else { HashSet::new() };
            for (line, actor) in incoming.iter().zip(&came).filter(|(l, _)| !out.contains(**l)) {
                if p["renames"] == json!(true) && same_name(&ctx.tx, bid, &cid, line, &mut left)? {
                    continue;
                }
                if insert_new(&ctx.tx, bid, &cid, line, actor.as_deref(), &mut known)? {
                    added += 1;
                    let ev: Value = serde_json::from_str(line).unwrap_or_default();
                    if ev["kind"] == "conflict" {
                        logged.extend(ev["fields"].as_object().into_iter().flat_map(|m| m.keys().cloned()));
                        settled.push((max_seq(&ctx.tx)?, ev["fields"].clone()));
                    }
                    if let Some(name) = ev["name"].as_str().filter(|n| ev["kind"] == "detach" && crate::model::names::safe_name(n) == **n) {
                        gone.insert(name.to_string());
                    }
                    talk |= matches!(ev["kind"].as_str(), Some("message" | "reply" | "unsay" | "resay" | "renumber"));
                    let ev = truly(ev, actor.as_deref(), me.as_deref());
                    for k in touched(&ev) {
                        keep_last(&mut their_last, k.clone(), &ev);
                        their_keys.insert(k);
                    }
                    fresh.push(ev);
                }
            }
            for name in &gone {
                board.settle_copy(&ctx.tx, &cid, name)?;
            }
            if talk {
                for (n, of) in same_number(&board.events(&ctx.tx, &cid)?) {
                    let to = next_n(&board.events(&ctx.tx, &cid)?);
                    board.append_event(ctx, &cid, "sync", "renumber", None, None, vec![("n", json!(n)), ("of", of), ("to_n", json!(to))], None)?;
                }
                retell(&ctx.tx, bid, &cid)?;
            }
            let Some(mut fields) = c.get("card").and_then(Value::as_object).cloned() else { continue };
            fields.insert("id".into(), json!(cid));
            let md = c.get("md").and_then(Value::as_str).unwrap_or("");
            crate::store::received::card(&mut fields, mine.as_ref(), &cid);
            if let Some(stored) = mine.as_ref().filter(|_| veil.on()) {
                let list = veil.whole(fields.get("related").unwrap_or(&Value::Null), stored.get("related"));
                fields.insert("related".into(), list);
                if fields.get("url").is_none_or(Value::is_null) && !veil.card(&mut Map::from_iter(stored.get("url").map(|u| ("url".to_string(), u.clone())))).is_empty() {
                    fields.insert("url".into(), stored["url"].clone());
                }
            }
            let Some(mine) = mine else {
                if account.is_some() && board.events(&ctx.tx, &cid)?.is_empty() {
                    let born = json!({"ts": fields.get("updated"), "by": "sync", "kind": "create"}).to_string();
                    insert_new(&ctx.tx, bid, &cid, &born, Some("@"), &mut known)?;
                }
                board.store_card(ctx, &fields)?;
                board.write_card_md(ctx, &cid, md)?;
                continue;
            };
            let (here, there) = (past(mine.get("updated")), past(fields.get("updated")));
            let theirs_win = |k: &str| {
                let (mine, theirs) = (past(my_last.get(k).and_then(|l| l.get("ts"))), past(their_last.get(k).and_then(|l| l.get("ts"))));
                mine < theirs || (mine == theirs && logged.contains(k))
            };
            let gave_up = |k: &str| fresh.iter().filter(|e| e["kind"] == "conflict").filter_map(|e| e["fields"].get(k)?.get("lost")).collect::<Vec<_>>();
            let (mut out, mut lost, mut took) = (mine.clone(), Map::new(), !their_keys.is_empty());
            let mut lose = |k: &str, kept: Option<&Value>, gone: Option<&Value>, last: Option<&Value>, now: Option<&Value>| -> Result<()> {
                if !told(&ctx.tx, bid, &cid, k, gone, last.map_or(&Value::Null, |l| &l["ts"]))? {
                    let mut f = json!({"lost": gone, "by": last.map(|l| &l["by"]), "owner": last.map(|l| &l["owner"]), "ts": last.map(|l| &l["ts"]), "now": now});
                    if k != TEXT {
                        f["kept"] = json!(kept);
                    }
                    lost.insert(k.to_string(), f);
                }
                Ok(())
            };
            for k in mine.keys().chain(fields.keys()).filter(|k| *k != "id" && *k != "updated").collect::<BTreeSet<_>>() {
                let (my, their) = (mine.get(k), fields.get(k));
                if alike(my, their) {
                    continue;
                }
                let both = mine_keys.contains(k);
                let said = fresh.iter().any(|e| e["changes"].get(k).is_some_and(|p| alike(p.get(1), their)));
                if !said && c["hidden"].as_array().is_some_and(|h| h.iter().any(|h| h == k)) {
                    continue;
                }
                let take = if both { said && theirs_win(k) } else { said || gave_up(k).into_iter().any(|v| alike(Some(v), my)) };
                if take {
                    took = true;
                    match their {
                        Some(v) => out.insert(k.clone(), v.clone()),
                        None => out.remove(k),
                    };
                }
                if both && take {
                    lose(k, their, my, my_last.get(k), their_last.get(k))?;
                } else if !take && if both { their_keys.contains(k) } else { !more(p) } {
                    lose(k, my, their, their_last.get(k), my_last.get(k))?;
                }
            }
            let title = |c: &Map<String, Value>| c.get("title").and_then(Value::as_str).unwrap_or("").to_string();
            let my_md = decode(&board.read_md(&ctx.tx, &cid));
            for (seq, k, x) in settled.iter().flat_map(|(seq, f)| f.as_object().into_iter().flatten().map(move |(k, x)| (*seq, k, x))) {
                if if k == TEXT { x["lost"] == json!(my_md) } else { alike(x.get("lost"), mine.get(k)) } {
                    crate::store::conflicts::held(ctx, bid, seq, k)?;
                }
            }
            let (mut from_theirs, mut back) = (false, None);
            let differs = md != my_md && retitle(&my_md, &title(&mine), &title(&fields)).as_deref() != Some(md);
            let made = if differs && mine_keys.contains(TEXT) && their_keys.contains(TEXT) {
                let titles = [&title(&mine), &title(&fields), &title(&out)];
                match ancestor(&ctx.tx, bid, &cid, &c, &incoming, first, answer)? {
                    Some(base) => joined(&ctx.tx, bid, &cid, &base, [&my_md, md], titles, &incoming, first)?,
                    None => None,
                }
            } else {
                None
            };
            if let Some(j) = &made {
                if let Some(x) = &j.clash {
                    lose(TEXT, None, Some(&json!(if x.mine { &my_md } else { md })), Some(&x.lost), Some(&x.kept))?;
                    back = Some(x.back.clone());
                }
                took = true;
            } else if differs {
                let (both, wrote) = (mine_keys.contains(TEXT), their_keys.contains(TEXT));
                let called = titles_of(&ctx.tx, bid, &cid, &[title(&mine), title(&fields)])?;
                let leads = |was: &str, now: &str| follows(was, now, &fresh, &called);
                let steps = if wrote { texts_after(&ctx.tx, bid, &cid, first)? } else { Vec::new() };
                let said = wrote && (both || leads(&my_md, md) || steps.iter().any(|(_, t)| leads(t, md)));
                let part = wrote && !both && !said && more(p);
                from_theirs = if both { theirs_win(TEXT) && said } else { said || part || gave_up(TEXT).into_iter().filter_map(Value::as_str).any(|t| leads(t, &my_md)) };
                let told_whole = part && steps.iter().any(|(was, _)| was.as_deref().is_some_and(|w| leads(&my_md, w)));
                if from_theirs && (both || (part && !told_whole)) {
                    lose(TEXT, None, Some(&json!(my_md)), my_last.get(TEXT), their_last.get(TEXT))?;
                } else if from_theirs && !part && gave_up(TEXT).is_empty() && !leads(&my_md, md) && !linked(&my_md, &steps, md, &leads) && !accounted(&my_md, &steps, md, &fresh, &called) {
                    lose(TEXT, None, Some(&json!(my_md)), my_last.get(TEXT), their_last.get(TEXT))?;
                } else if !from_theirs && if both { wrote } else { !more(p) } {
                    lose(TEXT, None, Some(&json!(md)), their_last.get(TEXT), my_last.get(TEXT))?;
                }
            }
            if (took || from_theirs) && here < there {
                out.insert("updated".into(), json!(fields["updated"]));
            }
            if canonical(&out) != canonical(&mine) {
                board.store_card(ctx, &out)?;
            }
            let titled = |text: &str, from: &Map<String, Value>| if title(from) == title(&out) { None } else { retitle(text, &title(from), &title(&out)) }.unwrap_or_else(|| text.to_string());
            let text = match &made {
                Some(j) => j.text.clone(),
                None if from_theirs => titled(md, &fields),
                None => titled(&my_md, &mine),
            };
            if text != my_md {
                board.write_card_md(ctx, &cid, &text)?;
            }
            if made.is_some() && text != titled(&my_md, &mine) && text != titled(md, &fields) {
                let was = if answer { md } else { &my_md };
                board.append_event(ctx, &cid, "sync", "text", None, Some(&crate::model::derive::edit_note(was, &text)), vec![("md", json!(text)), ("was", json!(was))], None)?;
            }
            if let Some(f) = lost.get_mut(TEXT) {
                let whole = f["lost"].as_str().unwrap_or_default().to_string();
                let again = back.unwrap_or_else(|| titled(&whole, if from_theirs { &mine } else { &fields }));
                let stays: HashSet<&str> = text.lines().map(str::trim).collect();
                f["gone"] = again.lines().map(str::trim).filter(|l| !l.is_empty() && !stays.contains(l)).take(GONE).collect();
                if again != whole {
                    f["back"] = crate::store::diff::cut(&whole, &again);
                }
            }
            if !lost.is_empty() {
                board.append_event(ctx, &cid, "sync", "conflict", None, None, vec![("fields", Value::Object(lost))], None)?;
            }
        }
        if let Some(was) = held {
            Board::open(&ctx.tx, &home, bid)?.keep_waiting(ctx, was)?;
        }
        Ok((added, before, max_seq(&ctx.tx)?))
    })
}

/// Returns event `ev`, which came in through `actor`, with the owner `me` may believe (see `owner::vouched`).
fn truly(ev: Value, actor: Option<&str>, me: Option<&str>) -> Value {
    match ev {
        Value::Object(o) => Value::Object(crate::store::owner::vouched(o, actor, me)),
        other => other,
    }
}

/// Keeps in `last` the `author` of event `ev` as who changed `key` last, unless the one there wrote later; a text the sync itself put together (see `joined`) only counts while nobody else is known.
fn keep_last(last: &mut Map<String, Value>, key: String, ev: &Value) {
    let older = |was: &Value| past(ev.get("ts")) >= past(was.get("ts")) && !(ev["kind"] == "text" && ev["by"] == "sync");
    if last.get(&key).is_none_or(older) {
        last.insert(key, author(ev));
    }
}

/// Returns who wrote event `ev` and when: {by, owner: the person, null when the event does not say, ts}.
fn author(ev: &Value) -> Value {
    json!({"by": ev["by"], "owner": ev["owner"], "ts": ev["ts"]})
}

/// Returns the key of the board metadata that board event `ev` changed, None for an event that changes none (an archiving, a conflict).
pub(crate) fn board_key(ev: &Value) -> Option<&'static str> {
    Some(match ev["kind"].as_str()? {
        "columns" if ev.get("approval_columns").is_some() => "approval_columns",
        "columns" if ev.get("template").is_some() => "column_templates",
        "columns" => "lanes",
        "bookmark" | "unbookmark" => "bookmarks",
        "tag_color" => "tag_colors",
        "background" => "background",
        "home_group" => "home_group",
        "brief" => "brief",
        "links" => "links",
        _ => return None,
    })
}

/// Returns what event `ev` changed: on a board, the metadata key of `board_key`; on a card, the fields named in its `changes`, plus `TEXT` for the kinds that write the card text (create, check, items, text). A title change is not one of them: the heading follows the title in the merge.
pub(crate) fn touched(ev: &Value) -> Vec<String> {
    let mut keys: Vec<String> = ev["changes"].as_object().into_iter().flat_map(|m| m.keys().cloned()).collect();
    if matches!(ev["kind"].as_str(), Some("create" | "check" | "items" | "text")) {
        keys.push(TEXT.into());
    }
    keys.extend(board_key(ev).map(str::to_string));
    keys
}

/// Returns what the events of card `cid` (`""` for the board) after event `since`, and the ones before it still to send (see `pending`), changed (see `touched`), leaving out the lines in `skip`, and the `author` of the newest event that changed each (see `keep_last`).
fn local_changes(conn: &rusqlite::Connection, bid: &str, cid: &str, since: i64, skip: &[&str]) -> Result<(BTreeSet<String>, Map<String, Value>)> {
    let mut st = conn.prepare(&format!("SELECT line FROM events WHERE board = ?1 AND card = ?2 AND (seq > ?3 OR {UNSENT}) AND {OURS} ORDER BY seq")).map_err(sql_err)?;
    let skip: HashSet<&str> = skip.iter().copied().collect();
    let (mut keys, mut last) = (BTreeSet::new(), Map::new());
    for line in st.query_map(params![bid, cid, since], |r| r.get::<_, String>(0)).map_err(sql_err)? {
        let line = line.map_err(sql_err)?;
        if !skip.contains(&line.as_str()) {
            let ev: Value = serde_json::from_str(&line).unwrap_or_default();
            for k in touched(&ev) {
                keep_last(&mut last, k.clone(), &ev);
                keys.insert(k);
            }
        }
    }
    Ok((keys, last))
}

/// Adds to `answer`, what push `p` of board `bid` gets back once merged, `refused`: [{card, eid, code}] with each `reword` event of the push that has an `eid` and changes no comment, and why (see `read::refusal`), the same whether the line is new or was there already. Leaves out the key when there is none.
pub fn tell_refused(db: &Db, bid: &str, p: &Value, answer: &mut Value) -> Result<()> {
    let mut refused = Vec::new();
    for c in p["cards"].as_array().into_iter().flatten() {
        let sent: Vec<Map<String, Value>> = c["events"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|l| l.contains("reword")).filter_map(|l| serde_json::from_str(l).ok()).filter(|e: &Map<String, Value>| e.get("kind").is_some_and(|k| k == "reword") && e.get("eid").is_some_and(Value::is_string)).collect();
        let (Some(cid), false) = (c["id"].as_str(), sent.is_empty()) else { continue };
        let evs = Board::open(&db.conn, &db.home, bid)?.events(&db.conn, cid)?;
        let (live, gone) = crate::store::read::said_of(&evs);
        for e in &sent {
            let kept = evs.iter().find(|k| ["kind", "eid", "ts", "note", "platform"].iter().all(|f| k.get(*f) == e.get(*f))).unwrap_or(e);
            if let Some(code) = crate::store::read::refusal(kept, &live, &gone) {
                refused.push(json!({"card": cid, "eid": e.get("eid"), "code": code}));
            }
        }
    }
    if !refused.is_empty() {
        answer["refused"] = json!(refused);
    }
    Ok(())
}

/// Returns the newest event number of the data root, 0 when there is none.
pub(crate) fn max_seq(conn: &rusqlite::Connection) -> Result<i64> {
    conn.query_row("SELECT coalesce(max(seq), 0) FROM events", [], |r| r.get(0)).map_err(sql_err)
}

const UNSENT: &str = "seq IN (SELECT value FROM json_each((SELECT value FROM meta WHERE key = 'sync.' || ?1 || '.unsent')))";

const OURS: &str = "seq NOT IN (SELECT value FROM json_each((SELECT value FROM meta WHERE key = 'sync.' || ?1 || '.came')))";

/// Returns what tells event number `seq` of this data root from another one that got the same number after a backup was restored: the start of a SHA-256 of its line; None when there is no such event.
fn tail(conn: &rusqlite::Connection, seq: i64) -> Result<Option<String>> {
    let line: Option<String> = conn.query_row("SELECT line FROM events WHERE seq = ?1", [seq], |r| r.get(0)).optional().map_err(sql_err)?;
    Ok(line.map(|l| crate::login::challenge(&format!("{seq}\n{l}")).chars().take(16).collect()))
}

/// Returns the answer to push `p` when its sender synced up to an event this data root no longer has (`tail` of `since` differs, as after a restored backup that got new events since): no changes and `seq` 0, which makes the sender send and ask for everything again. None in any other case, and for a sender that does not say its `tail`.
pub fn rolled(db: &Db, p: &Value) -> Result<Option<Value>> {
    let (Some(seen), Some(since)) = (p["tail"].as_str(), p["since"].as_i64()) else { return Ok(None) };
    let gone = p["again"] == json!(true) && since > 0 && since <= max_seq(&db.conn)? && tail(&db.conn, since)?.as_deref() != Some(seen);
    Ok(gone.then(|| json!({"contract": CONTRACT, "seq": 0, "cards": []})))
}

/// Returns the numbers of the events of board `bid` that wait to go to the Cloud, in order: the ones after `since` and the ones before it written while the account could only read the board, which `settle` keeps as a JSON list in `sync.<board>.unsent` until the Cloud takes them, without the ones that came from the Cloud, which it keeps in `sync.<board>.came` while the local position is behind them.
fn pending(conn: &rusqlite::Connection, bid: &str, since: i64) -> Result<Vec<i64>> {
    let mut st = conn.prepare(&format!("SELECT seq FROM events WHERE board = ?1 AND (seq > ?2 OR {UNSENT}) AND {OURS} ORDER BY seq")).map_err(sql_err)?;
    let rows = st.query_map(params![bid, since], |r| r.get(0)).map_err(sql_err)?;
    rows.map(|r| r.map_err(sql_err)).collect()
}

/// Returns (events of board `bid` written here that the Cloud has not got yet, the local event number synced up to, the Cloud event number synced up to), without reaching the Cloud. While the board waits because of `HELD`, all of its events count as waiting and both numbers are 0.
pub fn status(db: &Db, bid: &str) -> Result<(i64, i64, i64)> {
    if error(db, bid)?.as_deref() == Some("account") {
        let all = db.conn.query_row("SELECT count(*) FROM events WHERE board = ?1", [bid], |r| r.get(0)).map_err(sql_err)?;
        return Ok((all, 0, 0));
    }
    let local = cursor(db, &format!("sync.{bid}.local"))?;
    Ok((pending(&db.conn, bid, local)?.len() as i64, local, cursor(db, &format!("sync.{bid}.remote"))?))
}

/// Returns the text kept under `key` in the data root's meta table, None when missing.
fn kept(conn: &rusqlite::Connection, key: &str) -> Result<Option<String>> {
    conn.query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0)).optional().map_err(sql_err)
}

/// Returns the number kept under `key` in the data root's meta table, 0 when missing.
pub(crate) fn cursor(db: &Db, key: &str) -> Result<i64> {
    Ok(kept(&db.conn, key)?.and_then(|v| v.parse().ok()).unwrap_or(0))
}

/// Returns the text card `cid` of board `bid` had when it was last the same here and in the Cloud, None when it is not on record (see `keep_base`) or a version that keeps no such text synced the board since.
fn base_of(conn: &rusqlite::Connection, bid: &str, cid: &str) -> Result<Option<String>> {
    let sql = "SELECT t.value FROM meta t JOIN meta m ON m.key = 'base.' || ?1 JOIN meta r ON r.key = 'sync.' || ?1 || '.remote' AND r.value = m.value WHERE t.key = 'base.' || ?1 || '/' || ?2";
    conn.query_row(sql, [bid, cid], |r| r.get(0)).optional().map_err(sql_err)
}

/// Keeps `text` as what `base_of` returns for card `cid` of board `bid`, or forgets it with None.
fn set_base(conn: &rusqlite::Connection, bid: &str, cid: &str, text: Option<&str>) -> Result<()> {
    let key = format!("base.{bid}/{cid}");
    match text {
        Some(t) => conn.execute("INSERT OR REPLACE INTO meta (key, value) VALUES (?1, ?2)", [&key, t]),
        None => conn.execute("DELETE FROM meta WHERE key = ?1", [&key]),
    }
    .map(|_| ())
    .map_err(sql_err)
}

/// Moves the texts kept for board `bid` from the Cloud position `from` to `to`: the ones kept at another position, and all of them with `clear`, are forgotten.
fn move_bases(conn: &rusqlite::Connection, bid: &str, from: i64, to: i64, clear: bool) -> Result<()> {
    if clear || kept(conn, &format!("base.{bid}"))? != Some(from.to_string()) {
        conn.execute("DELETE FROM meta WHERE key > 'base.' || ?1 || '/' AND key < 'base.' || ?1 || '0'", [bid]).map_err(sql_err)?;
    }
    conn.execute("INSERT OR REPLACE INTO meta (key, value) VALUES ('base.' || ?1, ?2)", params![bid, to.to_string()]).map(|_| ()).map_err(sql_err)
}

/// Returns whether the text of card `cid` of board `bid` has a change still to send.
fn edited(conn: &rusqlite::Connection, bid: &str, cid: &str) -> Result<bool> {
    let local = kept(conn, &format!("sync.{bid}.local"))?.and_then(|v| v.parse::<i64>().ok()).unwrap_or(0);
    let sql = format!("SELECT EXISTS (SELECT 1 FROM events WHERE board = ?1 AND card = ?2 AND kind IN ('create', 'text', 'check', 'items') AND (seq > ?3 OR {UNSENT}) AND {OURS})");
    conn.query_row(&sql, params![bid, cid, local], |r| r.get(0)).map_err(sql_err)
}

/// Before the text of card `cid` of board `bid` changes from `text`, keeps `text` until the next sync as the one both sides had, so that two edits made at the same time can be put together (see `joined`). Does nothing on a board that does not sync, when one is already kept and when the text already changed since the last sync.
pub(crate) fn keep_base(conn: &rusqlite::Connection, bid: &str, cid: &str, text: &str) -> Result<()> {
    let Some(remote) = kept(conn, &format!("sync.{bid}.remote"))?.and_then(|v| v.parse::<i64>().ok()).filter(|n| *n > 0) else { return Ok(()) };
    if kept(conn, &format!("sync.{bid}.url"))?.is_none() || base_of(conn, bid, cid)?.is_some() {
        return Ok(());
    }
    if edited(conn, bid, cid)? {
        return Ok(());
    }
    move_bases(conn, bid, remote, remote, false)?;
    set_base(conn, bid, cid, Some(text))
}

#[derive(Clone)]
struct Peer {
    mark: String,
    credential: String,
}

const AGAIN: Duration = Duration::from_secs(600);

static KNOWN: std::sync::Mutex<BTreeMap<String, (String, std::time::Instant)>> = std::sync::Mutex::new(BTreeMap::new());

/// Keeps in `sync.<board>.role` the role the Cloud `url` says this account has on each board of its list `v` that syncs with no other Cloud, so `approvals::manages` knows whose yes counts; a list without roles changes nothing.
fn learn(home: &Path, url: &str, v: &Value) -> Result<()> {
    let roles: Vec<(&str, &str)> = v["boards"].as_array().into_iter().flatten().filter_map(|b| Some((b["id"].as_str()?, b["role"].as_str()?))).collect();
    if roles.is_empty() {
        return Ok(());
    }
    let mut db = Db::open_rw(home)?;
    let mut new = Vec::new();
    for (id, role) in roles {
        if kept(&db.conn, &format!("sync.{id}.url"))?.is_none_or(|u| u == url) && kept(&db.conn, &format!("sync.{id}.role"))?.as_deref() != Some(role) {
            new.push((format!("sync.{id}.role"), role));
        }
    }
    if new.is_empty() {
        return Ok(());
    }
    db.write(|ctx| {
        for (key, role) in &new {
            ctx.tx.execute("INSERT OR REPLACE INTO meta (key, value) VALUES (?1, ?2)", [key.as_str(), role]).map_err(sql_err)?;
        }
        Ok(())
    })
}

/// Returns whom `key` signs for at the Cloud `url`: `mark`, kept as `sync.<board>.with`, names the account and the space, and `credential` names the key or the login; both are SHA-256, with nothing of the key to read back. It is asked once every 10 minutes per process (`KNOWN` keeps the mark of each credential), each time with what `learn` keeps, with `GET /api/sync`, whose `space` and `account.id` stay the same in a new sign-in, a renewed token or another agent key. With a Cloud that has no such route (403, 404 or 405) or does not say them, the credential itself is the mark: the agent key or, when `key` is the access token of this machine's login, the client id of that login. Fails like `once` when the Cloud cannot be reached or refuses.
fn peer(home: &Path, url: &str, key: &str) -> Result<Peer> {
    let url = url.trim_end_matches('/');
    let login = crate::login::saved(home).ok().flatten().filter(|v| v["access_token"] == key);
    let who = login.as_ref().and_then(|v| v["client_id"].as_str()).unwrap_or(key);
    let credential = crate::login::challenge(&format!("{url}\n{who}"));
    if let Some(mark) = KNOWN.lock().ok().and_then(|k| k.get(&credential).filter(|(_, at)| at.elapsed() < AGAIN).map(|(m, _)| m.clone())) {
        return Ok(Peer { mark, credential });
    }
    let fail = |e: ureq::Error| BoardError::Io(format!("cloud: {e}"));
    let v: Value = match http().get(&format!("{url}/api/sync")).header("Authorization", &format!("Bearer {key}")).call() {
        Ok(mut r) => r.body_mut().with_config().limit(LIMIT).read_json().map_err(fail)?,
        Err(ureq::Error::StatusCode(403 | 404 | 405)) => Value::Null,
        Err(ureq::Error::StatusCode(401)) => return Err(BoardError::Io(REFUSED.into())),
        Err(e) => return Err(fail(e)),
    };
    let mark = match (v["space"].as_i64(), v["account"]["id"].as_i64()) {
        (Some(space), Some(id)) => crate::login::challenge(&format!("{url}\n{space}\n{id}")),
        _ => credential.clone(),
    };
    learn(home, &url, &v)?;
    if let Ok(mut k) = KNOWN.lock() {
        k.insert(credential.clone(), (mark.clone(), std::time::Instant::now()));
    }
    Ok(Peer { mark, credential })
}

/// Returns whether something on record at the Cloud `url` names another one than `who`: the mark of a board last synced there or, while "sync everything" is on there, the account that turned it on.
fn stranger(db: &Db, url: &str, who: &Peer) -> Result<bool> {
    let sql = "SELECT EXISTS (SELECT 1 FROM meta w JOIN meta u ON u.key = substr(w.key, 1, length(w.key) - 5) || '.url' WHERE w.key LIKE 'sync.%.with' AND u.value = ?1 AND w.value NOT IN (?2, ?3)) OR EXISTS (SELECT 1 FROM meta w JOIN meta u ON u.key = 'sync.all' WHERE w.key = 'sync.all_with' AND u.value = ?1 AND w.value NOT IN (?2, ?3))";
    db.conn.query_row(sql, params![url.trim_end_matches('/'), who.mark, who.credential], |r| r.get(0)).map_err(sql_err)
}

/// Returns whether the positions of board `bid` were kept with `who` at the Cloud `url`; None when it is not on record with anyone. A board synced by a version that did not keep the mark counts as synced with `who` when its last sync was with that address and nothing on record there names somebody else (see `stranger`).
fn ours(db: &Db, bid: &str, url: &str, who: &Peer) -> Result<Option<bool>> {
    if let Some(with) = kept(&db.conn, &format!("sync.{bid}.with"))? {
        return Ok(Some(with == who.mark || with == who.credential));
    }
    match kept(&db.conn, &format!("sync.{bid}.url"))? {
        Some(u) => Ok(Some(u == url.trim_end_matches('/') && !stranger(db, url, who)?)),
        None => Ok(None),
    }
}

/// Returns whether board `bid` stays out of a sync with `who` at the Cloud `url` that nobody asked for: it last synced with another account or another Cloud or, while "sync everything" is on (see `set_all`), it never synced and another account turned that on. `sync.all_with` keeps that account; "sync everything" turned on by a version that did not keep it goes, once, to the first account that syncs, unless something on record names another one (see `stranger`).
fn held(db: &mut Db, bid: &str, url: &str, who: &Peer) -> Result<bool> {
    let all = kept(&db.conn, "sync.all")?;
    let mut with = kept(&db.conn, "sync.all_with")?;
    if with.is_none() && all.as_deref() == Some(url.trim_end_matches('/')) && !stranger(db, url, who)? {
        db.write(|ctx| {
            ctx.tx.execute("INSERT OR IGNORE INTO meta (key, value) SELECT 'sync.all_with', ?1 WHERE EXISTS (SELECT 1 FROM meta WHERE key = 'sync.all')", [&who.mark]).map_err(sql_err)?;
            Ok(())
        })?;
        with = Some(who.mark.clone());
    }
    Ok(match ours(db, bid, url, who)? {
        Some(same) => !same,
        None => all.is_some() && !with.is_some_and(|w| w == who.mark || w == who.credential),
    })
}

/// Before the login of data root `home` is replaced or removed, marks with its account what an earlier version synced without a mark (see `ours` and `held`), so that another account does not take it over. Does nothing when there is nothing to mark, when `DEVBOARD_CLOUD_KEY` signs instead of the login, or when the Cloud cannot be reached or does not say the account.
pub(crate) fn adopt(home: &Path) {
    let Some(url) = crate::login::saved(home).ok().flatten().and_then(|v| v["url"].as_str().map(|u| u.trim_end_matches('/').to_string())) else { return };
    let boards = "SELECT id FROM boards b WHERE EXISTS (SELECT 1 FROM meta WHERE key = 'sync.' || b.id || '.url' AND value = ?1) AND NOT EXISTS (SELECT 1 FROM meta WHERE key = 'sync.' || b.id || '.with')";
    let all = "SELECT 1 FROM meta WHERE key = 'sync.all' AND value = ?1 AND NOT EXISTS (SELECT 1 FROM meta WHERE key = 'sync.all_with')";
    let bare = |db: &Db| db.conn.query_row(&format!("SELECT EXISTS ({boards}) OR EXISTS ({all})"), [&url], |r| r.get::<_, bool>(0)).unwrap_or(false);
    if std::env::var("DEVBOARD_CLOUD_KEY").is_ok_and(|k| !k.trim().is_empty()) || !Db::open_ro(home).ok().flatten().is_some_and(|db| bare(&db)) {
        return;
    }
    let Ok(who) = signed(home, &url, None, |k| peer(home, &url, k)) else { return };
    if who.mark == who.credential {
        return;
    }
    let _ = Db::open_rw(home).and_then(|mut db| {
        if stranger(&db, &url, &who)? {
            return Ok(());
        }
        db.write(|ctx| {
            ctx.tx.execute(&format!("INSERT OR IGNORE INTO meta (key, value) SELECT 'sync.' || id || '.with', ?2 FROM ({boards})"), params![url, who.mark]).map_err(sql_err)?;
            ctx.tx.execute(&format!("INSERT OR IGNORE INTO meta (key, value) SELECT 'sync.all_with', ?2 WHERE EXISTS ({all})"), params![url, who.mark]).map_err(sql_err)?;
            Ok(())
        })
    });
}

struct Push {
    with: String,
    fresh: bool,
    again: bool,
    since: i64,
    remote: i64,
    local: i64,
    cards: usize,
    rest: bool,
    texts: BTreeMap<String, String>,
}

/// Cloud addresses that answered `POST /api/sync` with 403, 404 or 405 in this process: `batch` sends their boards one request each.
static OLD: std::sync::Mutex<BTreeSet<String>> = std::sync::Mutex::new(BTreeSet::new());

/// Returns the HTTP client of the sync: 5 seconds to connect, 60 for the whole request.
fn http() -> ureq::Agent {
    crate::login::client().timeout_connect(Some(std::time::Duration::from_secs(5))).timeout_global(Some(std::time::Duration::from_secs(60))).build().into()
}

/// Returns the events of `list` (event numbers of one board) that answer `back` of the Cloud does not bring: the ones it brings are there already.
fn missing(conn: &rusqlite::Connection, list: Vec<i64>, back: &Value) -> Result<Vec<i64>> {
    let mut there = HashSet::new();
    let cards = back["cards"].as_array().into_iter().flatten().map(|c| (c["id"].as_str().unwrap_or_default(), &c["events"]));
    for (cid, lines) in std::iter::once(("", &back["board_events"])).chain(cards) {
        there.extend(lines.as_array().into_iter().flatten().filter_map(Value::as_str).map(|l| (cid.to_string(), l.to_string())));
    }
    let mut out = Vec::new();
    for n in list {
        let ev = conn.query_row("SELECT card, line FROM events WHERE seq = ?1", [n], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).map_err(sql_err)?;
        if !there.contains(&ev) {
            out.push(n);
        }
    }
    Ok(out)
}

/// Returns the push of board `bid` for `who` at the Cloud `url` and its body, after recording the card texts edited here without devboard, so that each goes with the event that explains it (see `merge`): what changed here since the local position synced up to, or since the first event still to send when that is earlier (see `pending`), in the shape `changes` returns and within `room`, with `since` set to the Cloud position synced up to, without the conflicts over `links` logged here, which may name a board of this machine only, and with, in each card whose text changed here, `base`: the cut that gives back the text both sides had before (see `base_of`). A board that must stay out (see `held`) fails with `HELD`, unless the person `asked` for it; one last synced with another account or another Cloud then goes from the beginning. In the push, `fresh` says it goes to another one than the last; `again`, whether a Cloud behind the position received makes all of it go again: not when a version that kept no mark left the positions and nobody asked for the board, since they may be of another account; the body says it too, under `again` (see `merge`).
fn outgoing(db: &mut Db, bid: &str, url: &str, who: &Peer, asked: bool, room: &mut usize) -> Result<(Push, Value)> {
    if !asked && held(db, bid, url, who)? {
        return Err(BoardError::Io(HELD.into()));
    }
    outside::record_board(db, bid)?;
    let same = ours(db, bid, url, who)? == Some(true);
    let at = |side: &str| if same { cursor(db, &format!("sync.{bid}.{side}")) } else { Ok(0) };
    let (since, remote) = (at("local")?, at("remote")?);
    let from = pending(&db.conn, bid, since)?.first().map_or(since, |n| since.min(n - 1));
    let mut out = changes(db, bid, from, room)?;
    out["since"] = json!(remote);
    if let Some(lines) = out.get_mut("board_events").and_then(Value::as_array_mut) {
        lines.retain(|l| l.as_str().is_some_and(|l| shown(l, Some(&[]))));
    }
    out["renames"] = json!(true);
    let mut texts = BTreeMap::new();
    for c in out["cards"].as_array_mut().into_iter().flatten() {
        let (Some(cid), Some(md)) = (c["id"].as_str().map(str::to_string), c["md"].as_str().map(str::to_string)) else { continue };
        if let Some(base) = if same { base_of(&db.conn, bid, &cid)? } else { None } {
            c["base"] = crate::store::diff::cut(&md, &base);
        }
        texts.insert(cid, md);
    }
    out["tail"] = if same { json!(kept(&db.conn, &format!("sync.{bid}.tail"))?) } else { Value::Null };
    let again = asked || kept(&db.conn, &format!("sync.{bid}.with"))?.is_some();
    out["again"] = json!(again);
    let push = Push { with: who.mark.clone(), fresh: !same, again, since, remote, local: out["seq"].as_i64().unwrap_or(0), cards: out["cards"].as_array().map_or(0, Vec::len), rest: more(&out), texts };
    Ok((push, out))
}

/// Before the merge of answer `back` to a push of board `bid` that took `texts`, the text of each card, makes each one the text both sides had (see `base_of`) where the card changed here again since: the Cloud wrote its answer over it.
fn rebase(db: &mut Db, bid: &str, back: &Value, texts: &BTreeMap<String, String>) -> Result<()> {
    let board = Board::open(&db.conn, &db.home, bid);
    let ids: Vec<&str> = back["cards"].as_array().into_iter().flatten().filter_map(|c| c["id"].as_str()).collect();
    let Ok(board) = board else { return Ok(()) };
    let again: Vec<(&str, &String)> = ids.into_iter().filter_map(|id| Some((id, texts.get(id)?))).filter(|(id, t)| decode(&board.read_md(&db.conn, id)) != **t).collect();
    if again.is_empty() {
        return Ok(());
    }
    let remote = cursor(db, &format!("sync.{bid}.remote"))?;
    db.write(|ctx| {
        move_bases(&ctx.tx, bid, remote, remote, false)?;
        again.iter().try_for_each(|(id, t)| set_base(&ctx.tx, bid, id, Some(t)))
    })
}

/// Merges answer `back` of the Cloud at `url` to `push` of board `bid` (see `merge`, with the local position of the push) and remembers the address, the time (`sync.<board>.at`, epoch seconds), whom it synced with and both positions, and clears the failure on record (see `record`). `expect` is the newest event number this sync knows of: while the number before the merge is still `expect`, the local position moves past the merged events and `expect` becomes the number after them; otherwise something else was written meanwhile, the local position moves only to the end of the push so those writes go out next time, and `expect` becomes None. An answer that ends before the Cloud position synced up to comes from a Cloud that lost events (one restored from a backup): both positions go back to the beginning, so all of the history goes and comes again. With another Cloud or account, and after such a restore, attachments and the background are looked at again too. An answer with `read` true means the Cloud took nothing, because the account may only read the board: the local position still moves past the merged events, and what this machine has and the Cloud did not bring stays to be sent (see `pending`). The first push the Cloud takes after that also makes `upload` and `backdrop` look at every file again. Returns how many events were new and whether there is more to sync. First, the cards here whose number the answer uses for other cards get a new one (see `step_aside`). An attachment whose name another machine took first gets another one (see `rename_files`). While something of the answer was left out (see `left_out`), the Cloud position stays and there is more to sync.
fn settle(db: &mut Db, bid: &str, url: &str, push: &Push, back: &Value, expect: &mut Option<i64>) -> Result<(usize, bool)> {
    let ck = format!("sync.{bid}.came");
    if push.fresh {
        db.conn.execute("DELETE FROM meta WHERE key = ?1", [&ck]).map_err(sql_err)?;
    }
    let moved = step_aside(db, bid, back)? | rename_files(db, bid, back, push.since)?;
    let read = back["read"] == json!(true);
    if !read && !push.rest && !push.fresh {
        rebase(db, bid, back, &push.texts)?;
    }
    let (got, before, after) = merge(db, bid, back, push.since)?;
    let skipped = left_out(db, bid, back, push.since)?;
    let local = if read || *expect == Some(before) { after } else { push.local.max(push.since) };
    *expect = (*expect == Some(before)).then_some(after);
    let named = back["account"].as_str().filter(|_| crate::store::owner::me(&db.conn).is_none()).map(str::to_string);
    let remote = back["seq"].as_i64().unwrap_or(0);
    let lost = push.again && remote < push.remote;
    let (local, remote) = if lost { (0, 0) } else { (local, if skipped { push.remote } else { remote }) };
    let (wk, home) = (format!("sync.{bid}.with"), db.home.clone());
    let (lk, rk, uk, ak) = (format!("sync.{bid}.local"), format!("sync.{bid}.remote"), format!("sync.{bid}.url"), format!("sync.{bid}.at"));
    db.write(|ctx| {
        let nk = format!("sync.{bid}.unsent");
        let mut wait = pending(&ctx.tx, bid, push.since)?;
        if read {
            wait.retain(|n| *n <= before);
            wait = missing(&ctx.tx, wait, back)?;
        } else {
            wait.retain(|n| *n <= push.since && *n > push.local);
        }
        let mut came: Vec<i64> = kept(&ctx.tx, &ck)?.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default();
        let mut st = ctx.tx.prepare("SELECT seq FROM events WHERE board = ?1 AND seq > ?2 AND seq <= ?3 ORDER BY seq").map_err(sql_err)?;
        let new: Vec<i64> = st.query_map(params![bid, before, after], |r| r.get(0)).map_err(sql_err)?.collect::<rusqlite::Result<_>>().map_err(sql_err)?;
        drop(st);
        let mine: HashSet<i64> = missing(&ctx.tx, new.clone(), back)?.into_iter().collect();
        came.extend(new.into_iter().filter(|n| !mine.contains(n)));
        came.retain(|n| *n > local && !lost);
        ctx.tx.execute("DELETE FROM meta WHERE key = ?1", [&ck]).map_err(sql_err)?;
        if !came.is_empty() {
            ctx.tx.execute("INSERT INTO meta (key, value) VALUES (?1, ?2)", params![ck, json!(came).to_string()]).map_err(sql_err)?;
        }
        move_bases(&ctx.tx, bid, push.remote, remote, lost || push.fresh)?;
        let tk = format!("sync.{bid}.tail");
        match back["tail"].as_str().filter(|_| !lost) {
            _ if skipped => Ok(0),
            Some(t) => ctx.tx.execute("INSERT OR REPLACE INTO meta (key, value) VALUES (?1, ?2)", params![tk, t]),
            None => ctx.tx.execute("DELETE FROM meta WHERE key = ?1", [&tk]),
        }
        .map_err(sql_err)?;
        let took = ctx.tx.execute("DELETE FROM meta WHERE key = ?1", [&nk]).map_err(sql_err)? > 0 && !read;
        if !lost && !wait.is_empty() {
            ctx.tx.execute("INSERT INTO meta (key, value) VALUES (?1, ?2)", params![nk, json!(wait).to_string()]).map_err(sql_err)?;
        }
        if lost || push.fresh || took {
            ctx.tx.execute("DELETE FROM meta WHERE key IN (?1, ?2)", [format!("sync.{bid}.files"), format!("sync.{bid}.bg")]).map_err(sql_err)?;
        }
        for (k, v) in [(&wk, push.with.clone()), (&lk, local.to_string()), (&rk, remote.to_string()), (&uk, url.trim_end_matches('/').to_string()), (&ak, chrono::Utc::now().timestamp().to_string())] {
            ctx.tx.execute("INSERT OR REPLACE INTO meta (key, value) VALUES (?1, ?2)", params![k, v]).map_err(sql_err)?;
        }
        ctx.tx.execute("DELETE FROM meta WHERE key IN (?1, ?2)", [format!("sync.{bid}.error"), format!("sync.{bid}.gone")]).map_err(sql_err)?;
        if let Some(board) = Board::open(&ctx.tx, &home, bid).ok().filter(|_| !lost) {
            for (cid, theirs) in back["cards"].as_array().into_iter().flatten().filter_map(|c| Some((c["id"].as_str()?, c["md"].as_str()?))) {
                let ahead = edited(&ctx.tx, bid, cid)? && decode(&board.read_md(&ctx.tx, cid)) != theirs;
                set_base(&ctx.tx, bid, cid, Some(theirs).filter(|_| ahead))?;
            }
        }
        if let Some(name) = named {
            ctx.tx.execute("INSERT OR IGNORE INTO meta (key, value) VALUES ('me', ?1)", [name]).map_err(sql_err)?;
        }
        Ok(())
    })?;
    Ok((got, lost || skipped || (!read && moved) || (!read && push.rest) || more(back)))
}

/// Runs one exchange of board `bid` of `home` with AnyBoard Cloud at `url` using agent key `key`, in one request to `/api/sync/<board>`: sends what changed here since the last sync and gets back what changed there since the last answer, then merges it and remembers where both sides are (see `settle`). A key that may only read the board gets the changes without sending its own, which stay to be sent. Returns (cards sent, events received, whether there is more to sync). Fails with `HELD` for a board of another account that nobody `asked` to sync (see `outgoing`), and with `cloud: …` when the Cloud cannot be reached or refuses (a refused key, HTTP 401, gives exactly `REFUSED`), leaving everything to send for the next try. A board this data root does not have is only asked for, never sent, and fails with `NotFound` when the Cloud has none either.
fn once(home: &Path, bid: &str, url: &str, key: &str, asked: bool) -> Result<(usize, usize, bool)> {
    let _turn = turn(home, TURN)?;
    let mut db = Db::open_rw(home)?;
    let (push, out) = outgoing(&mut db, bid, url, &peer(home, url, key)?, asked, &mut { ROOM })?;
    let fail = |e: String| BoardError::Io(format!("cloud: {e}"));
    let at = format!("{}/api/sync/{bid}", url.trim_end_matches('/'));
    let auth = format!("Bearer {key}");
    let http = http();
    let new = out.get("board").is_none();
    let gone = || BoardError::NotFound(format!("board {bid} is not on this computer, and it was deleted in the Cloud"));
    let nowhere = || BoardError::NotFound(format!("board {bid} is not on this computer, and the Cloud has none with this id that this account opens"));
    let mut sent = if new {
        http.get(&at).header("Authorization", &auth).header("X-Proof", "1").config().http_status_as_error(false).build().call()
    } else {
        http.post(&at).header("Authorization", &auth).header("X-Board", "1").header("X-Proof", "1").config().http_status_as_error(false).build().send_json(&out)
    };
    if let Ok(r) = &mut sent {
        let code = r.status().as_u16();
        if code == 404 && off(&r.body_mut().with_config().limit(LINE as u64).read_json().unwrap_or_default()) {
            return Err(if new { gone() } else { end(&mut db, bid, url)? });
        }
        if code >= 400 {
            sent = Err(ureq::Error::StatusCode(code));
        }
    }
    let read = !new && matches!(sent, Err(ureq::Error::StatusCode(403)));
    let mut resp = match sent {
        Err(ureq::Error::StatusCode(403 | 404)) if new => return Err(nowhere()),
        Err(ureq::Error::StatusCode(403)) => http.get(&format!("{at}?since={}", out["since"])).header("Authorization", &auth).header("X-Proof", "1").call(),
        r => r,
    }
    .map_err(|e| match e {
        ureq::Error::StatusCode(401) => BoardError::Io(REFUSED.into()),
        e => fail(e.to_string()),
    })?;
    let mut back: Value = resp.body_mut().with_config().limit(LIMIT).read_json().map_err(|e| fail(e.to_string()))?;
    if new && back.get("board").is_none() {
        return Err(nowhere());
    }
    if read {
        back["read"] = json!(true);
    }
    let (got, rest) = settle(&mut db, bid, url, &push, &back, &mut Some(push.local))?;
    Ok((if read { 0 } else { push.cards }, got, rest))
}

/// Returns whether answer `v` of the Cloud says the board was deleted there.
fn off(v: &Value) -> bool {
    v["off"] == json!(true)
}

/// Takes board `bid`, deleted in the Cloud at `url`, out of every automatic sync with that address (see `settings`), as `sync.<board>.gone` = the address, with its cards, history and positions left as they are; the first time, a desktop notice tells the person. Returns the error of that sync, `DELETED`. The next sync that works, asked by the person after the board is restored there, puts it back (see `settle`).
fn end(db: &mut Db, bid: &str, url: &str) -> Result<BoardError> {
    let (key, url) = (format!("sync.{bid}.gone"), url.trim_end_matches('/'));
    if kept(&db.conn, &key)?.as_deref() != Some(url) {
        db.write(|ctx| {
            ctx.tx.execute("DELETE FROM meta WHERE key = ?1", [format!("sync.{bid}.url")]).map_err(sql_err)?;
            ctx.tx.execute("INSERT OR REPLACE INTO meta (key, value) VALUES (?1, ?2)", params![key, url]).map_err(sql_err)?;
            Ok(())
        })?;
        let title = Board::open(&db.conn, &db.home, bid).ok().and_then(|b| b.meta.get("title")?.as_str().map(str::to_string)).unwrap_or_else(|| bid.to_string());
        let text = if crate::cli::fmt::portuguese() { "Excluído na Nuvem. A cópia deste computador continua inteira e não sincroniza mais." } else { "Deleted in the Cloud. The copy on this computer stays whole and no longer syncs." };
        crate::notify::user(&title, text);
    }
    Ok(BoardError::Io(DELETED.into()))
}

/// Syncs `boards` of `home` with the Cloud at `url` in one request to `/api/sync` signed with `key`: each board sends what changed here and gets what changed there, like `once`, and a board the Cloud refuses ({error, status} in the answer) gets that error while the others go on. Returns None when the Cloud has no such route (403, 404 or 405), else one result per board in order: (cards sent, events received, whether there is more to sync). Fails like `once` when the request does not get through.
fn post_batch(home: &Path, boards: &[&String], url: &str, key: &str) -> Result<Option<Vec<(String, Result<(usize, usize, bool)>)>>> {
    let _turn = turn(home, TURN)?;
    let mut db = Db::open_rw(home)?;
    let (mut body, mut plan, mut seqs) = (Map::new(), Vec::new(), BTreeSet::new());
    let (who, mut room) = (peer(home, url, key)?, ROOM);
    for b in boards {
        let (push, out) = outgoing(&mut db, b, url, &who, false, &mut room)?;
        seqs.insert(push.local);
        plan.push((b.to_string(), push));
        body.insert(b.to_string(), out);
    }
    let fail = |e: String| BoardError::Io(format!("cloud: {e}"));
    let at = format!("{}/api/sync", url.trim_end_matches('/'));
    let mut resp = match http().post(&at).header("Authorization", &format!("Bearer {key}")).header("X-Board", "1").header("X-Proof", "1").send_json(json!({"boards": body})) {
        Err(ureq::Error::StatusCode(403 | 404 | 405)) => return Ok(None),
        Err(ureq::Error::StatusCode(401)) => return Err(BoardError::Io(REFUSED.into())),
        Err(e) => return Err(fail(e.to_string())),
        Ok(r) => r,
    };
    let back: Value = resp.body_mut().with_config().limit(LIMIT).read_json().map_err(|e| fail(e.to_string()))?;
    let mut expect = if seqs.len() == 1 { seqs.first().copied() } else { None };
    let done = plan.into_iter().map(|(b, push)| {
        let r = match back["boards"].get(&b) {
            Some(v) if off(v) => end(&mut db, &b, url).and_then(Err),
            Some(v) if v.get("error").is_some() => Err(fail(format!("{} ({})", v["error"].as_str().unwrap_or("refused"), v["status"]))),
            Some(v) => settle(&mut db, &b, url, &push, v, &mut expect).map(|(got, rest)| (if v["read"] == json!(true) { 0 } else { push.cards }, got, rest)),
            None => Err(fail("no answer for this board".into())),
        };
        (b, r)
    });
    Ok(Some(done.collect()))
}

/// Syncs the boards of `boards` that have events waiting to go out, and every one of them when `pull` is set, with the Cloud at `url`, signed as `signed` does: in one request to `/api/sync` (see `post_batch`). When the Cloud answers that route with 403, 404 or 405, it is remembered until the process ends, and these and later boards go one request each to `/api/sync/<board>` (see `run`). Returns one result per board synced: (cards sent, events received), or its error; when the request fails as a whole, every board gets that error's message as `BoardError::Io`. Each failure is recorded on its board (see `record`). A board of another account or another Cloud (see `held`) neither goes nor comes: it gets no result, and its reason is recorded. A board this data root does not have yet is fetched on its own (see `once`).
pub fn batch(home: &Path, boards: &[String], url: &str, key: Option<&str>, pull: bool) -> Vec<(String, Result<(usize, usize)>)> {
    let waiting = |b: &str| matches!(Db::open_ro(home), Ok(Some(db)) if status(&db, b).is_ok_and(|s| s.0 > 0));
    let mut boards: Vec<&String> = boards.iter().filter(|b| pull || waiting(b)).collect();
    if !boards.is_empty() {
        let split = signed(home, url, key, |k| peer(home, url, k)).and_then(|who| {
            let mut db = Db::open_rw(home)?;
            boards.iter().map(|b| held(&mut db, b, url, &who)).collect::<Result<Vec<bool>>>()
        });
        match split {
            Ok(out) => {
                let (stay, go): (Vec<_>, Vec<_>) = boards.into_iter().zip(out).partition(|(_, held)| *held);
                let ids: Vec<&str> = stay.iter().map(|(b, _)| b.as_str()).collect();
                record(home, &ids, url, &BoardError::Io(HELD.into()));
                boards = go.into_iter().map(|(b, _)| b).collect();
            }
            Err(e) => return unsent(home, &boards, url, &e),
        }
    }
    let here = |b: &String| Db::open_ro(home).ok().flatten().is_some_and(|db| Board::open(&db.conn, home, b).is_ok());
    let (here, away): (Vec<&String>, Vec<&String>) = boards.into_iter().partition(|b| here(b));
    if !away.is_empty() {
        let mut done = if here.is_empty() { Vec::new() } else { batch(home, &here.into_iter().cloned().collect::<Vec<_>>(), url, key, pull) };
        done.extend(away.into_iter().map(|b| (b.clone(), run(home, b, url, key, false))));
        return done;
    }
    let boards = here;
    let base = url.trim_end_matches('/').to_string();
    let old = OLD.lock().is_ok_and(|o| o.contains(&base));
    if !boards.is_empty() && !old {
        match signed(home, url, key, |k| post_batch(home, &boards, url, k)) {
            Ok(Some(done)) => {
                return done
                    .into_iter()
                    .map(|(b, r)| {
                        let r = match r {
                            Ok((sent, got, true)) => run(home, &b, url, key, false).map(|(s, g)| (sent + s, got + g)),
                            Ok((sent, got, false)) => {
                                let _ = signed(home, url, key, |k| backdrop(home, &b, url, k));
                                let _ = signed(home, url, key, |k| upload(home, &b, url, k));
                                Ok((sent, got))
                            }
                            Err(e) => {
                                record(home, &[&b], url, &e);
                                Err(e)
                            }
                        };
                        (b, r)
                    })
                    .collect();
            }
            Ok(None) => {
                if let Ok(mut o) = OLD.lock() {
                    o.insert(base);
                }
            }
            Err(e) => return unsent(home, &boards, url, &e),
        }
    }
    boards.into_iter().map(|b| (b.clone(), run(home, b, url, key, false))).collect()
}

/// Records on each of `boards` that a request for all of them failed with `e` (see `record`) and returns that error for each.
fn unsent(home: &Path, boards: &[&String], url: &str, e: &BoardError) -> Vec<(String, Result<(usize, usize)>)> {
    let ids: Vec<&str> = boards.iter().map(|b| b.as_str()).collect();
    record(home, &ids, url, e);
    boards.iter().map(|b| (b.to_string(), Err(BoardError::Io(e.message())))).collect()
}

/// Returns whether answer or push `v` left events out (see `changes`).
fn more(v: &Value) -> bool {
    v["more"] == json!(true)
}

/// Syncs board `bid` with the Cloud at `url` in as many exchanges as it takes to have nothing left on either side (see `once`), and returns how many cards went and how many events came, signed as `signed` does. `asked` says the person asked for this very board: only then does it go to another account or another Cloud than the last one, all of it. Fails like `once`, and with a usage error when there is no key and no login for `url`; a failure is recorded on the board (see `record`).
pub fn run(home: &Path, bid: &str, url: &str, key: Option<&str>, asked: bool) -> Result<(usize, usize)> {
    let (mut sent, mut got) = (0, 0);
    let r = loop {
        match signed(home, url, key, |k| once(home, bid, url, k, asked)) {
            Ok((s, g, rest)) => {
                (sent, got) = (sent + s, got + g);
                if !rest {
                    break Ok((sent, got));
                }
            }
            Err(e) => break Err(e),
        }
    };
    match &r {
        Ok(_) => {
            let _ = signed(home, url, key, |k| backdrop(home, bid, url, k));
            let _ = signed(home, url, key, |k| upload(home, bid, url, k));
        }
        Err(e) => record(home, &[bid], url, e),
    }
    r
}

/// Returns the address, on the Cloud at `url`, of the attachments of card `cid` of board `bid`, or of the one called `name`.
fn files_at(url: &str, bid: &str, cid: &str, name: Option<&str>) -> String {
    let enc = |s: &str| s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.".contains(&b) { char::from(b).to_string() } else { format!("%{b:02X}") }).collect::<String>();
    format!("{}/api/b/{bid}/cards/{}/files{}", url.trim_end_matches('/'), enc(cid), name.map(|n| format!("/{}", enc(n))).unwrap_or_default())
}

/// Returns the HTTP client that moves an attachment of `len` bytes: 5 seconds to connect and, for the whole request, ten minutes or the time the file takes at 50 KB a second, whichever is longer.
fn carrier(len: u64) -> ureq::Agent {
    crate::login::client().timeout_connect(Some(Duration::from_secs(5))).timeout_global(Some(Duration::from_secs(600.max(len / 50_000)))).build().into()
}

/// Sends to the Cloud at `url`, signed with `key`, the attachments of board `bid` kept on this machine that the Cloud does not have, oldest first and up to about `UPLOAD` bytes a call; the rest goes on the next syncs. `sync.<board>.files` keeps the last event looked at. A file the Cloud refuses for its size or the account's role stays only here, and one whose bytes are not the recorded ones never goes; one it fails to take is tried again on the next syncs, after which the others still go. Does nothing while another process of this computer is sending the files, on `<home>/sync.files` (see `lock_on`); the exchanges of events do not wait for it.
fn upload(home: &Path, bid: &str, url: &str, key: &str) -> Result<()> {
    let Some(_lock) = lock_on(home, "sync.files", Duration::from_secs(10)) else { return Ok(()) };
    let db = Db::open_rw(home)?;
    let board = Board::open(&db.conn, &db.home, bid)?;
    let (mark, local) = (format!("sync.{bid}.files"), cursor(&db, &format!("sync.{bid}.local"))?);
    let from = cursor(&db, &mark)?;
    if from >= local {
        return Ok(());
    }
    let mut st = db.conn.prepare("SELECT seq, card, line FROM events WHERE board = ?1 AND seq > ?2 AND seq <= ?3 AND kind = 'attach' ORDER BY seq").map_err(sql_err)?;
    let rows: Vec<(i64, String, String)> = st.query_map(params![bid, from, local], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map_err(sql_err)?.collect::<rusqlite::Result<_>>().map_err(sql_err)?;
    let done = |seq: i64| db.conn.execute("INSERT OR REPLACE INTO meta (key, value) VALUES (?1, ?2)", params![mark, seq.to_string()]).map_err(sql_err);
    let fail = |e: ureq::Error| match e {
        ureq::Error::StatusCode(401) => BoardError::Io(REFUSED.into()),
        e => BoardError::Io(format!("cloud: {e}")),
    };
    let auth = format!("Bearer {key}");
    let (mut sent, mut stuck) = (0, false);
    for (seq, cid, line) in rows {
        if sent >= UPLOAD {
            return Ok(());
        }
        let ev: Value = serde_json::from_str(&line).unwrap_or_default();
        let name = ev["name"].as_str().unwrap_or_default();
        let path = board.files_dir(&cid).join(name);
        let current = board.files(&db.conn, &cid).is_ok_and(|l| l.iter().any(|f| f["name"] == name && f["sha1"] == ev["sha1"] && f["mode"] == "copy"));
        if current && crate::model::names::safe_name(name) == name && path.is_file() {
            match http().get(&files_at(url, bid, &cid, Some(name))).header("Authorization", &auth).header("Range", "bytes=0-0").call() {
                Ok(_) | Err(ureq::Error::StatusCode(416)) => {}
                Err(ureq::Error::StatusCode(404)) => {
                    if ev["sha1"] != crate::store::files::sha_of(&path)?.as_str() {
                        continue;
                    }
                    let file = std::fs::File::open(&path)?;
                    let len = file.metadata()?.len();
                    let shown = files_at("", "", "", Some(name)).rsplit('/').next().unwrap_or_default().to_string();
                    let req = carrier(len).post(&files_at(url, bid, &cid, None)).header("Authorization", &auth).header("X-Board", "1").header("X-Filename", &shown).header("Content-Length", &len.to_string());
                    match req.send(ureq::SendBody::from_owned_reader(file)) {
                        Ok(_) | Err(ureq::Error::StatusCode(403 | 413)) => sent += len,
                        Err(ureq::Error::StatusCode(code)) if code != 401 => stuck = true,
                        Err(e) => return Err(fail(e)),
                    }
                }
                Err(e) => return Err(fail(e)),
            }
        }
        if !stuck {
            done(seq)?;
        }
    }
    if !stuck {
        done(local)?;
    }
    Ok(())
}

/// Downloads the copy of attachment `name` of card `cid` when this machine does not have it, and keeps it; returns whether it did, false for a file that lives on a platform (`mode: remote`), which only opens there. It comes from the Cloud, when board `bid` syncs (see `settings`). Fails when the Cloud cannot be reached, does not have the file, or gives other bytes than the ones saved.
pub fn fetch(home: &Path, bid: &str, cid: &str, name: &str) -> Result<bool> {
    let Some(db) = Db::open_ro(home)? else { return Ok(false) };
    let board = Board::open(&db.conn, &db.home, bid)?;
    let Some(rec) = board.files(&db.conn, cid)?.into_iter().find(|f| f["name"] == name && f["mode"] != "link") else { return Ok(false) };
    if board.files_dir(cid).join(name).is_file() || rec["mode"] == "remote" {
        return Ok(false);
    }
    let Some((url, key, _)) = settings(home).filter(|s| s.2.iter().any(|b| b == bid)) else { return Ok(false) };
    signed(home, &url, key.as_deref(), |k| {
        let mut r = carrier(rec["size"].as_u64().unwrap_or(0)).get(&files_at(&url, bid, cid, Some(name))).header("Authorization", &format!("Bearer {k}")).call().map_err(|e| match e {
            ureq::Error::StatusCode(401) => BoardError::Io(REFUSED.into()),
            e => BoardError::Io(format!("cloud: {e}")),
        })?;
        board.fill(cid, &rec, &mut r.body_mut().as_reader())
    })?;
    Ok(true)
}

/// Makes the image of board `bid`'s uploaded background the same here and in the Cloud at `url`, signed with `key`: when the Cloud holds the image the board names, it is written here if missing, and the one it replaces is set aside (see `server::keep_background`); when it does not and this machine does, it is sent. The address and the id of the image settled are kept in `sync.<board>.bg`, so each image is compared once; an image neither side has yet is tried again on the next sync. Does nothing for a board without an uploaded background or a Cloud that does not serve backgrounds to agents.
fn backdrop(home: &Path, bid: &str, url: &str, key: &str) -> Result<()> {
    let db = Db::open_rw(home)?;
    let board = Board::open(&db.conn, &db.home, bid)?;
    let chosen = board.meta.get("background").cloned().unwrap_or_default();
    let mark = format!("sync.{bid}.bg");
    let (Some("upload"), Some(id)) = (chosen["kind"].as_str(), chosen["id"].as_str()) else { return Ok(()) };
    let seen: Option<String> = db.conn.query_row("SELECT value FROM meta WHERE key = ?1", [&mark], |r| r.get(0)).optional().map_err(sql_err)?;
    let same = format!("{} {id}", url.trim_end_matches('/'));
    if seen.as_ref() == Some(&same) {
        return Ok(());
    }
    let (at, auth) = (format!("{}/api/b/{bid}/background", url.trim_end_matches('/')), format!("Bearer {key}"));
    let fail = |e: ureq::Error| match e {
        ureq::Error::StatusCode(401) => BoardError::Io(REFUSED.into()),
        e => BoardError::Io(format!("cloud: {e}")),
    };
    let mine = crate::server::background_file(home, bid).filter(|(b, _)| crate::server::background_id(b) == id);
    let theirs = match http().get(&at).header("Authorization", &auth).call() {
        Ok(mut r) => {
            let bytes = r.body_mut().with_config().limit(crate::server::MAX_BACKGROUND as u64 + 1).read_to_vec().map_err(fail)?;
            crate::server::image_ext(&bytes).filter(|_| crate::server::background_id(&bytes) == id).map(|e| (e, bytes))
        }
        Err(ureq::Error::StatusCode(404)) => None,
        Err(e) => return Err(fail(e)),
    };
    match (theirs, mine) {
        (Some((ext, bytes)), None) => {
            crate::server::keep_background(&board.dir)?;
            crate::server::write_background(&board.dir, ext, &bytes)?
        }
        (None, Some((bytes, ext))) => {
            match http().post(&at).header("Authorization", &auth).header("X-Board", "1").header("X-Filename", &format!("bg.{ext}")).send(&bytes[..]) {
                Ok(_) | Err(ureq::Error::StatusCode(403)) => {}
                Err(e) => return Err(fail(e)),
            }
        }
        (Some(_), Some(_)) => {}
        (None, None) => return Ok(()),
    }
    db.conn.execute("INSERT OR REPLACE INTO meta (key, value) VALUES (?1, ?2)", params![mark, same]).map_err(sql_err)?;
    Ok(())
}

/// Returns why a sync failed with `e` as one word the page can explain, never the message itself, which may name an address: `login` (the key or the login was refused, or there is none), `account` (see `HELD`), `deleted` (see `end`), `space` (the space is in the trash of the Cloud, and syncing goes on when it is restored), `access` (the Cloud does not let this account open the board), `full` (the space has no room left), `certificate` (the server's certificate was refused), `offline` (the Cloud was not reached), `server` (it answered with an error or something unreadable) or `local` (this computer could not read or write the board).
pub(crate) fn why(e: &BoardError) -> &'static str {
    let m = e.message();
    if m == HELD {
        return "account";
    }
    if m == DELETED {
        return "deleted";
    }
    if m.contains("devboard login") {
        return "login";
    }
    let Some(m) = m.strip_prefix("cloud: ") else { return "local" };
    let status = m.strip_prefix("http status: ").or_else(|| m.strip_suffix(')').and_then(|m| m.rsplit_once('(')).map(|(_, s)| s)).and_then(|s| s.parse::<u16>().ok());
    match status {
        Some(401) => "login",
        Some(403 | 404) => "access",
        Some(410) => "space",
        Some(507) => "full",
        Some(429) => "busy",
        Some(_) => "server",
        None if m.contains("certificate") => "certificate",
        None if ["io: ", "timeout: ", "host not found", "connection failed", "CONNECT proxy failed"].iter().any(|p| m.starts_with(p)) => "offline",
        None => "server",
    }
}

/// Records on each of `boards` that its sync with the Cloud at `url` failed with `e`, as `sync.<board>.error` = the word of `why`; `settle` clears it when the board syncs. A board this data root does not have, or one that syncs with another Cloud (unless that is the reason), is left alone, and so is everything when the data root cannot be written.
pub fn record(home: &Path, boards: &[&str], url: &str, e: &BoardError) {
    let (word, url) = (why(e), url.trim_end_matches('/'));
    let _ = Db::open_rw(home).and_then(|mut db| db.write(|ctx| {
        for b in boards {
            ctx.tx
                .execute(
                    "INSERT OR REPLACE INTO meta (key, value) SELECT ?1, ?2 WHERE EXISTS (SELECT 1 FROM boards WHERE id = ?3) AND (?2 = 'account' OR NOT EXISTS (SELECT 1 FROM meta WHERE key = ?4 AND value != ?5))",
                    params![format!("sync.{b}.error"), word, b, format!("sync.{b}.url"), url],
                )
                .map_err(sql_err)?;
        }
        Ok(())
    }));
}

/// Returns why the last sync of board `bid` failed (see `why`), None when it did not fail or the board synced since.
pub fn error(db: &Db, bid: &str) -> Result<Option<String>> {
    db.conn.query_row("SELECT value FROM meta WHERE key = ?1", [format!("sync.{bid}.error")], |r| r.get(0)).optional().map_err(sql_err)
}

/// Returns whether any board of `settings` has a failure on record (see `record`) that trying again may solve; one held for another account waits for the person.
fn failing(home: &Path) -> bool {
    let Some((_, _, boards)) = settings(home) else { return false };
    Db::open_ro(home).ok().flatten().is_some_and(|db| boards.iter().any(|b| error(&db, b).is_ok_and(|e| e.is_some_and(|e| e != "account"))))
}

/// Returns what `call` gives with the credential of this machine for the Cloud at `url`: agent key `key` when given, else the access token of `devboard login` (see `login::access`), which is renewed before it expires and renewed once more, with `call` tried again, when `call` fails with exactly `REFUSED`. Fails like `call`, with a usage error when there is no key and no login for `url`, and, before anything goes out, for a Cloud that `login::trust` does not take.
pub fn signed<T>(home: &Path, url: &str, key: Option<&str>, call: impl Fn(&str) -> Result<T>) -> Result<T> {
    if let Some(k) = key {
        crate::login::trust(home, url)?;
        return call(k);
    }
    match call(&crate::login::access(home, url, false)?) {
        Err(BoardError::Io(m)) if m == REFUSED => call(&crate::login::access(home, url, true)?),
        r => r,
    }
}

/// Returns the Cloud settings of data root `home`: (the address of `DEVBOARD_CLOUD_URL`, else of the `devboard login`; the agent key of `DEVBOARD_CLOUD_KEY` when set, else None to sign with the login; the boards of `DEVBOARD_CLOUD_BOARDS` split on commas, else the boards `synced` names; without those of `held_back` and those deleted in that Cloud, see `end`). None without boards or an address.
pub fn settings(home: &Path) -> Option<(String, Option<String>, Vec<String>)> {
    let get = |k: &str| std::env::var(k).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    let url = get("DEVBOARD_CLOUD_URL").or_else(|| crate::login::saved(home).ok().flatten().and_then(|v| v["url"].as_str().map(str::to_string)))?;
    let mut boards: Vec<String> = match get("DEVBOARD_CLOUD_BOARDS") {
        Some(list) => list.split(',').map(str::trim).filter(|b| !b.is_empty()).map(str::to_string).collect(),
        None => synced(home, &url).unwrap_or_default(),
    };
    if !boards.is_empty() {
        let db = Db::open_ro(home).ok().flatten();
        let held = db.as_ref().and_then(|db| held_back(db).ok()).unwrap_or_default();
        let gone = |b: &str| db.as_ref().and_then(|db| kept(&db.conn, &format!("sync.{b}.gone")).ok().flatten()).is_some_and(|u| u == url.trim_end_matches('/'));
        boards.retain(|b| !held.contains(b) && !gone(b));
    }
    Some((url, get("DEVBOARD_CLOUD_KEY"), boards)).filter(|s| !s.2.is_empty())
}

/// Returns the archived boards that never synced: the Cloud does not know them, so the sync does not create them there on its own. One already synced is not among them, so its archiving still goes out.
pub fn held_back(db: &Db) -> Result<HashSet<String>> {
    let mut held = crate::store::home::archived(Some(db))?;
    let mut st = db.conn.prepare("SELECT substr(key, 6, length(key) - 12) FROM meta WHERE key LIKE 'sync.%.remote'").map_err(sql_err)?;
    for b in st.query_map([], |r| r.get::<_, String>(0)).map_err(sql_err)? {
        held.remove(&b.map_err(sql_err)?);
    }
    Ok(held)
}

/// Returns the boards of data root `home` in the automatic sync with the Cloud at `url`: every board whose last sync was with that address; and, while `sync.all` holds that address (see `set_all`), every board of the data root but the personal one (`user`), the ones created later included, except those switched off (`sync.<board>.off`, see `forget`).
fn synced(home: &Path, url: &str) -> Result<Vec<String>> {
    let Some(db) = Db::open_ro(home)? else { return Ok(vec![]) };
    let url = url.trim_end_matches('/');
    let ids = |sql: &str, arg: &[&str]| -> Result<BTreeSet<String>> {
        let mut st = db.conn.prepare(sql).map_err(sql_err)?;
        let rows = st.query_map(rusqlite::params_from_iter(arg), |r| r.get::<_, String>(0)).map_err(sql_err)?;
        rows.map(|r| r.map_err(sql_err)).collect()
    };
    let mut boards = ids("SELECT substr(key, 6, length(key) - 9) FROM meta WHERE key LIKE 'sync.%.url' AND value = ?1", &[url])?;
    if !ids("SELECT key FROM meta WHERE key = 'sync.all' AND value = ?1", &[url])?.is_empty() {
        boards.extend(ids("SELECT id FROM boards WHERE id != ?1", &[crate::store::board::USER_BOARD])?);
        for off in ids("SELECT substr(key, 6, length(key) - 9) FROM meta WHERE key LIKE 'sync.%.off'", &[])? {
            boards.remove(&off);
        }
    }
    Ok(boards.into_iter().collect())
}

/// Turns "sync everything" on or off for the Cloud at `url`, signed as `signed` does. On: records `sync.all` with the address and `sync.all_with` with the account (see `held`) and clears every `sync.<board>.off`, so all boards (the ones created later too) are in the automatic sync (see `synced`). Off: forgets `sync.all` and the address every board last synced with, so none syncs on its own; positions stay, so syncing again sends only what changed since. Turning it on fails, with nothing changed, when the Cloud cannot be asked who this machine signs for (see `peer`).
pub fn set_all(home: &Path, url: &str, key: Option<&str>, on: bool) -> Result<()> {
    let url = url.trim_end_matches('/').to_string();
    let who = if on { Some(signed(home, &url, key, |k| peer(home, &url, k)).map_err(|e| BoardError::Io(format!("nothing changed, because the Cloud did not say which account this is: {}", e.message())))?) } else { None };
    Db::open_rw(home)?.write(|ctx| {
        if let Some(who) = &who {
            ctx.tx.execute("INSERT OR REPLACE INTO meta (key, value) VALUES ('sync.all_with', ?1)", [&who.mark]).map_err(sql_err)?;
            ctx.tx.execute("DELETE FROM meta WHERE key LIKE 'sync.%.off'", []).map_err(sql_err)?;
            ctx.tx.execute("INSERT OR REPLACE INTO meta (key, value) VALUES ('sync.all', ?1)", [&url]).map_err(sql_err)?;
        } else {
            ctx.tx.execute("DELETE FROM meta WHERE key IN ('sync.all', 'sync.all_with') OR (key LIKE 'sync.%.url' AND value = ?1)", [&url]).map_err(sql_err)?;
            ctx.tx.execute("DELETE FROM meta WHERE key LIKE 'sync.%.off' OR key LIKE 'sync.%.error'", []).map_err(sql_err)?;
        }
        Ok(())
    })
}

/// Lets board `bid` back into the automatic sync while "sync everything" is on, by clearing `sync.<bid>.off`; nothing changes without `set_all`.
pub fn allow(home: &Path, bid: &str) -> Result<()> {
    Db::open_rw(home)?.write(|ctx| {
        ctx.tx.execute("DELETE FROM meta WHERE key = ?1", [format!("sync.{bid}.off")]).map_err(sql_err)?;
        Ok(())
    })
}

/// Runs one round of automatic sync: `batch` on the boards of `settings`, sending those with events waiting to go out, and all of them when `pull` is set. A board that fails, or that was deleted in the Cloud (see `end`), does not keep the others from syncing, and a round with a failure records its time under `sync.failed` (epoch seconds). Returns false when any failed; true when none did or nothing is configured.
pub fn round(home: &Path, pull: bool) -> bool {
    let Some((url, key, boards)) = settings(home) else { return true };
    let ok = batch(home, &boards, &url, key.as_deref(), pull).iter().all(|(_, r)| r.as_ref().map_or_else(|e| e.message() == DELETED, |_| true));
    if !ok {
        let now = chrono::Utc::now().timestamp().to_string();
        let _ = Db::open_rw(home).and_then(|mut db| db.write(|ctx| {
            ctx.tx.execute("INSERT OR REPLACE INTO meta (key, value) VALUES (?1, ?2)", params![FAILED, now]).map_err(sql_err)?;
            Ok(())
        }));
    }
    ok
}

/// Takes board `bid` out of the automatic sync of `settings` by forgetting the Cloud it last synced with; while "sync everything" is on (see `set_all`) it also records `sync.<bid>.off`, so the board stays out even though it is in "everything" and boards created later still go in. Its positions stay, so syncing it again sends only what changed since.
pub fn forget(home: &Path, bid: &str) -> Result<()> {
    Db::open_rw(home)?.write(|ctx| {
        ctx.tx.execute("DELETE FROM meta WHERE key IN (?1, ?2)", [format!("sync.{bid}.url"), format!("sync.{bid}.error")]).map_err(sql_err)?;
        ctx.tx.execute("INSERT OR REPLACE INTO meta (key, value) SELECT ?1, '1' WHERE EXISTS (SELECT 1 FROM meta WHERE key = 'sync.all')", [format!("sync.{bid}.off")]).map_err(sql_err)?;
        Ok(())
    })
}

/// Waits up to `patience` for the turn of this process to talk to the Cloud for data root `home`, on `<home>/sync.turn` (see `lock_on`): two exchanges at once would each take what the other brought for a change made here, and send the same file twice. The turn ends with the returned file.
fn turn(home: &Path, patience: Duration) -> Result<std::fs::File> {
    lock_on(home, "sync.turn", patience).ok_or_else(|| BoardError::Io("cloud: timeout: another sync of this computer is still running".into()))
}

/// Returns the open `<home>/sync.lock` once this process holds the sender lock of data root `home` on it, None when another keeps it for all of `patience` (see `lock_on`).
fn sender(home: &Path, patience: Duration) -> Option<std::fs::File> {
    lock_on(home, "sync.lock", patience)
}

/// Returns the open file `name` of data root `home` once this process holds the lock on it: an OS lock that one process at a time holds and that ends with that process. Tries every 50 ms for up to `patience`; returns None when another process keeps it, or when the file cannot be opened.
fn lock_on(home: &Path, name: &str, patience: Duration) -> Option<std::fs::File> {
    crate::store::db::make_home(home).ok()?;
    let f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(home.join(name)).ok()?;
    let end = Instant::now() + patience;
    loop {
        if f.try_lock().is_ok() {
            return Some(f);
        }
        if Instant::now() >= end {
            return None;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Returns the newest event number of data root `home`, 0 when it cannot be read.
fn newest(home: &Path) -> i64 {
    Db::open_ro(home).ok().flatten().and_then(|db| max_seq(&db.conn).ok()).unwrap_or(0)
}

/// Returns once no event has been written in data root `home` for `QUIET`, or once `MAX_WAIT` has passed since `first`, checking every 100 ms.
fn quiet(home: &Path, first: Instant) {
    let (mut last, mut at) = (newest(home), Instant::now());
    while at.elapsed() < QUIET && first.elapsed() < MAX_WAIT {
        std::thread::sleep(Duration::from_millis(100));
        let n = newest(home);
        if n != last {
            (last, at) = (n, Instant::now());
        }
    }
}

/// Returns how often the pump asks the Cloud for its changes while there is no event stream: `DEVBOARD_SYNC_PULL_MS` milliseconds when set to a number, else `PULL`.
fn pull_every() -> Duration {
    std::env::var("DEVBOARD_SYNC_PULL_MS").ok().and_then(|v| v.trim().parse().ok()).map_or(PULL, Duration::from_millis)
}

/// Follows the event stream of the Cloud at `url` (`GET /api/sync/events`, signed as `signed` does) for data root `home`: while it is open `live` is set, and `wake` gets a message when it opens and for each `data:` line {board, seq} whose board is in the automatic sync (see `settings`); `: ping` comments only keep it open. The stream has no overall time limit, but `SILENT` with nothing read drops it, and so does a line longer than `LINE` bytes, which is never kept whole. Returns Ok(true) once an open stream ends, Ok(false) when the Cloud has no stream (it answers 404 or 405, or anything but `text/event-stream`), and fails when it cannot be reached or refuses.
fn follow(home: &Path, url: &str, key: Option<&str>, wake: &Sender<()>, live: &AtomicBool) -> Result<bool> {
    let at = format!("{}/api/sync/events", url.trim_end_matches('/'));
    let http: ureq::Agent = crate::login::client().timeout_connect(Some(Duration::from_secs(5))).timeout_per_read(Some(SILENT)).build().into();
    let open = signed(home, url, key, |k| match http.get(&at).header("Authorization", &format!("Bearer {k}")).header("Accept", "text/event-stream").call() {
        Ok(r) => Ok(Some(r)),
        Err(ureq::Error::StatusCode(404 | 405)) => Ok(None),
        Err(ureq::Error::StatusCode(401)) => Err(BoardError::Io(REFUSED.into())),
        Err(e) => Err(BoardError::Io(format!("cloud: {e}"))),
    })?;
    let stream = |r: &ureq::http::Response<ureq::Body>| r.headers().get("content-type").and_then(|v| v.to_str().ok()).is_some_and(|v| v.starts_with("text/event-stream"));
    let Some(resp) = open.filter(stream) else { return Ok(false) };
    live.store(true, Ordering::SeqCst);
    let _ = wake.send(());
    let mut body = std::io::BufReader::new(resp.into_body().into_reader());
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match (&mut body).take(LINE as u64 + 1).read_until(b'\n', &mut buf) {
            Ok(n) if n > 0 && buf.len() <= LINE => {}
            _ => break,
        }
        let line = String::from_utf8_lossy(&buf);
        let Some(data) = line.trim_end().strip_prefix("data:") else { continue };
        let board = serde_json::from_str::<Value>(data.trim()).ok().and_then(|v| v["board"].as_str().map(str::to_string));
        if board.is_some_and(|b| settings(home).is_some_and(|s| s.2.contains(&b))) {
            let _ = wake.send(());
        }
    }
    live.store(false, Ordering::SeqCst);
    Ok(true)
}

/// Keeps the Cloud's event stream of data root `home` open from a thread of its own (see `follow`): after an open stream that lasted 60 seconds or more ends it connects again in 5 seconds; after a failed connection, or a stream that ended sooner, it waits 5 seconds, doubling up to 60, back to 5 once a stream lasts 60 seconds. A Cloud address with no stream is not asked again while the process runs. With no Cloud settings it looks again every 5 seconds.
fn listen(home: PathBuf, wake: Sender<()>, live: Arc<AtomicBool>) {
    std::thread::spawn(move || {
        let (first, longest) = (Duration::from_secs(5), Duration::from_secs(60));
        let (mut gone, mut wait) = (BTreeSet::new(), first);
        loop {
            let pause = match settings(&home) {
                Some((url, key, _)) if !gone.contains(&url) => match (Instant::now(), follow(&home, &url, key.as_deref(), &wake, &live)) {
                    (at, Ok(true)) if at.elapsed() >= longest => {
                        wait = first;
                        first
                    }
                    (_, Ok(false)) => {
                        gone.insert(url);
                        first
                    }
                    _ => {
                        let w = wait;
                        wait = (wait * 2).min(longest);
                        w
                    }
                },
                _ => first,
            };
            std::thread::sleep(pause);
        }
    });
}

/// Whether this process holds the sender lock through `pump`.
static PUMPING: AtomicBool = AtomicBool::new(false);

/// Keeps the boards of `settings` in sync from threads of their own, for the page server, the app and the MCP server, as the one sender of data root `home`. It first waits until it holds the sender lock (checking every second while another process keeps it), then sends and asks the Cloud for its changes in one round (see `round`). From then on it checks the newest event number every second and, when it changed, waits for `QUIET` with no new event (at most `MAX_WAIT`) and sends all of it in one round. It asks the Cloud for its changes when the Cloud's event stream opens or names a synced board (see `listen`), and every `PULL` (see `pull_every`) while no stream is open. After a round that fails it sends nothing new until `RETRY` has passed, then tries again, asking too, and does the same while a board has a failure on record, whoever tried it (see `failing`); an event stream that opens tries again at once.
pub fn pump(home: PathBuf) {
    std::thread::spawn(move || {
        let _lock = loop {
            if let Some(l) = sender(&home, Duration::ZERO) {
                break l;
            }
            std::thread::sleep(TICK);
        };
        PUMPING.store(true, Ordering::SeqCst);
        let (wake, asked) = std::sync::mpsc::channel();
        let live = Arc::new(AtomicBool::new(false));
        listen(home.clone(), wake, live.clone());
        let every = pull_every();
        let edits = || {
            let _ = outside::record(&home, outside::SETTLE);
            Instant::now()
        };
        let mut swept = edits();
        let mut seen = newest(&home);
        let mut ok = round(&home, true);
        let (mut tried, mut pulled) = (Instant::now(), Instant::now());
        loop {
            let mut ask = asked.recv_timeout(TICK.min(every)).is_ok();
            while asked.try_recv().is_ok() {
                ask = true;
            }
            if swept.elapsed() >= outside::SETTLE {
                swept = edits();
            }
            let pull = ask || (!live.load(Ordering::SeqCst) && pulled.elapsed() >= every) || (tried.elapsed() >= RETRY && (!ok || failing(&home)));
            let send = ok && newest(&home) != seen;
            if !pull && !send {
                continue;
            }
            if send {
                quiet(&home, Instant::now());
            }
            seen = newest(&home);
            ok = round(&home, pull);
            tried = Instant::now();
            if pull {
                pulled = tried;
            }
        }
    });
}

/// Sends what waits on the synced boards of data root `home` as its one sender, for `devboard sync --drain`: takes the sender lock, waiting up to `QUIET` for it and doing nothing when another process keeps it; waits for `QUIET` with no new event (at most `MAX_WAIT`); sends one round (see `round`) and lets the lock go. When the round reached the Cloud and something was written since it started, it does all of it again.
pub fn drain(home: &Path) {
    while let Some(lock) = sender(home, QUIET) {
        quiet(home, Instant::now());
        let sent = newest(home);
        let ok = round(home, false);
        drop(lock);
        if !ok || newest(home) == sent {
            break;
        }
    }
}

/// Hands what was just written on a synced board to the one sender of data root `home`, without reaching the network: does nothing when no board syncs, when the last round failed less than `RETRY` ago, or when another process holds the sender lock (the app, `serve`, an MCP server or a drain, which sends it within `QUIET`). Otherwise it starts `devboard sync --drain` (see `drain`) as a detached process with no input or output, which this process does not wait for, and returns at once; from a process whose `pump` holds the lock, the drain takes over once this process ends.
pub fn nudge(home: &Path) {
    if settings(home).is_none() {
        return;
    }
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    let Ok(Some(db)) = Db::open_ro(home) else { return };
    if cursor(&db, FAILED).is_ok_and(|at| now - at < RETRY.as_secs() as i64) {
        return;
    }
    drop(db);
    if !PUMPING.load(Ordering::SeqCst) && sender(home, Duration::ZERO).is_none() {
        return;
    }
    let Ok(exe) = std::env::current_exe() else { return };
    let mut c = std::process::Command::new(exe);
    c.args(["sync", "--drain"]).env("DEVBOARD_HOME", home).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    detach(&mut c);
    let _ = c.spawn();
}

/// Makes command `c` start in a process group of its own, so a Ctrl+C on this terminal does not stop it.
#[cfg(unix)]
fn detach(c: &mut std::process::Command) {
    use std::os::unix::process::CommandExt;
    c.process_group(0);
}

/// Makes command `c` start detached from this console, in a process group of its own, and keeps this process's standard handles out of it, so whoever reads this process's output does not wait for it.
#[cfg(windows)]
fn detach(c: &mut std::process::Command) {
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::Foundation::{SetHandleInformation, HANDLE_FLAG_INHERIT};
    use windows_sys::Win32::System::Console::{GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE};
    for h in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        unsafe {
            SetHandleInformation(GetStdHandle(h), HANDLE_FLAG_INHERIT, 0);
        }
    }
    c.creation_flags(0x0000_0008 | 0x0000_0200);
}

#[cfg(test)]
mod tests {
    use super::{left_out, merge, opens, step_aside, why, DELETED, HELD, REFUSED};
    use crate::error::BoardError;

    #[test]
    fn a_platform_address_opens_over_https_or_on_localhost_only() {
        for ok in ["https://cerne.test/quadros/1?card=2&tab=files", "http://localhost:3000/quadros/1"] {
            assert!(opens(ok), "{ok}");
        }
        for no in ["http://cerne.test/a", "http://localhost:1@cerne.test/a", "http://localhost.cerne.test/a", "javascript:alert(1)", "https://cerne.test/\u{e9}", "https://cerne.test/a\nb: c", "https://cerne.test/a b", ""] {
            assert!(!opens(no), "{no}");
        }
    }

    #[test]
    fn a_failure_is_one_word_without_the_address() {
        for (m, word) in [
            (REFUSED, "login"),
            (HELD, "account"),
            (DELETED, "deleted"),
            ("cloud: http status: 410", "space"),
            ("cloud: http status: 403", "access"),
            ("cloud: not found (404)", "access"),
            ("cloud: http status: 507", "full"),
            ("cloud: http status: 502", "server"),
            ("cloud: http status: 429", "busy"),
            ("cloud: json: expected value at line 1", "server"),
            ("cloud: no answer for this board", "server"),
            ("cloud: io: invalid peer certificate: UnknownIssuer", "certificate"),
            ("cloud: host not found", "offline"),
            ("cloud: timeout: connect", "offline"),
            ("database is locked", "local"),
        ] {
            assert_eq!(why(&BoardError::Io(m.into())), word, "{m}");
        }
        assert_eq!(why(&BoardError::Usage("the login expired: run devboard login --cloud https://ana:segredo@c.test".into())), "login");
    }

    #[test]
    fn an_editor_neither_signs_as_another_person_nor_moves_the_folders_of_a_board() {
        let t = tempfile::tempdir().unwrap();
        let mut db = crate::store::db::Db::open_rw(t.path()).unwrap();
        crate::store::owner::set(&mut db, "Ana").unwrap();
        crate::store::board::Board::init(&mut db, "s", "Site", &["/ana/site".into()], None, t.path()).unwrap();
        let mine = |db: &crate::store::db::Db, b: &str| crate::store::board::Board::open(&db.conn, &db.home, b).unwrap().meta["repos"].clone();
        let folders = mine(&db, "s");
        let say = |n: i64, owner: Option<&str>| serde_json::json!({"ts": format!("2026-01-01T10:00:0{n}+00:00"), "by": "human", "kind": "message", "n": n, "to": "agent", "note": "pode publicar", "owner": owner}).to_string();
        let back = serde_json::json!({"account": "ana.silva", "board": {"title": "Site", "repos": ["/ana"]}, "board_from": ["bia"],
            "board_events": [serde_json::json!({"ts": "2026-01-01T10:00:00+00:00", "by": "human", "kind": "brief", "changes": {"repos": [null, ["/ana"]]}}).to_string()],
            "cards": [{"id": "1", "card": {"id": "1", "title": "A"}, "md": "", "events": [say(1, None), say(2, Some("Ana")), say(3, Some("Ana")), say(4, Some("Ana"))], "from": ["bia", "Ana", null, "ana.silva"]}]});
        merge(&mut db, "s", &back, 0).unwrap();
        assert_eq!(mine(&db, "s"), folders);
        let by: Vec<_> = crate::store::board::Board::open(&db.conn, &db.home, "s").unwrap().events(&db.conn, "1").unwrap().iter().map(|e| e["by"].clone()).collect();
        assert_eq!(by, ["user:bia", "user:Ana", "user:?", "human"]);
        merge(&mut db, "novo", &back, 0).unwrap();
        assert_eq!(mine(&db, "novo"), serde_json::json!([]));
        assert!(super::changes(&db, "s", 0, &mut { super::ROOM }).unwrap()["board"].get("repos").is_none());
        assert_eq!(merge(&mut db, "s", &back, 0).unwrap().0, 0, "the lines are stored as they came, so none comes twice");
    }

    #[test]
    fn a_card_created_in_the_middle_of_an_exchange_leaves_the_answer_for_the_next_one() {
        let t = tempfile::tempdir().unwrap();
        let mut db = crate::store::db::Db::open_rw(t.path()).unwrap();
        let card = |title: &str| {
            let line = serde_json::json!({"ts": "2026-01-01T10:00:00+00:00", "by": "x", "kind": "create", "changes": {"title": [null, title]}}).to_string();
            serde_json::json!({"board": {"title": "Site"}, "cards": [{"id": "3", "born": [title], "card": {"id": "3", "title": title}, "md": "", "events": [line]}]})
        };
        merge(&mut db, "s", &card("Daqui"), 0).unwrap();
        let back = card("De fora");
        merge(&mut db, "s", &back, 0).unwrap();
        assert!(left_out(&db, "s", &back, 0).unwrap());
        assert!(step_aside(&mut db, "s", &back).unwrap());
        merge(&mut db, "s", &back, 0).unwrap();
        assert!(!left_out(&db, "s", &back, 0).unwrap());
        assert_eq!(db.conn.query_row("SELECT count(*) FROM cards", [], |r| r.get::<_, i64>(0)).unwrap(), 2);
    }

    const MD: &str = "# Hero\n\nTexto da Ana.\n\n## Checklist\n\n- [ ] um\n- [ ] dois\n";

    /// Returns a data root with card 1 of board s, titled Hero and with text `MD`, and the card as its reader has it.
    fn stored(dir: &std::path::Path) -> (crate::store::db::Db, serde_json::Value) {
        let mut db = crate::store::db::Db::open_rw(dir).unwrap();
        let line = serde_json::json!({"ts": "2026-01-01T10:00:00+00:00", "by": "ana", "kind": "create", "changes": {"title": [null, "Hero"]}}).to_string();
        let card = serde_json::json!({"id": "1", "title": "Hero", "tags": ["a"], "updated": "2026-01-01T10:00:00+00:00"});
        merge(&mut db, "s", &serde_json::json!({"board": {"title": "Site"}, "cards": [{"id": "1", "card": card, "md": MD, "events": [line]}]}), 0).unwrap();
        (db, card)
    }

    /// Merges into `db` a push of card 1 with `fields` over `card`, the text `md` and the events `evs`, whose sender saw everything there; returns the title, the text and the `fields` of its conflicts.
    fn push(db: &mut crate::store::db::Db, card: &serde_json::Value, fields: serde_json::Value, md: &str, evs: &[serde_json::Value], more: bool) -> (String, String, Vec<serde_json::Value>) {
        let mut card = card.clone();
        card.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());
        let lines: Vec<String> = evs.iter().map(|e| e.to_string()).collect();
        let since = super::max_seq(&db.conn).unwrap();
        merge(db, "s", &serde_json::json!({"more": more, "cards": [{"id": "1", "card": card, "md": md, "events": lines}]}), since).unwrap();
        let b = crate::store::board::Board::open(&db.conn, &db.home, "s").unwrap();
        let (now, text, _) = b.read_card(&db.conn, "1").unwrap();
        let lost = b.events(&db.conn, "1").unwrap().iter().filter(|e| e["kind"] == "conflict").map(|e| e["fields"].clone()).collect();
        (now["title"].as_str().unwrap().to_string(), text, lost)
    }

    #[test]
    fn a_value_no_event_explains_stays_out_and_is_kept_once() {
        let ev = |kind: &str, note: &str| serde_json::json!({"ts": "2026-01-02T10:00:00+00:00", "by": "bia", "kind": kind, "note": note});
        let bad = serde_json::json!({"title": "Invadido", "updated": "2099-01-01T00:00:00+00:00"});
        for evs in [vec![], vec![ev("note", "oi")], vec![ev("check", "[x] um")], vec![ev("items", "- um")], vec![ev("text", "Nota")], vec![serde_json::json!({"ts": "2026-01-02T10:00:00+00:00", "by": "bia", "kind": "set", "changes": {"title": ["Hero", "Outro"]}})]] {
            let t = tempfile::tempdir().unwrap();
            let (mut db, card) = stored(t.path());
            for _ in 0..2 {
                let (title, md, lost) = push(&mut db, &card, bad.clone(), "", &evs, false);
                assert_eq!((title.as_str(), md.as_str(), lost.len()), ("Hero", MD, 1), "{evs:?}: {lost:?}");
                assert_eq!((&lost[0]["title"]["lost"], &lost[0]["md"]["lost"]), (&serde_json::json!("Invadido"), &serde_json::json!("")));
            }
            let at: String = db.conn.query_row("SELECT updated FROM cards", [], |r| r.get(0)).unwrap();
            assert!(at.starts_with("2026"), "{at}");
        }
    }

    #[test]
    fn what_an_event_explains_comes_in_with_no_conflict() {
        let ev = |kind: &str, more: serde_json::Value| {
            let mut e = serde_json::json!({"ts": "2026-01-02T10:00:00+00:00", "by": "bia", "kind": kind});
            e.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            e
        };
        let title = ev("set", serde_json::json!({"changes": {"title": ["Hero", "Novo"]}}));
        let ticked = MD.replace("- [ ] um", "- [x] um");
        let cases = [
            ("Novo", MD.replace("# Hero", "# Novo"), vec![title.clone()]),
            ("Hero", ticked.clone(), vec![ev("check", serde_json::json!({"note": "[x] um"}))]),
            ("Novo", ticked.replace("# Hero", "# Novo"), vec![ev("check", serde_json::json!({"note": "[x] um"})), title.clone()]),
            ("Hero", format!("{MD}- [ ] tres\n"), vec![ev("items", serde_json::json!({"note": "+ tres", "items": ["tres"]}))]),
            ("Hero", MD.replace("- [ ] um\n", ""), vec![ev("items", serde_json::json!({"note": "- um", "removed": "um"}))]),
            ("Hero", MD.replace("dois", "2"), vec![ev("items", serde_json::json!({"note": "2: dois \u{2192} 2", "text": ["dois", "2"]}))]),
            ("Hero", "a mao\n".to_string(), vec![ev("text", serde_json::json!({"by": "outside", "md": "a mao\n", "was": MD}))]),
            ("Hero", String::new(), vec![ev("text", serde_json::json!({"md": "", "was": MD}))]),
            ("Hero", "- [x] so\n".to_string(), vec![ev("text", serde_json::json!({"md": "- [ ] so\n", "was": MD})), ev("check", serde_json::json!({"note": "[x] so"}))]),
        ];
        for (name, md, evs) in cases {
            let t = tempfile::tempdir().unwrap();
            let (mut db, card) = stored(t.path());
            assert_eq!(push(&mut db, &card, serde_json::json!({"title": name}), &md, &evs, false), (name.to_string(), md, vec![]));
        }
    }

    #[test]
    fn a_push_in_parts_loses_nothing_and_a_file_edited_here_stays() {
        let t = tempfile::tempdir().unwrap();
        let (mut db, card) = stored(t.path());
        let item = |n: &str| serde_json::json!({"ts": "2026-01-02T10:00:00+00:00", "by": "bia", "kind": "items", "note": format!("+ {n}")});
        let (whole, renamed) = (format!("{MD}- [ ] tres\n- [ ] quatro\n"), serde_json::json!({"title": "Novo"}));
        let (title, md, lost) = push(&mut db, &card, renamed.clone(), &whole, &[item("tres")], true);
        assert_eq!((title.as_str(), md.as_str(), &lost[0]["md"]["lost"], lost[0].get("title")), ("Hero", whole.as_str(), &serde_json::json!(MD), None));
        let set = serde_json::json!({"ts": "2026-01-02T10:00:01+00:00", "by": "bia", "kind": "set", "changes": {"title": ["Hero", "Novo"]}});
        assert_eq!(push(&mut db, &card, renamed, &whole, &[item("quatro"), set], false), ("Novo".into(), whole.replace("# Hero", "# Novo"), lost));

        std::fs::write(t.path().join("s/cards/1.md"), "a mao\n").unwrap();
        let (_, md, lost) = push(&mut db, &card, serde_json::json!({"title": "Novo"}), MD, &[], false);
        assert_eq!((md.as_str(), lost.len()), ("a mao\n", 1), "an old copy of the text is no change of it");
    }

    #[test]
    fn a_text_edited_twice_that_comes_in_parts_is_no_conflict() {
        let t = tempfile::tempdir().unwrap();
        let (mut db, card) = stored(t.path());
        let text = |n: u8, was: &str, md: &str| serde_json::json!({"ts": format!("2026-01-02T10:00:0{n}+00:00"), "by": "bia", "kind": "text", "md": md, "was": was});
        for (ev, more) in [(text(0, MD, "um\n"), true), (text(1, "um\n", "dois\n"), false)] {
            assert_eq!(push(&mut db, &card, serde_json::json!({}), "dois\n", &[ev], more), ("Hero".into(), "dois\n".into(), vec![]));
        }
    }

    #[test]
    fn an_older_change_that_arrives_later_is_no_edit_outside_devboard() {
        let t = tempfile::tempdir().unwrap();
        let (mut db, card) = stored(t.path());
        let since = super::max_seq(&db.conn).unwrap();
        let b = crate::store::board::Board::open(&db.conn, &db.home, "s").unwrap();
        b.set(&mut db, "1", serde_json::Map::from_iter([("next".to_string(), serde_json::json!("meu"))]), None, "human", None, None).unwrap();
        let mut old = card.clone();
        old.as_object_mut().unwrap().extend([("next".to_string(), serde_json::json!("dela")), ("updated".to_string(), serde_json::json!("2026-01-02T10:00:00+00:00"))]);
        let ev = serde_json::json!({"ts": "2026-01-02T10:00:00+00:00", "by": "bia", "kind": "set", "changes": {"next": [null, "dela"]}}).to_string();
        merge(&mut db, "s", &serde_json::json!({"cards": [{"id": "1", "card": old, "md": MD, "events": [ev]}]}), since).unwrap();
        assert_eq!(b.read_card(&db.conn, "1").unwrap().0["next"], "meu");
        let drift = b.audit(&db.conn).unwrap();
        assert!(!drift.get("1").is_some_and(|f| f.contains(&"next".to_string())), "{drift:?}");
    }

    #[test]
    fn a_side_that_lost_takes_what_the_other_kept() {
        let t = tempfile::tempdir().unwrap();
        let (mut db, card) = stored(t.path());
        let said = serde_json::json!({"ts": "2026-01-02T10:00:00+00:00", "by": "sync", "kind": "conflict", "fields": {"title": {"kept": "Da Nuvem", "lost": "Hero"}, "md": {"lost": MD}}});
        let (title, md, lost) = push(&mut db, &card, serde_json::json!({"title": "Da Nuvem"}), "da Nuvem\n", &[said], false);
        assert_eq!((title.as_str(), md.as_str(), lost.len()), ("Da Nuvem", "da Nuvem\n", 1));
    }
}
