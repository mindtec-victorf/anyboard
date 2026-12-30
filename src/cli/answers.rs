use crate::cli::context::clip;
use crate::cli::hook::{author, told, UNSIGNED};
use crate::error::Result;
use crate::model::derive::checklist;
use crate::model::text::{plain, quoted, truthy};
use crate::model::time::short_time;
use crate::store::board::Board;
use crate::store::db::{sql_err, Db};
use crate::store::home::{archived, list_boards, session_mark};
use crate::store::read::{messages_of, state_of};
use rusqlite::params;
use serde_json::{Map, Value};

const ROOM: usize = 1000;

const CITED: usize = 5;

struct Fact {
    keys: Vec<String>,
    line: String,
}

/// Returns the answer that stands on message `m`: the person's last one, else the one that closed it.
pub fn standing(m: &Value) -> &Value {
    m["replies"].as_array().and_then(|l| l.iter().rfind(|r| by_person(r))).filter(|_| m.get("prev_assignee").is_some()).unwrap_or(&m["reply"])
}

/// Returns whether event, message or reply `v` was written by the person: signed `human` and from no agent session.
pub(super) fn by_person(v: &Value) -> bool {
    v["by"] == "human" && v["session"].is_null()
}

/// Returns what the person did since agent session `session` last heard, on every board that is not archived: the answers to its questions (see `decisions`) and what became of the cards it created (see `fate`), the oldest question or card first, as (the lines, the keys of the facts left for later). Lines go up to `ROOM` characters in all, the first one always fits, and `seen` gets the keys of the facts told only.
pub fn untold(db: &Db, session: &str, seen: &mut Vec<String>) -> Result<(Vec<String>, Vec<String>)> {
    let (mut lines, mut left, mut room) = (Vec::new(), Vec::new(), ROOM);
    if session.is_empty() {
        return Ok((lines, left));
    }
    let hidden = archived(Some(db))?;
    let mut st = db
        .conn
        .prepare_cached("SELECT board, card, CASE kind WHEN 'message' THEN CAST(json_extract(line, '$.n') AS INTEGER) END FROM events e WHERE kind IN ('message', 'create') AND actor IS NULL AND instr(line, ?1) > 0 AND (kind = 'create' OR json_extract(line, '$.to') = 'user') AND EXISTS (SELECT 1 FROM events h WHERE h.board = e.board AND h.card = e.card AND (h.by_ = 'human' OR h.kind = 'reply')) ORDER BY seq")
        .map_err(sql_err)?;
    let rows: Vec<(String, String, Option<i64>)> = st.query_map(params![session_mark(session)], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map_err(sql_err)?.flatten().collect();
    for (bid, cid, n) in rows.into_iter().filter(|r| !hidden.contains(&r.0)) {
        let Ok(b) = Board::open(&db.conn, &db.home, &bid) else { continue };
        let facts = match n {
            Some(n) => decisions(db, &b, &cid, n, session, seen),
            None => fate(db, &b, &cid, seen),
        };
        for f in facts.unwrap_or_default() {
            let size = f.line.chars().count() + 1;
            if lines.is_empty() || size <= room {
                room = room.saturating_sub(size);
                seen.extend(f.keys);
                lines.push(f.line);
            } else {
                left.extend(f.keys);
            }
        }
    }
    Ok((lines, left))
}

/// Returns the answers to question `n` of card `cid` that `seen` does not have: the person's last one, with what it replaces (see `replaced`), and the one that closed the question when somebody else signed it, never one session `session` wrote. Each has the keys the hook and the watch use for it, `<board>/m:<card>:<n>:<position>` and, for the one that closed the question, `<board>/r:<card>:<n>`; the person's last one also has those of their earlier ones.
fn decisions(db: &Db, b: &Board, cid: &str, n: i64, session: &str, seen: &[String]) -> Result<Vec<Fact>> {
    let Some(m) = messages_of(&b.events(&db.conn, cid)?).into_iter().find(|m| m.get("n").and_then(Value::as_i64) == Some(n)) else { return Ok(Vec::new()) };
    let answers = m.get("replies").and_then(Value::as_array).cloned().unwrap_or_default();
    let last = answers.iter().rposition(by_person);
    let (mut out, mut passed) = (Vec::new(), Vec::new());
    for (i, a) in answers.iter().enumerate() {
        let closed = closing(&m, a);
        let mut keys = vec![format!("{}/m:{cid}:{n}:{}", b.id, i + 1)];
        if closed {
            keys.push(format!("{}/r:{cid}:{n}", b.id));
        }
        let person = by_person(a);
        if keys.iter().any(|k| seen.contains(k)) || a["session"] == session || !(person || closed) {
            continue;
        }
        if person && last != Some(i) {
            passed.extend(keys);
            continue;
        }
        let at = format!("{}:{cid}#{n}", b.id);
        let question = quoted(&clip(&m.get("text").map(plain).unwrap_or_default(), 120));
        let answer = told(Some(a), cid);
        let line = if person {
            format!("the user decided {at} {question}: {answer}{}", replaced(db, b, cid, &m, i))
        } else {
            format!("{} answered your question {at} {question}: {answer}{UNSIGNED}", author(Some(a)))
        };
        keys.append(&mut passed);
        out.push(Fact { keys, line });
    }
    Ok(out)
}

/// Returns whether reply `a` is the one that closed message `m`.
fn closing(m: &Map<String, Value>, a: &Value) -> bool {
    m.get("reply").filter(|r| r.is_object()).is_some_and(|r| ["ts", "by", "text"].iter().all(|k| r[*k] == a[*k]))
}

/// Returns, for the reply at position `i` (0 for the first) of message `m` of card `cid`, the words that say it replaces an earlier answer: that answer, its day and where it is still cited (see `citing`); empty unless `m` is a question to the person, the reply is theirs and an earlier one was theirs or closed the question.
pub fn replaced(db: &Db, b: &Board, cid: &str, m: &Map<String, Value>, i: usize) -> String {
    let answers = m.get("replies").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    if !m.contains_key("prev_assignee") || !answers.get(i).is_some_and(by_person) {
        return String::new();
    }
    let Some(old) = answers[..i].iter().rfind(|a| by_person(a) || closing(m, a)) else { return String::new() };
    let mut places = citing(db, b, cid, m.get("n").and_then(Value::as_i64).unwrap_or(0)).unwrap_or_default();
    let more = places.len().saturating_sub(CITED);
    places.truncate(CITED);
    let more = if more > 0 { format!(" and {more} more") } else { String::new() };
    let still = if places.is_empty() { String::new() } else { format!("; still citing the old one: {}{more}", places.join(", ")) };
    format!("; it replaces the answer of {} ({}){still}", short_time(old["ts"].as_str().unwrap_or("")), quoted(&clip(&plain(&old["text"]), 80)))
}

/// Returns whether `text` has `mark`, the reference to a message, on its own: with no letter, digit, `-`, `_`, `.` or `:` right before it and no digit right after it.
fn cites(text: &str, mark: &str) -> bool {
    text.match_indices(mark).any(|(i, _)| {
        let before = text[..i].chars().next_back().is_some_and(|c| c.is_alphanumeric() || "-_.:".contains(c));
        !before && !text[i + mark.len()..].starts_with(|c: char| c.is_ascii_digit())
    })
}

/// Returns where the texts of the cards that are not archived, on every board that is not archived, cite message `n` of card `cid` of board `b`, as `<board>:<card>#<n>` or, on the same board, `<card>#<n>`: `<board>:<card> item <number>` for a checklist item and `<board>:<card>` for any other line, each place once.
fn citing(db: &Db, b: &Board, cid: &str, n: i64) -> Result<Vec<String>> {
    let (near, far) = (format!("{cid}#{n}"), format!("{}:{cid}#{n}", b.id));
    let hidden = archived(Some(db))?;
    let mut out: Vec<String> = Vec::new();
    for (bid, _) in list_boards(Some(db))?.into_iter().filter(|x| !hidden.contains(&x.0)) {
        let Ok(other) = Board::open(&db.conn, &db.home, &bid) else { continue };
        for c in other.cards_with(&db.conn, false)? {
            let id = c.get("id").map(plain).unwrap_or_default();
            let md = String::from_utf8_lossy(&other.read_md(&db.conn, &id)).into_owned();
            if !md.contains(&near) {
                continue;
            }
            let items = checklist(&md);
            for (at, _) in md.split('\n').enumerate().filter(|(_, l)| cites(l, &far) || (bid == b.id && cites(l, &near))) {
                let item = items.iter().position(|x| x.0 == at).map(|i| format!(" item {}", i + 1)).unwrap_or_default();
                let place = format!("{bid}:{id}{item}");
                if !out.contains(&place) {
                    out.push(place);
                }
            }
        }
    }
    Ok(out)
}

/// Returns what the person made of card `cid`, when the last event that moved, ticked or archived it is theirs and `seen` does not have it: that the card was archived, closed or moved to the column it is in. The key is `<board>/c:<card>:<time of the event>`.
fn fate(db: &Db, b: &Board, cid: &str, seen: &[String]) -> Result<Vec<Fact>> {
    let changes = |e: &Map<String, Value>, k: &str| e.get("changes").is_some_and(|c| c.get(k).is_some());
    let moves = |e: &Map<String, Value>| e.get("kind").is_some_and(|k| k == "check") || changes(e, "status") || changes(e, "archived");
    let Some(last) = b.events(&db.conn, cid)?.into_iter().rfind(|e| moves(e)) else { return Ok(Vec::new()) };
    let key = format!("{}/c:{cid}:{}", b.id, last.get("ts").map(plain).unwrap_or_default());
    let pinned = changes(&last, "status");
    if !by_person(&Value::Object(last)) || seen.contains(&key) {
        return Ok(Vec::new());
    }
    let v = b.view(&db.conn, cid)?;
    let what = if truthy(v.get("archived")) {
        "archived".to_string()
    } else if state_of(&v) == Some("done") {
        "closed".to_string()
    } else if pinned {
        format!("moved to {}", v.get("column").map(plain).unwrap_or_default())
    } else {
        return Ok(Vec::new());
    };
    let title = quoted(&clip(&v.get("title").map(plain).unwrap_or_default(), 80));
    Ok(vec![Fact { keys: vec![key], line: format!("your card {}:{cid} {title} was {what} by the user", b.id) }])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reference_counts_only_on_its_own() {
        assert!(cites("as p:1#2 says", "p:1#2") && cites("1#2", "1#2") && cites("(1#2)", "1#2"));
        for other in ["1#23", "11#2", "q:1#2", "a-1#2"] {
            assert!(!cites(other, "1#2"), "{other}");
        }
    }
}
