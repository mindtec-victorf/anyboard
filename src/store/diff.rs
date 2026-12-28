//! Text versions kept as differences: a `text` event holds only the lines it changed, over the version before it. The history of a card holds one whole text, its first version; with it every later one is put together again.
//!
//! A whole version is `{md, undo}`: the text after the edit, and the cut that gives back the text before it. A difference is `{base, gap?, cut, sum, deep}`: `base` names the text of an earlier `text` event of the card (see `sum`),
//! `gap` turns it into the text before the edit when other kinds of event changed it in between, and `cut` turns that into the text after the edit, named `sum`.
//! A cut is `[line, lines out, text in]`, over the lines the text has when split at `\n`; the text in is null when no line comes in.

use crate::error::Result;
use crate::store::db::sql_err;
use rusqlite::{params, Connection};
use serde_json::{json, Map, Value};

/// Returns the name of text `text`: the first 16 hex digits of its sha1.
pub fn sum(text: &str) -> String {
    use sha1::{Digest, Sha1};
    Sha1::digest(text.as_bytes()).iter().take(8).map(|b| format!("{b:02x}")).collect()
}

/// Returns the cut that turns text `a` into text `b`: one run of lines, from the first that differs to the last.
pub fn cut(a: &str, b: &str) -> Value {
    let (a, b): (Vec<&str>, Vec<&str>) = (a.split('\n').collect(), b.split('\n').collect());
    let head = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let room = a.len().min(b.len()) - head;
    let tail = a.iter().rev().zip(b.iter().rev()).take(room).take_while(|(x, y)| x == y).count();
    let new = &b[head..b.len() - tail];
    json!([head, a.len() - head - tail, (!new.is_empty()).then(|| new.join("\n"))])
}

/// Returns text `a` after cut `c`, None when the cut is malformed or falls outside the text.
pub fn apply(a: &str, c: &Value) -> Option<String> {
    let at = usize::try_from(c.get(0)?.as_u64()?).ok()?;
    let out = usize::try_from(c.get(1)?.as_u64()?).ok()?;
    let lines: Vec<&str> = a.split('\n').collect();
    let end = at.checked_add(out).filter(|e| *e <= lines.len())?;
    let new = match c.get(2)? {
        Value::Null => None,
        v => Some(v.as_str()?),
    };
    Some(lines[..at].iter().copied().chain(new).chain(lines[end..].iter().copied()).collect::<Vec<_>>().join("\n"))
}

/// Returns `text` event `ev`, which has the texts after (`md`) and before (`was`) the edit, as it goes into the history of card `cid` of board `board`: as a difference over the last `text` event there, or as a whole version when there is none or
/// its text cannot be put together. Any other event comes back as it is.
pub fn pack(conn: &Connection, board: &str, cid: &str, ev: &Map<String, Value>) -> Result<Map<String, Value>> {
    match (ev.get("kind").and_then(Value::as_str), ev.get("md"), ev.get("was").and_then(Value::as_str)) {
        (Some("text"), Some(_), Some(was)) => Ok(write(ev, last(conn, board, cid, was)?)),
        _ => Ok(ev.clone()),
    }
}

/// Returns `text` event `ev`, which has the texts after (`md`) and before (`was`) the edit, as a difference over the text named by `over`, whose cut leads from that text to `was` when they differ, or as a whole version when `over` is None.
pub fn write(ev: &Map<String, Value>, over: Option<(String, Option<Value>)>) -> Map<String, Value> {
    let text = |k: &str| ev.get(k).and_then(Value::as_str).unwrap_or_default();
    let (md, was) = (text("md"), text("was"));
    let mut out: Map<String, Value> = ev.iter().filter(|(k, _)| *k != "md" && *k != "was").map(|(k, v)| (k.clone(), v.clone())).collect();
    match over {
        Some((base, gap)) => {
            out.insert("base".into(), json!(base));
            out.extend(gap.map(|g| ("gap".to_string(), g)));
            out.insert("cut".into(), cut(was, md));
            out.insert("sum".into(), json!(sum(md)));
        }
        None => {
            out.insert("md".into(), json!(md));
            out.insert("undo".into(), cut(md, was));
        }
    }
    out
}

/// Returns the name of the text the last `text` event of card `cid` of board `board` left and the cut that turns it into `was`, None as the cut when it is `was` itself; None when there is no such event or its text cannot be put together.
fn last(conn: &Connection, board: &str, cid: &str, was: &str) -> Result<Option<(String, Option<Value>)>> {
    let mut st = conn.prepare_cached("SELECT line FROM events WHERE board = ?1 AND card = ?2 AND kind = 'text' ORDER BY seq DESC").map_err(sql_err)?;
    let mut rows = st.query(params![board, cid]).map_err(sql_err)?;
    let mut chain: Vec<Map<String, Value>> = Vec::new();
    let mut need: Option<String> = None;
    while let Some(r) = rows.next().map_err(sql_err)? {
        let Ok(ev) = serde_json::from_str::<Map<String, Value>>(&r.get::<_, String>(0).map_err(sql_err)?) else { continue };
        let get = |k: &str| ev.get(k).and_then(Value::as_str);
        let Some(name) = get("sum").map(str::to_string).or_else(|| get("md").map(sum)) else { continue };
        if need.is_none() && name == sum(was) {
            return Ok(Some((name, None)));
        }
        if need.as_ref().is_some_and(|n| *n != name) {
            continue;
        }
        need = get("base").map(str::to_string);
        chain.push(ev);
        if need.is_none() {
            break;
        }
    }
    chain.reverse();
    unpack(&mut chain);
    Ok(chain.last().and_then(|e| e.get("md")?.as_str()).map(|md| (sum(md), Some(cut(md, was)))))
}

/// Gives every `text` event of `evs`, the history of one card in order, its whole texts back as `md` and `was` and takes the keys of this module out. An event whose version cannot be put together, because the one it stands on is not in the history,
/// keeps neither. Events written whole before differences existed stay as they are.
pub fn unpack(evs: &mut [Map<String, Value>]) {
    let mut known: Vec<(Option<String>, usize)> = Vec::new();
    for i in 0..evs.len() {
        if evs[i].get("kind").and_then(Value::as_str) != Some("text") {
            continue;
        }
        let ev = &evs[i];
        let mut name = None;
        let texts = if let Some(undo) = ev.get("undo") {
            ev.get("md").and_then(Value::as_str).and_then(|md| Some((apply(md, undo)?, md.to_string())))
        } else if let Some(base) = ev.get("base").and_then(Value::as_str) {
            let on = known.iter_mut().rev().find_map(|(n, at)| {
                let md = evs[*at].get("md").and_then(Value::as_str)?;
                (n.get_or_insert_with(|| sum(md)).as_str() == base).then_some(md)
            });
            let made = on.and_then(|b| {
                let was = match ev.get("gap") {
                    Some(g) => apply(b, g)?,
                    None => b.to_string(),
                };
                let md = apply(&was, ev.get("cut")?)?;
                Some((was, md))
            });
            name = ev.get("sum").and_then(Value::as_str).map(str::to_string);
            made.filter(|(_, md)| name.as_deref() == Some(sum(md).as_str()))
        } else {
            if ev.contains_key("md") {
                known.push((None, i));
            }
            continue;
        };
        let ev = &mut evs[i];
        for k in ["base", "gap", "cut", "sum", "undo"] {
            ev.remove(k);
        }
        if let Some((was, md)) = texts {
            ev.insert("md".into(), json!(md));
            ev.insert("was".into(), json!(was));
            known.push((name, i));
        }
    }
}

/// Takes the texts and the keys of this module out of event `ev`, for a list that only tells what happened.
pub fn strip(ev: &mut Map<String, Value>) {
    if ev.get("kind").and_then(Value::as_str) == Some("text") {
        for k in ["md", "was", "base", "gap", "cut", "sum", "undo"] {
            ev.remove(k);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cut_gives_back_any_text() {
        let texts = ["", "\n", "a", "a\n", "a\nb\nc\n", "a\nX\nc\n", "a\nc\n", "b\nc", "a\r\nb\r\n", "a\r\nb", "a\na\na\n", "a\na\n", "ção\n\n\nfim"];
        for a in texts {
            for b in texts {
                assert_eq!(apply(a, &cut(a, b)).as_deref(), Some(b), "{a:?} -> {b:?}");
            }
        }
        assert_eq!((apply("a", &json!([2, 0, "x"])), apply("a", &json!([0, 2, null])), apply("a", &json!("x"))), (None, None, None));
    }

    #[test]
    fn a_history_of_differences_reads_like_one_of_whole_texts() {
        history(0, 1);
        history(3, 0);
    }

    /// Writes 130 edits, the first `old` as whole texts, and checks that they read back alike and that `whole_at` of the others were kept whole.
    fn history(old: usize, whole_at: usize) {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE events (seq INTEGER PRIMARY KEY, board TEXT, card TEXT, kind TEXT, line TEXT)").unwrap();
        let store = |e: &Map<String, Value>| conn.execute("INSERT INTO events (board, card, kind, line) VALUES ('b', '1', 'text', ?1)", [Value::Object(e.clone()).to_string()]).unwrap();
        let mut text: Vec<String> = (0..200).map(|i| format!("line {i} of the text")).collect();
        let (mut whole, mut stored) = (Vec::new(), Vec::new());
        for i in 0..130 {
            if i % 7 == 3 {
                text[5] = format!("ticked outside a text event {i}");
            }
            let was = text.join("\n");
            text[(i * 37) % 200] = format!("edit {i}");
            let ev = json!({"ts": i.to_string(), "kind": "text", "md": text.join("\n"), "was": was}).as_object().unwrap().clone();
            let kept = if i < old { ev.clone() } else { pack(&conn, "b", "1", &ev).unwrap() };
            store(&kept);
            whole.push(ev);
            stored.push(kept);
        }
        assert_eq!(stored.iter().skip(old).filter(|e| e.contains_key("md")).count(), whole_at);
        assert!(stored.iter().any(|e| e.contains_key("gap")));
        let mut read = stored.clone();
        unpack(&mut read);
        assert_eq!(read, whole);
        let mut orphan = stored[10..12].to_vec();
        unpack(&mut orphan);
        assert!(orphan.iter().all(|e| !e.contains_key("md") && !e.contains_key("was")));
    }
}
