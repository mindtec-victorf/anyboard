use crate::cli::fmt::{ev_short, plain, signed_name};
use crate::cli::navigate::arg;
use crate::cli::today::clip;
use crate::error::{BoardError, Result};
use crate::model::ids::parse_ttl;
use crate::model::time::{iso, now_ts, parse_ts, short_time};
use crate::store::board::{Board, USER_BOARD};
use crate::store::db::{sql_err, Db};
use crate::store::{home, owner};
use rusqlite::params;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

const CARDS: usize = 20;

/// Returns the person an event belongs to: its `owner`, else the name in `user:<name>`; None when the event does not say.
fn person(ev: &Map<String, Value>) -> Option<&str> {
    let text = |k: &str| ev.get(k).and_then(Value::as_str).filter(|s| !s.is_empty());
    text("owner").or_else(|| text("by").and_then(|b| b.strip_prefix("user:")))
}

/// Returns the time `since` names, in epoch seconds: a length back from now (30m, 2h, 7d) or a date or time in ISO 8601. Fails when it is neither.
fn start(since: &str) -> Result<f64> {
    parse_ttl(since)
        .map(|s| now_ts() - s as f64)
        .ok()
        .or_else(|| parse_ts(since))
        .ok_or_else(|| BoardError::Usage("since must look like 2h, 7d or 2026-12-20".into()))
}

/// Returns what was done after `since` (see `start`) on board `only`, or on every board the connection may open (see `Db::only`), For you left out, as {since, people, unsigned}. `people`, by name, has {person, changes, boards: [{board, title, changes, cards: [{card, title, changes, at, by, last}]}]}: `by` lists the person and the agents of theirs that wrote, `last` is the newest event in one line, and the newest card comes first; a change of the board itself has `card` empty. `who` keeps the person with that name, letter case aside. `unsigned` counts the changes that do not say whose they are. Records of the sync itself are left out. Fails with `not found` when `only` is not a board the connection may open.
pub fn gather(db: &Db, only: Option<&str>, who: Option<&str>, since: &str) -> Result<Value> {
    let from = start(since)?;
    let (me, veil) = (owner::me(&db.conn), crate::store::veil::Veil::read(&db.conn));
    let may = |b: &str| b != USER_BOARD && db.only.as_ref().is_none_or(|o| o.iter().any(|x| x == b));
    let mut ids: Vec<String> = home::list_boards(Some(db))?.into_iter().filter(|(b, k)| k == "board" && may(b)).map(|(b, _)| b).collect();
    if let Some(b) = only {
        ids.retain(|x| x == b);
        if ids.is_empty() {
            return Err(BoardError::NotFound(format!("board \"{b}\" not found")));
        }
    }
    let mut people: BTreeMap<String, (String, i64, Vec<Value>)> = BTreeMap::new();
    let mut unsigned = 0;
    let mut st = db.conn.prepare("SELECT card, line, ts, actor FROM events WHERE board = ?1 ORDER BY seq DESC").map_err(sql_err)?;
    for bid in ids {
        let board = Board::open(&db.conn, &db.home, &bid)?;
        let mut here: BTreeMap<String, (String, Vec<Value>)> = BTreeMap::new();
        let rows = st.query_map(params![bid], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, Option<String>>(3)?))).map_err(sql_err)?;
        for (card, line, ts, actor) in rows.flatten() {
            let Some(at) = ts.as_deref().and_then(parse_ts).filter(|t| *t >= from) else { continue };
            let Ok(ev) = serde_json::from_str(&line).map(|e| owner::vouched(e, actor.as_deref(), me.as_deref())) else { continue };
            if ev.get("by").is_some_and(|b| b == "sync") {
                continue;
            }
            let Some(name) = person(&ev).map(str::to_string) else {
                unsigned += 1;
                continue;
            };
            if who.is_some_and(|w| w.trim().to_lowercase() != name.to_lowercase()) {
                continue;
            }
            let mut ev = owner::seen(ev, me.as_deref());
            veil.event(&mut ev);
            let by = signed_name(&ev, &name);
            let (_, cards) = here.entry(name.to_lowercase()).or_insert_with(|| (name, Vec::new()));
            match cards.iter_mut().find(|c| c["card"] == card.as_str()) {
                Some(c) => {
                    c["changes"] = json!(c["changes"].as_i64().unwrap_or(0) + 1);
                    let list = c["by"].as_array_mut().expect("by is a list");
                    if !list.iter().any(|x| *x == by.as_str()) {
                        list.push(json!(by));
                    }
                    if c["ts"].as_f64().is_some_and(|t| t < at) {
                        (c["ts"], c["at"], c["last"]) = (json!(at), json!(ts), json!(ev_short(&ev, 160).0));
                    }
                }
                None => {
                    let title = if card.is_empty() { Value::Null } else { board.read_card(&db.conn, &card).ok().and_then(|(c, _, _)| c.get("title").cloned()).unwrap_or(Value::Null) };
                    cards.push(json!({"card": card, "title": title, "changes": 1, "at": ts, "ts": at, "by": [by], "last": ev_short(&ev, 160).0}));
                }
            }
        }
        for (key, (name, mut cards)) in here {
            cards.sort_by(|a, b| b["ts"].as_f64().unwrap_or(0.0).total_cmp(&a["ts"].as_f64().unwrap_or(0.0)));
            let n: i64 = cards.iter().filter_map(|c| c["changes"].as_i64()).sum();
            cards.iter_mut().filter_map(Value::as_object_mut).for_each(|c| {
                c.remove("ts");
            });
            let (_, all, boards) = people.entry(key).or_insert_with(|| (name, 0, Vec::new()));
            *all += n;
            boards.push(json!({"board": bid, "title": board.meta.get("title"), "changes": n, "cards": cards}));
        }
    }
    let people: Vec<Value> = people.into_values().map(|(name, n, boards)| json!({"person": name, "changes": n, "boards": boards})).collect();
    Ok(json!({"since": iso(from), "people": people, "unsigned": unsigned}))
}

/// Returns the text of what `gather` found: per person, the boards with the cards that changed, at most `CARDS` a person, each with who wrote and the newest event, then how many were left out and the command, run as `cli`, that gives them all.
pub fn text(v: &Value, cli: &str) -> String {
    let list = |v: &Value, k: &str| v[k].as_array().cloned().unwrap_or_default();
    let mut s = format!("since {}\n", short_time(v["since"].as_str().unwrap_or("")));
    for p in list(v, "people") {
        let boards = list(&p, "boards");
        s.push_str(&format!("{} · {} change(s) on {} board(s)\n", plain(&p["person"]), p["changes"], boards.len()));
        let (mut shown, mut left) = (0, 0);
        for b in &boards {
            let cards = list(b, "cards");
            s.push_str(&format!("  {} [{}] · {} change(s), {} card(s)\n", plain(&b["title"]), plain(&b["board"]), b["changes"], cards.iter().filter(|c| c["card"] != "").count()));
            for c in cards {
                if shown == CARDS {
                    left += 1;
                    continue;
                }
                shown += 1;
                let what = if c["card"] == "" { "the board itself".to_string() } else { format!("{} [{}:{}]", clip(c["title"].as_str().unwrap_or("(gone)"), 60), plain(&b["board"]), plain(&c["card"])) };
                let by: Vec<&str> = c["by"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                s.push_str(&format!("    {what} · {} · {}\n      {}\n", c["changes"], clip(&by.join(", "), 80), plain(&c["last"])));
            }
        }
        if left > 0 {
            s.push_str(&format!("  +{left} more card(s): {cli} activity {} --json\n", arg(p["person"].as_str().unwrap_or(""))));
        }
    }
    if v["people"].as_array().is_none_or(Vec::is_empty) {
        s.push_str("nothing recorded\n");
    }
    if v["unsigned"].as_i64().unwrap_or(0) > 0 {
        s.push_str(&format!("{} change(s) do not say whose they are (written before AnyBoard kept it)\n", v["unsigned"]));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::board::insert_event;

    #[test]
    fn each_person_comes_with_their_agents_and_only_on_the_boards_the_reader_opens() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Db::open_rw(dir.path()).unwrap();
        for b in ["a", "b"] {
            Board::init(&mut db, b, b, &[], None, dir.path()).unwrap();
        }
        let put = |b: &str, card: &str, v: Value| insert_event(&db.conn, b, card, v.as_object().unwrap(), None).unwrap();
        let now = iso(now_ts());
        put("a", "1", json!({"ts": now, "by": "human", "kind": "note", "note": "x", "owner": "Igor"}));
        put("a", "1", json!({"ts": now, "by": "claude-1", "kind": "note", "note": "y", "owner": "igor", "session": "s"}));
        put("a", "2", json!({"ts": now, "by": "claude-2", "kind": "note", "note": "z", "owner": "Ana"}));
        put("a", "2", json!({"ts": now, "by": "claude-3", "kind": "note", "note": "old"}));
        put("b", "9", json!({"ts": now, "by": "human", "kind": "note", "note": "w", "owner": "Igor"}));
        put("b", "9", json!({"ts": "2020-01-01T10:00:00-03:00", "by": "human", "kind": "note", "note": "w", "owner": "Igor"}));
        let all = gather(&db, None, Some("IGOR"), "7d").unwrap();
        assert_eq!((all["people"].as_array().unwrap().len(), &all["people"][0]["changes"], all["people"][0]["boards"].as_array().unwrap().len()), (1, &json!(3), 2));
        assert_eq!(all["people"][0]["boards"][0]["cards"][0]["by"], json!(["claude-1 (agent)", "Igor"]));
        assert_eq!(all["unsigned"], 1);
        db.only = Some(vec!["b".into()]);
        let some = gather(&db, None, None, "2019-12-31").unwrap();
        assert_eq!((some["people"].as_array().unwrap().len(), &some["people"][0]["changes"], &some["unsigned"]), (1, &json!(2), &json!(0)));
        assert!(gather(&db, Some("a"), None, "7d").is_err() && gather(&db, None, None, "ontem").is_err());
        assert!(text(&some, "devboard").contains("Igor · 2 change(s) on 1 board(s)"));
    }
}
