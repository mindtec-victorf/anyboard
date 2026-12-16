use crate::error::{BoardError, Result};
use crate::model::derive::COLUMNS;
use crate::model::text::quoted;
use crate::store::board::{insert_event, Board};
use crate::store::db::{sql_err, Db};
use rusqlite::params;
use serde_json::{json, Map, Value};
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

/// Moves card `cid` of board `from` to board `to` and returns its id there, the next free number. The new card gets the card's fields (`status` only when `to` has that column, no `parent`), its text, its whole history in order (comments, replies, reactions and attachments included) and the bytes of its copied and detached attachments; links to its attachments in the text and the history point at the new card. The card on `from` is then archived with the note `moved to <to>/<id>`. Fails with `card <repr> is already on board <repr>` when `to` is `from`, and like `Board::open` and `Board::read_card`.
pub fn move_card(db: &mut Db, from: &Board, cid: &str, to: &str, by: &str) -> Result<String> {
    if to == from.id {
        return Err(BoardError::Usage(format!("card {} is already on board {}", quoted(cid), quoted(to))));
    }
    let dest = Board::open(&db.conn, &db.home, to)?;
    let (mut card, md, _) = from.read_card(&db.conn, cid)?;
    let nid = (dest.card_ids(&db.conn)?.iter().filter_map(|i| i.parse::<i64>().ok()).max().unwrap_or(0).max(0) + 1).to_string();
    let (old, new) = (format!("/api/b/{}/cards/{cid}/files/", from.id), format!("/api/b/{to}/cards/{nid}/files/"));
    card.insert("id".into(), json!(nid));
    card.remove("parent");
    let lanes = dest.lanes();
    if card.get("status").and_then(Value::as_str).is_some_and(|s| !COLUMNS.contains(&s) && !lanes.iter().any(|l| l.key == s)) {
        card.remove("status");
    }
    let mut st = db.conn.prepare("SELECT line FROM events WHERE board = ?1 AND card = ?2 ORDER BY seq").map_err(sql_err)?;
    let lines: Vec<String> = st.query_map(params![from.id, cid], |r| r.get(0)).map_err(sql_err)?.filter_map(|r| r.ok()).collect();
    drop(st);
    copy_dir(&from.files_dir(cid), &dest.files_dir(&nid))?;
    copy_dir(&from.archived_dir(cid), &dest.archived_dir(&nid))?;
    db.write(|ctx| {
        for line in &lines {
            let line = line.replace(&old, &new);
            let Ok(Value::Object(ev)) = serde_json::from_str::<Value>(&line) else { continue };
            insert_event(&ctx.tx, to, &nid, &ev, Some(&line))?;
        }
        dest.store_card(ctx, &card)?;
        dest.write_card_md(ctx, &nid, &md.replace(&old, &new))
    })?;
    let mut changes = Map::new();
    changes.insert("archived".into(), json!(true));
    from.set(db, cid, changes, Some(&format!("moved to {to}/{nid}")), by, None, None)?;
    Ok(nid)
}
