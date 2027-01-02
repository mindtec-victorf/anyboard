use crate::error::{BoardError, Result};
use crate::model::paths::{expand_user, is_within, resolve_path};
use crate::model::text::quoted;
use crate::model::text::json_text;
use crate::model::time::{iso, now_ts, parse_ts};
use crate::special::AnyBoard;
use crate::store::board::Board;
use crate::store::db::{sql_err, Db, WriteCtx};
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::path::Path;


/// Returns (id, kind) for every regular board in the database and every rollout ledger, sorted by id; an absent database has no boards.
pub fn list_boards(db: Option<&Db>) -> Result<Vec<(String, String)>> {
    let mut out = Vec::new();
    if let Some(db) = db {
        let mut st = db.conn.prepare_cached("SELECT id FROM boards").map_err(sql_err)?;
        for id in st.query_map([], |r| r.get::<_, String>(0)).map_err(sql_err)?.flatten() {
            out.push((id, "board".to_string()));
        }
        for (id, _) in crate::special::rollout::sources(&db.home) {
            out.push((id, "rollout".to_string()));
        }
    }
    out.sort();
    Ok(out)
}

/// Returns the ids of archived boards: replays the archive log, the last record of each board winning, and skips unreadable records.
pub fn archived(db: Option<&Db>) -> Result<HashSet<String>> {
    let mut state: HashMap<String, bool> = HashMap::new();
    if let Some(db) = db {
        let mut st = db.conn.prepare_cached("SELECT line FROM archive_log ORDER BY seq").map_err(sql_err)?;
        for line in st.query_map([], |r| r.get::<_, String>(0)).map_err(sql_err)?.flatten() {
            if let Ok(Value::Object(rec)) = serde_json::from_str::<Value>(&line) {
                if let (Some(b), Some(a)) = (rec.get("board").and_then(Value::as_str), rec.get("archived").and_then(Value::as_bool)) {
                    state.insert(b.to_string(), a);
                }
            }
        }
    }
    Ok(state.into_iter().filter(|(_, a)| *a).map(|(b, _)| b).collect())
}

/// Returns what is known of the archiving of board `bid`: (whether the archive log has it archived now, the record that rules as {ts, by, archived}, None when it was never archived). The records are the board's `archive` and `unarchive` events, whichever machine wrote them, and its last line in the archive log (boards archived by 0.x have only that); the newest `ts` rules, and archived rules over active in the same second.
fn archive_records(conn: &rusqlite::Connection, bid: &str) -> Result<(bool, Option<Map<String, Value>>)> {
    let lines = |sql: &str, args: &[&str]| -> Result<Vec<Map<String, Value>>> {
        let mut st = conn.prepare_cached(sql).map_err(sql_err)?;
        let rows = st.query_map(rusqlite::params_from_iter(args), |r| r.get::<_, String>(0)).map_err(sql_err)?;
        Ok(rows.flatten().filter_map(|l| serde_json::from_str::<Value>(&l).ok()).filter_map(|v| v.as_object().cloned()).collect())
    };
    let last = lines("SELECT line FROM archive_log ORDER BY seq", &[])?.into_iter().rfind(|r| r.get("board").and_then(Value::as_str) == Some(bid) && r.get("archived").is_some_and(Value::is_boolean));
    let on = |r: &Map<String, Value>| r.get("archived").and_then(Value::as_bool).unwrap_or(false);
    let now = last.as_ref().is_some_and(on);
    let mut all: Vec<Map<String, Value>> = last.into_iter().collect();
    for mut ev in lines("SELECT line FROM events WHERE board = ?1 AND card = '' AND kind IN ('archive', 'unarchive')", &[bid])? {
        let on = ev.get("kind").and_then(Value::as_str) == Some("archive");
        ev.insert("archived".into(), json!(on));
        all.push(ev);
    }
    let rules = all.into_iter().max_by(|a, b| written(a).total_cmp(&written(b)).then(on(a).cmp(&on(b))));
    Ok((now, rules))
}

/// Returns the time of record `r` (its `ts`) in seconds, 0 when missing or unreadable.
fn written(r: &Map<String, Value>) -> f64 {
    r.get("ts").and_then(Value::as_str).and_then(parse_ts).unwrap_or(0.0)
}

/// Returns the time to write on a new archive or unarchive of board `bid`: now, or one second after the newest one on record when that is not in the past, so the last action always rules (see `archive_records`), also over a machine whose clock runs ahead.
pub(crate) fn archive_time(ctx: &WriteCtx, bid: &str) -> Result<String> {
    let last = archive_records(&ctx.tx, bid)?.1.map_or(0.0, |r| written(&r));
    Ok(iso(now_ts().max(last.floor() + 1.0)))
}

/// Brings the archive log to what the history of board `bid` says after a sync (see `archive_records`): when the record that rules differs from the log, adds a line with its `ts` and `by`. Writes no event, so nothing goes back to the other side.
pub(crate) fn settle_archive(ctx: &WriteCtx, bid: &str) -> Result<()> {
    let (now, Some(r)) = archive_records(&ctx.tx, bid)? else { return Ok(()) };
    if r["archived"] != json!(now) {
        let line = json_text(&json!({"ts": r.get("ts"), "by": r.get("by"), "board": bid, "archived": r["archived"]}));
        ctx.tx.execute("INSERT INTO archive_log (line) VALUES (?1)", [line]).map_err(sql_err)?;
    }
    Ok(())
}

/// Returns the board whose repos (a WSL path in its Windows form, see `expand_user`) contain `cwd` (the folder itself or any folder under it, compared by whole path components): the deepest repo wins, ties go to the first id in sorted order, archived boards and boards that fail to load are skipped; None when no board matches.
pub fn resolve(db: Option<&Db>, cwd: &Path) -> Result<Option<String>> {
    let Some(d) = db else { return Ok(None) };
    let here = resolve_path(&cwd.to_string_lossy(), cwd);
    let hidden = archived(db)?;
    let mut best: Option<String> = None;
    let mut depth: i64 = -1;
    for (bid, kind) in list_boards(db)? {
        if kind != "board" || hidden.contains(&bid) {
            continue;
        }
        let Ok(b) = Board::open(&d.conn, &d.home, &bid) else { continue };
        for r in b.meta.get("repos").and_then(Value::as_array).cloned().unwrap_or_default() {
            let Some(r) = r.as_str() else { continue };
            let rp = expand_user(r);
            let parts = rp.components().count() as i64;
            if is_within(&here, &rp) && parts > depth {
                best = Some(bid.clone());
                depth = parts;
            }
        }
    }
    Ok(best)
}

/// Returns the regular boards other than `bid`, the most recently written first, when `bid` covers a folder that holds many projects: another board has a folder of its own inside one of those of `bid`, as with a board on the parent folder of every repository. Empty for any other board. Archived boards are left out.
pub fn beside(db: &Db, bid: &str) -> Result<Vec<Board>> {
    let hidden = archived(Some(db))?;
    let folders = |b: &Board| b.meta.get("repos").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(expand_user).collect::<Vec<_>>();
    let own = folders(&Board::open(&db.conn, &db.home, bid)?);
    let mut all: Vec<Board> = list_boards(Some(db))?.into_iter().filter(|(b, kind)| kind == "board" && b != bid && !hidden.contains(b)).filter_map(|(b, _)| Board::open(&db.conn, &db.home, &b).ok()).collect();
    let within = |b: &Board| folders(b).iter().any(|f| own.iter().any(|o| is_within(f, o) && f != o));
    if !all.iter().any(within) {
        return Ok(Vec::new());
    }
    let mut st = db.conn.prepare("SELECT board, max(seq) FROM events GROUP BY board").map_err(sql_err)?;
    let last: std::collections::HashMap<String, i64> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).map_err(sql_err)?.flatten().collect();
    all.sort_by_key(|b| std::cmp::Reverse(last.get(&b.id).copied().unwrap_or(0)));
    Ok(all)
}

const SESSION_WINDOW: i64 = 20_000;

/// Returns the text every event written from agent session `session` carries in its compact JSON line, and no other event does (a quote inside a note is escaped).
pub fn session_mark(session: &str) -> String {
    format!("\"session\":{}", crate::model::text::json_text(&Value::String(session.to_string())))
}

/// Returns the (board, card) pairs agent session `session` holds with an active claim, on any board, the most recently written first: each card counts from the session's last event on it other than a claim, or from when the claim began when that is later, so renewing a claim does not move a card up. A claim that only came in through someone else is not of the session. Only the events of the held cards are read.
pub fn held_by(db: &Db, session: &str) -> Result<Vec<(String, String)>> {
    let mut st = db
        .conn
        .prepare_cached(
            "SELECT c.board, c.card, \
             max(COALESCE(julianday(c.since), 0), COALESCE((SELECT julianday(e.ts) FROM events e WHERE e.board = c.board AND e.card = c.card AND e.kind <> 'claim' AND instr(e.line, ?2) > 0 ORDER BY e.seq DESC LIMIT 1), 0)) AS written, \
             (SELECT max(e.seq) FROM events e WHERE e.board = c.board AND e.card = c.card AND instr(e.line, ?2) > 0) AS newest \
             FROM holds c WHERE c.session = ?1 AND c.until_ts > ?3 \
             AND EXISTS (SELECT 1 FROM events e WHERE e.board = c.board AND e.card = c.card AND e.kind = 'claim' AND e.actor IS NULL AND instr(e.line, ?2) > 0) ORDER BY written DESC, newest DESC",
        )
        .map_err(sql_err)?;
    let rows: Vec<(String, String)> =
        st.query_map(params![session, session_mark(session), now_ts()], |r| Ok((r.get(0)?, r.get(1)?))).map_err(sql_err)?.flatten().collect();
    Ok(rows)
}

/// Returns whether agent session `session` left card `cid` of board `board` alone for more than `seconds`: it wrote nothing on it since then, not even a claim it asked for (a renewal by `Board::hold`, marked `auto`, does not count).
pub fn idle(db: &Db, board: &str, cid: &str, session: &str, seconds: f64) -> Result<bool> {
    let last: Option<String> = db
        .conn
        .query_row(
            "SELECT ts FROM events WHERE board = ?1 AND card = ?2 AND instr(line, ?3) > 0 \
             AND NOT (kind = 'claim' AND instr(line, '\"auto\":true') > 0) ORDER BY seq DESC LIMIT 1",
            params![board, cid, session_mark(session)],
            |r| r.get(0),
        )
        .optional()
        .map_err(sql_err)?
        .flatten();
    Ok(last.as_deref().and_then(parse_ts).is_none_or(|t| now_ts() - t > seconds))
}

/// Returns the (board, card, claimed, worked) tuples agent session `session` wrote to among the newest `SESSION_WINDOW` events of all boards, each card once, the latest written first: `claimed` says whether the session claimed the card in that window, `worked` whether it wrote its text, ticked an item or proved the work there, and the card is empty for an event of the board itself; an event that came in through someone else does not count. A session whose events are all older counts as one that never wrote.
pub fn touched_by(db: &Db, session: &str) -> Result<Vec<(String, String, bool, bool)>> {
    let mut st = db
        .conn
        .prepare_cached(
            "SELECT board, card, COALESCE(kind, '') = 'claim', COALESCE(kind, '') IN ('text', 'check', 'verified') FROM events \
             WHERE seq > (SELECT COALESCE(max(seq), 0) FROM events) - ?1 AND actor IS NULL AND instr(line, ?2) > 0 ORDER BY seq DESC",
        )
        .map_err(sql_err)?;
    let rows: Vec<(String, String, bool, bool)> =
        st.query_map(params![SESSION_WINDOW, session_mark(session)], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).map_err(sql_err)?.flatten().collect();
    let mut out: Vec<(String, String, bool, bool)> = Vec::new();
    for (bid, cid, claimed, worked) in rows {
        match out.iter_mut().find(|t| t.0 == bid && t.1 == cid) {
            Some(t) => (t.2, t.3) = (t.2 | claimed, t.3 | worked),
            None => out.push((bid, cid, claimed, worked)),
        }
    }
    Ok(out)
}

/// Opens the board named by `board`, else the board resolved from `cwd`; fails with `no board for <cwd>; pass --board (boards: <ids>)` (or `none yet (devboard init)`) when nothing resolves, and like `special::open` for unknown ids.
pub fn pick(db: Option<&Db>, board: Option<&str>, cwd: &Path) -> Result<AnyBoard> {
    let bid = match board.filter(|b| !b.is_empty()) {
        Some(b) => b.to_string(),
        None => match resolve(db, cwd)? {
            Some(b) => b,
            None => {
                let ids: Vec<String> = list_boards(db)?.into_iter().map(|(b, _)| b).collect();
                let names = if ids.is_empty() { "none yet (devboard init)".to_string() } else { ids.join(", ") };
                return Err(BoardError::Usage(format!("no board for {}; pass --board (boards: {names})", cwd.display())));
            }
        },
    };
    match db {
        Some(d) => crate::special::open(d, &bid),
        None => {
            if bid == crate::store::board::USER_BOARD {
                return Err(BoardError::NotFound("no boards yet".into()));
            }
            crate::model::ids::check_id("board", &bid)?;
            Err(BoardError::NotFound(format!("board {} not found (devboard boards lists them)", quoted(&bid))))
        }
    }
}

/// Opens any board by id (regular, `user` or rollout); fails like `special::open`.
pub fn open_any(db: &Db, bid: &str) -> Result<AnyBoard> {
    crate::special::open(db, bid)
}
