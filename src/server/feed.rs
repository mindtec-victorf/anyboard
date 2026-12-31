use crate::error::{BoardError, Result};
use crate::model::derive;
use crate::store::board::{Board, USER_BOARD};
use crate::store::db::{sql_err, Db};
use crate::store::owner;
use crate::store::read::state_of;
use rusqlite::params;
use serde_json::{json, Map, Value};

const FIELDS: [&str; 15] = ["title", "column", "parent", "progress", "priority", "due", "tags", "assignee", "next", "situation", "blocked", "waiting", "color", "updated", "etag"];

/// Returns what another platform needs to follow board `bid` after event `since` (0 for the whole board): {board, title, seq: what to send as `since` next time, columns: [{key, title, status}], cards}. `cards` has each card with a later event, as it is now: {id, title, column, status (todo, blocked, doing, final or done, null in a free column), parent, progress, priority, due, tags, assignee, next, situation, blocked, waiting, color, updated and etag, those that are set, archived, text (Markdown), items: [{n, text, done}], messages, notes: [{ts, by, owner?, text}] written after `since`, by: who wrote on the card after `since`}, or {id, gone: true} when it left the board. Fails when the board does not exist or is the person's automatic board.
pub fn since(db: &Db, bid: &str, since: i64) -> Result<Value> {
    if bid == USER_BOARD {
        return Err(BoardError::NotFound("not found".into()));
    }
    let b = Board::open(&db.conn, &db.home, bid)?;
    let seq = crate::sync::max_seq(&db.conn)?;
    let (me, veil) = (owner::me(&db.conn), crate::store::veil::Veil::read(&db.conn));
    let mut st = db.conn.prepare("SELECT card, line, actor FROM events WHERE board = ?1 AND card <> '' AND seq > ?2 AND seq <= ?3 ORDER BY seq").map_err(sql_err)?;
    let rows = st.query_map(params![bid, since, seq], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?))).map_err(sql_err)?;
    let mut changed: Vec<(String, Vec<Map<String, Value>>)> = Vec::new();
    for (card, line, actor) in rows.flatten() {
        let Ok(mut ev) = serde_json::from_str(&line).map(|e| owner::seen(owner::vouched(e, actor.as_deref(), me.as_deref()), me.as_deref())) else { continue };
        veil.event(&mut ev);
        match changed.iter_mut().find(|(id, _)| *id == card) {
            Some((_, l)) => l.push(ev),
            None => changed.push((card, vec![ev])),
        }
    }
    let mut cards = Vec::new();
    for (id, evs) in changed {
        cards.push(match b.detail(&db.conn, &id, 1) {
            Ok(v) => card(&id, &v, &evs),
            Err(_) => json!({"id": id, "gone": true}),
        });
    }
    let columns: Vec<Value> = b.lanes().iter().filter(|l| !l.archived).map(|l| json!({"key": l.key, "title": l.title, "status": l.status})).collect();
    Ok(json!({"board": bid, "title": b.meta.get("title"), "seq": seq, "columns": columns, "cards": cards}))
}

/// Returns card `id` as `since` gives it, from its detail `v` and its new events `evs`.
fn card(id: &str, v: &Map<String, Value>, evs: &[Map<String, Value>]) -> Value {
    let mut c = json!({"id": id, "status": state_of(v), "archived": v.get("archived") == Some(&json!(true))});
    for k in FIELDS {
        if let Some(x) = v.get(k).filter(|x| !x.is_null()) {
            c[k] = x.clone();
        }
    }
    let md = v.get("md").and_then(Value::as_str).unwrap_or("");
    c["text"] = json!(md);
    c["items"] = derive::checklist(md).into_iter().enumerate().map(|(i, (_, done, text))| json!({"n": i + 1, "text": text, "done": done})).collect();
    c["messages"] = v.get("messages").cloned().unwrap_or_else(|| json!([]));
    c["notes"] = evs
        .iter()
        .filter(|e| e.get("kind") == Some(&json!("note")) && !e.contains_key("auto"))
        .map(|e| {
            let mut n = json!({"ts": e.get("ts"), "by": e.get("by"), "text": e.get("note")});
            if let Some(o) = e.get("owner") {
                n["owner"] = o.clone();
            }
            n
        })
        .collect();
    let mut by: Vec<&Value> = Vec::new();
    for w in evs.iter().filter_map(|e| e.get("by")) {
        if !by.contains(&w) {
            by.push(w);
        }
    }
    c["by"] = json!(by);
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_platform_gets_the_whole_board_then_only_what_changed() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Db::open_rw(dir.path()).unwrap();
        Board::init(&mut db, "a", "A", &[], None, dir.path()).unwrap();
        let send = |ops: Value| crate::server::ops::batch(dir.path(), json!({"board": "a", "by": "cerne", "ops": ops}).as_object().cloned().unwrap(), None, false).unwrap();
        send(json!([{"op": "add", "card": "1", "title": "One", "md": "- [ ] x\n"}, {"op": "add", "card": "2", "title": "Two"}]));
        let all = since(&db, "a", 0).unwrap();
        assert_eq!((all["cards"].as_array().unwrap().len(), &all["cards"][0]["items"][0]["text"]), (2, &json!("x")));
        send(json!([{"op": "note", "card": "2", "text": "sent"}]));
        let next = since(&db, "a", all["seq"].as_i64().unwrap()).unwrap();
        assert_eq!((next["cards"].as_array().unwrap().len(), &next["cards"][0]["notes"][0]["text"], &next["cards"][0]["by"]), (1, &json!("sent"), &json!(["cerne"])));
        assert!(since(&db, "a", next["seq"].as_i64().unwrap()).unwrap()["cards"].as_array().unwrap().is_empty());
        assert!(since(&db, "user", 0).is_err());
    }
}
