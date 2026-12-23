use crate::error::{BoardError, Result};
use crate::model::derive::COLUMNS;
use crate::model::ids::check_id;
use crate::model::text::quoted;
use serde_json::{json, Map, Value};

#[derive(Debug, Clone, PartialEq)]
pub struct Lane {
    pub key: String,
    pub title: Option<String>,
    pub status: Option<String>,
    pub default: bool,
    pub next: Option<String>,
    pub when: Option<String>,
    pub color: Option<String>,
    pub archived: bool,
    pub later: bool,
}

/// Returns the lane of a base column: its key is the status, with no title, next or condition.
fn base(key: &str) -> Lane {
    Lane { key: key.into(), title: None, status: Some(key.into()), default: false, next: None, when: None, color: None, archived: false, later: false }
}

/// Returns a board's columns in order: the `lanes` list of its metadata when present (a base key always has its own status; `default` counts only on other keys), else the five base columns todo, blocked, doing, final, done.
pub fn lanes(meta: &Map<String, Value>) -> Vec<Lane> {
    let Some(list) = meta.get("lanes").and_then(Value::as_array) else {
        return COLUMNS.iter().map(|k| base(k)).collect();
    };
    let s = |o: &Map<String, Value>, k: &str| o.get(k).and_then(Value::as_str).filter(|v| !v.is_empty()).map(str::to_string);
    list.iter()
        .filter_map(Value::as_object)
        .filter_map(|o| {
            let key = s(o, "key")?;
            let is_base = COLUMNS.contains(&key.as_str());
            Some(Lane {
                status: if is_base { Some(key.clone()) } else { s(o, "status").filter(|v| COLUMNS.contains(&v.as_str())) },
                default: !is_base && o.get("default").and_then(Value::as_bool).unwrap_or(false),
                title: s(o, "title"),
                next: s(o, "next"),
                when: s(o, "when"),
                color: s(o, "color"),
                archived: o.get("archived").and_then(Value::as_bool).unwrap_or(false),
                later: o.get("later").and_then(Value::as_bool).unwrap_or(false),
                key,
            })
        })
        .collect()
}

/// Returns the metadata form of the columns: one object per lane with key and only the parts that are set (title, status for other keys, default when true, next, when, color, archived when true, later when true).
pub fn to_meta(lanes: &[Lane]) -> Value {
    Value::Array(
        lanes
            .iter()
            .map(|l| {
                let mut o = Map::new();
                o.insert("key".into(), json!(l.key));
                for (k, v) in [("title", &l.title), ("next", &l.next), ("when", &l.when), ("color", &l.color)] {
                    if let Some(v) = v {
                        o.insert(k.into(), json!(v));
                    }
                }
                if l.archived {
                    o.insert("archived".into(), json!(true));
                }
                if l.later {
                    o.insert("later".into(), json!(true));
                }
                if !COLUMNS.contains(&l.key.as_str()) {
                    if let Some(st) = &l.status {
                        o.insert("status".into(), json!(st));
                    }
                    if l.default {
                        o.insert("default".into(), json!(true));
                    }
                }
                Value::Object(o)
            })
            .collect(),
    )
}

/// Returns the column keys a board shows: those of `lanes` when the metadata has it, else the keys of its `columns` map.
pub fn keys(meta: &Map<String, Value>) -> Vec<String> {
    if meta.contains_key("lanes") {
        return lanes(meta).into_iter().map(|l| l.key).collect();
    }
    meta.get("columns").and_then(Value::as_object).map(|c| c.keys().cloned().collect()).unwrap_or_default()
}

/// Returns the key of the column where cards with base status `status` land on their own, among the columns that are not archived: the first other column marked default for it, else the base column itself, else the first column with that status, else `status`.
pub fn landing<'a>(lanes: &'a [Lane], status: &'a str) -> &'a str {
    let of = |l: &&Lane| l.status.as_deref() == Some(status) && !l.archived;
    lanes
        .iter()
        .filter(of)
        .find(|l| l.default)
        .or_else(|| lanes.iter().find(|l| l.key == status && !l.archived))
        .or_else(|| lanes.iter().find(of))
        .map(|l| l.key.as_str())
        .unwrap_or(status)
}

/// Returns (column key, base status) of a card: a card pinned to one of the columns sits there; any other card sits where its derived base status (`derive::column`) lands. The base status is None for a column that stands for no status.
pub fn place(lanes: &[Lane], card: &Map<String, Value>, prog: Option<i64>) -> (String, Option<String>) {
    if let Some(l) = card.get("status").and_then(Value::as_str).and_then(|s| lanes.iter().find(|l| l.key == s)) {
        return (l.key.clone(), l.status.clone());
    }
    let b = crate::model::derive::column(card, prog);
    let key = landing(lanes, b).to_string();
    let st = lanes.iter().find(|l| l.key == key).map(|l| l.status.clone()).unwrap_or(Some(b.into()));
    (key, st)
}

/// Returns the column `key`, or fails with `unknown column <repr>; columns: <keys>`.
pub fn find<'a>(lanes: &'a [Lane], key: &str) -> Result<&'a Lane> {
    lanes.iter().find(|l| l.key == key).ok_or_else(|| {
        BoardError::Usage(format!("unknown column {}; columns: {}", quoted(key), lanes.iter().map(|l| l.key.as_str()).collect::<Vec<_>>().join(", ")))
    })
}

#[derive(Clone)]
pub struct Change {
    pub title: Option<Option<String>>,
    pub status: Option<Option<String>>,
    pub default: Option<bool>,
    pub next: Option<Option<String>>,
    pub when: Option<Option<String>>,
    pub after: Option<Option<String>>,
    pub color: Option<Option<String>>,
    pub archived: Option<bool>,
    pub remove: bool,
}

/// Returns the columns with column `key` created or changed by `c`, or removed with `c.remove`. The column goes after `after` (None in `after` puts it first); without `after` a column keeps its place and a new one goes at the end. Fails with `invalid column id ...` for a bad key; `status must be one of todo, blocked, doing, final, done`; `a base column always stands for its own status`; `default needs a status`; an unknown `next` or `after` column; `column color must be a color #rrggbb (empty clears)`; `a column cannot lead to itself`; `cannot remove a base column while no other column is default for <status>`; removing an unknown column; and `column <key> has <n> card(s); move them first` when `cards_in` is above 0.
pub fn apply(mut lanes: Vec<Lane>, key: &str, c: Change, cards_in: usize) -> Result<Vec<Lane>> {
    check_id("column", key)?;
    let is_base = COLUMNS.contains(&key);
    if c.remove {
        let at = lanes.iter().position(|l| l.key == key).ok_or_else(|| BoardError::Usage(format!("unknown column {}", quoted(key))))?;
        if is_base && !lanes.iter().any(|l| l.default && l.status.as_deref() == Some(key)) {
            return Err(BoardError::Usage(format!("cannot remove a base column while no other column is default for {key}")));
        }
        if cards_in > 0 {
            return Err(BoardError::Usage(format!("column {key} has {cards_in} card(s); move them first")));
        }
        lanes.remove(at);
        for l in lanes.iter_mut().filter(|l| l.next.as_deref() == Some(key)) {
            l.next = None;
        }
        return Ok(lanes);
    }
    let kept = lanes.iter().position(|l| l.key == key);
    let mut lane = match kept {
        Some(i) => lanes.remove(i),
        None => Lane { key: key.into(), title: None, status: if is_base { Some(key.into()) } else { None }, default: false, next: None, when: None, color: None, archived: false, later: false },
    };
    if let Some(st) = c.status {
        if is_base && st.as_deref() != Some(key) {
            return Err(BoardError::Usage("a base column always stands for its own status".into()));
        }
        if let Some(s) = &st {
            if !COLUMNS.contains(&s.as_str()) {
                return Err(BoardError::Usage("status must be one of todo, blocked, doing, final, done".into()));
            }
        }
        lane.status = st;
    }
    if let Some(d) = c.default {
        lane.default = d && !is_base;
    }
    if lane.default && lane.status.is_none() {
        return Err(BoardError::Usage("default needs a status".into()));
    }
    if let Some(t) = c.title {
        lane.title = t;
    }
    if let Some(w) = c.when {
        lane.when = w;
    }
    if let Some(a) = c.archived {
        lane.archived = a;
    }
    if let Some(col) = c.color {
        lane.color = col.map(|v| crate::model::card::check_color("column color", &v)).transpose()?;
    }
    if let Some(n) = c.next {
        if let Some(n) = &n {
            if n == key {
                return Err(BoardError::Usage("a column cannot lead to itself".into()));
            }
            find(&lanes, n)?;
        }
        lane.next = n;
    }
    if lane.default {
        let st = lane.status.clone();
        for l in lanes.iter_mut().filter(|l| l.status == st) {
            l.default = false;
        }
    }
    let at = match c.after {
        Some(None) => 0,
        Some(Some(a)) => lanes.iter().position(|l| l.key == a).map(|i| i + 1).ok_or_else(|| find(&lanes, &a).err().unwrap())?,
        None => kept.unwrap_or(lanes.len()),
    };
    lanes.insert(at, lane);
    Ok(lanes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn later_is_read_and_stored_only_when_true() {
        let meta = json!({"lanes": [{"key": "todo"}, {"key": "ideas", "title": "Ideas", "later": true}, {"key": "doing", "later": false}]}).as_object().cloned().unwrap();
        let ls = lanes(&meta);
        assert_eq!(ls.iter().map(|l| l.later).collect::<Vec<_>>(), [false, true, false]);
        assert_eq!(to_meta(&ls), json!([{"key": "todo"}, {"key": "ideas", "title": "Ideas", "later": true}, {"key": "doing"}]));
    }

    #[test]
    fn changing_another_part_of_a_column_keeps_later() {
        let meta = json!({"lanes": [{"key": "ideas", "later": true}]}).as_object().cloned().unwrap();
        let change = Change { title: Some(Some("Ideas".into())), status: None, default: None, next: None, when: None, after: None, color: None, archived: None, remove: false };
        let ls = apply(lanes(&meta), "ideas", change, 0).unwrap();
        assert_eq!((ls[0].later, ls[0].title.as_deref()), (true, Some("Ideas")));
    }
}
