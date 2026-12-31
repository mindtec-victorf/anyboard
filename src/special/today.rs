use crate::error::Result;
use crate::model::card::due_key;
use crate::model::derive::checklist;
use crate::model::ids::check_by;
use crate::model::lanes::{self, Lane};
use crate::model::text::truthy;
use crate::model::time::{now, parse_ts};
use crate::special::userboard::sources;
use crate::store::board::{append_board_event, Board};
use crate::store::db::{sql_err, Db};
use crate::store::read::state_of;
use rusqlite::params;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};

pub const GROUPS: [&str; 4] = ["waiting", "doing", "behind", "finished"];

#[derive(Default)]
pub struct Source {
    pub id: String,
    pub title: String,
    pub lanes: Vec<Lane>,
    pub cards: Vec<Map<String, Value>>,
    pub finished: HashMap<String, String>,
    pub asks: HashMap<String, String>,
    pub worked: HashMap<String, String>,
}

/// Returns the text of field `k` of a card or event, empty when it has none.
fn text<'a>(c: &'a Map<String, Value>, k: &str) -> &'a str {
    c.get(k).and_then(Value::as_str).unwrap_or("")
}

/// Returns the group (an index of `GROUPS`) an open card belongs to on a board with columns `lanes`, the first that fits: one assigned to `user` or with an open request is waiting; a stale one is behind; one in progress or final, or claimed, is in doing. A done card, a divider or link card, one in a `later` column and any other are in none.
fn open_group(lanes: &[Lane], c: &Map<String, Value>) -> Option<usize> {
    if truthy(c.get("kind")) || state_of(c) == Some("done") || lanes.iter().any(|l| l.later && l.key == text(c, "column")) {
        return None;
    }
    if text(c, "assignee") == "user" || truthy(c.get("requests_open")) {
        return Some(0);
    }
    if truthy(c.get("stale")) {
        return Some(2);
    }
    (matches!(state_of(c), Some("doing" | "final")) || truthy(c.get("claimed_by"))).then_some(1)
}

/// Returns whether card `c` waits for the person on a board with columns `lanes` (see `open_group`).
pub fn for_person(lanes: &[Lane], c: &Map<String, Value>) -> bool {
    open_group(lanes, c) == Some(0)
}

/// Returns the group (an index of `GROUPS`) a card belongs to: that of `open_group`, or finished for a done card that was finished today and is neither a divider or link card nor in a `later` column.
fn group_of(s: &Source, c: &Map<String, Value>) -> Option<usize> {
    let shown = !truthy(c.get("kind")) && !s.lanes.iter().any(|l| l.later && l.key == text(c, "column"));
    let finished = shown && state_of(c) == Some("done") && s.finished.contains_key(text(c, "id"));
    if finished { Some(3) } else { open_group(&s.lanes, c) }
}

/// Returns whether a card that is in no group (see `open_group`) is blocked and waits for someone other than the person: its column stands for blocked and it is neither a divider or link card nor in a `later` column.
fn blocked_by_others(lanes: &[Lane], c: &Map<String, Value>) -> bool {
    state_of(c) == Some("blocked") && !truthy(c.get("kind")) && !lanes.iter().any(|l| l.later && l.key == text(c, "column"))
}

/// Returns the ids of the cards of `cards`, on a board with columns `lanes`, that stand in progress only for the cards under them: one of these, at any depth, is in progress or behind (see `open_group`), and no agent holds the card itself (being present on it holds nothing).
fn packages<'a>(lanes: &[Lane], cards: &'a [Map<String, Value>]) -> HashSet<&'a str> {
    let by_id: HashMap<&str, &Map<String, Value>> = cards.iter().map(|c| (text(c, "id"), c)).collect();
    let mut out = HashSet::new();
    for c in cards.iter().filter(|c| matches!(open_group(lanes, c), Some(1 | 2))) {
        let mut seen = HashSet::from([text(c, "id")]);
        let mut at = c;
        while let Some(up) = by_id.get(text(at, "parent")).copied() {
            if !seen.insert(text(up, "id")) {
                break;
            }
            out.insert(text(up, "id"));
            at = up;
        }
    }
    let holds = |c: &Value| c.is_object() && !truthy(c.get("presence"));
    out.retain(|id| {
        let c = by_id[id];
        !c.get("claimed_by").is_some_and(holds) && !c.get("claims").and_then(Value::as_array).is_some_and(|l| l.iter().any(holds))
    });
    out
}

/// Returns how many of the cards `cards` of a board with columns `lanes` are waiting for the person, in progress, behind and blocked by others, each card counted once by the rules of Today; a card in progress only for the cards under it (see `packages`) is not counted.
pub fn tally(lanes: &[Lane], cards: &[Map<String, Value>]) -> [usize; 4] {
    let mut n = [0; 4];
    let packages = packages(lanes, cards);
    for c in cards {
        match open_group(lanes, c) {
            Some(1) if packages.contains(text(c, "id")) => {}
            Some(g) => n[g] += 1,
            None => n[3] += usize::from(blocked_by_others(lanes, c)),
        }
    }
    n
}

/// Returns (board id, card view) of every card that waits for the person by the rules of Today, on every board that is not archived (see `sources`) or on `board` alone, in board order.
pub fn waiting(db: &Db, board: Option<&str>) -> Result<Vec<(String, Map<String, Value>)>> {
    let mut out = Vec::new();
    for b in sources(db)?.into_iter().filter(|b| board.is_none_or(|id| id == b.id)) {
        let lanes = b.lanes();
        out.extend(b.cards_with(&db.conn, false)?.into_iter().filter(|c| for_person(&lanes, c)).map(|c| (b.id.clone(), c)));
    }
    Ok(out)
}

/// Returns the id of the top-most ancestor of card `id` among the cards of `by_id`, `id` itself when it has none; stops at a card already passed.
fn root_of<'a>(by_id: &HashMap<&'a str, &'a Map<String, Value>>, id: &'a str) -> &'a str {
    let mut seen = HashSet::from([id]);
    let mut at = id;
    while let Some((&up, _)) = by_id.get(at).and_then(|c| by_id.get_key_value(text(c, "parent"))) {
        if !seen.insert(up) {
            break;
        }
        at = up;
    }
    at
}

/// Returns the names of the agents on the cards a row stands for, each once, the one of card `c` first and then in the order of `members`: the agents holding a card, else the agent it is assigned to (`agent:<name>@<repo>` gives `<name>`). The person is never in it, and `agent`, an assignee that names no one, is in it only when no named agent is.
fn agents_of(c: &Map<String, Value>, members: &[&Map<String, Value>]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for m in std::iter::once(c).chain(members.iter().copied()) {
        let held = crate::store::read::agents_on(m);
        for raw in if held.is_empty() { vec![text(m, "assignee")] } else { held } {
            let name = raw.strip_prefix("agent:").unwrap_or(raw).split('@').next().unwrap_or_default();
            if !name.is_empty() && name != "user" && !names.iter().any(|n| n == name) {
                names.push(name.to_string());
            }
        }
    }
    if names.len() > 1 {
        names.retain(|n| n != "agent");
    }
    names
}

/// Returns the row of card `c`, standing for itself and the other cards of the same top card in `members`: board, board_title, id, title, more and updated (the newest among them), plus the parts it has: progress, next, who (the agent holding the card, else its assignee; for a card with neither, the newest of `members` that has one), agents (see `agents_of`), ask (the open request), stale, finished (when, for a card finished today), under (the other cards of `members` in their order, each {id, title} with the next and ask it has), and parent {id, title} when the top card is another one.
fn row(s: &Source, c: &Map<String, Value>, top: Option<&Map<String, Value>>, members: &[&Map<String, Value>]) -> Value {
    let mut r = Map::new();
    r.insert("board".into(), json!(s.id));
    r.insert("board_title".into(), json!(s.title));
    r.insert("id".into(), json!(text(c, "id")));
    r.insert("title".into(), json!(text(c, "title")));
    r.insert("more".into(), json!(members.len() - 1));
    r.insert("updated".into(), json!(members.first().map(|m| text(m, "updated")).unwrap_or("")));
    let with = |m: &Map<String, Value>| Some(m.get("claimed_by").and_then(|v| v.get("agent")).and_then(Value::as_str).unwrap_or(text(m, "assignee")).to_string()).filter(|w| !w.is_empty());
    if let Some(w) = with(c).or_else(|| members.iter().find_map(|m| with(m))) {
        r.insert("who".into(), json!(w));
    }
    let agents = agents_of(c, members);
    if !agents.is_empty() {
        r.insert("agents".into(), json!(agents));
    }
    if let Some(at) = s.finished.get(text(c, "id")) {
        r.insert("finished".into(), json!(at));
    }
    for (k, v) in [("progress", c.get("progress")), ("next", c.get("next")), ("stale", c.get("stale"))] {
        if let Some(v) = v.filter(|v| !v.is_null()) {
            r.insert(k.into(), v.clone());
        }
    }
    if let Some(a) = s.asks.get(text(c, "id")) {
        r.insert("ask".into(), json!(a));
    }
    let under: Vec<Value> = members
        .iter()
        .filter(|m| text(m, "id") != text(c, "id"))
        .map(|m| {
            let mut u = json!({"id": text(m, "id"), "title": text(m, "title")});
            if truthy(m.get("next")) {
                u["next"] = m["next"].clone();
            }
            if let Some(a) = s.asks.get(text(m, "id")) {
                u["ask"] = json!(a);
            }
            u
        })
        .collect();
    if !under.is_empty() {
        r.insert("under".into(), json!(under));
    }
    if let Some(t) = top {
        r.insert("parent".into(), json!({"id": text(t, "id"), "title": text(t, "title")}));
    }
    Value::Object(r)
}

/// Returns Today built from `boards`: {waiting, doing, behind, finished, blocked}: each group a list of rows (see `row`), newest update first, and blocked how many blocked cards are in no group (see `blocked_by_others`). Each card is in one group at most (see `group_of`). Within a group, the cards under the same top card are one row, shown as the top card when it is in the group itself, else as the most recently updated of them. In doing, each card is a row of its own instead, the last worked on first (see `Source::worked`, its last update when it has none) and then the most urgent priority, and a card that only stands for those under it (see `packages`) has none.
pub fn group(boards: &[Source]) -> Value {
    let when = |c: &Map<String, Value>| parse_ts(text(c, "updated")).unwrap_or(0.0);
    let mut out: [Vec<(f64, i64, Value)>; 4] = Default::default();
    let mut blocked = 0;
    for s in boards {
        let by_id: HashMap<&str, &Map<String, Value>> = s.cards.iter().map(|c| (text(c, "id"), c)).collect();
        let packages = packages(&s.lanes, &s.cards);
        let mut rows: Vec<(usize, &str, Vec<&Map<String, Value>>)> = Vec::new();
        for c in &s.cards {
            let Some(g) = group_of(s, c) else {
                blocked += usize::from(blocked_by_others(&s.lanes, c));
                continue;
            };
            let root = root_of(&by_id, text(c, "id"));
            if g == 1 {
                if !packages.contains(text(c, "id")) {
                    let top = by_id.get(root).copied().filter(|_| text(c, "id") != root);
                    let at = s.worked.get(text(c, "id")).and_then(|t| parse_ts(t)).unwrap_or_else(|| when(c));
                    let priority = c.get("priority").and_then(Value::as_i64).filter(|p| *p > 0).unwrap_or(i64::MAX);
                    out[g].push((at, priority, row(s, c, top, &[c])));
                }
                continue;
            }
            match rows.iter_mut().find(|r| r.0 == g && r.1 == root) {
                Some(r) => r.2.push(c),
                None => rows.push((g, root, vec![c])),
            }
        }
        for (g, root, mut members) in rows {
            members.sort_by(|a, b| when(b).total_cmp(&when(a)));
            let newest = members[0];
            let lead = members.iter().copied().find(|c| text(c, "id") == root).unwrap_or(newest);
            let top = by_id.get(root).copied().filter(|_| text(lead, "id") != root);
            out[g].push((when(newest), 0, row(s, lead, top, &members)));
        }
    }
    let mut day = Map::new();
    for (name, mut rows) in GROUPS.into_iter().zip(out) {
        rows.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        day.insert(name.into(), rows.into_iter().map(|r| r.2).collect());
    }
    day.insert("blocked".into(), json!(blocked));
    Value::Object(day)
}

/// Returns the time of the last of the events `evs`, from epoch `start` on, that finished the card, None when none did: it moved from a column that does not stand for done to one that does, its progress reached 100, or a new text has every checklist item ticked when the text before had not.
fn finished_since(evs: &[Map<String, Value>], lanes: &[Lane], start: f64) -> Option<String> {
    let done = |v: &Value| v.as_str().is_some_and(|k| lanes.iter().any(|l| l.key == k && l.status.as_deref() == Some("done")));
    let full = |v: &Value| v.as_i64() == Some(100);
    let ticked = |v: &Value| v.as_str().map(checklist).is_some_and(|items| !items.is_empty() && items.iter().all(|i| i.1));
    let finishes = |e: &Map<String, Value>| {
        let changed = |k: &str| e.get("changes").and_then(|c| c.get(k));
        changed("status").is_some_and(|p| done(&p[1]) && !done(&p[0]))
            || changed("progress").or_else(|| e.get("progress")).is_some_and(|p| full(&p[1]) && !full(&p[0]))
            || e.get("md").is_some_and(|md| ticked(md) && !e.get("was").is_some_and(ticked))
    };
    evs.iter().rev().filter(|e| parse_ts(text(e, "ts")).is_some_and(|t| t >= start)).find(|e| finishes(e)).map(|e| text(e, "ts").to_string())
}

/// Returns the time of the last work written on each card of `ids` of board `board`, by card: the latest event that is neither a claim, a release nor a message with its answers and reactions.
fn last_work(db: &Db, board: &str, ids: &[&str]) -> Result<HashMap<String, String>> {
    let mut st = db
        .conn
        .prepare_cached(
            "SELECT card, ts, max(julianday(ts)) FROM events WHERE board = ?1 AND card IN (SELECT value FROM json_each(?2)) \
             AND kind NOT IN ('claim', 'release', 'message', 'reply', 'react', 'unsay', 'resay', 'reword') GROUP BY card",
        )
        .map_err(sql_err)?;
    let rows = st.query_map(params![board, json!(ids).to_string()], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?.unwrap_or_default()))).map_err(sql_err)?;
    Ok(rows.flatten().collect())
}

/// Returns Today as {date, waiting, doing, behind, finished, blocked, calls, due, late} (see `group`; calls lists the agents that stopped and wait for another one, see `Board::call`, the oldest first, each {board, id, title, n, by, for, text, since}; due is how many open cards have a due date and late how many of these are past it), read from every board that is not archived (see `sources`, which honours `db.only`), or from `board` alone when given, whose id then comes as `only`; an unknown board fails with `NotFound`. `date` is the local date, whose midnight starts "finished today". A card linked on other boards appears once, from its own board.
pub fn gather(db: &Db, board: Option<&str>) -> Result<Value> {
    if let Some(id) = board {
        crate::store::home::open_any(db, id)?;
    }
    let date: String = now().chars().take(10).collect();
    let start = parse_ts(&date).unwrap_or(0.0);
    let (mut boards, mut calls) = (Vec::new(), Vec::new());
    let (at, mut due, mut late) = (now(), 0, 0);
    for b in sources(db)?.into_iter().filter(|b| board.is_none_or(|id| id == b.id)) {
        let mut s = Source { id: b.id.clone(), title: b.meta.get("title").and_then(Value::as_str).unwrap_or(&b.id).to_string(), lanes: b.lanes(), cards: b.cards_with(&db.conn, false)?, ..Default::default() };
        for m in b.inbox(&db.conn, "user")? {
            s.asks.insert(text(&m, "card").to_string(), text(&m, "text").to_string());
        }
        calls.extend(b.inbox(&db.conn, "agent")?.into_iter().filter(|m| m.contains_key("for")).map(|m| json!({"board": b.id, "id": m["card"], "title": m["title"], "n": m["n"], "by": m["by"], "for": m["for"], "text": m["text"], "since": m["ts"]})));
        for c in s.cards.iter().filter(|c| state_of(c) == Some("done") && parse_ts(text(c, "updated")).is_some_and(|t| t >= start)) {
            if let Some(at) = finished_since(&b.events(&db.conn, text(c, "id"))?, &s.lanes, start) {
                s.finished.insert(text(c, "id").to_string(), at);
            }
        }
        let doing: Vec<&str> = s.cards.iter().filter(|c| open_group(&s.lanes, c) == Some(1)).map(|c| text(c, "id")).collect();
        s.worked = last_work(db, &b.id, &doing)?;
        for d in s.cards.iter().filter(|c| state_of(c) != Some("done")).map(|c| text(c, "due")).filter(|d| !d.is_empty()) {
            due += 1;
            late += usize::from(due_key(d).as_str() <= at.get(..16).unwrap_or(""));
        }
        boards.push(s);
    }
    let mut day = group(&boards);
    calls.sort_by(|a, b| parse_ts(a["since"].as_str().unwrap_or("")).unwrap_or(0.0).total_cmp(&parse_ts(b["since"].as_str().unwrap_or("")).unwrap_or(0.0)));
    day["calls"] = json!(calls);
    day["due"] = json!(due);
    day["late"] = json!(late);
    day["date"] = json!(date);
    if let Some(id) = board {
        day["only"] = json!(id);
    }
    Ok(day)
}

/// Marks column `key` of board `b` as "ideas and future" (`on`: its cards stay out of Today) or clears the mark, stores the columns in the board metadata and logs a `columns` board event with the key and the columns, in one transaction; writes nothing when the column already is that way. Returns the columns. Fails with `unknown column <repr>; columns: <keys>`.
pub fn set_later(db: &mut Db, b: &mut Board, key: &str, on: bool, by: &str) -> Result<Vec<Lane>> {
    let by = check_by(by)?;
    let home = db.home.clone();
    db.write(|ctx| {
        *b = Board::open(ctx.tx, &home, &b.id)?;
        let mut ls = b.lanes();
        if lanes::find(&ls, key)?.later == on {
            return Ok(ls);
        }
        let cards = b.all_cards(ctx.tx, false)?;
        for l in ls.iter_mut().filter(|l| l.key == key) {
            l.later = on;
        }
        let (meta, _) = crate::store::board::edit_meta(ctx, &b.id, |m| Ok(m.insert("lanes".into(), lanes::to_meta(&ls))))?;
        let mut payload = Map::new();
        payload.insert("key".into(), json!(key));
        payload.insert("lanes".into(), lanes::to_meta(&ls));
        append_board_event(ctx, &b.id, "columns", payload, &by)?;
        let was = b.clone();
        b.meta = meta;
        b.keeps_waiting(ctx, &was, &cards)?;
        Ok(ls)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Returns the object of a JSON literal.
    fn obj(v: Value) -> Map<String, Value> {
        v.as_object().cloned().unwrap()
    }

    /// Returns a board named `id` with the base columns plus `ideas`, a `later` column, and the given cards.
    fn source(id: &str, cards: Vec<Value>) -> Source {
        let meta = obj(json!({"lanes": [{"key": "todo"}, {"key": "blocked"}, {"key": "doing"}, {"key": "final"}, {"key": "done"}, {"key": "ideas", "later": true}]}));
        Source { id: id.into(), title: id.to_uppercase(), lanes: lanes::lanes(&meta), cards: cards.into_iter().map(obj).collect(), ..Default::default() }
    }

    /// Returns the `<board>:<id>` of the rows of a group, in order.
    fn ids(day: &Value, g: &str) -> Vec<String> {
        day[g].as_array().unwrap().iter().map(|r| format!("{}:{}", r["board"].as_str().unwrap(), r["id"].as_str().unwrap())).collect()
    }

    #[test]
    fn each_card_is_in_one_group_and_newest_comes_first() {
        let mut a = source("a", vec![
            json!({"id": "1", "title": "Ask", "column": "doing", "requests_open": 1, "stale": {"why": "silent"}, "updated": "2026-12-23T09:00:00-03:00"}),
            json!({"id": "2", "title": "Mine", "column": "todo", "assignee": "user", "updated": "2026-12-23T10:00:00-03:00"}),
            json!({"id": "3", "title": "Old", "column": "doing", "stale": {"why": "commits", "commits": 6}}),
            json!({"id": "4", "title": "Now", "column": "todo", "claimed_by": {"agent": "claude"}, "assignee": "agent"}),
            json!({"id": "5", "title": "Later", "column": "todo"}),
            json!({"id": "6", "title": "Done today", "column": "done", "assignee": "user"}),
            json!({"id": "7", "title": "Done before", "column": "done", "assignee": "user"}),
            json!({"id": "8", "title": "Stuck", "column": "blocked", "blocked": "the vendor"}),
            json!({"id": "9", "title": "Stuck on me", "column": "blocked", "assignee": "user", "updated": "2026-12-22T10:00:00-03:00"}),
        ]);
        a.finished.insert("6".into(), "2026-12-23T09:14:00-03:00".into());
        a.asks.insert("1".into(), "Which one?".into());
        let b = source("b", vec![json!({"id": "1", "title": "B", "column": "x", "state": "final"})]);
        let day = group(&[a, b]);
        assert_eq!(ids(&day, "waiting"), ["a:2", "a:1", "a:9"]);
        assert_eq!((&day["blocked"], day["finished"][0]["finished"].as_str()), (&json!(1), Some("2026-12-23T09:14:00-03:00")));
        assert_eq!(ids(&day, "doing"), ["a:4", "b:1"]);
        assert_eq!(ids(&day, "behind"), ["a:3"]);
        assert_eq!(ids(&day, "finished"), ["a:6"]);
        assert_eq!((day["waiting"][1]["ask"].as_str(), day["doing"][0]["who"].as_str()), (Some("Which one?"), Some("claude")));
    }

    #[test]
    fn dividers_links_and_later_columns_stay_out() {
        let day = group(&[source("a", vec![
            json!({"id": "1", "title": "D", "column": "doing", "kind": "divider"}),
            json!({"id": "2", "title": "L", "column": "doing", "kind": "link"}),
            json!({"id": "3", "title": "I", "column": "ideas", "state": null, "assignee": "user"}),
            json!({"id": "4", "title": "B", "column": "ideas", "state": "blocked"}),
        ])]);
        assert!(GROUPS.iter().all(|g| day[g] == json!([])) && day["blocked"] == 0, "{day}");
    }

    #[test]
    fn subcards_fold_into_their_top_card() {
        let day = group(&[source("a", vec![
            json!({"id": "1", "title": "Top", "column": "doing", "stale": {"why": "silent"}, "updated": "2026-12-20T09:00:00-03:00"}),
            json!({"id": "2", "title": "Mid", "column": "doing", "stale": {"why": "silent"}, "parent": "1", "updated": "2026-12-22T09:00:00-03:00"}),
            json!({"id": "3", "title": "Leaf", "column": "doing", "stale": {"why": "silent"}, "parent": "2"}),
            json!({"id": "4", "title": "For me", "column": "todo", "parent": "2", "assignee": "user"}),
            json!({"id": "5", "title": "Loop", "column": "doing", "stale": {"why": "silent"}, "parent": "5"}),
        ])]);
        assert_eq!(ids(&day, "behind"), ["a:1", "a:5"]);
        assert_eq!((&day["behind"][0]["more"], &day["behind"][0]["updated"]), (&json!(2), &json!("2026-12-22T09:00:00-03:00")));
        assert!(day["behind"][0].get("parent").is_none());
        assert_eq!(day["behind"][0]["under"], json!([{"id": "2", "title": "Mid"}, {"id": "3", "title": "Leaf"}]));
        assert!(day["behind"][1].get("under").is_none(), "{day}");
        assert_eq!((ids(&day, "waiting"), &day["waiting"][0]["parent"]["title"]), (vec!["a:4".to_string()], &json!("Top")));
    }

    #[test]
    fn in_progress_lists_the_cards_worked_on_and_not_their_packages() {
        let cards = |top: Value, mid: Value| {
            let mut all = vec![
                json!({"id": "1", "title": "Package", "column": "doing", "updated": "2026-12-23T12:00:00-03:00"}),
                json!({"id": "2", "title": "Stage", "column": "doing", "parent": "1"}),
                json!({"id": "3", "title": "Old idea", "column": "doing", "parent": "2", "priority": 3, "updated": "2026-12-23T11:00:00-03:00"}),
                json!({"id": "4", "title": "Now", "column": "doing", "parent": "2", "priority": 1, "updated": "2026-12-20T09:00:00-03:00"}),
                json!({"id": "5", "title": "Same time", "column": "doing", "priority": 2, "updated": "2026-12-23T11:00:00-03:00"}),
                json!({"id": "6", "title": "Alone", "column": "doing", "updated": "2026-12-01T11:00:00-03:00"}),
                json!({"id": "7", "title": "To do", "column": "todo", "parent": "6"}),
            ];
            all[0]["claimed_by"] = top;
            all[1]["claimed_by"] = mid;
            let mut s = source("a", all);
            s.worked.insert("4".into(), "2026-12-23T15:00:00-03:00".into());
            s
        };
        let s = cards(Value::Null, json!({"agent": "claude", "presence": true}));
        let day = group(std::slice::from_ref(&s));
        assert_eq!(ids(&day, "doing"), ["a:4", "a:5", "a:3", "a:6"]);
        assert_eq!((&day["doing"][0]["parent"]["title"], &day["doing"][0]["more"]), (&json!("Package"), &json!(0)));
        assert_eq!(tally(&s.lanes, &s.cards)[1], 4, "the count of the hook is the one of Today");
        let held = group(&[cards(json!({"agent": "claude"}), Value::Null)]);
        assert_eq!(ids(&held, "doing"), ["a:4", "a:1", "a:5", "a:3", "a:6"], "a package an agent holds is work itself");
    }

    #[test]
    fn a_row_names_every_agent_under_it_once() {
        let day = group(&[source("a", vec![
            json!({"id": "1", "title": "Top", "column": "doing", "stale": {"why": "silent"}, "assignee": "agent"}),
            json!({"id": "2", "title": "A", "column": "doing", "stale": {"why": "silent"}, "parent": "1", "claimed_by": {"agent": "claude-a"}, "updated": "2026-12-23T09:00:00-03:00"}),
            json!({"id": "3", "title": "B", "column": "doing", "stale": {"why": "silent"}, "parent": "1", "assignee": "agent:codex@site", "updated": "2026-12-23T08:00:00-03:00"}),
            json!({"id": "4", "title": "C", "column": "doing", "stale": {"why": "silent"}, "parent": "1", "claimed_by": {"agent": "claude-a"}, "updated": "2026-12-23T07:00:00-03:00"}),
            json!({"id": "5", "title": "Alone", "column": "doing", "stale": {"why": "silent"}}),
            json!({"id": "6", "title": "Mine", "column": "todo", "assignee": "user"}),
        ])]);
        assert_eq!(day["behind"][0]["agents"], json!(["claude-a", "codex"]));
        assert!(day["behind"][1].get("agents").is_none() && day["waiting"][0].get("agents").is_none(), "{day}");
    }

    #[test]
    fn finished_needs_an_event_of_today_that_finished_the_card() {
        let ls = source("a", vec![]).lanes;
        let start = parse_ts("2026-12-23T00:00:00-03:00").unwrap();
        let on = |e: Value| finished_since(&[obj(e)], &ls, start).is_some();
        assert!(on(json!({"ts": "2026-12-23T08:00:00-03:00", "kind": "set", "changes": {"status": ["doing", "done"]}})));
        assert!(on(json!({"ts": "2026-12-23T08:00:00-03:00", "kind": "check", "progress": [80, 100]})));
        assert!(on(json!({"ts": "2026-12-23T08:00:00-03:00", "kind": "text", "was": "- [ ] a", "md": "- [x] a"})));
        assert!(!on(json!({"ts": "2026-12-22T23:59:00-03:00", "kind": "set", "changes": {"status": ["doing", "done"]}})));
        assert!(!on(json!({"ts": "2026-12-23T08:00:00-03:00", "kind": "set", "changes": {"title": ["a", "b"]}})));
    }

    #[test]
    fn gather_shows_a_linked_card_once_and_set_later_hides_its_column() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Db::open_rw(dir.path()).unwrap();
        let mut a = Board::init(&mut db, "a", "A", &[], None, dir.path()).unwrap();
        let b = Board::init(&mut db, "b", "B", &[], None, dir.path()).unwrap();
        a.add(&mut db, "1", "Work", obj(json!({"status": "doing"})), None, "claude", None).unwrap();
        a.add(&mut db, "2", "Shipped", obj(json!({"status": "done"})), None, "claude", None).unwrap();
        let mut meta = b.meta.clone();
        meta.insert("links".into(), json!(["a:1"]));
        db.conn.execute("UPDATE boards SET meta_json = ?1 WHERE id = 'b'", [crate::model::text::pretty(&Value::Object(meta))]).unwrap();
        let day = gather(&db, None).unwrap();
        assert_eq!((ids(&day, "doing"), ids(&day, "finished")), (vec!["a:1".to_string()], vec!["a:2".to_string()]));
        set_later(&mut db, &mut a, "doing", true, "claude").unwrap();
        assert!(ids(&gather(&db, None).unwrap(), "doing").is_empty());
        set_later(&mut db, &mut a, "doing", false, "claude").unwrap();
        assert_eq!(ids(&gather(&db, None).unwrap(), "doing"), ["a:1"]);
        assert_eq!(gather(&db, Some("a")).unwrap()["only"], "a");
        assert!(gather(&db, Some("nope")).is_err());
        assert!(set_later(&mut db, &mut a, "nope", true, "claude").is_err());
    }
}
