use crate::error::{BoardError, Result};
use crate::model::derive::COLUMNS;
use crate::model::text::quoted;
use crate::store::approvals::gates;
use crate::store::board::{insert_event, Board};
use crate::store::db::{sql_err, Db};
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// Copies every file directly inside folder `from` into folder `to` (created when needed); a missing `from` copies nothing.
fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    let Ok(list) = std::fs::read_dir(from) else { return Ok(()) };
    std::fs::create_dir_all(to)?;
    for e in list.flatten().filter(|e| e.path().is_file()) {
        std::fs::copy(e.path(), to.join(e.file_name()))?;
    }
    Ok(())
}

/// Returns (board, card) where card `cid` of board `from` went when `move_cards` took it away and it is still archived there; None otherwise.
fn gone_to(db: &Db, from: &Board, cid: &str) -> Result<Option<String>> {
    let (card, _, _) = from.read_card(&db.conn, cid)?;
    if card.get("archived") != Some(&json!(true)) {
        return Ok(None);
    }
    let last = from.events(&db.conn, cid)?.into_iter().rev().find_map(|e| e.get("note").and_then(Value::as_str).and_then(|n| n.strip_prefix("moved to ")).map(str::to_string));
    Ok(last)
}

/// Returns the card of board `to` that already is card `cid` of board `from`, left there by a move that was cut before it took the card away: a copy still there and made after everything written to the card.
fn landed(db: &Db, from: &str, cid: &str, to: &str) -> Result<Option<String>> {
    db.conn
        .query_row(
            "SELECT e.card FROM events e JOIN cards c ON c.board = e.board AND c.id = e.card WHERE e.board = ?1 AND json_extract(e.line, '$.note') = ?2 AND e.seq > (SELECT coalesce(max(seq), 0) FROM events WHERE board = ?3 AND card = ?4) ORDER BY e.seq DESC LIMIT 1",
            params![to, format!("moved from {from}/{cid}"), from, cid],
            |r| r.get(0),
        )
        .optional()
        .map_err(sql_err)
}

/// Returns what moving `cards` of board `from` to board `to` takes, as (id here, id there), each card followed by its subcards at any depth, without the archived ones: a card keeps its id when no card of `to` has or had it, else it gets the next free number; one a move cut short already copied goes on as that copy (see `landed`). A card named twice, or already under another one, comes once. Fails with `card <repr> is already on board <repr>` when `to` is `from`, with `card <repr> already moved to <board>/<id>` for one that was taken away, and like `Board::open` and `Board::read_card`.
pub fn plan(db: &Db, from: &Board, cards: &[String], to: &str) -> Result<Vec<(String, String)>> {
    let mut all: Vec<String> = Vec::new();
    for cid in cards {
        if to == from.id {
            return Err(BoardError::Usage(format!("card {} is already on board {}", quoted(cid), quoted(to))));
        }
        if let Some(at) = gone_to(db, from, cid)? {
            return Err(BoardError::Usage(format!("card {} already moved to {at}", quoted(cid))));
        }
        let mut tree = vec![cid.clone()];
        let mut i = 0;
        while i < tree.len() {
            for kid in from.children_ids(&db.conn, &tree[i])? {
                if !tree.contains(&kid) && from.read_card(&db.conn, &kid)?.0.get("archived") != Some(&json!(true)) {
                    tree.push(kid);
                }
            }
            i += 1;
        }
        all.retain(|c| !tree.contains(c));
        all.extend(tree);
    }
    let dest = Board::open(&db.conn, &db.home, to)?;
    let mut st = db.conn.prepare("SELECT id FROM cards WHERE board = ?1 UNION SELECT card FROM events WHERE board = ?1").map_err(sql_err)?;
    let mut used: HashSet<String> = st.query_map([&dest.id], |r| r.get(0)).map_err(sql_err)?.filter_map(|r| r.ok()).collect();
    let (free, taken): (Vec<String>, Vec<String>) = all.iter().cloned().partition(|c| !used.contains(c));
    used.extend(free.iter().cloned());
    let mut there: HashMap<String, String> = HashMap::new();
    for c in &all {
        if let Some(nid) = landed(db, &from.id, c, to)? {
            there.insert(c.clone(), nid);
        }
    }
    let mut next = used.iter().filter_map(|i| i.parse::<i64>().ok()).max().unwrap_or(0).max(0);
    Ok(all
        .into_iter()
        .map(|c| {
            if let Some(nid) = there.remove(&c) {
                return (c, nid);
            }
            if !taken.contains(&c) {
                return (c.clone(), c);
            }
            next += 1;
            (c, next.to_string())
        })
        .collect())
}

/// Moves `cards` of board `from`, with their subcards, to board `to` and returns what `plan` returns. Each new card gets the card's fields (`status` only when `to` has that column; `parent` only when it moved too, else the parent stays in `related`), its text, its whole history in order (comments, replies, reactions and attachments included) and the bytes of its copied and detached attachments, the ones not on this computer yet downloaded first (see `sync::fetch`; when one cannot be, also because the board, once synced, is not connected now, nothing moves); links to its attachments in the text and the history point at the new card, and a `set` event says where it came from. Each card on `from` is then archived with the note `moved to <to>/<id>`, and every card and board that named it in `related` or in its links names the new one.
pub fn move_cards(db: &mut Db, from: &Board, cards: &[String], to: &str, by: &str) -> Result<Vec<(String, String)>> {
    crate::store::outside::record_board(db, &from.id)?;
    let moved = plan(db, from, cards, to)?;
    let dest = Board::open(&db.conn, &db.home, to)?;
    let synced: bool = db.conn.query_row("SELECT EXISTS (SELECT 1 FROM meta WHERE key IN ('sync.' || ?1 || '.remote', 'sync.' || ?1 || '.off'))", [&from.id], |r| r.get(0)).map_err(sql_err)?;
    for (cid, _) in &moved {
        for f in from.files(&db.conn, cid)? {
            let Some(name) = f["name"].as_str() else { continue };
            crate::sync::fetch(&db.home, &from.id, cid, name).map_err(|e| BoardError::Io(format!("nothing was moved: {name} of card {cid} is not on this computer and could not be downloaded ({})", e.message())))?;
            if synced && f["mode"] != "link" && f["mode"] != "remote" && !from.files_dir(cid).join(name).is_file() {
                return Err(BoardError::Usage(format!("nothing was moved: {name} of card {cid} is not on this computer; connect the board {} to the Cloud, sync it and try again", from.id)));
            }
        }
    }
    for (cid, _) in &moved {
        db.write(|ctx| match from.before_yes(ctx, cid)? {
            Some(b) if b.held().is_some() || b.lacks() => Err(from.needs_yes(ctx.tx, cid, b.held().unwrap_or(""))?),
            _ => Ok(()),
        })?;
    }
    let here = |id: &str| moved.iter().find(|m| m.0 == id).map(|m| m.1.clone());
    for (cid, nid) in &moved {
        if landed(db, &from.id, cid, to)?.is_none() {
            copy(db, from, &dest, cid, nid, &here, by)?;
        }
    }
    for (cid, nid) in moved.iter().rev() {
        repoint(db, &format!("{}:{cid}", from.id), &format!("{to}:{nid}"), by, &|b, c| b == from.id && here(c).is_some())?;
        let mut changes = Map::new();
        changes.insert("archived".into(), json!(true));
        from.set(db, cid, changes, Some(&format!("moved to {to}/{nid}")), by, None, None)?;
    }
    Ok(moved)
}

/// Gives card `cid` of `board` the next number above every one the board has or had and above `over`, and returns it: the card moves whole (fields, text, history, attachments, messages and claims), its number is free again, and its subcards and every card and board that names it follow. A write to the card while it is copied makes the copy start over, up to 5 times, and then the move fails with nothing changed.
pub fn renumber(db: &mut Db, board: &Board, cid: &str, over: i64, by: &str) -> Result<String> {
    let most = db.conn.query_row("SELECT max(CAST(id AS INTEGER)) FROM (SELECT id FROM cards WHERE board = ?1 UNION SELECT card FROM events WHERE board = ?1)", [&board.id], |r| r.get::<_, Option<i64>>(0)).map_err(sql_err)?;
    let nid = (most.unwrap_or(0).max(over).max(0) + 1).to_string();
    let state = |conn: &rusqlite::Connection| {
        let last = conn.query_row("SELECT max(seq) FROM events WHERE board = ?1 AND card = ?2", [&board.id, cid], |r| r.get::<_, Option<i64>>(0)).map_err(sql_err)?;
        Ok::<_, BoardError>((last, std::fs::read(board.md_path(cid)).ok()))
    };
    for left in (0..5).rev() {
        let was = state(&db.conn)?;
        copy(db, board, board, cid, &nid, &|id| Some(if id == cid { nid.clone() } else { id.to_string() }), by)?;
        let gone = db.write(|ctx| {
            let gone = if state(&ctx.tx)? == was { cid } else { nid.as_str() };
            for (table, column) in [("cards", "id"), ("events", "card"), ("messages", "card"), ("claims", "card"), ("files", "card"), ("md_cache", "card")] {
                ctx.tx.execute(&format!("DELETE FROM {table} WHERE board = ?1 AND {column} = ?2"), [&board.id, gone]).map_err(sql_err)?;
            }
            Ok(gone)
        })?;
        let _ = std::fs::remove_file(board.md_path(gone));
        let _ = std::fs::remove_dir_all(board.files_dir(gone));
        let _ = std::fs::remove_dir_all(board.archived_dir(gone));
        if gone == cid {
            break;
        }
        if left == 0 {
            return Err(BoardError::Io(format!("card {cid} is being written; it gets its new number on the next sync")));
        }
    }
    for kid in board.children_ids(&db.conn, cid)? {
        board.set(db, &kid, Map::from_iter([("parent".to_string(), json!(nid))]), None, by, None, None)?;
    }
    repoint(db, &format!("{}:{cid}", board.id), &format!("{}:{nid}", board.id), by, &|_, _| false)?;
    Ok(nid)
}

/// Writes card `cid` of `from` as card `nid` of `dest` (see `move_cards`); `here` gives the new id of a card that moves too. A yes quoted from the chat or the terminal on a board without an approval column is only to confirm on one that has it (see `Board::approve`).
fn copy(db: &mut Db, from: &Board, dest: &Board, cid: &str, nid: &str, here: &dyn Fn(&str) -> Option<String>, by: &str) -> Result<()> {
    let (was, md, _) = from.read_card(&db.conn, cid)?;
    let (old, new) = (format!("/api/b/{}/cards/{cid}/files/", from.id), format!("/api/b/{}/cards/{nid}/files/", dest.id));
    let mut card = was.clone();
    let mut related: Vec<Value> = was.get("related").and_then(Value::as_array).cloned().unwrap_or_default();
    for r in related.iter_mut() {
        if let Some(id) = r.as_str().and_then(|r| r.strip_prefix(&format!("{}:", from.id))).and_then(here) {
            *r = json!(format!("{}:{id}", dest.id));
        }
    }
    if let Some(p) = was.get("parent").and_then(Value::as_str) {
        match here(p) {
            Some(id) => card.insert("parent".into(), json!(id)),
            None => {
                let up = json!(format!("{}:{p}", from.id));
                if !related.contains(&up) {
                    related.push(up);
                }
                card.remove("parent")
            }
        };
    }
    if !related.is_empty() {
        card.insert("related".into(), Value::Array(related));
    }
    let lanes = dest.lanes();
    if card.get("status").and_then(Value::as_str).is_some_and(|s| !COLUMNS.contains(&s) && !lanes.iter().any(|l| l.key == s)) {
        card.remove("status");
    }
    let mut changes = Map::new();
    for k in ["parent", "related", "status"] {
        let (a, b) = (was.get(k).cloned().unwrap_or(Value::Null), card.get(k).cloned().unwrap_or(Value::Null));
        if a != b {
            changes.insert(k.into(), json!([a, b]));
        }
    }
    card.insert("id".into(), json!(nid));
    let mut st = db.conn.prepare("SELECT line, actor FROM events WHERE board = ?1 AND card = ?2 ORDER BY seq").map_err(sql_err)?;
    let lines: Vec<(String, Option<String>)> = st.query_map(params![from.id, cid], |r| Ok((r.get(0)?, r.get(1)?))).map_err(sql_err)?.filter_map(|r| r.ok()).collect();
    let me = crate::store::owner::me(&db.conn);
    drop(st);
    copy_dir(&from.files_dir(cid), &dest.files_dir(nid))?;
    copy_dir(&from.archived_dir(cid), &dest.archived_dir(nid))?;
    db.write(|ctx| {
        let quoted = from.id != dest.id && gates(&ctx.tx, from)?.is_empty() && !gates(&ctx.tx, dest)?.is_empty();
        for (line, actor) in &lines {
            let line = line.replace(&old, &new);
            let Ok(Value::Object(said)) = serde_json::from_str::<Value>(&line) else { continue };
            let mut ev = crate::store::owner::vouched(said.clone(), actor.as_deref(), me.as_deref());
            if quoted && matches!(ev.get("approval").and_then(|a| a["heard"].as_str()), Some("chat" | "terminal")) {
                ev["approval"]["to_confirm"] = json!(true);
            }
            let line = if ev == said { line } else { crate::model::text::json_text(&Value::Object(ev.clone())) };
            insert_event(&ctx.tx, &dest.id, nid, &ev, Some(&line))?;
        }
        dest.append_event(ctx, nid, by, "set", Some(changes), Some(&format!("moved from {}/{cid}", from.id)), vec![], None)?;
        dest.store_card(ctx, &card)?;
        dest.write_card_md(ctx, nid, &md.replace(&old, &new))?;
        if from.id == dest.id { Ok(()) } else { dest.require_new_yes(ctx, nid, by) }
    })
}

/// Makes every card that names `old` (`<board>:<card>`) in `related`, except the ones `move_cards` archived and those `leave` names by board and card, and every board that links it, name `new` instead.
fn repoint(db: &mut Db, old: &str, new: &str, by: &str, leave: &dyn Fn(&str, &str) -> bool) -> Result<()> {
    let mut st = db.conn.prepare("SELECT c.board, c.id, c.json FROM cards c, json_each(c.json, '$.related') j WHERE j.value = ?1").map_err(sql_err)?;
    let found: Vec<(String, String, String)> = st.query_map([old], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map_err(sql_err)?.filter_map(|r| r.ok()).collect();
    drop(st);
    for (bid, cid, card) in found {
        let card: Value = serde_json::from_str(&card).unwrap_or_default();
        let mut list: Vec<Value> = Vec::new();
        for r in card["related"].as_array().into_iter().flatten() {
            let r = if r == old { json!(new) } else { r.clone() };
            if !list.contains(&r) && r != json!(format!("{bid}:{cid}")) {
                list.push(r);
            }
        }
        if card["archived"] != json!(true) && !leave(&bid, &cid) {
            let mut changes = Map::new();
            changes.insert("related".into(), Value::Array(list));
            Board::open(&db.conn, &db.home, &bid)?.set(db, &cid, changes, None, by, None, None)?;
        }
    }
    crate::special::relink(db, old, new, by)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Checks that a move cut after some copies, or after taking away some cards, goes on when asked again, with one copy of each card; and that a card written after its copy goes again whole.
    #[test]
    fn a_move_cut_short_goes_on_without_copies() {
        let t = tempfile::tempdir().unwrap();
        let mut db = Db::open_rw(t.path()).unwrap();
        let a = Board::init(&mut db, "a", "a", &[], None, t.path()).unwrap();
        let b = Board::init(&mut db, "b", "b", &[], None, t.path()).unwrap();
        b.add(&mut db, "1", "other", Map::new(), Some(String::new()), "ana", None).unwrap();
        a.add(&mut db, "1", "up", Map::new(), Some(String::new()), "ana", None).unwrap();
        for kid in ["2", "3"] {
            a.add(&mut db, kid, kid, Map::from_iter([("parent".to_string(), json!("1"))]), Some(String::new()), "ana", None).unwrap();
        }
        let first = plan(&db, &a, &["1".into()], "b").unwrap();
        let here = |id: &str| first.iter().find(|m| m.0 == id).map(|m| m.1.clone());
        copy(&mut db, &a, &b, "1", &here("1").unwrap(), &here, "ana").unwrap();
        copy(&mut db, &a, &b, "2", "2", &here, "ana").unwrap();
        assert_eq!(plan(&db, &a, &["1".into()], "b").unwrap(), first);
        a.note(&mut db, "2", "later", "ana", None).unwrap();
        let again = move_cards(&mut db, &a, &["1".into()], "b", "ana").unwrap();
        assert_eq!(again.iter().find(|m| m.0 == "1"), first.iter().find(|m| m.0 == "1"));
        assert_ne!(again.iter().find(|m| m.0 == "2"), first.iter().find(|m| m.0 == "2"));
        assert_eq!(card(&db, &b, "3")["parent"], json!(here("1").unwrap()));
        assert_eq!(card(&db, &a, "3")["archived"], json!(true));
    }

    /// Returns a card's fields.
    fn card(db: &Db, b: &Board, id: &str) -> Value {
        Value::Object(b.read_card(&db.conn, id).unwrap().0)
    }

    #[test]
    fn a_tree_moves_whole_keeps_free_ids_and_every_reference_follows() {
        let t = tempfile::tempdir().unwrap();
        let mut db = Db::open_rw(t.path()).unwrap();
        let board = |db: &mut Db, id: &str| Board::init(db, id, id, &[], None, t.path()).unwrap();
        let (a, b, c) = (board(&mut db, "a"), board(&mut db, "b"), board(&mut db, "c"));
        let add = |db: &mut Db, b: &Board, id: &str, f: Value| b.add(db, id, id, f.as_object().unwrap().clone(), Some(String::new()), "ana", None).unwrap();
        add(&mut db, &a, "9", json!({}));
        add(&mut db, &a, "1", json!({"parent": "9"}));
        add(&mut db, &a, "kid", json!({"parent": "1"}));
        add(&mut db, &a, "deep", json!({"parent": "kid", "related": ["a:1"]}));
        add(&mut db, &a, "old", json!({"parent": "1", "archived": true}));
        add(&mut db, &b, "1", json!({}));
        add(&mut db, &c, "x", json!({"related": ["a:kid"]}));
        crate::special::link(&mut db, "c", "a:1", "ana").unwrap();
        let want = [("1", "2"), ("kid", "kid"), ("deep", "deep")].map(|(x, y)| (x.to_string(), y.to_string()));
        assert_eq!(plan(&db, &a, &["kid".into(), "1".into()], "b").unwrap(), want);
        assert_eq!(card(&db, &a, "1")["archived"], Value::Null, "a rehearsal writes nothing");
        assert_eq!(move_cards(&mut db, &a, &["1".into()], "b", "ana").unwrap(), want);
        assert_eq!((&card(&db, &b, "kid")["parent"], &card(&db, &b, "deep")["related"]), (&json!("2"), &json!(["b:2"])));
        assert_eq!((&card(&db, &b, "2")["parent"], &card(&db, &b, "2")["related"]), (&Value::Null, &json!(["a:9"])));
        assert_eq!(card(&db, &c, "x")["related"], json!(["b:kid"]));
        assert_eq!(crate::special::links(&Board::open(&db.conn, &db.home, "c").unwrap()), ["b:2"]);
        assert_eq!((&card(&db, &a, "deep")["archived"], &card(&db, &a, "9")["archived"]), (&json!(true), &Value::Null));
        assert!(move_cards(&mut db, &a, &["1".into()], "b", "ana").unwrap_err().to_string().contains("already moved to b/2"));
        assert!(b.audit(&db.conn).unwrap().is_empty(), "{:?}", b.audit(&db.conn).unwrap());
    }
}
