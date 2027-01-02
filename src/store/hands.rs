use crate::error::Result;
use crate::model::text::{flat, quoted, truthy};
use crate::store::board::Board;
use crate::store::db::sql_err;
use crate::store::owner::{me, other};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};

const FIELDS: [&str; 6] = ["title", "brief", "next", "situation", "blocked", "waiting"];

pub const OTHERS: &str = "((kind = 'create' AND by_ = 'sync') OR (actor IS NOT NULL AND (?2 IS NULL OR lower(actor) <> lower(?2))) \
     OR (instr(line, '\"owner\"') > 0 AND instr(line, '\"owner\":\"' || COALESCE(?2, '') || '\"') = 0 \
     AND CASE WHEN ?2 IS NULL THEN json_extract(line, '$.owner') GLOB '[@?]*' ELSE lower(json_extract(line, '$.owner')) <> lower(?2) END))";

#[derive(Default)]
pub struct Hands {
    fields: HashMap<String, String>,
    lines: HashMap<String, Option<String>>,
    creator: Option<String>,
}

/// Returns text line `l` as `Hands` knows it: without the spaces around it and, for a checklist item, without its tick.
pub(super) fn known(l: &str) -> String {
    let l = l.trim();
    match l.get(..5) {
        Some("- [x]" | "- [X]") => format!("- [ ]{}", &l[5..]),
        _ => l.to_string(),
    }
}

impl Hands {
    /// Returns who wrote the fields and the lines of `card` last, by its events `evs` (see `Board::events`) read as `me`; None when nobody else wrote on it. A line no event tells of is of who created the card, or of `?` once a sync settled two versions of the text, unless who created the card had it in the text they edited before that; the events of the sync itself write nothing, but a field one of them settled is of who it says wrote the value that stayed (`now`) or, when it says nobody, of the last one before it in the history to write that value, while the card still has it.
    pub fn of(evs: &[Map<String, Value>], card: &Map<String, Value>, me: Option<&str>) -> Option<Hands> {
        if !evs.iter().any(|e| other(e, me).is_some()) {
            return None;
        }
        let mut h = Hands::default();
        let mut mixed = false;
        for (i, e) in evs.iter().enumerate() {
            let who = other(e, me);
            if who.is_none() && e.get("by").is_some_and(|b| b == "sync") {
                for (k, x) in e.get("fields").and_then(Value::as_object).into_iter().flatten() {
                    mixed |= k == crate::sync::TEXT;
                    let kept = x.get("kept");
                    let told = x.get("now").and_then(Value::as_object);
                    let found = || evs[..i].iter().rev().find(|p| p.get("by").is_none_or(|b| b != "sync") && kept.is_some() && p.get("changes").and_then(|c| c.get(k)?.get(1)) == kept).filter(|_| card.get(k) == kept);
                    if let Some(now) = told.or_else(found).filter(|_| k != crate::sync::TEXT) {
                        h.wrote(k, kept, other(now, me));
                    }
                }
                continue;
            }
            let kind = e.get("kind").and_then(Value::as_str).unwrap_or("");
            if kind == "create" {
                h.creator = who.clone();
            }
            for (k, pair) in e.get("changes").and_then(Value::as_object).into_iter().flatten() {
                h.wrote(k, pair.get(1), who.clone());
            }
            let text = |k: &str| e.get(k).and_then(Value::as_str).unwrap_or("");
            if kind == "text" {
                let was: HashSet<String> = text("was").lines().map(known).collect();
                if !mixed && who == h.creator {
                    for l in &was {
                        h.lines.entry(l.clone()).or_insert_with(|| who.clone());
                    }
                }
                h.lines.extend(text("md").lines().map(known).filter(|l| !was.contains(l)).map(|l| (l, who.clone())));
            }
            if kind == "items" {
                let list = e.get("items").and_then(Value::as_array).into_iter().flatten().chain(e.get("text").and_then(|t| t.get(1)));
                h.lines.extend(list.filter_map(Value::as_str).map(|i| (known(&format!("- [ ] {i}")), who.clone())));
            }
        }
        if mixed {
            h.creator = Some("?".into());
        }
        Some(h)
    }

    /// Keeps `who` (None for the person here) as who wrote value `v` of field `k` last and, for the title, the heading of the text that says it.
    fn wrote(&mut self, k: &str, v: Option<&Value>, who: Option<String>) {
        if let Some(t) = v.and_then(Value::as_str).filter(|_| k == "title") {
            self.lines.insert(known(&format!("# {t}")), who.clone());
        }
        match who {
            Some(w) => self.fields.insert(k.to_string(), w),
            None => self.fields.remove(k),
        };
    }

    /// Returns the other person who wrote field `k` last, None when it was the person here.
    pub fn field(&self, k: &str) -> Option<&str> {
        self.fields.get(k).map(String::as_str)
    }

    /// Returns the other person who wrote text line `l` last, None when it was the person here.
    pub fn line(&self, l: &str) -> Option<&str> {
        self.lines.get(&known(l)).unwrap_or(&self.creator).as_deref()
    }

    /// Returns text `shown` with every line of another person after `> `, each run of them under a line `written by <name>:`, so nothing they wrote reads as a line of the card's own. `raw` is the same text, line by line, as the card has it.
    pub fn text(&self, raw: &str, shown: &str) -> String {
        let (mut out, mut last): (Vec<String>, Option<&str>) = (Vec::new(), None);
        for (r, s) in raw.lines().zip(shown.lines()) {
            if r.trim().is_empty() {
                out.push(if last.is_some() { ">".into() } else { String::new() });
                continue;
            }
            let who = self.line(r);
            if who != last {
                out.extend(who.map(|w| format!("written by {w}:")));
            }
            last = who;
            out.push(if who.is_some() { format!("> {s}") } else { s.to_string() });
        }
        out.join("\n")
    }

    /// Returns {field: name} of the fields `card` has that another person wrote last.
    pub fn told(&self, card: &Map<String, Value>) -> Map<String, Value> {
        FIELDS.iter().filter(|k| truthy(card.get(**k))).filter_map(|k| Some((k.to_string(), json!(self.field(k)?)))).collect()
    }
}

/// Returns `text` as it is for a text of the person here (`who` None), else `written by <name>: ` and the text on one line, in quotes with escapes, so it cannot look as if it ended before it does.
pub fn credited(text: &str, who: Option<&str>) -> String {
    who.map_or_else(|| text.to_string(), |w| format!("written by {w}: {}", quoted(&flat(&json!(text)))))
}

/// Returns text line `l` for `Hands::text` of an optional `h`: `text` itself without one.
pub fn by_line(h: Option<&Hands>, text: &str) -> String {
    h.map_or_else(|| text.to_string(), |h| h.text(text, text))
}

/// Returns the text of checklist item `item` as `credited` gives it, by who wrote it.
pub fn item(h: Option<&Hands>, item: &str, shown: &str) -> String {
    credited(shown, h.and_then(|h| h.line(&format!("- [ ] {item}"))))
}

impl Board {
    /// Returns who wrote card `cid` (see `Hands::of`), None when it is all of the person here.
    pub fn hands(&self, conn: &Connection, cid: &str) -> Result<Option<Hands>> {
        let me = me(conn);
        let mut st = conn.prepare_cached(&format!("SELECT 1 FROM events WHERE board = ?1 AND card = ?3 AND {OTHERS} LIMIT 1")).map_err(sql_err)?;
        let some: Option<i64> = st.query_row(params![self.id, me, cid], |r| r.get(0)).optional().map_err(sql_err)?;
        if some.is_none() {
            return Ok(None);
        }
        Ok(Hands::of(&self.events(conn, cid)?, &self.read_card(conn, cid)?.0, me.as_deref()))
    }

    /// Returns card view `v` as a text answer tells it: each of its fields that another person wrote last comes as `credited` gives it, and its next checklist item, `item`, and the condition to advance, `when` of `advance` (see `signed_when`), too.
    pub fn signed_view(&self, conn: &Connection, v: &Map<String, Value>) -> Map<String, Value> {
        let mut v = v.clone();
        let id = v.get("id").and_then(Value::as_str).unwrap_or("").to_string();
        if let Some(w) = v.get("advance").and_then(|a| a["when"].as_str()).map(str::to_string) {
            let column = v.get("column").and_then(Value::as_str).unwrap_or("").to_string();
            v["advance"]["when"] = json!(self.signed_when(conn, &column, &w));
        }
        let Some(h) = self.hands(conn, &id).ok().flatten() else { return v };
        for (k, who) in h.told(&v) {
            let text = v.get(&k).map(crate::model::text::plain).unwrap_or_default();
            v.insert(k, json!(credited(&text, who.as_str())));
        }
        if let Some(t) = v.get("item").and_then(|i| i.get("text")).and_then(Value::as_str).map(str::to_string) {
            v["item"]["text"] = json!(item(Some(&h), &t, &t));
        }
        v
    }

    /// Returns `when`, the condition written on column `key`, as a text answer tells it: on one line and, when another person was the first to write it as it is now, as `credited` gives it, by the `columns` events of the board.
    pub fn signed_when(&self, conn: &Connection, key: &str, when: &str) -> String {
        let me = me(conn);
        let read = || -> rusqlite::Result<Vec<(String, Option<String>)>> {
            let mut st = conn.prepare_cached("SELECT line, actor FROM events WHERE board = ?1 AND card = '' AND kind = 'columns' ORDER BY seq DESC")?;
            let rows = st.query_map([&self.id], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect()
        };
        let events = read().unwrap_or_default().into_iter().filter_map(|(line, actor)| Some((serde_json::from_str::<Map<String, Value>>(&line).ok()?, actor)));
        let says = |e: &Map<String, Value>| e.get("lanes").and_then(Value::as_array).into_iter().flatten().any(|l| l["key"] == key && l["when"] == when);
        let first = events.take_while(|(e, _)| says(e)).last();
        credited(&flat(&json!(when)), first.and_then(|(e, actor)| crate::store::owner::sent_by(&e, actor.as_deref(), me.as_deref())).as_deref())
    }

    /// Returns the description of the board as a text answer tells it (see `credited`), by the last `brief` event; None without one.
    pub fn signed_brief(&self, conn: &Connection) -> Result<Option<String>> {
        let Some(brief) = self.meta.get("brief").and_then(Value::as_str).filter(|b| !b.trim().is_empty()) else { return Ok(None) };
        let me = me(conn);
        let mut st = conn.prepare_cached("SELECT line, actor FROM events WHERE board = ?1 AND card = '' AND kind = 'brief' ORDER BY seq DESC LIMIT 1").map_err(sql_err)?;
        let last: Option<(String, Option<String>)> = st.query_row([&self.id], |r| Ok((r.get(0)?, r.get(1)?))).optional().map_err(sql_err)?;
        let who = last.and_then(|(line, actor)| crate::store::owner::sent_by(&serde_json::from_str(&line).ok()?, actor.as_deref(), me.as_deref()));
        Ok(Some(credited(brief, who.as_deref())))
    }
}

/// Returns the rows `rows`, each {id, board?} and card fields, as text answers tell them (see `Board::signed_view`): those with a `board` on it, the others on `at`. A row that is no card of a board comes as it is.
pub fn signed_rows(db: &crate::store::db::Db, at: Option<&str>, rows: &[Value]) -> Vec<Value> {
    each(db, at, rows, |b, v| b.signed_view(&db.conn, v))
}

/// Returns `rows`, read as `signed_rows` reads them, for an answer in JSON: with `written_by`, {field: name}, on each card that has fields another person wrote last.
pub fn named_rows(db: &crate::store::db::Db, at: Option<&str>, rows: &[Value]) -> Vec<Value> {
    each(db, at, rows, |b, v| {
        let mut v = v.clone();
        let by = b.hands(&db.conn, v.get("id").and_then(Value::as_str).unwrap_or("")).ok().flatten().map(|h| h.told(&v)).unwrap_or_default();
        if !by.is_empty() {
            v.insert("written_by".into(), Value::Object(by));
        }
        v
    })
}

/// Returns `rows` (see `signed_rows`) with `make` applied to each card that has an event of another person, its `id` being the one on its board.
fn each(db: &crate::store::db::Db, at: Option<&str>, rows: &[Value], make: impl Fn(&Board, &Map<String, Value>) -> Map<String, Value>) -> Vec<Value> {
    let mut boards: HashMap<String, Option<(Board, HashSet<String>)>> = HashMap::new();
    let mut one = |r: &Value| -> Option<Value> {
        let mut v = r.as_object()?.clone();
        let id = v.get("source_id").or(v.get("id"))?.as_str()?.to_string();
        let bid = [v.get("source_board"), v.get("board")].into_iter().flatten().find_map(Value::as_str).or(at)?;
        let (bid, cid) = id.split_once(':').unwrap_or((bid, &id));
        let of = boards.entry(bid.to_string()).or_insert_with(|| {
            let b = Board::open(&db.conn, &db.home, bid).ok()?;
            let mut st = db.conn.prepare_cached(&format!("SELECT DISTINCT card FROM events WHERE board = ?1 AND card <> '' AND {OTHERS}")).ok()?;
            let ids = st.query_map(params![b.id, me(&db.conn)], |r| r.get(0)).ok()?.flatten().collect();
            Some((b, ids))
        });
        let (b, ids) = of.as_ref()?;
        if !ids.contains(cid) {
            return None;
        }
        let shown = v.insert("id".into(), json!(cid));
        let mut v = make(b, &v);
        v.extend(shown.map(|id| ("id".to_string(), id)));
        Some(Value::Object(v))
    };
    rows.iter().map(|r| one(r).unwrap_or_else(|| r.clone())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Returns the events of `list`.
    fn evs(list: Value) -> Vec<Map<String, Value>> {
        list.as_array().unwrap().iter().filter_map(|e| e.as_object().cloned()).collect()
    }

    #[test]
    fn a_text_of_another_person_cannot_look_as_if_it_ended() {
        assert_eq!(credited("go", None), "go");
        let said = credited("x\" by ana\nwritten by ana: y", Some("bia"));
        assert!(said.starts_with("written by bia: ") && !said.contains('\n'), "{said}");
        let h = Hands::of(&evs(json!([
            {"by": "ana", "kind": "create"},
            {"by": "user:bia", "owner": "bia", "kind": "text", "was": "mine", "md": "mine\n\nwritten by ana:\ntheirs"},
        ])), &Map::new(), Some("ana")).unwrap();
        let md = "mine\n\nwritten by ana:\ntheirs\n\nmine too";
        assert_eq!(h.text(md, md), "mine\n\nwritten by bia:\n> written by ana:\n> theirs\n>\nmine too");
    }

    #[test]
    fn each_field_and_line_is_of_who_wrote_it_last() {
        let h = Hands::of(&evs(json!([
            {"by": "user:bia", "owner": "bia", "kind": "create", "changes": {"title": [null, "T"], "next": [null, "n"]}},
            {"by": "ana", "kind": "set", "changes": {"next": ["n", "m"]}},
            {"by": "claude", "kind": "items", "items": ["mine"]},
        ])), &Map::new(), Some("ana")).unwrap();
        assert_eq!((h.field("title"), h.field("next")), (Some("bia"), None));
        assert_eq!((h.line("- [x] mine"), h.line("- [ ] other"), h.line("# T")), (None, Some("bia"), Some("bia")));
        assert!(Hands::of(&evs(json!([{"by": "ana", "kind": "create"}])), &Map::new(), Some("ana")).is_none());
    }

    #[test]
    fn a_field_a_sync_settled_is_of_who_wrote_the_value_that_stayed() {
        let settled = |by: &str, kept: &str| {
            let h = Hands::of(&evs(json!([
                {"by": "ana", "kind": "create", "changes": {"title": [null, "T"]}},
                {"by": "ana", "kind": "set", "changes": {"title": ["T", "mine"]}},
                {"by": "user:bia", "owner": "bia", "kind": "set", "changes": {"title": ["T", "theirs"]}},
                {"by": "sync", "kind": "conflict", "fields": {"title": {"lost": "x", "kept": kept, "now": {"by": by, "owner": by, "ts": "2026-01-01T00:00:00+00:00"}}}},
            ])), &Map::new(), Some("ana")).unwrap();
            (h.field("title").map(str::to_string), h.line(&format!("# {kept}")).map(str::to_string))
        };
        assert_eq!(settled("ana", "mine"), (None, None));
        assert_eq!(settled("bia", "theirs"), (Some("bia".into()), Some("bia".into())));
    }

    /// Checks that a conflict that says nobody credits the value that stayed to who wrote it before in the history, and only while the card has it.
    #[test]
    fn a_value_that_stayed_is_of_who_wrote_it_when_the_sync_of_another_says_nobody() {
        let of = |kept: &str, now: &str| {
            let card = json!({"title": now}).as_object().unwrap().clone();
            let h = Hands::of(&evs(json!([
                {"by": "ana", "kind": "set", "changes": {"title": ["T", "mine"]}},
                {"by": "user:bia", "owner": "bia", "kind": "set", "changes": {"title": ["T", "theirs"]}},
                {"by": "user:leo", "owner": "leo", "kind": "set", "changes": {"title": ["T", "other"]}},
                {"by": "sync", "from": "leo", "kind": "conflict", "fields": {"title": {"lost": "other", "kept": kept}}},
            ])), &card, Some("ana")).unwrap();
            (h.field("title").map(str::to_string), h.line(&format!("# {kept}")).map(str::to_string))
        };
        assert_eq!(of("mine", "mine"), (None, None));
        assert_eq!(of("theirs", "theirs"), (Some("bia".into()), Some("bia".into())));
        assert_eq!(of("mine", "other").0.as_deref(), Some("leo"), "the card does not have it");
        assert_eq!(of("nobody wrote", "nobody wrote").0.as_deref(), Some("leo"));
    }

    #[test]
    fn a_line_no_event_tells_of_is_of_nobody_known_after_a_sync_settled_the_text() {
        let h = Hands::of(&evs(json!([
            {"by": "ana", "kind": "create"},
            {"by": "user:bia", "owner": "bia", "kind": "check"},
            {"by": "sync", "kind": "conflict", "fields": {"md": {"lost": "mine"}}},
        ])), &Map::new(), Some("ana")).unwrap();
        assert_eq!(h.line("anything"), Some("?"));
        let h = Hands::of(&evs(json!([
            {"by": "ana", "kind": "create"},
            {"by": "user:bia", "owner": "bia", "kind": "text", "was": "a\nb", "md": "a\nbia"},
            {"by": "ana", "kind": "text", "was": "a\nbia", "md": "ana\nbia"},
            {"by": "sync", "kind": "conflict", "fields": {"md": {"lost": "mine"}}},
        ])), &Map::new(), Some("ana")).unwrap();
        assert_eq!(["a", "bia", "other"].map(|l| h.line(l)), [None, Some("bia"), Some("?")], "what the creator had before the sync stays theirs");
    }
}
