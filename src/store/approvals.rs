use crate::error::{BoardError, Result};
use crate::model::derive::checklist;
use crate::model::ids::check_by;
use crate::model::lanes;
use crate::store::board::{append_board_event, Board};
use crate::store::db::{sql_err, Db};
use crate::store::hands::OTHERS;
use crate::store::owner::{me, sent_by};
use rusqlite::{params, Connection};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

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

/// Returns the last word of the person on a card with fields `card`, text `md` and the approvals `given` on it, the oldest first, `after` being what other people changed since the person's (see `Lock::since`), which is then all of `changed`; when the person gave none, the newest of someone else, whose name comes in `other`; None without any.
fn last(given: &[Word], card: &Map<String, Value>, md: &str, after: Option<String>) -> Option<Approval> {
    let w = given.iter().rev().find(|w| w.who.is_none()).or(given.last())?;
    let a = &w.ev["approval"];
    let s = |v: Option<&Value>| v.and_then(Value::as_str).unwrap_or("").to_string();
    let withdrawn = a["withdrawn"] == json!(true);
    Some(Approval {
        ts: s(w.ev.get("ts")),
        by: s(w.ev.get("by")),
        quote: s(a.get("quote")),
        covers: s(a.get("covers")),
        not: s(a.get("not")),
        withdrawn,
        changed: match after.filter(|_| w.who.is_none()) {
            _ if withdrawn => Vec::new(),
            Some(what) => vec![what],
            None => changed(&a["of"], &basis(card, md)),
        },
        other: w.who.clone(),
    })
}

/// Returns the columns that the metadata `meta` of a board marks as waiting for the person's approval.
fn marked(meta: &Map<String, Value>) -> Vec<String> {
    listed(meta.get(GATES))
}

/// Returns the texts of list `v`.
fn listed(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array).into_iter().flatten().filter_map(|v| v.as_str().map(str::to_string)).collect()
}

/// Returns the columns of board `b` whose cards are only candidates until the person approves them (see `set_gate`): the ones its metadata marks and the ones only someone else unmarked, since only the person here, or an agent of theirs, turns an approval column off on this computer.
pub fn gates(conn: &Connection, b: &Board) -> Result<Vec<String>> {
    let me = me(conn);
    let mut st = conn.prepare_cached("SELECT seq, line, actor FROM events WHERE board = ?1 AND card = '' AND kind = 'columns' ORDER BY seq").map_err(sql_err)?;
    let rows = st.query_map([&b.id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map_err(sql_err)?;
    let evs = rows.flatten().filter_map(|(seq, line, actor): (i64, String, Option<String>)| {
        let ev: Map<String, Value> = serde_json::from_str(&line).ok()?;
        let who = sent_by(&ev, actor.as_deref(), me.as_deref());
        ev.contains_key(GATES).then_some((seq, ev, who))
    });
    let (mut mine, theirs): (Vec<_>, Vec<_>) = evs.partition(|e| e.2.is_none());
    mine.sort_by(|a, b| time(&a.1).total_cmp(&time(&b.1)));
    let (mut on, mut off): (Vec<String>, HashMap<String, i64>) = (Vec::new(), HashMap::new());
    for (seq, ev, _) in &mine {
        let list = listed(ev.get(GATES));
        let now = match ev.get("key").and_then(Value::as_str) {
            Some(k) if list.iter().any(|x| x == k) => on.iter().cloned().chain([k.to_string()]).collect(),
            Some(k) => on.iter().filter(|x| *x != k).cloned().collect(),
            None => list,
        };
        off.extend(on.iter().cloned().chain(ev.get("key").and_then(Value::as_str).map(str::to_string)).filter(|k| !now.contains(k)).map(|k| (k, *seq)));
        on = now;
    }
    for (seq, ev, _) in &theirs {
        let keys = ev.get("key").and_then(Value::as_str).map_or_else(|| listed(ev.get(GATES)), |k| vec![k.to_string()]);
        on.extend(keys.into_iter().filter(|k| off.get(k).is_none_or(|at| at < seq)));
    }
    let mut out = marked(&b.meta);
    for k in on {
        if !out.contains(&k) {
            out.push(k);
        }
    }
    Ok(out)
}

/// Makes the cards of column `key` of board `b` candidates until the person approves them (`on`), so `next` does not offer them, or clears that; stored in the board metadata beside the columns, with every other one `gates` returns, and logged as a `columns` board event, in one transaction. Writes nothing when it already is that way in both. Fails with `unknown column <repr>; columns: <keys>`.
pub fn set_gate(db: &mut Db, b: &mut Board, key: &str, on: bool, by: &str) -> Result<()> {
    let by = check_by(by)?;
    let home = db.home.clone();
    db.write(|ctx| {
        *b = Board::open(ctx.tx, &home, &b.id)?;
        let ls = b.lanes();
        lanes::find(&ls, key)?;
        let mut keys = gates(ctx.tx, b)?;
        if [&keys, &marked(&b.meta)].iter().all(|l| l.iter().any(|k| k == key) == on) {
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

struct Word {
    seq: i64,
    ev: Map<String, Value>,
    who: Option<String>,
}

struct Mark {
    seq: i64,
    ts: f64,
    name: String,
    what: &'static str,
    who: String,
}

impl Mark {
    /// Returns whether the person's yes `w` was given with this change in sight: it is among the ones the yes says it saw or, for a yes of an older version, which says none, it came before it in the history here, and by its date too when the yes is on another card (`far`).
    fn covered(&self, w: &Word, far: bool) -> bool {
        match w.ev["approval"].get("seen").and_then(Value::as_array) {
            Some(seen) => seen.iter().any(|s| s == self.name.as_str()),
            None => self.seq < w.seq && (!far || self.ts <= time(&w.ev)),
        }
    }

    /// Returns the change and who made it, as `text changed by bia`.
    fn told(&self) -> String {
        format!("{} by {}", self.what, self.who)
    }
}

#[derive(Default)]
struct Past {
    marks: Vec<Mark>,
    moved: Option<String>,
    link: Option<String>,
    status: Value,
    archived: bool,
}

struct Consent {
    holds: bool,
    why: Option<String>,
    own: Option<String>,
}

/// What decides whether a card of a board waits for the person's approval, read from its history: an event counts as the person's when nobody else sent it (see `owner::sent_by`), whatever it says.
struct Lock<'a> {
    b: &'a Board,
    conn: &'a Connection,
    me: Option<String>,
    gates: Vec<String>,
    lanes: Option<(Vec<lanes::Lane>, String)>,
    all: Option<(HashSet<String>, HashMap<String, Rc<Vec<Word>>>)>,
    pasts: HashMap<String, Rc<Past>>,
}

/// Returns when event `ev` says it was written, 0 when it does not.
fn time(ev: &Map<String, Value>) -> f64 {
    ev.get("ts").and_then(Value::as_str).and_then(crate::model::time::parse_ts).unwrap_or(0.0)
}

/// Returns the short name of event line `line`, the same on every computer: 96 bits of its SHA-256.
fn name(line: &str) -> String {
    crate::login::challenge(line).chars().take(16).collect()
}

/// Returns what event `ev` changed of what a person approves on a card, in words: that it was created, its text, title, brief or next step, the card it is under or whether it is a divider; None for any other event. A conflict the sync settled counts as a change of the fields it names.
fn content(ev: &Map<String, Value>) -> Option<&'static str> {
    let kind = ev.get("kind").and_then(Value::as_str).unwrap_or("");
    let on = |k: &str| [ev.get("changes"), ev.get("fields").filter(|_| kind == "conflict")].into_iter().flatten().any(|c| c.get(k).is_some());
    match kind {
        "create" => return Some("created"),
        "text" | "items" => return Some("text changed"),
        _ => {}
    }
    let words = [(crate::sync::TEXT, "text changed"), ("title", "title changed"), ("brief", "brief changed"), ("next", "next step changed"), ("parent", "moved to another card"), ("kind", "kind changed")];
    words.iter().find(|(k, _)| on(k)).map(|(_, what)| *what)
}

/// Returns whether work on a card in column `key` with status `st` is offered, `ls` being the columns: it is to do, started or final, and the column is not one for later.
fn offered(ls: &[lanes::Lane], key: &str, st: Option<&str>) -> bool {
    matches!(st, Some("todo" | "doing" | "final")) && !ls.iter().any(|l| l.key == key && l.later)
}

impl<'a> Lock<'a> {
    /// Reads what the cards of board `b` share: with `gates`, the columns that ask for approval, also the columns as the person here left them and who changed them since. `whole` reads the approvals of every card and which cards have events of others at once, for a question about many cards.
    fn new(b: &'a Board, conn: &'a Connection, gates: Vec<String>, whole: bool) -> Result<Lock<'a>> {
        let mut l = Lock { b, conn, me: me(conn), gates, lanes: None, all: None, pasts: HashMap::new() };
        if !l.gates.is_empty() {
            l.lanes = l.left_lanes()?;
        }
        if whole {
            let mut st = conn.prepare_cached(&format!("SELECT DISTINCT card FROM events WHERE board = ?1 AND card <> '' AND {OTHERS}")).map_err(sql_err)?;
            let others = st.query_map(params![b.id, l.me], |r| r.get(0)).map_err(sql_err)?.flatten().collect();
            let mut st = conn.prepare_cached("SELECT card, seq, line, actor FROM events WHERE board = ?1 AND kind = 'note' AND instr(line, '\"approval\"') > 0 ORDER BY seq").map_err(sql_err)?;
            let rows = st.query_map([&b.id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).map_err(sql_err)?;
            let mut words: HashMap<String, Vec<Word>> = HashMap::new();
            for (card, seq, line, actor) in rows.flatten() {
                words.entry(card).or_default().extend(l.word(seq, line, actor));
            }
            l.all = Some((others, words.into_iter().map(|(k, v)| (k, Rc::new(v))).collect()));
        }
        Ok(l)
    }

    /// Returns the columns as the last `columns` event of the person here left them, or as the board began when they have none, and the name of who changed them after that; None when nobody else did.
    fn left_lanes(&self) -> Result<Option<(Vec<lanes::Lane>, String)>> {
        let mut st = self.conn.prepare_cached("SELECT line, actor FROM events WHERE board = ?1 AND card = '' AND kind IN ('columns', 'conflict') ORDER BY seq DESC").map_err(sql_err)?;
        let rows = st.query_map([&self.b.id], |r| Ok((r.get(0)?, r.get(1)?))).map_err(sql_err)?;
        let (mut by, mut meta) = (None, self.b.meta.clone());
        meta.remove("lanes");
        for (line, actor) in rows.flatten() {
            let (line, actor): (String, Option<String>) = (line, actor);
            let Ok(ev) = serde_json::from_str::<Map<String, Value>>(&line) else { continue };
            let who = sent_by(&ev, actor.as_deref(), self.me.as_deref());
            let changed = ev.contains_key("lanes") || ev.get("fields").is_some_and(|f| f.get("lanes").is_some());
            match (who, ev.get("lanes")) {
                (Some(w), _) if changed => by = by.or(Some(w)),
                (None, Some(ls)) => {
                    meta.insert("lanes".into(), ls.clone());
                    break;
                }
                _ => {}
            }
        }
        Ok(by.map(|w| (lanes::lanes(&meta), w)))
    }

    /// Returns the approval that event `line` holds, None when it holds none.
    fn word(&self, seq: i64, line: String, actor: Option<String>) -> Option<Word> {
        let ev: Map<String, Value> = serde_json::from_str(&line).ok()?;
        let who = sent_by(&ev, actor.as_deref(), self.me.as_deref());
        ev.get("approval").is_some_and(Value::is_object).then_some(Word { seq, who, ev })
    }

    /// Returns the approvals on card `cid`, of anyone, the oldest first.
    fn words(&self, cid: &str) -> Result<Rc<Vec<Word>>> {
        if let Some((_, words)) = &self.all {
            return Ok(words.get(cid).cloned().unwrap_or_default());
        }
        let mut st = self.conn.prepare_cached("SELECT seq, line, actor FROM events WHERE board = ?1 AND card = ?2 AND kind = 'note' AND instr(line, '\"approval\"') > 0 ORDER BY seq").map_err(sql_err)?;
        let rows = st.query_map(params![self.b.id, cid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map_err(sql_err)?;
        Ok(Rc::new(rows.flatten().filter_map(|(seq, line, actor)| self.word(seq, line, actor)).collect()))
    }

    /// Returns what other people did to card `cid`: each change of `content`, who moved it or put it away or back since the person here did, who put it under its parent (see `linked`), and its status and whether it was archived as the person here left it. A card with an event of others and none that creates it counts as created by them, and a text the sync itself settled on such a card counts as a change of theirs.
    fn past(&mut self, cid: &str) -> Result<Rc<Past>> {
        if let Some(p) = self.pasts.get(cid) {
            return Ok(p.clone());
        }
        let mut p = Past::default();
        if self.all.as_ref().is_none_or(|(others, _)| others.contains(cid)) {
            let mut st = self.conn.prepare_cached("SELECT seq, line, actor FROM events WHERE board = ?1 AND card = ?2 ORDER BY seq").map_err(sql_err)?;
            let rows = st.query_map(params![self.b.id, cid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map_err(sql_err)?;
            let mut evs = Vec::new();
            for (seq, line, actor) in rows.flatten() {
                let (seq, line, actor): (i64, String, Option<String>) = (seq, line, actor);
                let Ok(ev) = serde_json::from_str::<Map<String, Value>>(&line) else { continue };
                let who = sent_by(&ev, actor.as_deref(), self.me.as_deref());
                evs.push((seq, line, ev, who));
            }
            let first = evs.iter().find_map(|e| e.3.clone());
            let born = evs.iter().any(|e| e.2.get("kind") == Some(&json!("create")));
            for (seq, line, ev, who) in evs.iter().filter(|_| first.is_some()) {
                let sync = who.is_none() && ev.get("by") == Some(&json!("sync"));
                let settled = sync && ev.get("fields").is_some_and(|f| f.get(crate::sync::TEXT).is_some());
                let who = who.clone().or(settled.then(|| "a sync".to_string()));
                let to = |k: &str| [ev.get("changes").and_then(|c| c.get(k)?.get(1)), ev.get("fields").and_then(|f| f.get(k)?.get("kept"))].into_iter().flatten().next();
                match &who {
                    None if sync => {}
                    Some(w) => {
                        let what = content(ev).or((!born && p.marks.is_empty()).then_some("created"));
                        p.marks.extend(what.map(|what| Mark { seq: *seq, ts: time(ev), name: name(line), what, who: w.clone() }));
                        if to("status").is_some() || to("archived").is_some() {
                            p.moved.get_or_insert_with(|| w.clone());
                        }
                    }
                    None => {
                        if let Some(s) = to("status") {
                            p.status = s.clone();
                        }
                        if let Some(a) = to("archived") {
                            p.archived = a == &json!(true);
                        }
                        if to("status").is_some() || to("archived").is_some() {
                            p.moved = None;
                        }
                    }
                }
            }
            p.link = self.linked(cid, &evs, first)?;
        }
        let p = Rc::new(p);
        self.pasts.insert(cid.to_string(), p.clone());
        Ok(p)
    }

    /// Returns who put card `cid` under the card it is under, from its events `evs`, `first` being the first other person on it: whoever wrote the last event that set `parent`, not counting the ones the sync here writes when it renumbers cards. When that event is of the person here and names another card, or there is none, it is `first`. None when it was the person here.
    fn linked(&self, cid: &str, evs: &[(i64, String, Map<String, Value>, Option<String>)], first: Option<String>) -> Result<Option<String>> {
        let to = |e: &(i64, String, Map<String, Value>, Option<String>)| e.2.get("changes").and_then(|c| c.get("parent")?.get(1)).cloned();
        let sync = |e: &(i64, String, Map<String, Value>, Option<String>)| e.3.is_none() && e.2.get("by") == Some(&json!("sync"));
        let Some(at) = evs.iter().rposition(|e| to(e).is_some() && !sync(e)) else { return Ok(first) };
        let now = self.b.read_card(self.conn, cid)?.0.get("parent").cloned().unwrap_or(Value::Null);
        let renamed = evs[at + 1..].iter().any(|e| to(e).is_some());
        Ok(evs[at].3.clone().or(if renamed || to(&evs[at]) == Some(now) { None } else { first }))
    }

    /// Returns the first change of another person on card `cid` that the yes `w` does not cover (see `Mark::covered`), as `Mark::told` gives it.
    fn since(&mut self, cid: &str, w: Option<&Word>, far: bool) -> Result<Option<String>> {
        Ok(self.past(cid)?.marks.iter().find(|m| w.is_none_or(|w| !m.covered(w, far))).map(Mark::told))
    }

    /// Returns the short names of the changes other people made on card `cid` and on every card under it.
    fn seen(&mut self, cid: &str) -> Result<Vec<String>> {
        let mut st = self.conn.prepare("WITH RECURSIVE t(id) AS (SELECT ?2 UNION SELECT c.id FROM cards c JOIN t ON json_extract(c.json, '$.parent') = t.id WHERE c.board = ?1) SELECT id FROM t").map_err(sql_err)?;
        let ids: Vec<String> = st.query_map(params![self.b.id, cid], |r| r.get(0)).map_err(sql_err)?.flatten().collect();
        let mut out = Vec::new();
        for id in ids {
            out.extend(self.past(&id)?.marks.iter().map(|m| m.name.clone()));
        }
        Ok(out)
    }

    /// Returns the last word of the person on card `cid` (see `last`).
    fn approval(&mut self, cid: &str) -> Result<Option<Approval>> {
        let (card, md, _) = self.b.read_card(self.conn, cid)?;
        let words = self.words(cid)?;
        let after = match words.iter().rev().find(|w| w.who.is_none()) {
            Some(w) => self.since(cid, Some(w), false)?.map(|m| format!("{m} after your yes")),
            None => None,
        };
        Ok(last(&words, &card, &md, after))
    }

    /// Returns whether a yes of the person here covers card `cid`: their last word on it or, when it has none, on the nearest card above it that has one. A yes covers the cards under it only where the person here put them there, and it stops holding when they take it back, when what it approved changes (see `basis`) or when another person changes, after it, something of `content` on any card from this one up to it. `why` says what another person did that keeps it from holding, and `own` the first change of others on this very card that no yes covers.
    fn consent(&mut self, cid: &str) -> Result<Consent> {
        let (mut path, mut put): (Vec<String>, Option<String>) = (Vec::new(), None);
        let mut at = cid.to_string();
        while !path.contains(&at) {
            let Ok((card, md, _)) = self.b.read_card(self.conn, &at) else { break };
            path.push(at.clone());
            let words = self.words(&at)?;
            if let Some(w) = words.iter().rev().find(|w| w.who.is_none()) {
                let mut why = None;
                for id in path.iter().filter(|_| w.ev["approval"]["withdrawn"] != json!(true)) {
                    if why.is_none() {
                        let on = if id == cid { String::new() } else { format!(" on card {id}") };
                        why = self.since(id, Some(w), *id != at)?.map(|m| format!("{m}{on} after your yes"));
                    }
                }
                let own = self.since(cid, Some(w).filter(|_| put.is_none()), cid != at)?;
                let why = why.or(put);
                let holds = why.is_none() && last(&words, &card, &md, None).is_some_and(|a| a.holds());
                return Ok(Consent { holds, why, own });
            }
            let Some(up) = card.get("parent").and_then(Value::as_str) else { break };
            put = put.or(self.past(&at)?.link.as_ref().map(|w| format!("put under card {up} by {w}")));
            at = up.to_string();
        }
        Ok(Consent { holds: false, why: None, own: self.since(cid, None, false)? })
    }

    /// Returns None when the card of view `v` may be offered, else why it waits for the person's yes, `Some(None)` when they just have not given one. Without a yes that holds (see `consent`), a card waits when its column asks for approval, now or as the person here left the card and the columns, and, in any other column, when another person created it, changed what it says, or made it work to do by moving it or changing the columns; one that is done or archived waits for nothing there.
    fn waits(&mut self, v: &Map<String, Value>) -> Result<Option<Option<String>>> {
        let text = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("");
        let state = crate::store::read::state_of(v).map(str::to_string);
        let past = self.past(text("id"))?;
        let now = self.b.lanes();
        let ls = self.lanes.as_ref().map_or(&now, |l| &l.0);
        let mut left = v.clone();
        if past.moved.is_some() {
            left.insert("status".into(), past.status.clone());
        }
        let (home, st) = lanes::place(ls, &left, v.get("progress").and_then(Value::as_i64));
        let gated = |k: &str| self.gates.iter().any(|g| g == k);
        let here = gated(text("column"));
        let was = gated(&home) || left.get("status").and_then(Value::as_str).is_some_and(gated);
        let live = !matches!(state.as_deref(), Some("done")) && v.get("archived") != Some(&json!(true));
        if !here && !live {
            return Ok(None);
        }
        let gone = was || past.moved.is_some() && past.archived || (offered(&now, text("column"), state.as_deref()) && !offered(ls, &home, st.as_deref()));
        let shifted = past.moved.as_ref().map(|w| format!("moved by {w}")).or(self.lanes.as_ref().map(|l| format!("columns changed by {}", l.1)));
        if !here && !gone && past.marks.is_empty() {
            return Ok(None);
        }
        let c = self.consent(text("id"))?;
        Ok(if c.holds {
            None
        } else if here || c.own.is_some() {
            Some(c.why.or(c.own))
        } else if gone {
            Some(c.why.or(shifted))
        } else {
            None
        })
    }
}

impl Board {
    /// Records that the person approved card `cid`: a `note` event whose text is their words `quote`, what the yes `covers` and what it does `not`, and which carries them as `approval` with what the card was then (see `basis`) and, in `seen`, the changes other people had made on it and on the cards under it (see `Lock::seen`), so a later change shows. With `withdrawn`, records that they took it back. Fails with `quote what the person said` for a blank quote and with `say what the approval covers` for a blank `covers` on an approval.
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
            let a = if withdrawn { json!({"quote": quote, "withdrawn": true}) } else { json!({"quote": quote, "covers": covers, "not": not, "of": basis(&card, &md), "seen": Lock::new(self, &ctx.tx, Vec::new(), false)?.seen(cid)?}) };
            self.append_event(ctx, cid, &by, "note", None, Some(&note), vec![("approval", a)], None)?;
            Ok(())
        })
    }

    /// Returns the last word of the person on card `cid` (see `last`).
    pub fn approval(&self, conn: &Connection, cid: &str) -> Result<Option<Approval>> {
        Lock::new(self, conn, Vec::new(), false)?.approval(cid)
    }

    /// Returns whether an approval that holds covers card `cid` (see `Lock::consent`).
    pub fn approved(&self, conn: &Connection, cid: &str) -> Result<bool> {
        Ok(Lock::new(self, conn, Vec::new(), false)?.consent(cid)?.holds)
    }

    /// Adds `candidate` to the views of the cards that wait for the person's approval (see `Lock::waits`), with `waits`, the reason, when that is something another person did. A board without a column that asks for approval (see `gates`) has none.
    pub fn mark_candidates(&self, conn: &Connection, views: &mut [Map<String, Value>]) -> Result<()> {
        let gates = gates(conn, self)?;
        if gates.is_empty() {
            return Ok(());
        }
        let mut lock = Lock::new(self, conn, gates, views.len() > 1)?;
        for v in views {
            if let Some(why) = lock.waits(v)? {
                v.insert("candidate".into(), json!(true));
                v.extend(why.map(|w| ("waits".to_string(), json!(w))));
            }
        }
        Ok(())
    }

    /// Returns (card id, title, last word, see `last`) of every card of the board, not archived, on which someone approved something or took it back, the newest first.
    pub fn approvals(&self, conn: &Connection) -> Result<Vec<(String, String, Approval)>> {
        let mut st = conn.prepare("SELECT DISTINCT card FROM events WHERE board = ?1 AND kind = 'note' AND json_extract(line, '$.approval') IS NOT NULL").map_err(sql_err)?;
        let ids: Vec<String> = st.query_map([&self.id], |r| r.get(0)).map_err(sql_err)?.filter_map(|r| r.ok()).collect();
        let mut out = Vec::new();
        let mut lock = Lock::new(self, conn, Vec::new(), true)?;
        for id in ids {
            let Ok((card, _, _)) = self.read_card(conn, &id) else { continue };
            if card.get("archived") == Some(&json!(true)) {
                continue;
            }
            if let Some(a) = lock.approval(&id)? {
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

    /// Returns a board of Ana with a gate on `todo` and card 1, with card 2 under it, that she approved.
    fn approved(dir: &std::path::Path) -> (Db, Board) {
        let mut db = Db::open_rw(dir).unwrap();
        crate::store::owner::set(&mut db, "Ana").unwrap();
        let mut b = Board::init(&mut db, "p", "P", &[], None, dir).unwrap();
        for (id, parent) in [("1", Value::Null), ("2", json!("1"))] {
            b.add(&mut db, id, id, json!({"parent": parent}).as_object().unwrap().clone(), Some("- [ ] a\n".into()), "ana", None).unwrap();
        }
        set_gate(&mut db, &mut b, "todo", true, "ana").unwrap();
        b.approve(&mut db, "1", "go", "all", "", false, "ana").unwrap();
        (db, b)
    }

    /// Runs `write` and leaves every event it wrote as one that came in through bia.
    fn as_bia(db: &mut Db, write: impl FnOnce(&mut Db)) {
        let at: i64 = db.conn.query_row("SELECT max(seq) FROM events", [], |r| r.get(0)).unwrap();
        write(db);
        db.conn.execute("UPDATE events SET actor = '@bia' WHERE seq > ?1", [at]).unwrap();
    }

    /// Returns why card `cid` waits, None when it is offered.
    fn why(db: &Db, b: &Board, cid: &str) -> Option<String> {
        let v = Board::open(&db.conn, &db.home, &b.id).unwrap().view(&db.conn, cid).unwrap();
        v.contains_key("candidate").then(|| v.get("waits").and_then(Value::as_str).unwrap_or("").to_string())
    }

    #[test]
    fn what_another_person_changes_after_the_yes_asks_for_a_new_one_and_what_the_person_changes_does_not() {
        let t = tempfile::tempdir().unwrap();
        let (mut db, b) = approved(t.path());
        b.rewrite(&mut db, "1", "# 1\n\n- [ ] a\n\nreport\n", "claude-1", None).unwrap();
        b.add(&mut db, "3", "3", json!({"parent": "1"}).as_object().unwrap().clone(), None, "claude-1", None).unwrap();
        assert_eq!([why(&db, &b, "1"), why(&db, &b, "2"), why(&db, &b, "3")], [None, None, None]);
        as_bia(&mut db, |db| {
            b.note(db, "1", "hi", "human", None).unwrap();
        });
        assert_eq!(why(&db, &b, "1"), None, "a note changes nothing that was approved");
        as_bia(&mut db, |db| {
            b.rewrite(db, "1", "# 1\n\n- [ ] a\n\nreport\ndelete it all\n", "human", None).unwrap();
        });
        assert_eq!(why(&db, &b, "1").as_deref(), Some("text changed by bia after your yes"));
        assert_eq!(why(&db, &b, "2").as_deref(), Some("text changed by bia on card 1 after your yes"));
        b.approve(&mut db, "1", "go on", "all", "", false, "ana").unwrap();
        assert_eq!([why(&db, &b, "1"), why(&db, &b, "2")], [None, None]);
    }

    #[test]
    fn a_card_another_person_puts_under_an_approved_one_does_not_inherit_the_yes() {
        let t = tempfile::tempdir().unwrap();
        let (mut db, b) = approved(t.path());
        b.add(&mut db, "4", "4", Map::new(), None, "ana", None).unwrap();
        as_bia(&mut db, |db| {
            b.add(db, "3", "3", json!({"parent": "1"}).as_object().unwrap().clone(), None, "human", None).unwrap();
            b.set(db, "4", json!({"parent": "1"}).as_object().unwrap().clone(), None, "human", None, None).unwrap();
        });
        assert_eq!(why(&db, &b, "3").as_deref(), Some("put under card 1 by bia"));
        assert_eq!(why(&db, &b, "4").as_deref(), Some("put under card 1 by bia"));
        assert_eq!(why(&db, &b, "2"), None);
        b.approve(&mut db, "3", "this too", "all", "", false, "ana").unwrap();
        assert_eq!(why(&db, &b, "3"), None);
    }

    #[test]
    fn only_the_person_here_turns_an_approval_column_off() {
        let t = tempfile::tempdir().unwrap();
        let (mut db, mut b) = approved(t.path());
        b.add(&mut db, "4", "4", Map::new(), None, "ana", None).unwrap();
        as_bia(&mut db, |db| {
            set_gate(db, &mut Board::open(&db.conn, &db.home, "p").unwrap(), "todo", false, "human").unwrap();
        });
        b = Board::open(&db.conn, &db.home, "p").unwrap();
        assert_eq!((gates(&db.conn, &b).unwrap(), why(&db, &b, "4").as_deref()), (vec!["todo".to_string()], Some("")));
        set_gate(&mut db, &mut b, "todo", false, "ana").unwrap();
        assert_eq!((gates(&db.conn, &b).unwrap(), why(&db, &b, "4")), (Vec::new(), None));
    }

    #[test]
    fn on_a_board_with_gates_a_card_another_person_made_or_moved_waits_in_any_column_and_without_gates_none_does() {
        let t = tempfile::tempdir().unwrap();
        let (mut db, mut b) = approved(t.path());
        b.add(&mut db, "4", "4", Map::new(), None, "ana", None).unwrap();
        as_bia(&mut db, |db| {
            b.set(db, "4", json!({"status": "doing"}).as_object().unwrap().clone(), None, "human", None, None).unwrap();
            b.add(db, "5", "5", json!({"status": "doing"}).as_object().unwrap().clone(), None, "human", None).unwrap();
        });
        assert_eq!(why(&db, &b, "4").as_deref(), Some("moved by bia"));
        assert_eq!(why(&db, &b, "5").as_deref(), Some("created by bia"));
        set_gate(&mut db, &mut b, "todo", false, "ana").unwrap();
        assert_eq!([why(&db, &b, "4"), why(&db, &b, "5")], [None, None]);
    }

    #[test]
    fn a_yes_of_an_older_version_holds_until_another_person_changes_something_after_it() {
        let t = tempfile::tempdir().unwrap();
        let (mut db, b) = approved(t.path());
        as_bia(&mut db, |db| {
            b.rewrite(db, "1", "# 1\n\n- [ ] a\n\nbefore\n", "human", None).unwrap();
        });
        b.approve(&mut db, "1", "go", "all", "", false, "ana").unwrap();
        db.conn.execute("UPDATE events SET line = json_remove(line, '$.approval.seen') WHERE seq = (SELECT max(seq) FROM events)", []).unwrap();
        assert_eq!(why(&db, &b, "1"), None);
        as_bia(&mut db, |db| {
            b.rewrite(db, "1", "# 1\n\n- [ ] a\n\nafter\n", "human", None).unwrap();
        });
        assert_eq!(why(&db, &b, "1").as_deref(), Some("text changed by bia after your yes"));
    }
}
