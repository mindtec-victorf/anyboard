use crate::error::{BoardError, Result};
use crate::model::derive::checklist;
use crate::model::ids::check_by;
use crate::model::lanes;
use crate::store::board::{append_board_event, Board};
use crate::store::db::{sql_err, Db};
use crate::store::owner::{me, other};
use rusqlite::Connection;
use serde_json::{json, Map, Value};

const GATES: &str = "approval_columns";

pub struct Approval {
    pub ts: String,
    pub by: String,
    pub quote: String,
    pub covers: String,
    pub not: String,
    pub withdrawn: bool,
    pub changed: Vec<String>,
    pub other: Option<String>,
}

impl Approval {
    /// Returns whether the person's yes still holds: it is theirs, not of `other`, it was not taken back and what it approved is the same.
    pub fn holds(&self) -> bool {
        self.other.is_none() && !self.withdrawn && self.changed.is_empty()
    }
}

/// Returns what an approval of a card is about: its title, its brief and the text of its checklist items, without their ticks.
fn basis(card: &Map<String, Value>, md: &str) -> Value {
    let field = |k: &str| card.get(k).cloned().unwrap_or(Value::Null);
    json!({"title": field("title"), "brief": field("brief"), "items": checklist(md).into_iter().map(|i| i.2).collect::<Vec<_>>()})
}

/// Returns what differs between the basis `was` of an approval and the one of now, in words: `title changed`, `brief changed`, `<n> item(s) added` and `<n> item(s) removed`; an item whose words changed counts in both.
fn changed(was: &Value, now: &Value) -> Vec<String> {
    let mut out: Vec<String> = ["title", "brief"].iter().filter(|k| was[**k] != now[**k]).map(|k| format!("{k} changed")).collect();
    let list = |v: &Value| v["items"].as_array().cloned().unwrap_or_default();
    let (a, b) = (list(was), list(now));
    let only = |x: &[Value], y: &[Value]| x.iter().filter(|i| !y.contains(i)).count();
    for (n, what) in [(only(&b, &a), "added"), (only(&a, &b), "removed")] {
        if n > 0 {
            out.push(format!("{n} item(s) {what}"));
        }
    }
    out
}

/// Returns the last word of the person `me` on a card with fields `card`, text `md` and events `evs` (see `Board::events`): the newest event of theirs that carries `approval` (see `Board::approve`); when they have none, the newest of someone else, whose name comes in `other`; None without any. With no `me`, every one is of the person.
pub fn last(evs: &[Map<String, Value>], card: &Map<String, Value>, md: &str, me: Option<&str>) -> Option<Approval> {
    let given = || evs.iter().rev().filter(|e| e.get("approval").is_some_and(Value::is_object));
    let e = given().find(|e| other(e, me).is_none()).or_else(|| given().next())?;
    let a = &e["approval"];
    let s = |v: Option<&Value>| v.and_then(Value::as_str).unwrap_or("").to_string();
    let withdrawn = a["withdrawn"] == json!(true);
    Some(Approval {
        ts: s(e.get("ts")),
        by: s(e.get("by")),
        quote: s(a.get("quote")),
        covers: s(a.get("covers")),
        not: s(a.get("not")),
        withdrawn,
        changed: if withdrawn { Vec::new() } else { changed(&a["of"], &basis(card, md)) },
        other: other(e, me),
    })
}

/// Returns the columns of a board whose cards are only candidates until the person approves them (see `set_gate`).
pub fn gates(meta: &Map<String, Value>) -> Vec<String> {
    meta.get(GATES).and_then(Value::as_array).into_iter().flatten().filter_map(|v| v.as_str().map(str::to_string)).collect()
}

/// Makes the cards of column `key` of board `b` candidates until the person approves them (`on`), so `next` does not offer them, or clears that; stored in the board metadata beside the columns and logged as a `columns` board event, in one transaction. Writes nothing when it already is that way. Fails with `unknown column <repr>; columns: <keys>`.
pub fn set_gate(db: &mut Db, b: &mut Board, key: &str, on: bool, by: &str) -> Result<()> {
    let by = check_by(by)?;
    let home = db.home.clone();
    db.write(|ctx| {
        *b = Board::open(ctx.tx, &home, &b.id)?;
        let ls = b.lanes();
        lanes::find(&ls, key)?;
        let mut keys = gates(&b.meta);
        if keys.iter().any(|k| k == key) == on {
            return Ok(());
        }
        keys.retain(|k| k != key);
        if on {
            keys.push(key.to_string());
        }
        let (meta, _) = crate::store::board::edit_meta(ctx, &b.id, |m| Ok(if keys.is_empty() { m.remove(GATES) } else { m.insert(GATES.into(), json!(keys)) }))?;
        let mut payload = Map::new();
        payload.insert("key".into(), json!(key));
        payload.insert("lanes".into(), lanes::to_meta(&ls));
        payload.insert(GATES.into(), json!(keys));
        append_board_event(ctx, &b.id, "columns", payload, &by)?;
        b.meta = meta;
        Ok(())
    })
}

impl Board {
    /// Records that the person approved card `cid`: a `note` event whose text is their words `quote`, what the yes `covers` and what it does `not`, and which carries them as `approval` with what the card was then (see `basis`), so a later change shows. With `withdrawn`, records that they took it back. Fails with `quote what the person said` for a blank quote and with `say what the approval covers` for a blank `covers` on an approval.
    pub fn approve(&self, db: &mut Db, cid: &str, quote: &str, covers: &str, not: &str, withdrawn: bool, by: &str) -> Result<()> {
        let by = check_by(by)?;
        let (quote, covers, not) = (quote.trim(), covers.trim(), not.trim());
        if quote.is_empty() {
            return Err(BoardError::Usage("quote what the person said: only they approve".into()));
        }
        if covers.is_empty() && !withdrawn {
            return Err(BoardError::Usage("say what the approval covers: --covers \"...\"".into()));
        }
        let mut note = format!("{}: \"{quote}\"", if withdrawn { "Approval taken back by the person" } else { "Approved by the person" });
        for (k, v) in [("covers", covers), ("does not cover", not)] {
            if !v.is_empty() {
                note.push_str(&format!(" · {k}: {v}"));
            }
        }
        db.write(|ctx| {
            let (card, md, _) = self.read_card(&ctx.tx, cid)?;
            let a = if withdrawn { json!({"quote": quote, "withdrawn": true}) } else { json!({"quote": quote, "covers": covers, "not": not, "of": basis(&card, &md)}) };
            self.append_event(ctx, cid, &by, "note", None, Some(&note), vec![("approval", a)], None)?;
            Ok(())
        })
    }

    /// Returns the last word of the person on card `cid` (see `last`).
    pub fn approval(&self, conn: &Connection, cid: &str) -> Result<Option<Approval>> {
        let (card, md, _) = self.read_card(conn, cid)?;
        Ok(last(&self.events(conn, cid)?, &card, &md, me(conn).as_deref()))
    }

    /// Returns whether an approval that holds covers card `cid`: its own last word or, when it has none of the person, that of the nearest card above it that has one.
    pub fn approved(&self, conn: &Connection, cid: &str) -> Result<bool> {
        let mut at = cid.to_string();
        let mut seen = Vec::new();
        while !seen.contains(&at) {
            let Ok((card, _, _)) = self.read_card(conn, &at) else { return Ok(false) };
            if let Some(a) = self.approval(conn, &at)?.filter(|a| a.other.is_none()) {
                return Ok(a.holds());
            }
            seen.push(at);
            let Some(up) = card.get("parent").and_then(Value::as_str) else { return Ok(false) };
            at = up.to_string();
        }
        Ok(false)
    }

    /// Adds `candidate` to the views of the cards in a column whose cards wait for the person's approval (see `set_gate`) and that have none that holds.
    pub fn mark_candidates(&self, conn: &Connection, views: &mut [Map<String, Value>]) -> Result<()> {
        let keys = gates(&self.meta);
        for v in views.iter_mut().filter(|v| v.get("column").and_then(Value::as_str).is_some_and(|c| keys.iter().any(|k| k == c))) {
            let id = v.get("id").and_then(Value::as_str).unwrap_or_default().to_string();
            if !self.approved(conn, &id)? {
                v.insert("candidate".into(), json!(true));
            }
        }
        Ok(())
    }

    /// Returns (card id, title, last word, see `last`) of every card of the board, not archived, on which someone approved something or took it back, the newest first.
    pub fn approvals(&self, conn: &Connection) -> Result<Vec<(String, String, Approval)>> {
        let mut st = conn.prepare("SELECT DISTINCT card FROM events WHERE board = ?1 AND kind = 'note' AND json_extract(line, '$.approval') IS NOT NULL").map_err(sql_err)?;
        let ids: Vec<String> = st.query_map([&self.id], |r| r.get(0)).map_err(sql_err)?.filter_map(|r| r.ok()).collect();
        let mut out = Vec::new();
        for id in ids {
            let Ok((card, md, _)) = self.read_card(conn, &id) else { continue };
            if card.get("archived") == Some(&json!(true)) {
                continue;
            }
            if let Some(a) = last(&self.events(conn, &id)?, &card, &md, me(conn).as_deref()) {
                out.push((id, card.get("title").and_then(Value::as_str).unwrap_or("").to_string(), a));
            }
        }
        out.sort_by(|a, b| b.2.ts.cmp(&a.2.ts));
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_approval_holds_until_what_it_approved_changes_and_only_then_next_offers_a_candidate() {
        let t = tempfile::tempdir().unwrap();
        let mut db = Db::open_rw(t.path()).unwrap();
        let mut b = Board::init(&mut db, "p", "P", &[], None, t.path()).unwrap();
        for (id, parent) in [("1", Value::Null), ("2", json!("1"))] {
            b.add(&mut db, id, id, json!({"parent": parent}).as_object().unwrap().clone(), Some("- [ ] a\n".into()), "ana", None).unwrap();
        }
        let ready = |b: &Board, db: &Db| b.ready(&db.conn, Some("ana"), t.path()).unwrap().cards.len();
        assert_eq!(ready(&b, &db), 1);
        set_gate(&mut db, &mut b, "todo", true, "ana").unwrap();
        assert_eq!((ready(&b, &db), &b.view(&db.conn, "2").unwrap()["candidate"]), (0, &json!(true)));
        assert!(b.approve(&mut db, "1", " ", "all", "", false, "ana").is_err());
        b.approve(&mut db, "1", "go", "all of it", "publishing", false, "ana").unwrap();
        assert_eq!(ready(&b, &db), 1, "the yes to the package covers its subcards");
        b.check(&mut db, "1", 1, true, "ana", None, None).unwrap();
        assert!(b.approval(&db.conn, "1").unwrap().unwrap().holds(), "a tick changes nothing");
        b.add_items(&mut db, "1", &["b".into()], "ana", None).unwrap();
        assert_eq!(b.approval(&db.conn, "1").unwrap().unwrap().changed, ["1 item(s) added"]);
        assert_eq!(ready(&b, &db), 0);
        b.approve(&mut db, "1", "yes, with b", "all", "", false, "ana").unwrap();
        assert_eq!(ready(&b, &db), 1);
        b.approve(&mut db, "1", "wait", "", "", true, "ana").unwrap();
        assert_eq!((ready(&b, &db), b.approvals(&db.conn).unwrap().len()), (0, 1));
        set_gate(&mut db, &mut b, "todo", false, "ana").unwrap();
        assert!(ready(&b, &db) == 1 && !b.meta.contains_key(GATES));
    }

    #[test]
    fn only_the_yes_of_the_person_here_opens_the_gate_and_the_one_of_another_member_says_whose_it_is() {
        let t = tempfile::tempdir().unwrap();
        let mut db = Db::open_rw(t.path()).unwrap();
        crate::store::owner::set(&mut db, "Ana").unwrap();
        let mut b = Board::init(&mut db, "p", "P", &[], None, t.path()).unwrap();
        for (id, parent) in [("1", Value::Null), ("2", json!("1"))] {
            b.add(&mut db, id, id, json!({"parent": parent}).as_object().unwrap().clone(), None, "ana", None).unwrap();
        }
        set_gate(&mut db, &mut b, "todo", true, "ana").unwrap();
        let yes = |db: &mut Db, cid: &str, from: Option<&str>, withdrawn: bool| {
            b.approve(db, cid, "go\n- now", "all", "", withdrawn, "human").unwrap();
            db.conn.execute("UPDATE events SET actor = ?1 WHERE seq = (SELECT max(seq) FROM events)", [from]).unwrap();
        };
        let line = |db: &Db, cid: &str| crate::cli::screen::approval_line(&b.approval(&db.conn, cid).unwrap().unwrap());
        let open = |db: &Db| b.approved(&db.conn, "2").unwrap();
        for (from, name) in [("@bia", "bia"), ("@Ana", "@Ana"), ("@", "?")] {
            yes(&mut db, "2", Some(from), false);
            assert!(!open(&db) && line(&db, "2").starts_with(&format!("approved by {name}, not by the person here · ")), "{}", line(&db, "2"));
        }
        let told = b.events(&db.conn, "2").unwrap();
        assert!(told[1]["note"].as_str().unwrap().starts_with("Approved by bia: "));
        yes(&mut db, "1", None, false);
        assert!(open(&db), "the yes of the person to the package holds under the one of another member");
        yes(&mut db, "1", Some("@bia"), true);
        db.conn.execute("INSERT INTO events (board, card, ts, by_, kind, line, actor) VALUES ('p', '2', '2099-01-01T00:00:00+00:00', 'sync', 'note', ?1, '@bia')", [json!({"ts": "2099-01-01T00:00:00+00:00", "by": "sync", "kind": "note", "approval": {"quote": "no", "withdrawn": true}}).to_string()]).unwrap();
        assert!(open(&db) && line(&db, "1").starts_with("approved by the person · ") && line(&db, "1").ends_with("\"go - now\" · covers: all\n"), "nobody takes back the yes of another");
    }
}
