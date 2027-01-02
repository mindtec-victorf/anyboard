use crate::cli::apply::{self, OpSet};
use crate::error::{BoardError, Result};
use crate::model::lanes::{self, Change, Lane};
use crate::special::AnyBoard;
use crate::store::db::Db;
use serde_json::{json, Map, Value};

/// Returns a column key made from a title: lowercase ASCII letters and digits, accents removed, every other run of characters as one `-`, at most 41 characters; `column` when nothing is left.
pub(crate) fn slug(title: &str) -> String {
    let mut out = String::new();
    for c in crate::query::fold(title).chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let s: String = out.trim_matches('-').chars().take(41).collect::<String>().trim_matches('-').to_string();
    if s.is_empty() { "column".into() } else { s }
}

/// Returns the text field `k` of an import entry, trimmed; None when absent or empty; fails with `<what>: <k> must be text` for another type.
fn text_of(o: &Map<String, Value>, k: &str, what: &str) -> Result<Option<String>> {
    match o.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.trim().to_string()).filter(|s| !s.is_empty())),
        _ => Err(BoardError::Usage(format!("{what}: {k} must be text"))),
    }
}

/// Returns the column changes of an import document's `columns` list as (key, change), each column given as {key?, title?, status?, color?}: the key defaults to the slug of the title, a missing status keeps an existing column's status and makes a new one free, and a null status makes it free. Fails with `columns[<i>]: ...` for an entry that is not an object or has neither key nor title.
fn columns_of(doc: &Map<String, Value>) -> Result<Vec<(String, Change)>> {
    let mut out = Vec::new();
    for (i, c) in doc.get("columns").and_then(Value::as_array).into_iter().flatten().enumerate() {
        let what = format!("columns[{i}]");
        let o = c.as_object().ok_or_else(|| BoardError::Usage(format!("{what} must be an object")))?;
        let title = text_of(o, "title", &what)?;
        let key = match (text_of(o, "key", &what)?, &title) {
            (Some(k), _) => k,
            (None, Some(t)) => slug(t),
            (None, None) => return Err(BoardError::Usage(format!("{what} needs key or title"))),
        };
        let status = match o.get("status") {
            None => None,
            Some(Value::Null) => Some(None),
            Some(_) => Some(text_of(o, "status", &what)?),
        };
        out.push((key, Change { title: title.map(Some), status, default: None, next: None, when: None, after: None, color: text_of(o, "color", &what)?.map(Some), archived: None, remove: false }));
    }
    Ok(out)
}

/// Appends to `ops` the page-independent ops of one imported card and its subcards, depth first: an `add` with the next free id from `next` (title, the text from `content` or `md`, due, tags, priority, who it is for (`for`), situation, next, the column as status, the parent when nested), then one `note` per comment ("<by> (<date>): <text>", the by and date parts only when given). `path` names the entry in errors (`cards[0].subcards[1]`).
fn card_ops(c: &Value, path: &str, parent: Option<&str>, next: &mut i64, ops: &mut Vec<Value>, columns: &mut Vec<(String, String)>) -> Result<()> {
    let o = c.as_object().ok_or_else(|| BoardError::Usage(format!("{path} must be an object")))?;
    let title = text_of(o, "title", path)?.ok_or_else(|| BoardError::Usage(format!("{path} needs a title")))?;
    let id = next.to_string();
    *next += 1;
    let mut fields = Map::new();
    for (k, field) in [("due", "due"), ("for", "assignee"), ("situation", "situation"), ("next", "next")] {
        if let Some(d) = text_of(o, k, path)? {
            fields.insert(field.into(), json!(d));
        }
    }
    if let Some(p) = o.get("priority").filter(|p| !p.is_null()) {
        fields.insert("priority".into(), p.clone());
    }
    if let Some(t) = o.get("tags").filter(|t| !t.is_null()) {
        fields.insert("tags".into(), t.clone());
    }
    if let Some(col) = text_of(o, "column", path)? {
        columns.push((path.to_string(), col.clone()));
        fields.insert("status".into(), json!(col));
    }
    if let Some(p) = parent {
        fields.insert("parent".into(), json!(p));
    }
    let md = match text_of(o, "content", path)?.or(text_of(o, "md", path)?) {
        Some(body) => json!(format!("# {title}\n\n{body}\n")),
        None => Value::Null,
    };
    ops.push(json!({"op": "add", "card": id, "title": title, "fields": fields, "md": md}));
    for (i, m) in o.get("comments").and_then(Value::as_array).into_iter().flatten().enumerate() {
        let what = format!("{path}.comments[{i}]");
        let mo = m.as_object().ok_or_else(|| BoardError::Usage(format!("{what} must be an object")))?;
        let text = text_of(mo, "text", &what)?.ok_or_else(|| BoardError::Usage(format!("{what} needs text")))?;
        let head = match (text_of(mo, "by", &what)?, text_of(mo, "ts", &what)?) {
            (Some(b), Some(t)) => format!("{b} ({t}): "),
            (Some(b), None) => format!("{b}: "),
            (None, Some(t)) => format!("({t}): "),
            (None, None) => String::new(),
        };
        ops.push(json!({"op": "note", "card": id, "text": format!("{head}{text}")}));
    }
    for (i, s) in o.get("subcards").and_then(Value::as_array).into_iter().flatten().enumerate() {
        card_ops(s, &format!("{path}.subcards[{i}]"), Some(&id), next, ops, columns)?;
    }
    Ok(())
}

/// Imports a document {columns: [...], cards: [...]} into board `b` (see `columns_of` and `card_ops`; cards take the next free numeric ids and go under card `parent` when given). Everything is checked before anything is written: the columns against the board's columns, each card's column against the columns the board will have, and the card ops as one `apply` batch; then the columns are written and the cards go in as one batch. Returns (columns written, cards created, comments added).
pub fn import(db: &mut Db, b: &AnyBoard, doc: &Value, parent: Option<&str>, by: &str) -> Result<(usize, usize, usize)> {
    let doc = doc.as_object().ok_or_else(|| BoardError::Usage("the import must be an object {columns, cards}".into()))?;
    let mut tb = b.writable()?.clone();
    let cols = columns_of(doc)?;
    let mut lanes_after: Vec<Lane> = tb.lanes();
    for (key, ch) in &cols {
        lanes_after = lanes::apply(lanes_after, key, ch.clone(), 0)?;
    }
    let mut next = tb.card_ids(&db.conn)?.iter().filter_map(|i| i.parse::<i64>().ok()).max().unwrap_or(0).max(0) + 1;
    let mut ops = Vec::new();
    let mut used = Vec::new();
    for (i, c) in doc.get("cards").and_then(Value::as_array).into_iter().flatten().enumerate() {
        card_ops(c, &format!("cards[{i}]"), parent, &mut next, &mut ops, &mut used)?;
    }
    for (path, col) in &used {
        if !crate::model::derive::COLUMNS.contains(&col.as_str()) && lanes::find(&lanes_after, col).is_err() {
            return Err(BoardError::Usage(format!("{path}: unknown column {}", crate::model::text::quoted(col))));
        }
    }
    let planned = apply::plan(db, b, &ops, OpSet::Apply07)?;
    let cards = ops.iter().filter(|o| o["op"] == "add").count();
    let notes = ops.len() - cards;
    db.batch(|db| {
        for (key, ch) in &cols {
            tb.set_lane(db, key, ch.clone(), by)?;
        }
        let b = crate::store::home::open_any(db, &b.id())?;
        apply::run(db, &b, planned, Some("import"), by)
    })?;
    Ok((cols.len(), cards, notes))
}

#[cfg(test)]
mod tests {
    /// Checks that column keys come from titles without accents or punctuation.
    #[test]
    fn slug_makes_column_keys() {
        assert_eq!(super::slug("Em revisão (cliente)"), "em-revisao-cliente");
        assert_eq!(super::slug("!!"), "column");
    }
}
