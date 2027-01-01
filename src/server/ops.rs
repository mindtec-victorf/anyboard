use crate::cli::apply::{self, OpSet};
use crate::error::{BoardError, Result};
use crate::model::ids::check_by;
use crate::store::board::Board;
use crate::store::db::{sql_err, Db};
use crate::store::owner::{admit, Caller};
use serde_json::{json, Map, Value};
use std::path::Path;

/// Returns the (column key, on) of every `column` op of a batch that carries `mark`, in order: `later`, the "ideas and future" mark of a column (see `today::set_later`), or `approval`, whether its cards wait for the person's yes (see `approvals::set_gate`); fails with `op <n>: <mark> must be true/false` for any other value.
fn marks_of(ops: &[Value], mark: &str) -> Result<Vec<(String, bool)>> {
    let mut marks = Vec::new();
    for (i, op) in ops.iter().enumerate().filter(|(_, op)| op["op"] == "column") {
        match op.get(mark) {
            None => {}
            Some(Value::Bool(on)) => marks.push((op["key"].as_str().unwrap_or("").to_string(), *on)),
            Some(_) => return Err(BoardError::Usage(format!("op {}: {mark} must be true/false", i + 1))),
        }
    }
    Ok(marks)
}

/// Runs a `POST /api/ops` body {board, ops, by?} as one validated batch with the page op set, written as a person (see `Db::person`; not when a program of a guest asks), surely by their hand when `window` says so (see `Board::by_hand`), and, with `who` (a guest), as that person and not finding linked cards of boards they may not open (see `owner::admit`): nothing is written unless every op is valid. A `column` op may carry `later` (see `later_marks`), written after the ops, in the same transaction. `by` defaults to `human`. Answers 200 with {applied, seq: the highest event number after the batch, cards: {card id as sent: its view}, and `warnings`, the notices of the writes, when there are any}; errors are a usage error (400, `op <n>: ...`), a conflict (409, with the card view) or a read-only board (405).
pub fn batch(home: &Path, body: Map<String, Value>, who: Option<&Caller>, window: bool) -> Result<(u16, Value)> {
    let bid = body.get("board").and_then(Value::as_str).filter(|b| !b.is_empty()).ok_or_else(|| BoardError::Usage("board required".into()))?;
    let ops = body.get("ops").and_then(Value::as_array).ok_or_else(|| BoardError::Usage("ops must be a list".into()))?;
    let by = check_by(body.get("by").and_then(Value::as_str).unwrap_or("human"))?;
    let mut db = Db::open_rw(home)?;
    db.person = !who.is_some_and(|w| w.agent);
    db.window = window;
    admit(&mut db, who)?;
    let b = crate::special::open(&db, bid)?;
    let (later, gates) = (marks_of(ops, "later")?, marks_of(ops, "approval")?);
    let planned = apply::plan(&db, &b, ops, OpSet::Page)?;
    let touched: Vec<String> = planned.iter().filter_map(|o| o.card().map(str::to_string)).collect();
    let applied = db.batch(|db| {
        let applied = apply::run(db, &b, planned, None, &by)?;
        for (key, on) in later {
            let mut tb = Board::open(&db.conn, &db.home, bid)?;
            crate::special::today::set_later(db, &mut tb, &key, on, &by)?;
        }
        for (key, on) in gates {
            let mut tb = Board::open(&db.conn, &db.home, bid)?;
            crate::store::approvals::set_gate(db, &mut tb, &key, on, &by)?;
        }
        Ok(applied)
    })?;
    let mut cards = Map::new();
    for cid in touched {
        if let Ok(v) = b.view(&db, &cid) {
            cards.insert(cid, Value::Object(v));
        }
    }
    let seq: i64 = db.conn.query_row("SELECT coalesce(max(seq), 0) FROM events", [], |r| r.get(0)).map_err(sql_err)?;
    let mut res = json!({"applied": applied, "seq": seq, "cards": cards});
    if !db.warnings.is_empty() {
        res["warnings"] = json!(db.warnings);
    }
    Ok((200, res))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_column_op_sets_and_clears_later() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Db::open_rw(dir.path()).unwrap();
        Board::init(&mut db, "a", "A", &[], None, dir.path()).unwrap();
        let send = |later: Value| batch(dir.path(), json!({"board": "a", "ops": [{"op": "column", "key": "todo", "later": later}]}).as_object().cloned().unwrap(), None, false);
        let is_later = || Board::open(&db.conn, &db.home, "a").unwrap().lanes().iter().any(|l| l.key == "todo" && l.later);
        send(json!(true)).unwrap();
        assert!(is_later());
        send(json!(false)).unwrap();
        assert!(!is_later());
        assert!(send(json!("yes")).is_err());
    }
}
