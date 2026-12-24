use crate::error::Result;
use crate::model::derive;
use crate::model::ids::is_agent_name;
use crate::model::lanes::{self, Lane};
use crate::model::time::{now_ts, parse_ts};
use crate::store::board::{etag_of, Board};
use crate::store::db::sql_err;
use rusqlite::{params, Connection};
use serde_json::{json, Map, Value};
use std::collections::HashMap;

/// Sorts card ids like devboard 0.7: numeric ids by value first, then the others alphabetically.
pub fn sort_ids(ids: &mut [String]) {
    ids.sort_by_cached_key(|s| {
        if !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()) {
            (0u8, s.parse::<u128>().unwrap_or(u128::MAX), String::new())
        } else {
            (1u8, 0, s.clone())
        }
    });
}

/// Replays a card's events into its messages: each `message` event opens message n (`to` defaults to `agent`, `prev_assignee`, `session` and `host` kept when present, and `back`, the way back to the session that wrote it, see `board::back_link`; `replies` empty); each `reply` to it adds {ts, by, text, plus session, host and back the same way} to `replies` in order. A reply marked `reopen` leaves the message open for the agents (`to` becomes `agent`); any other reply closes an open message, and the first reply that closes it is its `reply`. An `unsay` event removes message n with its thread. A `react` event turns its writer's reaction `emoji` on (or off, with `on` false) on message n, or on its first answer written by `reply_by` at `reply_ts`, see `react_on`.
pub fn messages_of(evs: &[Map<String, Value>]) -> Vec<Map<String, Value>> {
    said_of(evs).0
}

/// Replays a card's events like `messages_of` and returns (the messages, the deleted ones): an `unsay` moves message n, as it stood, to the deleted list with `unsaid` {ts, by} added, and a `resay` brings it back without `unsaid`, the messages kept in number order. The deleted list is in the order the messages were deleted.
pub fn said_of(evs: &[Map<String, Value>]) -> (Vec<Map<String, Value>>, Vec<Map<String, Value>>) {
    let mut out: Vec<(i64, Map<String, Value>)> = Vec::new();
    let mut gone: Vec<(i64, Map<String, Value>)> = Vec::new();
    for ev in evs {
        match ev.get("kind").and_then(Value::as_str) {
            Some("message") => {
                let Some(n) = ev.get("n").and_then(Value::as_i64) else { continue };
                let mut m = Map::new();
                m.insert("n".into(), json!(n));
                m.insert("ts".into(), ev.get("ts").cloned().unwrap_or(Value::Null));
                m.insert("by".into(), ev.get("by").cloned().unwrap_or(Value::Null));
                m.insert("text".into(), ev.get("note").cloned().unwrap_or(json!("")));
                m.insert("to".into(), ev.get("to").cloned().unwrap_or(json!("agent")));
                m.insert("open".into(), json!(true));
                m.insert("reply".into(), Value::Null);
                m.insert("replies".into(), json!([]));
                for k in ["prev_assignee", "session", "host"] {
                    if let Some(v) = ev.get(k) {
                        m.insert(k.into(), v.clone());
                    }
                }
                if let Some(b) = crate::store::board::back_link(ev) {
                    m.insert("back".into(), json!(b));
                }
                match out.iter_mut().find(|(k, _)| *k == n) {
                    Some(slot) => slot.1 = m,
                    None => out.push((n, m)),
                }
            }
            Some("unsay") => {
                let Some(n) = ev.get("n").and_then(Value::as_i64) else { continue };
                if let Some(i) = out.iter().position(|(k, _)| *k == n) {
                    let (k, mut m) = out.remove(i);
                    m.insert("unsaid".into(), json!({"ts": ev.get("ts").cloned().unwrap_or(Value::Null), "by": ev.get("by").cloned().unwrap_or(Value::Null)}));
                    gone.retain(|(g, _)| *g != k);
                    gone.push((k, m));
                }
            }
            Some("resay") => {
                let Some(n) = ev.get("n").and_then(Value::as_i64) else { continue };
                if let Some(i) = gone.iter().position(|(k, _)| *k == n) {
                    let (k, mut m) = gone.remove(i);
                    m.remove("unsaid");
                    let at = out.iter().position(|(o, _)| *o > k).unwrap_or(out.len());
                    out.insert(at, (k, m));
                }
            }
            Some("react") => {
                let (Some(n), Some(emoji)) = (ev.get("n").and_then(Value::as_i64), ev.get("emoji").and_then(Value::as_str)) else { continue };
                let Some((_, m)) = out.iter_mut().find(|(k, _)| *k == n) else { continue };
                let slot = match (ev.get("reply_by"), ev.get("reply_ts")) {
                    (Some(rb), Some(rt)) => m.get_mut("replies").and_then(Value::as_array_mut).and_then(|l| l.iter_mut().find(|x| x["by"] == *rb && x["ts"] == *rt)).and_then(Value::as_object_mut),
                    _ => Some(m),
                };
                if let Some(t) = slot {
                    react_on(t, emoji, ev.get("by").cloned().unwrap_or(Value::Null), ev.get("on") != Some(&json!(false)));
                }
            }
            Some("reply") => {
                let Some(n) = ev.get("reply_to").and_then(Value::as_i64) else { continue };
                if let Some((_, m)) = out.iter_mut().find(|(k, _)| *k == n) {
                    let mut r = json!({"ts": ev.get("ts").cloned().unwrap_or(Value::Null), "by": ev.get("by").cloned().unwrap_or(Value::Null), "text": ev.get("note").cloned().unwrap_or(json!(""))});
                    for k in ["session", "host"] {
                        if let Some(v) = ev.get(k) {
                            r[k] = v.clone();
                        }
                    }
                    if let Some(b) = crate::store::board::back_link(ev) {
                        r["back"] = json!(b);
                    }
                    if ev.get("reopen") == Some(&json!(true)) {
                        m.insert("open".into(), json!(true));
                        m.insert("to".into(), json!("agent"));
                    } else if m.get("open") == Some(&json!(true)) {
                        m.insert("open".into(), json!(false));
                        if m.get("reply").is_none_or(Value::is_null) {
                            m.insert("reply".into(), r.clone());
                        }
                    }
                    if let Some(Value::Array(list)) = m.get_mut("replies") {
                        list.push(r);
                    }
                }
            }
            _ => {}
        }
    }
    (out.into_iter().map(|(_, m)| m).collect(), gone.into_iter().map(|(_, m)| m).collect())
}

/// Turns the reaction `emoji` of `by` on or off on a message or answer `t`: `reactions` lists {emoji, by: [writers]} in the order each emoji first came, an emoji nobody keeps leaves the list and an empty list leaves `t`.
fn react_on(t: &mut Map<String, Value>, emoji: &str, by: Value, on: bool) {
    let Value::Array(list) = t.entry("reactions").or_insert_with(|| json!([])) else { return };
    let i = match list.iter().position(|x| x["emoji"] == emoji) {
        Some(i) => i,
        None => {
            list.push(json!({"emoji": emoji, "by": []}));
            list.len() - 1
        }
    };
    let gone = match &mut list[i]["by"] {
        Value::Array(who) => {
            who.retain(|w| *w != by);
            if on {
                who.push(by);
            }
            who.is_empty()
        }
        _ => true,
    };
    if gone {
        list.remove(i);
    }
    if list.is_empty() {
        t.remove("reactions");
    }
}

/// Returns who gets a card back once the person answers a request: the agent assignee it had before (`prev_assignee`, unless that was `user`), else `agent:<asker>` when the asker is a real agent name, else `agent`.
pub fn hand_back(msg: &Map<String, Value>) -> String {
    if let Some(p) = msg.get("prev_assignee").and_then(Value::as_str).filter(|p| !p.is_empty() && *p != "user") {
        return p.to_string();
    }
    match msg.get("by").and_then(Value::as_str) {
        Some(a) if a != "agent" && a != "human" && is_agent_name(a) => format!("agent:{a}"),
        _ => "agent".into(),
    }
}

/// Replays a card's events into its current attachments (the last `attach` of a name wins; `detach` removes it), each as {name, size, sha1, mode, path, ts, by}.
pub fn files_of(evs: &[Map<String, Value>]) -> Vec<Map<String, Value>> {
    filed_of(evs).0
}

/// Replays a card's events like `files_of` and returns (the attachments, the detached ones): a `detach` moves the record of its name to the detached list with `detached` {ts, by} added, and a later `attach` of that name takes it off the list. The detached list is in the order the files were detached.
pub fn filed_of(evs: &[Map<String, Value>]) -> (Vec<Map<String, Value>>, Vec<Map<String, Value>>) {
    let mut out: Vec<(String, Map<String, Value>)> = Vec::new();
    let mut gone: Vec<(String, Map<String, Value>)> = Vec::new();
    for ev in evs {
        let name = ev.get("name").and_then(Value::as_str).unwrap_or("").to_string();
        match ev.get("kind").and_then(Value::as_str) {
            Some("attach") => {
                let mut rec = Map::new();
                for k in ["name", "size", "sha1", "mode", "path", "ts", "by"] {
                    rec.insert(k.into(), ev.get(k).cloned().unwrap_or(Value::Null));
                }
                gone.retain(|(n, _)| *n != name);
                match out.iter_mut().find(|(n, _)| *n == name) {
                    Some(slot) => slot.1 = rec,
                    None => out.push((name, rec)),
                }
            }
            Some("detach") => {
                if let Some(i) = out.iter().position(|(n, _)| *n == name) {
                    let (n, mut r) = out.remove(i);
                    r.insert("detached".into(), json!({"ts": ev.get("ts").cloned().unwrap_or(Value::Null), "by": ev.get("by").cloned().unwrap_or(Value::Null)}));
                    gone.retain(|(g, _)| *g != n);
                    gone.push((n, r));
                }
            }
            _ => {}
        }
    }
    (out.into_iter().map(|(_, r)| r).collect(), gone.into_iter().map(|(_, r)| r).collect())
}

/// Replays a card's events into its active claim {agent, since, until, note, and session and host when the claim came from an agent session}: a claim by the same agent before expiry keeps `since`, a release clears it, and a claim whose `until_ts` has passed counts as none.
pub fn claim_of(evs: &[Map<String, Value>]) -> Option<Map<String, Value>> {
    let mut cur: Option<(Map<String, Value>, f64)> = None;
    for ev in evs {
        match ev.get("kind").and_then(Value::as_str) {
            Some("claim") => {
                let agent = ev.get("agent").cloned().unwrap_or(Value::Null);
                let ev_ts = ev.get("ts").and_then(Value::as_str).and_then(parse_ts).unwrap_or(0.0);
                let since = match &cur {
                    Some((c, u)) if c.get("agent") == Some(&agent) && *u > ev_ts => c["since"].clone(),
                    _ => ev.get("ts").cloned().unwrap_or(Value::Null),
                };
                let mut c = Map::new();
                c.insert("agent".into(), agent);
                c.insert("since".into(), since);
                c.insert("until".into(), ev.get("until").cloned().unwrap_or(Value::Null));
                c.insert("note".into(), ev.get("note").cloned().unwrap_or(Value::Null));
                for k in ["session", "host"] {
                    if let Some(s) = ev.get(k) {
                        c.insert(k.into(), s.clone());
                    }
                }
                cur = Some((c, ev.get("until_ts").and_then(Value::as_f64).unwrap_or(0.0)));
            }
            Some("release") => cur = None,
            _ => {}
        }
    }
    cur.filter(|(_, u)| *u > now_ts()).map(|(c, _)| c)
}

/// Returns the seconds agents spent on a card, replayed from its events up to `now`: a claim opens a period, a renewal or any event by the holder moves its last activity, and the period closes at a release, at a claim by another agent, or, once the claim expires unreleased, at the holder's last activity; a claim still running counts up to `now`.
pub fn worked_of(evs: &[Map<String, Value>], now: f64) -> f64 {
    let mut total = 0.0;
    let mut cur: Option<(String, f64, f64, f64)> = None;
    for ev in evs {
        let t = ev.get("ts").and_then(Value::as_str).and_then(parse_ts).unwrap_or(0.0);
        if let Some((_, start, last, until)) = &cur {
            if t > *until {
                total += last - start;
                cur = None;
            }
        }
        let kind = ev.get("kind").and_then(Value::as_str).unwrap_or("");
        let agent = ev.get(if kind == "claim" { "agent" } else { "by" }).and_then(Value::as_str).unwrap_or("").to_string();
        match (kind, cur.as_mut()) {
            ("claim", Some(c)) if c.0 == agent => {
                c.2 = t;
                c.3 = ev.get("until_ts").and_then(Value::as_f64).unwrap_or(t);
            }
            ("claim", _) => {
                if let Some((_, start, _, _)) = cur.take() {
                    total += t - start;
                }
                cur = Some((agent, t, t, ev.get("until_ts").and_then(Value::as_f64).unwrap_or(t)));
            }
            ("release", Some(_)) => {
                if let Some((_, start, _, _)) = cur.take() {
                    total += t - start;
                }
            }
            (_, Some(c)) if c.0 == agent => c.2 = t,
            _ => {}
        }
    }
    if let Some((_, start, last, until)) = cur {
        total += if now < until { now - start } else { last - start };
    }
    total.max(0.0)
}

/// Returns a card's (progress, column, status its column stands for) from its fields, its text and its subtask rows: its own progress when it has no checklist and no subtasks, else the mean over its checklist items (0 or 100 each) and its subtasks (100 when done, else their progress or 0), rounded half to even and never above 99 while a subtask is not done; a card with a subtask in a column standing for doing, final or done counts as started.
fn settle(card: &Map<String, Value>, md: &str, kids: Option<&[(Map<String, Value>, Option<String>)]>, lanes: &[Lane]) -> (Option<i64>, String, Option<String>) {
    let items = derive::checklist(md);
    let done = items.iter().filter(|i| i.1).count();
    let prog = match kids {
        None if items.is_empty() => card.get("progress").and_then(Value::as_i64),
        _ => {
            let ks = kids.unwrap_or_default();
            let sum: i64 = done as i64 * 100
                + ks.iter().map(|(k, st)| if st.as_deref() == Some("done") { 100 } else { k.get("progress").and_then(Value::as_i64).unwrap_or(0) }).sum::<i64>();
            let whole = ks.iter().all(|(_, st)| st.as_deref() == Some("done"));
            Some(derive::round_half_even(sum as f64 / (items.len() + ks.len()) as f64).min(if whole { 100 } else { 99 }))
        }
    };
    let moving = kids.is_some_and(|ks| ks.iter().any(|(_, st)| matches!(st.as_deref(), Some("doing" | "final" | "done"))));
    let (column, state) = if moving && !card.contains_key("started") {
        let mut c = card.clone();
        c.insert("started".into(), json!(true));
        lanes::place(lanes, &c, prog)
    } else {
        lanes::place(lanes, card, prog)
    };
    (prog, column, state)
}

type Row = (Map<String, Value>, Option<String>);

struct Tree {
    raw: HashMap<String, (Map<String, Value>, String)>,
    kids_of: HashMap<String, Vec<String>>,
    rows: HashMap<String, Row>,
}

impl Tree {
    /// Returns the subtask row ({id, title, column, progress}, the status its column stands for) of card `id`, settling its own subtasks first so progress climbs the whole tree; rows already built are reused, and a subtask already on `path` (a cycle) is left out.
    fn row(&mut self, id: &str, lanes: &[Lane], path: &mut Vec<String>) -> Row {
        if let Some(r) = self.rows.get(id) {
            return r.clone();
        }
        path.push(id.to_string());
        let ids: Vec<String> = self.kids_of.get(id).into_iter().flatten().filter(|k| !path.contains(k)).cloned().collect();
        let kids: Vec<Row> = ids.iter().map(|k| self.row(k, lanes, path)).collect();
        path.pop();
        let (card, md) = &self.raw[id];
        let (prog, col, state) = settle(card, md, (!kids.is_empty()).then_some(kids.as_slice()), lanes);
        let row = (json!({"id": id, "title": card.get("title"), "column": col, "progress": prog}).as_object().cloned().unwrap_or_default(), state);
        self.rows.insert(id.to_string(), row.clone());
        row
    }
}

/// Appends to `out` the subtask tree of card `cid` depth first, each row with its `depth` (0 for the card's own subtasks); a card already on `path` is not entered again.
fn flatten(children: &HashMap<String, Vec<Row>>, cid: &str, depth: i64, path: &mut Vec<String>, out: &mut Vec<Value>) {
    path.push(cid.to_string());
    for (k, _) in children.get(cid).into_iter().flatten() {
        let id = k.get("id").and_then(Value::as_str).unwrap_or_default().to_string();
        if path.contains(&id) {
            continue;
        }
        let mut row = k.clone();
        row.insert("depth".into(), json!(depth));
        out.push(Value::Object(row));
        flatten(children, &id, depth + 1, path, out);
    }
    path.pop();
}

pub struct Projections {
    pub messages_open: HashMap<String, i64>,
    pub requests_open: HashMap<String, i64>,
    pub files_count: HashMap<String, i64>,
    pub claims: HashMap<String, Map<String, Value>>,
    pub lanes: Vec<Lane>,
    pub children: HashMap<String, Vec<(Map<String, Value>, Option<String>)>>,
}

/// Returns the base status of a card view: its `state` when the view has one (null for a column that stands for no status), else its column.
pub fn state_of(c: &Map<String, Value>) -> Option<&str> {
    match c.get("state") {
        Some(v) => v.as_str(),
        None => c.get("column").and_then(Value::as_str),
    }
}

const SAID: &str = "NOT (COALESCE(kind, '') = 'note' AND instr(line, '\"auto\":\"subagent\"') > 0 AND (instr(line, '\"note\":\"subagent:') > 0 OR instr(line, '\"note\":\"subagent\"') > 0))";

impl Board {
    /// Returns the board's card ids in display order (numeric ids by value, then the others alphabetically).
    pub fn card_ids(&self, conn: &Connection) -> Result<Vec<String>> {
        let mut st = conn.prepare_cached("SELECT id FROM cards WHERE board = ?1").map_err(sql_err)?;
        let mut ids: Vec<String> = st.query_map([&self.id], |r| r.get(0)).map_err(sql_err)?.filter_map(|r| r.ok()).collect();
        sort_ids(&mut ids);
        Ok(ids)
    }

    /// Returns a card's events in history order, without those `SAID` leaves out, each as the JSON object devboard 0.7 wrote (ts, by, kind, then the other keys).
    pub fn events(&self, conn: &Connection, cid: &str) -> Result<Vec<Map<String, Value>>> {
        let mut st = conn.prepare_cached(&format!("SELECT line FROM events WHERE board = ?1 AND card = ?2 AND {SAID} ORDER BY seq")).map_err(sql_err)?;
        let lines: Vec<String> = st.query_map(params![self.id, cid], |r| r.get(0)).map_err(sql_err)?.filter_map(|r| r.ok()).collect();
        Ok(lines.iter().filter_map(|l| serde_json::from_str::<Value>(l).ok()).filter_map(|v| v.as_object().cloned()).collect())
    }

    /// Returns the per-card counters of the board read from the projections: open messages to the agent, open requests to the user, attachments, active (unexpired) claims ({agent, since, until, note}, plus session and host when the claim recorded them), the board's columns, and per parent card its subtasks (divider and link cards left out) in display order as ({id, title, column, progress}, the status their column stands for), each subtask's progress and column settled from its own subtasks first.
    pub fn projections(&self, conn: &Connection) -> Result<Projections> {
        let mut p = Projections {
            messages_open: HashMap::new(),
            requests_open: HashMap::new(),
            files_count: HashMap::new(),
            claims: HashMap::new(),
            lanes: self.lanes(),
            children: HashMap::new(),
        };
        let mut st = conn
            .prepare_cached("SELECT id, json FROM cards WHERE board = ?1 AND json_extract(json, '$.parent') IS NOT NULL AND json_extract(json, '$.kind') IS NULL")
            .map_err(sql_err)?;
        let kids: Vec<(String, String)> = st.query_map([&self.id], |r| Ok((r.get(0)?, r.get(1)?))).map_err(sql_err)?.filter_map(|r| r.ok()).collect();
        let mut tree = Tree { raw: HashMap::new(), kids_of: HashMap::new(), rows: HashMap::new() };
        for (id, json) in kids {
            let Ok(Value::Object(card)) = serde_json::from_str::<Value>(&json) else { continue };
            let Some(parent) = card.get("parent").and_then(Value::as_str).map(str::to_string) else { continue };
            let md = String::from_utf8_lossy(&self.read_md(conn, &id)).into_owned();
            tree.kids_of.entry(parent).or_default().push(id.clone());
            tree.raw.insert(id, (card, md));
        }
        for ids in tree.kids_of.values_mut() {
            sort_ids(ids);
        }
        let parents: Vec<String> = tree.kids_of.keys().cloned().collect();
        for parent in parents {
            let ids = tree.kids_of[&parent].clone();
            let list = ids.iter().map(|id| tree.row(id, &p.lanes, &mut vec![parent.clone()])).collect();
            p.children.insert(parent, list);
        }
        let mut st = conn
            .prepare_cached("SELECT card, to_, count(*) FROM messages WHERE board = ?1 AND open = 1 GROUP BY card, to_")
            .map_err(sql_err)?;
        let rows = st.query_map([&self.id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?))).map_err(sql_err)?;
        for (card, to, n) in rows.flatten() {
            if to == "user" {
                p.requests_open.insert(card, n);
            } else if to == "agent" {
                p.messages_open.insert(card, n);
            }
        }
        let mut st = conn.prepare_cached("SELECT card, count(*) FROM files WHERE board = ?1 GROUP BY card").map_err(sql_err)?;
        for (card, n) in st.query_map([&self.id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))).map_err(sql_err)?.flatten() {
            p.files_count.insert(card, n);
        }
        let mut st = conn
            .prepare_cached("SELECT card, agent, since, until, note, session, host FROM claims WHERE board = ?1 AND until_ts > ?2")
            .map_err(sql_err)?;
        let rows = st
            .query_map(params![self.id, now_ts()], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    json!({"agent": r.get::<_, String>(1)?, "since": r.get::<_, Option<String>>(2)?, "until": r.get::<_, Option<String>>(3)?, "note": r.get::<_, Option<String>>(4)?}),
                    r.get::<_, Option<String>>(5)?,
                    r.get::<_, Option<String>>(6)?,
                ))
            })
            .map_err(sql_err)?;
        for (card, claim, session, host) in rows.flatten() {
            let mut c = claim.as_object().cloned().unwrap_or_default();
            for (k, v) in [("session", session), ("host", host)] {
                if let Some(v) = v.filter(|v| !v.is_empty()) {
                    c.insert(k.into(), json!(v));
                }
            }
            p.claims.insert(card, c);
        }
        Ok(p)
    }

    /// Builds a card view: the stored fields (with `archived: true` also when the card sits in an archived column) followed by progress, progress_source, checklist ([total, done] or null), children ([total, done] of its own subtasks, only for a card with subtasks), column, state (only when the column is not a base one: the status it stands for, or null), etag, messages_open, requests_open, files_count and claimed_by. Progress and column come from `settle`, each subtask's progress already climbed from its own subtasks; progress_source is `subtasks`, `checklist` or `manual`.
    pub fn build_view(&self, card: Map<String, Value>, md: &str, etag: String, p: &Projections) -> Map<String, Value> {
        let cid = card.get("id").and_then(Value::as_str).unwrap_or("").to_string();
        let items = derive::checklist(md);
        let done = items.iter().filter(|i| i.1).count();
        let kids = p.children.get(&cid).filter(|k| !k.is_empty());
        let (prog, column, state) = settle(&card, md, kids.map(Vec::as_slice), &p.lanes);
        let mut v = card;
        v.insert("progress".into(), json!(prog));
        let source = if kids.is_some() { "subtasks" } else if items.is_empty() { "manual" } else { "checklist" };
        v.insert("progress_source".into(), json!(source));
        v.insert("checklist".into(), if items.is_empty() { Value::Null } else { json!([items.len(), done]) });
        if let Some(ks) = kids {
            v.insert("children".into(), json!([ks.len(), ks.iter().filter(|k| k.1.as_deref() == Some("done")).count()]));
        }
        if !derive::COLUMNS.contains(&column.as_str()) {
            v.insert("state".into(), json!(state));
        }
        if p.lanes.iter().any(|l| l.archived && l.key == column) {
            v.insert("archived".into(), json!(true));
        }
        v.insert("column".into(), json!(column));
        v.insert("etag".into(), json!(etag));
        v.insert("messages_open".into(), json!(p.messages_open.get(&cid).copied().unwrap_or(0)));
        v.insert("requests_open".into(), json!(p.requests_open.get(&cid).copied().unwrap_or(0)));
        v.insert("files_count".into(), json!(p.files_count.get(&cid).copied().unwrap_or(0)));
        v.insert("claimed_by".into(), p.claims.get(&cid).cloned().map(Value::Object).unwrap_or(Value::Null));
        v
    }

    /// Adds `stale` to the views of the cards that are behind (see `derive::Pulse::stale`), among those that are open (not archived, no divider or link) in a column standing for doing or final. One query reads the kind, time and `auto` of the events of those cards alone, whatever the number of cards.
    fn mark_stale(&self, conn: &Connection, views: &mut [Map<String, Value>]) -> Result<()> {
        let open = |v: &&Map<String, Value>| matches!(state_of(v), Some("doing" | "final")) && !v.contains_key("archived") && !v.contains_key("kind");
        let ids: Vec<&str> = views.iter().filter(open).filter_map(|v| v.get("id").and_then(Value::as_str)).collect();
        if ids.is_empty() {
            return Ok(());
        }
        let ids = json!(ids).to_string();
        let mut st = conn
            .prepare_cached(&format!(
                "SELECT card, kind, ts, CASE WHEN kind <> 'note' OR instr(line, '\"auto\":\"') = 0 THEN NULL WHEN instr(line, '\"auto\":\"commit\"') > 0 THEN 'commit' ELSE 'other' END
                 FROM events WHERE board = ?1 AND card IN (SELECT value FROM json_each(?2)) AND kind NOT IN ('claim', 'release') AND {SAID} ORDER BY card, seq",
            ))
            .map_err(sql_err)?;
        let rows = st
            .query_map(params![self.id, ids], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?.unwrap_or_default(), r.get::<_, Option<String>>(3)?))
            })
            .map_err(sql_err)?;
        let mut pulses: HashMap<String, derive::Pulse> = HashMap::new();
        for (card, kind, ts, auto) in rows.flatten() {
            pulses.entry(card).or_default().add(&kind, auto.as_deref(), &ts);
        }
        let now = now_ts();
        for v in views {
            let stale = v.get("id").and_then(Value::as_str).and_then(|id| pulses.get(id)).and_then(|p| p.stale(now));
            if let Some(s) = stale {
                v.insert("stale".into(), s);
            }
        }
        Ok(())
    }

    /// Returns the view of one card (see `build_view`), with `stale` when it is behind (see `mark_stale`).
    pub fn view(&self, conn: &Connection, cid: &str) -> Result<Map<String, Value>> {
        let (card, md, etag) = self.read_card(conn, cid)?;
        let p = self.projections(conn)?;
        let mut v = [self.build_view(card, &md, etag, &p)];
        self.mark_stale(conn, &mut v)?;
        let [v] = v;
        Ok(v)
    }

    /// Returns whether card `cid` would sit in Done if nothing pinned it to a column: its checklist, subtasks and progress are at 100 and it is not blocked or waiting.
    pub(super) fn complete(&self, conn: &Connection, cid: &str) -> Result<bool> {
        let (mut card, md, etag) = self.read_card(conn, cid)?;
        card.remove("status");
        Ok(state_of(&self.build_view(card, &md, etag, &self.projections(conn)?)) == Some("done"))
    }

    /// Returns the views of every card that is not archived (see `build_view`) in display order, reading each card row once, the projections once, and each card text from the cache when its file has not changed (see `file_stamp`).
    pub fn cards(&self, conn: &Connection) -> Result<Vec<Map<String, Value>>> {
        self.cards_with(conn, true)
    }

    /// Returns the card views like `cards`, with an empty etag when `with_etag` is false (for text output, which never shows it).
    pub fn cards_with(&self, conn: &Connection, with_etag: bool) -> Result<Vec<Map<String, Value>>> {
        Ok(self.all_cards(conn, with_etag)?.into_iter().filter(|c| c.get("archived").is_none()).collect())
    }

    /// Returns the views of every card of the board, archived ones included, like `cards_with`, with `stale` on those that are behind (see `mark_stale`).
    pub fn all_cards(&self, conn: &Connection, with_etag: bool) -> Result<Vec<Map<String, Value>>> {
        let p = self.projections(conn)?;
        let mut st = conn.prepare_cached("SELECT id, json FROM cards WHERE board = ?1").map_err(sql_err)?;
        let rows: Vec<(String, String)> =
            st.query_map([&self.id], |r| Ok((r.get(0)?, r.get(1)?))).map_err(sql_err)?.filter_map(|r| r.ok()).collect();
        let mut by_id: HashMap<String, String> = rows.into_iter().collect();
        let mut ids: Vec<String> = by_id.keys().cloned().collect();
        sort_ids(&mut ids);
        let mut cache: HashMap<String, (i64, i64, Vec<u8>)> = HashMap::new();
        if let Ok(mut st) = conn.prepare_cached("SELECT card, mtime_ns, size, text FROM md_cache WHERE board = ?1") {
            if let Ok(rows) = st.query_map([&self.id], |r| Ok((r.get::<_, String>(0)?, (r.get(1)?, r.get(2)?, r.get(3)?)))) {
                cache.extend(rows.flatten());
            }
        }
        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            let json = by_id.remove(&id).unwrap_or_default();
            let path = self.md_path(&id);
            let md = match (crate::store::board::file_stamp(&path), cache.remove(&id)) {
                (Some((m, s)), Some((cm, cs, text))) if m == cm && s == cs => text,
                (None, _) if !path.exists() => Vec::new(),
                _ => std::fs::read(&path).unwrap_or_default(),
            };
            let etag = if with_etag { etag_of(json.as_bytes(), &md) } else { String::new() };
            let card = match serde_json::from_str::<Value>(&json) {
                Ok(Value::Object(o)) => o,
                _ => Map::new(),
            };
            out.push(self.build_view(card, &String::from_utf8_lossy(&md), etag, &p));
        }
        self.mark_stale(conn, &mut out)?;
        Ok(out)
    }

    /// Returns a card view (with `stale` when it is behind, see `mark_stale`) plus `subtasks` (only when it has some: its whole subtask tree depth first, as {id, title, column, progress, depth} with depth 0 for its own subtasks), `advance` (only when its column has a next one, as {to, when}), `md`, `events` (the last `events` of them; 0 means all, a negative n drops the first |n|; each with `back` when an agent session wrote it, see `with_back`), `messages`, `files`, `unsaid` (only when some message was deleted: the deleted messages, see `said_of`), `detached` (only when some detached file can still come back: those records, see `filed_of` and `kept`) and `worked` (the whole seconds agents spent on it, see `worked_of`).
    pub fn detail(&self, conn: &Connection, cid: &str, events: i64) -> Result<Map<String, Value>> {
        let (card, md, etag) = self.read_card(conn, cid)?;
        let p = self.projections(conn)?;
        let mut subtasks = Vec::new();
        flatten(&p.children, cid, 0, &mut Vec::new(), &mut subtasks);
        let mut v = [self.build_view(card, &md, etag, &p)];
        self.mark_stale(conn, &mut v)?;
        let [mut v] = v;
        if !subtasks.is_empty() {
            v.insert("subtasks".into(), Value::Array(subtasks));
        }
        let col = v.get("column").and_then(Value::as_str).unwrap_or("");
        if let Some(l) = p.lanes.iter().find(|l| l.key == col && l.next.is_some()) {
            v.insert("advance".into(), json!({"to": l.next, "when": l.when}));
        }
        let evs = self.events(conn, cid)?;
        let shown: Vec<Value> = tail_of(&evs, events).iter().cloned().map(|e| Value::Object(with_back(e))).collect();
        v.insert("md".into(), json!(md));
        v.insert("events".into(), Value::Array(shown));
        let (said, unsaid) = said_of(&evs);
        let (files, detached) = filed_of(&evs);
        let detached: Vec<Map<String, Value>> = detached.into_iter().filter(|f| self.kept(cid, f)).collect();
        v.insert("messages".into(), Value::Array(said.into_iter().map(Value::Object).collect()));
        v.insert("files".into(), Value::Array(files.into_iter().map(Value::Object).collect()));
        if !unsaid.is_empty() {
            v.insert("unsaid".into(), Value::Array(unsaid.into_iter().map(Value::Object).collect()));
        }
        if !detached.is_empty() {
            v.insert("detached".into(), Value::Array(detached.into_iter().map(Value::Object).collect()));
        }
        v.insert("worked".into(), json!(worked_of(&evs, now_ts()).round() as i64));
        Ok(v)
    }

    /// Returns the board timeline: every event (without those `SAID` leaves out) with `card`, `seq` (its index in the card's history) and, for an event an agent session wrote, `back` (see `with_back`) added, sorted newest first by (time, card id as text, seq), limited to the first `limit` (0 means all). SQLite sorts and cuts, so only the returned events are parsed.
    pub fn history(&self, conn: &Connection, limit: i64) -> Result<Vec<Map<String, Value>>> {
        let mut st = conn
            .prepare_cached(&format!(
                "SELECT card, line, n FROM (SELECT card, line, ts, seq, ROW_NUMBER() OVER (PARTITION BY card ORDER BY seq) - 1 AS n                  FROM events WHERE board = ?1 AND card <> '' AND {SAID}) ORDER BY COALESCE(julianday(ts), 0) DESC, card DESC, n DESC LIMIT ?2",
            ))
            .map_err(sql_err)?;
        let rows: Vec<(String, String, i64)> = st
            .query_map(params![self.id, if limit > 0 { limit } else { -1 }], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .map_err(sql_err)?
            .filter_map(|r| r.ok())
            .collect();
        let all: Vec<Map<String, Value>> = rows
            .into_iter()
            .filter_map(|(card, line, n)| {
                let mut ev = serde_json::from_str::<Value>(&line).ok()?.as_object()?.clone();
                ev.insert("card".into(), json!(card));
                ev.insert("seq".into(), json!(n));
                Some(with_back(ev))
            })
            .collect();
        Ok(head_of(all, limit))
    }

    /// Returns the cards that are blocked or waiting, or sit in a column that stands for blocked.
    pub fn pending(&self, conn: &Connection) -> Result<Vec<Map<String, Value>>> {
        Ok(self
            .cards(conn)?
            .into_iter()
            .filter(|c| {
                crate::model::text::truthy(c.get("blocked"))
                    || crate::model::text::truthy(c.get("waiting"))
                    || state_of(c) == Some("blocked")
            })
            .collect())
    }

    /// Returns an opaque change token of the board: 12 hex digits of sha1 over its metadata, its newest event number and the name, modification time and size of every card text file, so any write (including a text edit made outside devboard) changes it.
    pub fn rev(&self, conn: &Connection) -> Result<String> {
        use sha1::{Digest, Sha1};
        let mut h = Sha1::new();
        h.update(serde_json::to_string(&self.meta).unwrap_or_default());
        let seq: Option<i64> = conn.query_row("SELECT max(seq) FROM events WHERE board = ?1", [&self.id], |r| r.get(0)).map_err(sql_err)?;
        h.update(format!("{seq:?};"));
        if let Ok(rd) = std::fs::read_dir(self.dir.join("cards")) {
            let mut names: Vec<_> = rd.flatten().filter(|e| !e.file_name().to_string_lossy().starts_with('.')).collect();
            names.sort_by_key(|e| e.file_name());
            for e in names {
                if let Ok(m) = e.metadata() {
                    let mtime = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_nanos()).unwrap_or(0);
                    h.update(format!("{}:{}:{};", e.file_name().to_string_lossy(), mtime, m.len()));
                }
            }
        }
        Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect::<String>()[..12].to_string())
    }
}

/// Returns the last `n` items (all items for n = 0; a negative n drops the first |n|).
pub fn tail_of<T: Clone>(items: &[T], n: i64) -> Vec<T> {
    let len = items.len() as i64;
    let start = if n == 0 { 0 } else if n > 0 { (len - n).max(0) } else { (-n).min(len) };
    items[start as usize..].to_vec()
}

/// Returns the first `limit` items (all items for limit = 0; a negative limit drops the last |limit|).
pub fn head_of<T>(mut items: Vec<T>, limit: i64) -> Vec<T> {
    let len = items.len() as i64;
    let end = if limit == 0 { len } else if limit > 0 { limit.min(len) } else { (len + limit).max(0) };
    items.truncate(end as usize);
    items
}

#[cfg(test)]
mod tests {
    use super::worked_of;
    use crate::model::time::iso;
    use serde_json::{json, Map, Value};

    fn ev(kind: &str, who: &str, at: f64, until: f64) -> Map<String, Value> {
        let key = if kind == "claim" { "agent" } else { "by" };
        match json!({"kind": kind, key: who, "ts": iso(at), "until_ts": until}) {
            Value::Object(o) => o,
            _ => unreachable!(),
        }
    }

    #[test]
    fn worked_time_sums_claim_periods() {
        let h = 3600.0;
        let evs = vec![
            ev("claim", "claude", 0.0, 2.0 * h),
            ev("set", "claude", 0.5 * h, 0.0),
            ev("release", "claude", h, 0.0),
            ev("claim", "codex", 10.0 * h, 12.0 * h),
            ev("set", "codex", 10.25 * h, 0.0),
            ev("set", "user", 20.0 * h, 0.0),
            ev("claim", "claude", 30.0 * h, 32.0 * h),
        ];
        assert_eq!(worked_of(&evs, 30.5 * h), h + 0.25 * h + 0.5 * h);
        assert_eq!(worked_of(&evs[..4], 10.0 * h + 60.0), h + 60.0);
    }
}

impl Board {
    /// Returns when card `cid` started as (time, true): the first event that set `started`, gave it a progress above 0, pinned it to a column standing for doing, final or done, or ticked a checklist item; else (the time of its first event, false), the moment it was created; None for a card with no events.
    pub fn started_at(&self, conn: &Connection, cid: &str) -> Result<Option<(String, bool)>> {
        let evs = self.events(conn, cid)?;
        let lanes = self.lanes();
        let working = |st: &str| lanes::find(&lanes, st).ok().and_then(|l| l.status.clone()).is_some_and(|s| matches!(s.as_str(), "doing" | "final" | "done"));
        let began = |e: &Map<String, Value>| {
            let new = |k: &str| e.get("changes").and_then(|c| c.get(k)).and_then(|p| p.get(1)).cloned().unwrap_or(Value::Null);
            new("started") == json!(true)
                || new("progress").as_i64().is_some_and(|p| p > 0)
                || new("status").as_str().is_some_and(working)
                || (e.get("kind").and_then(Value::as_str) == Some("check") && e.get("done") == Some(&json!(true)))
        };
        let ts = |e: &Map<String, Value>| e.get("ts").and_then(Value::as_str).unwrap_or_default().to_string();
        Ok(match evs.iter().find(|e| began(e)) {
            Some(e) => Some((ts(e), true)),
            None => evs.first().map(|e| (ts(e), false)),
        })
    }
}

/// Returns event `ev` with `back`, the way back to the agent session that wrote it (see `board::back_link`), added when it names a session.
pub fn with_back(mut ev: Map<String, Value>) -> Map<String, Value> {
    if let Some(b) = crate::store::board::back_link(&ev) {
        ev.insert("back".into(), json!(b));
    }
    ev
}
