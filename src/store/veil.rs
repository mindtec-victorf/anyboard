use crate::error::Result;
use crate::model::text::json_text;
use crate::store::db::sql_err;
use rusqlite::Connection;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};

/// Which boards a reader may know of: None for the owner of the data root, who knows them all.
#[derive(Clone, Default)]
pub struct Veil(Option<HashSet<String>>);

impl Veil {
    /// Returns the veil of a reader that may open only the boards `only`.
    pub fn of(only: Option<&[String]>) -> Veil {
        Veil(only.map(|o| o.iter().cloned().collect()))
    }

    /// Returns the veil `conn` reads under (see `lay`).
    pub fn read(conn: &Connection) -> Veil {
        let ids = conn.prepare_cached("SELECT id FROM temp.opens").and_then(|mut st| st.query_map([], |r| r.get(0))?.collect());
        Veil(ids.ok())
    }

    /// Makes everything read through `conn` come under this veil; one that hides nothing leaves it as it is.
    pub fn lay(&self, conn: &Connection) -> Result<()> {
        let Some(ids) = &self.0 else { return Ok(()) };
        conn.execute_batch("DROP TABLE IF EXISTS temp.opens; CREATE TEMP TABLE opens (id TEXT PRIMARY KEY)").map_err(sql_err)?;
        ids.iter().try_for_each(|id| conn.execute("INSERT INTO temp.opens (id) VALUES (?1)", [id]).map(|_| ()).map_err(sql_err))
    }

    /// Returns whether the veil may hide something.
    pub fn on(&self) -> bool {
        self.0.is_some()
    }

    /// Returns whether `r` (`<board>:<card>`) names a card of a board that is hidden.
    fn hides(&self, r: &Value) -> bool {
        let board = r.as_str().and_then(|r| r.split_once(':')).map(|(b, _)| b);
        self.0.as_ref().zip(board).is_some_and(|(o, b)| !o.contains(b))
    }

    /// Returns whether address `url` is the page of a board that is hidden, or of one of its cards.
    fn hides_url(&self, url: &Value) -> bool {
        let board = url.as_str().and_then(|u| u.split_once("#/b/")).and_then(|(_, r)| r.split(['/', '?']).next());
        self.0.as_ref().zip(board).is_some_and(|(o, b)| !o.contains(b))
    }

    /// Takes out of value `v` of card field `key` what names a hidden board; returns whether there was any.
    fn value(&self, key: &str, v: &mut Value) -> bool {
        match key {
            "related" => v.as_array_mut().is_some_and(|l| {
                let n = l.len();
                l.retain(|r| !self.hides(r));
                l.len() < n
            }),
            "url" if self.hides_url(v) => {
                *v = Value::Null;
                true
            }
            _ => false,
        }
    }

    /// Takes the hidden boards out of the fields of `card`: they leave `related`, and a `url` that opens one goes away. Returns the fields that had any.
    pub fn card(&self, card: &mut Map<String, Value>) -> Vec<&'static str> {
        if !self.on() {
            return Vec::new();
        }
        let had: Vec<&str> = ["related", "url"].into_iter().filter(|k| card.get_mut(*k).is_some_and(|v| self.value(k, v))).collect();
        for k in &had {
            if card[*k].is_null() || card[*k].as_array().is_some_and(Vec::is_empty) {
                card.remove(*k);
            }
        }
        had
    }

    /// Takes the hidden boards out of event `ev`: out of the values of `related` and `url` it changed or left out, and out of the note of a card that moved to or from one. Returns whether there was any.
    pub fn event(&self, ev: &mut Map<String, Value>) -> bool {
        if !self.on() {
            return false;
        }
        let mut had = false;
        for key in ["related", "url"] {
            for v in ev.get_mut("changes").and_then(|c| c.get_mut(key)?.as_array_mut()).into_iter().flatten() {
                had |= self.value(key, v);
            }
            for v in ev.get_mut("fields").and_then(|f| f.get_mut(key)?.as_object_mut()).into_iter().flat_map(|f| f.iter_mut()).map(|(_, v)| v) {
                had |= self.value(key, v);
            }
        }
        let note = ev.get("note").and_then(Value::as_str).unwrap_or_default();
        let place = ["moved to ", "moved from "].into_iter().find_map(|w| Some((w, note.strip_prefix(w)?.split_once('/')?.0)));
        if let Some((w, _)) = place.filter(|(_, b)| self.0.as_ref().is_some_and(|o| !b.contains(' ') && !o.contains(*b))) {
            ev.insert("note".into(), json!(format!("{w}another board")));
            had = true;
        }
        had
    }

    /// Returns history line `line` without the hidden boards (see `event`), None when it names none.
    pub fn line(&self, line: &str) -> Option<String> {
        if !self.on() || !["\"related\"", "\"url\"", "\"moved "].iter().any(|k| line.contains(k)) {
            return None;
        }
        let mut ev = serde_json::from_str::<Map<String, Value>>(line).ok()?;
        self.event(&mut ev).then(|| json_text(&Value::Object(ev)))
    }

    /// Returns `list`, the `related` list a reader under this veil wrote, with the links of `stored`, the one the card has, that the reader could not see.
    pub fn whole(&self, list: &Value, stored: Option<&Value>) -> Value {
        let hidden: Vec<Value> = stored.and_then(Value::as_array).into_iter().flatten().filter(|r| self.hides(r)).cloned().collect();
        if hidden.is_empty() {
            return list.clone();
        }
        let mut out: Vec<Value> = list.as_array().into_iter().flatten().filter(|r| !hidden.contains(r)).cloned().collect();
        out.extend(hidden);
        Value::Array(out)
    }

    /// Returns the history lines `lines`, sent by a reader under this veil, as the history of a card with fields `stored` keeps them: one that is in `known`, the lines it has, comes as it is there, even when the reader got it without what is hidden and the Cloud signed it again as theirs, and a new one that changes `related` has the links the reader could not see in both lists.
    pub fn lines(&self, lines: Vec<Value>, known: &HashSet<String>, stored: Option<&Map<String, Value>>) -> Vec<Value> {
        if !self.on() {
            return lines;
        }
        let seen: HashMap<String, &String> = known.iter().filter_map(|l| Some((unsigned(&self.line(l)?)?, l))).collect();
        let related = stored.and_then(|c| c.get("related"));
        let told = |l: &str| {
            let mut ev = serde_json::from_str::<Map<String, Value>>(l).ok()?;
            let pair = ev.get_mut("changes")?.get_mut("related")?.as_array_mut()?;
            pair.iter_mut().for_each(|v| *v = self.whole(v, related));
            Some(json_text(&Value::Object(ev))).filter(|new| self.line(new).as_deref() == Some(l))
        };
        let one = |v: Value| match v.as_str().filter(|l| !known.contains(*l)) {
            Some(l) => unsigned(l).and_then(|l| seen.get(&l)).map(|l| l.to_string()).or_else(|| told(l)).map_or(v.clone(), Value::String),
            None => v,
        };
        lines.into_iter().map(one).collect()
    }
}

/// Returns event `line` without who signed it, None when it is not a JSON object.
fn unsigned(line: &str) -> Option<String> {
    let mut ev = serde_json::from_str::<Map<String, Value>>(line).ok()?;
    ev.retain(|k, _| k != "by" && k != "owner");
    Some(json_text(&Value::Object(ev)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(v: Value) -> Map<String, Value> {
        v.as_object().cloned().unwrap()
    }

    #[test]
    fn a_guest_never_reads_a_board_that_is_hidden() {
        let veil = Veil::of(Some(&["obra".to_string()]));
        let mut card = map(json!({"id": "1", "related": ["obra:2", "segredo:9"], "url": "#/b/segredo/c/9"}));
        assert_eq!(veil.card(&mut card), ["related", "url"]);
        assert_eq!(Value::Object(card), json!({"id": "1", "related": ["obra:2"]}));
        for ev in [json!({"kind": "set", "changes": {"related": [null, ["segredo:9"]]}}), json!({"kind": "conflict", "fields": {"related": {"kept": ["segredo:9"], "lost": null}}}), json!({"kind": "set", "note": "moved to segredo/4"})] {
            assert!(!veil.line(&ev.to_string()).unwrap().contains("segredo"));
        }
        assert_eq!(veil.line(r#"{"kind":"set","changes":{"related":[null,["obra:2"]]}}"#), None);
        assert_eq!(Veil::default().line(r#"{"note":"moved to segredo/4"}"#), None);
    }

    #[test]
    fn what_a_guest_writes_keeps_the_links_it_could_not_see() {
        let veil = Veil::of(Some(&["obra".to_string()]));
        let stored = map(json!({"related": ["segredo:9", "obra:2"]}));
        assert_eq!(veil.whole(&json!([]), stored.get("related")), json!(["segredo:9"]));
        let sent = r#"{"kind":"set","changes":{"related":[["obra:2"],["obra:2","obra:3"]]}}"#;
        let kept = veil.lines(vec![json!(sent)], &HashSet::new(), Some(&stored));
        assert_eq!(kept, [json!(r#"{"kind":"set","changes":{"related":[["obra:2","segredo:9"],["obra:2","obra:3","segredo:9"]]}}"#)]);
        let known = HashSet::from([kept[0].as_str().unwrap().to_string()]);
        assert_eq!(veil.lines(vec![json!(sent)], &known, Some(&stored)), kept);
    }
}
