use crate::error::{BoardError, Result};
use crate::model::derive::checklist;
use crate::model::ids::check_by;
use crate::model::lanes;
use crate::store::board::{append_board_event, Board};
use crate::store::db::{sql_err, Db, WriteCtx};
use crate::store::hands::{known, OTHERS};
use crate::store::templates::card_texts;
use crate::store::owner::{behind, me, sent_by};
use crate::store::read::{files_of, messages_of, state_of};
use crate::store::talk::person;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

const GATES: &str = "approval_columns";

/// Returns whether the yes of event `ev` is only `to_confirm`: nobody checked that the words are the person's, so it opens nothing, whatever is answered on the card.
fn to_confirm(ev: &Map<String, Value>) -> bool {
    ev["approval"]["to_confirm"] == json!(true)
}

pub struct Approval {
    pub ts: String,
    pub by: String,
    pub quote: String,
    pub covers: String,
    pub not: String,
    pub withdrawn: bool,
    pub changed: Vec<String>,
    pub other: Option<String>,
    pub counts: bool,
    pub to_confirm: bool,
    pub refused: bool,
}

impl Approval {
    /// Returns whether the yes still holds: it is of someone whose yes counts here (see `Lock::counts`), it is not waiting to be confirmed, it was not taken back and what it approved is the same.
    pub fn holds(&self) -> bool {
        self.counts && !self.to_confirm && !self.withdrawn && self.changed.is_empty()
    }
}

/// Returns the short names of the lines of card text `md` that a yes covers: every line with something written but its title, its checklist items, which count on their own, and its section `Summary` or `Resumo`, which tells where the work stands.
fn lines(md: &str) -> Vec<String> {
    let (mut status, mut out) = (false, Vec::new());
    for l in md.lines().map(known) {
        if let Some(h) = l.strip_prefix("## ") {
            status = matches!(crate::query::fold(h.trim()).as_str(), "summary" | "resumo");
        }
        if status || l.is_empty() || l.starts_with("# ") || l.starts_with("- [ ]") {
            continue;
        }
        let n = name(&l);
        if !out.contains(&n) {
            out.push(n);
        }
    }
    out
}

/// Returns what an approval of a card is about: its title, brief, link and references, the text of its checklist items, without their ticks, the name and SHA-1 of its attachments `files`, and the lines of its text (see `lines`).
fn basis(card: &Map<String, Value>, md: &str, files: &[Map<String, Value>]) -> Value {
    let field = |k: &str| card.get(k).cloned().filter(|v| v != &json!([])).unwrap_or(Value::Null);
    let files: Vec<Value> = files.iter().map(|f| json!([f.get("name"), f.get("sha1")])).collect();
    json!({"title": field("title"), "brief": field("brief"), "url": field("url"), "refs": field("refs"), "items": checklist(md).into_iter().map(|i| i.2).collect::<Vec<_>>(), "files": files, "text": lines(md)})
}

/// Returns what differs between the basis `was` of an approval and the one of now, in words: `title changed`, `brief changed`, `link changed`, `references changed`, `<n> item(s) added`, `<n> item(s) removed`, `<n> attachment(s) changed or removed` and `text changed`; an item whose words changed counts in both. An attachment or a line of text added since changes nothing here: what another person adds is told by `Lock::since`. A part the basis of an earlier version does not have is not compared.
fn changed(was: &Value, now: &Value) -> Vec<String> {
    let mut out: Vec<String> = [("title", "title"), ("brief", "brief"), ("url", "link"), ("refs", "references")].iter().filter(|(k, _)| was.get(*k).is_some_and(|v| *v != now[*k])).map(|(_, said)| format!("{said} changed")).collect();
    let only = |x: &Value, y: &Value| {
        let there = y.as_array().map(Vec::as_slice).unwrap_or_default();
        x.as_array().into_iter().flatten().filter(|i| !there.contains(i)).count()
    };
    for (n, what) in [(only(&now["items"], &was["items"]), "item(s) added"), (only(&was["items"], &now["items"]), "item(s) removed"), (only(&was["files"], &now["files"]), "attachment(s) changed or removed")] {
        if n > 0 {
            out.push(format!("{n} {what}"));
        }
    }
    if only(&was["text"], &now["text"]) > 0 {
        out.push("text changed".into());
    }
    out
}

/// Returns text `v` as the request of an approval shows it, at most 300 characters; null for anything else.
fn shown(v: &Value) -> Value {
    v.as_str().map_or(Value::Null, |s| if s.chars().count() > 300 { json!(s.chars().take(299).chain(['…']).collect::<String>()) } else { json!(s) })
}

/// Returns everything the basis `now` of a card is about, as the `covers` of a new request (see `Board::approval_request`): the parts of the text it has (`title`, `brief`, `text`, which the lines a new card starts with do not make), how many checklist items, the link, each reference and each attachment by name.
fn whole(now: &Value) -> Vec<Value> {
    let list = |k: &str| now[k].as_array().cloned().unwrap_or_default();
    let mut out: Vec<Value> = ["title", "brief"].iter().filter(|k| now[**k].is_string()).map(|k| json!({"kind": "text", "label": k})).collect();
    let blank: Vec<String> = card_texts().flat_map(lines).collect();
    if list("text").iter().any(|l| !blank.iter().any(|b| l == b)) {
        out.push(json!({"kind": "text", "label": "text"}));
    }
    if !list("items").is_empty() {
        out.push(json!({"kind": "items", "label": list("items").len().to_string()}));
    }
    if now["url"].is_string() {
        out.push(json!({"kind": "link", "label": shown(&now["url"])}));
    }
    out.extend(list("refs").iter().map(|r| json!({"kind": "ref", "label": shown(r)})));
    out.extend(list("files").iter().map(|f| json!({"kind": "file", "label": shown(&f[0])})));
    out
}

/// Returns every difference between the basis `was` of an approval and the one of now, additions included, as the `covers` of a request for a new yes (see `Board::approval_request`): each has `from`, what it was, and `to`, what it is, one of them alone for what was added or removed. The text of the card, of which an approval keeps no words, and an attachment replaced under the same name have neither. What the approval does not say it knew is left out.
fn between(was: &Value, now: &Value) -> Vec<Value> {
    let mut out = Vec::new();
    let mut tell = |kind: &str, label: &Value, from: &Value, to: &Value| {
        let mut e = json!({"kind": kind, "label": shown(label)});
        for (k, v) in [("from", from), ("to", to)] {
            if v.is_string() {
                e[k] = shown(v);
            }
        }
        out.push(e);
    };
    let none = Value::Null;
    for (k, kind) in [("title", "text"), ("brief", "text"), ("url", "link")] {
        if let Some(old) = was.get(k).filter(|v| **v != now[k]) {
            let label = if kind == "text" { json!(k) } else if now[k].is_string() { now[k].clone() } else { old.clone() };
            tell(kind, &label, old, &now[k]);
        }
    }
    for (k, kind) in [("items", "items"), ("refs", "ref"), ("files", "file")] {
        let Some(old) = was.get(k) else { continue };
        let missing = |x: &Value, y: &Value| -> Vec<Value> {
            let there = y.as_array().map(Vec::as_slice).unwrap_or_default();
            x.as_array().into_iter().flatten().filter(|i| !there.contains(i)).map(|i| if k == "files" { i[0].clone() } else { i.clone() }).collect()
        };
        let (mut gone, mut new) = (missing(old, &now[k]), missing(&now[k], old));
        if k == "files" {
            for name in gone.clone().iter().filter(|n| new.contains(n)) {
                tell(kind, name, &none, &none);
            }
            let both: Vec<Value> = gone.iter().filter(|n| new.contains(n)).cloned().collect();
            gone.retain(|n| !both.contains(n));
            new.retain(|n| !both.contains(n));
        }
        if gone.len() == new.len() {
            gone.iter().zip(&new).for_each(|(g, n)| tell(kind, n, g, n));
        } else {
            gone.iter().for_each(|g| tell(kind, g, g, &none));
            new.iter().for_each(|n| tell(kind, n, &none, n));
        }
    }
    if was.get("text").is_some_and(|t| *t != now["text"]) {
        tell("text", &json!("text"), &none, &none);
    }
    out
}

/// Returns whether `a` and `b` name the same person, None being the person here, letter case aside.
fn same(a: &Option<String>, b: &Option<String>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
        (a, b) => a.is_none() && b.is_none(),
    }
}

/// Returns whether the person here manages board `bid`, so their yes counts: a board that is only on this computer is theirs, and of one that syncs the Cloud says it (see `sync::learn`). A board whose role is not known yet counts as theirs.
pub fn manages(conn: &Connection, bid: &str) -> Result<bool> {
    let role: Option<String> = conn.query_row("SELECT r.value FROM meta r JOIN meta u ON u.key = 'sync.' || ?1 || '.url' WHERE r.key = 'sync.' || ?1 || '.role'", [bid], |r| r.get(0)).optional().map_err(sql_err)?;
    Ok(behind(conn) || role.is_none_or(|r| r == "admin"))
}

/// Returns whether the person this connection answers may approve the cards of board `bid` on the page: who manages it (see `manages`) and, behind AnyBoard Cloud, only who the Cloud said does (see `owner::Caller`).
fn decides(conn: &Connection, bid: &str) -> Result<bool> {
    if !behind(conn) {
        return manages(conn, bid);
    }
    Ok(conn.prepare_cached("SELECT 1 FROM temp.managed WHERE board = ?1").and_then(|mut st| st.exists([bid])).unwrap_or(false))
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
    gates_before(conn, b, i64::MAX)
}

/// Returns what `gates` returned before event `end`: of the columns the metadata marks, the ones an event tells of count only by the events before it.
fn gates_before(conn: &Connection, b: &Board, end: i64) -> Result<Vec<String>> {
    let me = me(conn);
    let mut st = conn.prepare_cached("SELECT seq, line, actor FROM events WHERE board = ?1 AND card = '' AND kind = 'columns' ORDER BY seq").map_err(sql_err)?;
    let rows = st.query_map([&b.id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map_err(sql_err)?;
    let evs = rows.flatten().filter_map(|(seq, line, actor): (i64, String, Option<String>)| {
        let ev: Map<String, Value> = serde_json::from_str(&line).ok()?;
        let who = sent_by(&ev, actor.as_deref(), me.as_deref());
        ev.contains_key(GATES).then_some((seq, ev, who))
    });
    let (evs, later): (Vec<_>, Vec<_>) = evs.partition(|e| e.0 < end);
    let (mut mine, theirs): (Vec<_>, Vec<_>) = evs.into_iter().partition(|e| e.2.is_none());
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
    out.retain(|k| !later.iter().any(|(_, ev, _)| ev.get("key").is_none_or(|x| x == k) && listed(ev.get(GATES)).contains(k)));
    for k in on {
        if !out.contains(&k) {
            out.push(k);
        }
    }
    Ok(out)
}

/// Returns when board `b` last began to ask for a yes to start (see `Board::asks`), by the number of that event in the history here: the first of the last run of `columns` events that leave a column for todo or doing, or one the board no longer has, asking for approval. What another person turns off ends no run (see `gates`), nor does what the sync turns back on. None when no event tells.
fn asked_since(conn: &Connection, b: &Board) -> Result<Option<i64>> {
    let (me, ls) = (me(conn), b.lanes());
    let mut st = conn.prepare_cached("SELECT seq, line, actor FROM events WHERE board = ?1 AND card = '' AND kind = 'columns' ORDER BY seq").map_err(sql_err)?;
    let rows = st.query_map([&b.id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map_err(sql_err)?;
    let (mut since, mut ended) = (None, None);
    for (seq, line, actor) in rows.flatten() {
        let (seq, line, actor): (i64, String, Option<String>) = (seq, line, actor);
        let Ok(ev) = serde_json::from_str::<Map<String, Value>>(&line) else { continue };
        if !ev.contains_key(GATES) {
            continue;
        }
        if listed(ev.get(GATES)).iter().any(|k| to_start(&ls, k)) {
            since = since.or(ended.filter(|_| ev.get("by") == Some(&json!("sync")))).or(Some(seq));
        } else if sent_by(&ev, actor.as_deref(), me.as_deref()).is_none() {
            ended = since.take().or(ended);
        }
    }
    Ok(since)
}

/// Returns whether column `key` of `ls`, when it asks for approval, asks for it before work starts: it stands for todo or doing, or the board no longer has it.
fn to_start(ls: &[lanes::Lane], key: &str) -> bool {
    matches!(stands(ls, &json!(key)), Some("todo" | "doing")) || !ls.iter().any(|l| l.key == key)
}

/// Makes the cards of column `key` of board `b` candidates until the person approves them (`on`), so `next` does not offer them, or clears that, which only who manages the board does (see `decides`), by hand (see `Board::by_hand`); stored in the board metadata beside the columns, with every other one `gates` returns, and logged as a `columns` board event, in one transaction. Writes nothing when it already is that way in both. Fails with `unknown column <repr>; columns: <keys>`.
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
        if (!on || ctx.person) && !decides(ctx.tx, &b.id)? {
            return Err(BoardError::Usage("only admins of the board change which columns ask for approval".into()));
        }
        if !on && !b.by_hand(ctx)? {
            return Err(only_by_hand());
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

/// Returns the error of a write that only the person's hand makes (see `Board::by_hand`).
pub(crate) fn only_by_hand() -> BoardError {
    BoardError::Usage("only the person does this, in the window of the AnyBoard app or on the page of AnyBoard Cloud: ask them".into())
}

const ASKS: [[&str; 3]; 4] = [
    ["Use the Approve button of this card (an answer here approves nothing):", "covers", "does not cover"],
    ["Use o botão Aprovar deste card (responder aqui não aprova):", "cobre", "não cobre"],
    ["Is this your yes?", "covers", "does not cover"],
    ["Confirma o seu sim?", "cobre", "não cobre"],
];

/// Returns the text, in the words of `ask` (see `ASKS`, whose last two are of earlier versions), that tells the person about the yes of words `quote`, which `covers` and does `not` cover what it says, and where to give it (see `Board::approve`).
fn question([head, yes, no]: [&str; 3], quote: &str, covers: &str, not: &str) -> String {
    let text = format!("{head} \"{quote}\" · {yes}: {covers}");
    if not.is_empty() { text } else { format!("{text} · {no}: {not}") }
}

#[derive(Clone)]
struct Word {
    seq: i64,
    ev: Map<String, Value>,
    who: Option<String>,
}

/// Returns whether the yes or no `w` was given on the page (see `Board::decide`).
fn on_page(w: &Word) -> bool {
    w.ev["approval"]["heard"] == json!("page")
}

struct Mark {
    seq: i64,
    ts: f64,
    names: [String; 2],
    what: &'static str,
    who: Option<String>,
    nobody: bool,
}

impl Mark {
    /// Returns whether the yes `w` was given with this change in sight: it is among the ones the yes says it saw or, for a yes of an older version, which says none, or does not know this kind of change, it came before it in the history here, and by its date too when the yes is on another card (`far`).
    fn covered(&self, w: &Word, far: bool) -> bool {
        let a = &w.ev["approval"];
        let list = |k: &str| a.get(k).and_then(Value::as_array);
        let known = a["of"].get("refs").is_some() || matches!(self.what, "created" | "text changed" | "title changed" | "brief changed" | "next step changed" | "moved to another card" | "kind changed");
        if known && (list("seen").is_some() || list("saw").is_some()) {
            return [("seen", &self.names[0]), ("saw", &self.names[1])].iter().any(|(k, n)| list(k).is_some_and(|l| l.iter().any(|s| s == n.as_str())));
        }
        self.seq < w.seq && (!far || self.ts <= time(&w.ev))
    }

    /// Returns the change and who made it, as `text changed by bia`.
    fn told(&self) -> String {
        format!("{} by {}", self.what, self.who.as_deref().unwrap_or("you"))
    }
}

/// Returns whose the yes `w` is, as the end of a sentence.
fn whose(w: &Word) -> String {
    w.who.as_ref().map_or_else(|| "your yes".to_string(), |o| format!("the yes of {o}"))
}

#[derive(Default)]
struct Past {
    marks: Vec<Mark>,
    moved: Option<String>,
    link: Option<String>,
    first: Option<String>,
    status: Value,
    archived: bool,
}

struct Consent {
    holds: bool,
    no: bool,
    why: Option<String>,
    own: Option<String>,
}

pub(crate) struct Before {
    was: Map<String, Value>,
    why: Option<String>,
    running: bool,
    held: bool,
    lacks: bool,
}

impl Before {
    /// Returns why an agent may not take the card now, empty when the person just has not given their yes: it waits for it where it is, and its work had not started or, in a column that asks for approval and stands for neither todo nor doing, goes no further. None when it may.
    pub(crate) fn held(&self) -> Option<&str> {
        self.why.as_deref().filter(|_| self.held)
    }

    /// Returns whether work on the card may not start anywhere yet: a column that stands for todo or doing asks for approval, no yes covers the card and its work is not going on.
    pub(crate) fn lacks(&self) -> bool {
        self.lacks
    }

    /// Returns whether an agent may not work on the card, divider or not: it lacks the yes to start, or waits for one and its work is not going on.
    fn stuck(&self) -> bool {
        self.lacks || !self.running && self.why.is_some()
    }
}

struct Was {
    view: Map<String, Value>,
    waits: bool,
    running: bool,
    yes: bool,
}

pub(crate) struct Held {
    gates: Vec<String>,
    lanes: Vec<lanes::Lane>,
    cards: HashMap<String, Was>,
    only: Option<String>,
    seq: i64,
}

struct Lock<'a> {
    b: &'a Board,
    conn: &'a Connection,
    me: Option<String>,
    gates: Vec<String>,
    gated: bool,
    lanes: Option<(Vec<lanes::Lane>, String)>,
    all: Option<(HashSet<String>, HashMap<String, Rc<Vec<Word>>>)>,
    left: Option<HashMap<String, i64>>,
    behind: bool,
    manages: bool,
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

/// Returns the short name of event `ev` without who signed it, which the Cloud may rewrite, nor what the Cloud found out about its proof (see `window::prove`), nor its numbers, which it may write another way: the same on every computer whoever keeps it.
fn unsigned(ev: &Map<String, Value>) -> String {
    let mut ev = ev.clone();
    ev.retain(|k, _| !matches!(k.as_str(), "by" | "owner" | "session" | "host" | "via" | "size" | "proof" | "unproven"));
    if let Some(c) = ev.get_mut("changes").and_then(Value::as_object_mut) {
        c.retain(|k, _| !matches!(k.as_str(), "rank" | "progress" | "estimate"));
    }
    name(&Value::Object(ev).to_string())
}

/// Returns what event `ev` changed of what a person approves on a card, in words: that it was created, its text, title, brief, next step, link, references or attachments, the card it is under or whether it is a divider; None for any other event. A conflict the sync settled counts as a change of the fields it names.
fn content(ev: &Map<String, Value>) -> Option<&'static str> {
    let kind = ev.get("kind").and_then(Value::as_str).unwrap_or("");
    let on = |k: &str| [ev.get("changes"), ev.get("fields").filter(|_| kind == "conflict")].into_iter().flatten().any(|c| c.get(k).is_some());
    match kind {
        "create" => return Some("created"),
        "text" | "items" => return Some("text changed"),
        "attach" => return Some("attachment added or replaced"),
        "detach" => return Some("attachment removed"),
        _ => {}
    }
    let words = [(crate::sync::TEXT, "text changed"), ("title", "title changed"), ("brief", "brief changed"), ("next", "next step changed"), ("url", "link changed"), ("refs", "references changed"), ("parent", "moved to another card"), ("kind", "kind changed")];
    words.iter().find(|(k, _)| on(k)).map(|(_, what)| *what)
}

/// Returns whether work on a card in column `key` with status `st` is offered, `ls` being the columns: it is to do, started or final, and the column is not one for later.
fn offered(ls: &[lanes::Lane], key: &str, st: Option<&str>) -> bool {
    matches!(st, Some("todo" | "doing" | "final")) && !ls.iter().any(|l| l.key == key && l.later)
}

/// Returns whether a card with status `st` was started.
fn begun(st: Option<&str>) -> bool {
    matches!(st, Some("doing" | "final" | "done"))
}

/// Returns how many checklist items of card view `v` are ticked.
fn ticks(v: &Map<String, Value>) -> i64 {
    v.get("checklist").and_then(|c| c.get(1)).and_then(Value::as_i64).unwrap_or(0)
}

/// Returns whether the card of view `v` was worked on: it is started, in doing, final or done, has an item ticked or, without a checklist, a progress above 0.
fn worked(v: &Map<String, Value>) -> bool {
    let progress = || v.get("checklist").is_none_or(Value::is_null) && v.get("progress").and_then(Value::as_f64).unwrap_or(0.0) > 0.0;
    begun(state_of(v)) || v.get("started") == Some(&json!(true)) || ticks(v) > 0 || progress()
}

/// Returns the two values event `ev` gives field `k`, before and after; None when it does not change it.
fn change<'e>(ev: &'e Map<String, Value>, k: &str) -> Option<(&'e Value, &'e Value)> {
    let pair = ev.get("changes")?.get(k)?;
    Some((pair.get(0)?, pair.get(1)?)).filter(|(was, now)| was != now)
}

/// Returns whether event `ev` of a card starts it, `ls` being the columns: it marks it as started, takes it to a column of started work, gives it progress, or ticks an item, also in its text. One that leaves the card as it was starts nothing.
pub(crate) fn starts(ls: &[lanes::Lane], ev: &Map<String, Value>) -> bool {
    let kind = ev.get("kind").and_then(Value::as_str).unwrap_or("");
    let progress = |v: &Value| v.as_f64().unwrap_or(0.0);
    let ticked = |k: &str| ev.get(k).and_then(Value::as_str).map_or(0, |md| checklist(md).iter().filter(|i| i.1).count());
    change(ev, "started").is_some_and(|(_, now)| now == &json!(true))
        || change(ev, "status").is_some_and(|(_, now)| begun(stands(ls, now)))
        || change(ev, "progress").is_some_and(|(was, now)| progress(now) > progress(was))
        || (kind == "check" && ev.get("done") == Some(&json!(true)))
        || (kind == "text" && ticked("md") > ticked("was"))
}

/// Returns whether the field values `changes` of a write say that the card is started: marked so, or in a column of started work of `ls`.
pub(super) fn begins(ls: &[lanes::Lane], changes: &Map<String, Value>) -> bool {
    changes.get("started") == Some(&json!(true)) || changes.get("status").is_some_and(|k| begun(stands(ls, k)))
}

/// Returns the status that column `key` of `ls` stands for, a base status standing for itself.
fn stands<'s>(ls: &'s [lanes::Lane], key: &'s Value) -> Option<&'s str> {
    let key = key.as_str()?;
    ls.iter().find(|l| l.key == key).map_or(Some(key), |l| l.status.as_deref())
}

/// Returns whether work went on between the views `was` and `now` of a card, which is worked on now (see `worked`): that is new, or it was marked as started, has more items ticked or more progress, or went to another status of started work.
fn advances(was: &Map<String, Value>, now: &Map<String, Value>) -> bool {
    let progress = |v: &Map<String, Value>| v.get("progress").and_then(Value::as_f64).unwrap_or(0.0);
    let started = |v: &Map<String, Value>| v.get("started") == Some(&json!(true));
    worked(now) && (!worked(was) || started(now) && !started(was) || ticks(now) > ticks(was) || progress(now) > progress(was) || begun(state_of(now)) && state_of(now) != state_of(was))
}

/// Returns the events of card `cid` of board `b` with their numbers, in order and with their whole texts (see `diff::unpack`).
fn history(conn: &Connection, b: &Board, cid: &str) -> Result<Vec<(i64, Map<String, Value>)>> {
    let mut st = conn.prepare_cached("SELECT seq, line FROM events WHERE board = ?1 AND card = ?2 ORDER BY seq").map_err(sql_err)?;
    let rows: Vec<(i64, String)> = st.query_map(params![b.id, cid], |r| Ok((r.get(0)?, r.get(1)?))).map_err(sql_err)?.flatten().collect();
    let (seqs, mut evs): (Vec<i64>, Vec<Map<String, Value>>) = rows.into_iter().filter_map(|(seq, l)| Some((seq, serde_json::from_str(&l).ok()?))).unzip();
    crate::store::diff::unpack(&mut evs);
    Ok(seqs.into_iter().zip(evs).collect())
}

/// Returns the board that event `ev` says its card was moved from (see `move_card`), None for any other event.
fn came_from(ev: &Map<String, Value>) -> Option<&str> {
    Some(ev.get("note")?.as_str()?.strip_prefix("moved from ")?.split_once('/')?.0)
}

impl<'a> Lock<'a> {
    /// Reads what the cards of board `b` share: with `gates`, the columns that ask for approval, also the columns as the person here left them and who changed them since. `whole` reads the approvals of every card and which cards have events of others at once, for a question about many cards.
    fn new(b: &'a Board, conn: &'a Connection, gates: Vec<String>, whole: bool) -> Result<Lock<'a>> {
        let gated = !gates.is_empty() || !self::gates(conn, b)?.is_empty();
        let mut l = Lock { b, conn, me: me(conn), gates, gated, lanes: None, all: None, left: None, behind: behind(conn), manages: manages(conn, &b.id)?, pasts: HashMap::new() };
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
            let mut st = conn.prepare_cached("SELECT card, max(seq) FROM events WHERE board = ?1 AND kind = 'note' AND instr(line, '\"waits\":true') > 0 GROUP BY card").map_err(sql_err)?;
            l.left = Some(st.query_map([&b.id], |r| Ok((r.get(0)?, r.get(1)?))).map_err(sql_err)?.flatten().collect());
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

    /// Returns the approvals on card `cid`, of anyone, the oldest first. On a board where a column asks for approval, a yes that was not given on the page is only to confirm (see `to_confirm`) while the work of the card has not started (see `started`), as in AnyBoard Cloud, and always for a card under it (`below`).
    fn words(&self, cid: &str, below: bool) -> Result<Rc<Vec<Word>>> {
        let words = self.written(cid)?;
        let typed = |w: &Word| !to_confirm(&w.ev) && !on_page(w) && w.ev["approval"]["withdrawn"] != json!(true);
        if !self.gated || !words.iter().any(typed) || (!below && !self.left(cid)? && self.started(cid, None)?) {
            return Ok(words);
        }
        let mut words = words.to_vec();
        for w in words.iter_mut().filter(|w| typed(w)) {
            w.ev["approval"]["to_confirm"] = json!(true);
        }
        Ok(Rc::new(words))
    }

    /// Returns the approvals on card `cid` as its history tells them, the oldest first.
    fn written(&self, cid: &str) -> Result<Rc<Vec<Word>>> {
        if let Some((_, words)) = &self.all {
            return Ok(words.get(cid).cloned().unwrap_or_default());
        }
        let mut st = self.conn.prepare_cached("SELECT seq, line, actor FROM events WHERE board = ?1 AND card = ?2 AND kind = 'note' AND instr(line, '\"approval\"') > 0 ORDER BY seq").map_err(sql_err)?;
        let rows = st.query_map(params![self.b.id, cid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map_err(sql_err)?;
        Ok(Rc::new(rows.flatten().filter_map(|(seq, line, actor)| self.word(seq, line, actor)).collect()))
    }

    /// Returns whether the yes `w` is of someone who may give it. One of a person who manages the board always is: the Cloud says it on the yes of anyone else (`admin`), and `manages` on the one of the person here. Any other yes of the person here counts only for the cards no approval column holds, so not when `strict`. Behind the Cloud, a yes it did not mark comes from before it did and counts for who gave it.
    fn counts(&self, w: &Word, strict: bool) -> bool {
        let said = w.ev["approval"].get("admin").and_then(Value::as_bool);
        let admin = match (&w.who, self.behind) {
            (None, false) => self.manages,
            (None, true) => said.unwrap_or(true),
            (Some(_), _) => said == Some(true),
        };
        admin || (!strict && w.who.is_none())
    }

    /// Returns the question that tells the person about the yes `w` on card `cid` (see `Board::approve`), as `messages_of` gives it; None for a yes that asked none. Only a question that says what this yes says (see `question`, without the name of its `owner` that AnyBoard Cloud puts before the quote) is its own.
    fn question(&self, cid: &str, w: &Word) -> Result<Option<Map<String, Value>>> {
        let a = &w.ev["approval"];
        let (ask, [quote, covers, not]) = (&a["ask"], ["quote", "covers", "not"].map(|k| a[k].as_str().unwrap_or("")));
        let said = w.ev.get("owner").and_then(Value::as_str).and_then(|o| quote.strip_prefix(o)?.strip_prefix(": "));
        if ![quote, said.unwrap_or(quote)].iter().any(|q| ASKS.iter().any(|k| ask["text"] == json!(question(*k, q, covers, not)))) {
            return Ok(None);
        }
        Ok(messages_of(&self.b.events(self.conn, cid)?).into_iter().rfind(|m| m["ts"] == ask["ts"] && *crate::store::read::first_text(&json!(m)) == ask["text"]))
    }

    /// Returns the newest yes, or yes taken back, of `words`, the ones on one card, that counts (see `counts`) and has nothing to confirm.
    fn newest<'w>(&self, words: &'w [Word], strict: bool) -> Option<&'w Word> {
        words.iter().filter(|w| self.counts(w, strict) && !to_confirm(&w.ev)).max_by(|a, b| time(&a.ev).total_cmp(&time(&b.ev)).then(a.seq.cmp(&b.seq)))
    }

    /// Returns why none of `words`, the ones on one card, opens it, by the newest: it has to be confirmed, or is of someone who does not manage the board. None without any.
    fn refused(&self, words: &[Word]) -> Option<String> {
        let w = words.last()?;
        Some(match &w.who {
            _ if to_confirm(&w.ev) => format!("{} is to confirm: only the Approve button of the card does it", whose(w)),
            Some(o) => format!("approved by {o}, who does not manage this board"),
            None => "only who manages this board approves it".into(),
        })
    }

    /// Returns what an approval of card `cid`, with fields `card` and text `md`, is about now (see `basis`).
    fn basis(&self, cid: &str, card: &Map<String, Value>, md: &str) -> Result<Value> {
        Ok(basis(card, md, &files_of(&self.b.events(self.conn, cid)?)))
    }

    /// Returns what was done to card `cid`: each change of `content` and whose it is, who else moved it or put it away or back since the person here did, who put it under its parent (see `linked`), and its status and whether it was archived as the person here left it. A card with an event of others and none that creates it counts as created by them, and a text the sync itself settled on such a card counts as a change of theirs. The changes of a card only the person here wrote on are left out while nobody else gave a yes on the board.
    fn past(&mut self, cid: &str) -> Result<Rc<Past>> {
        if let Some(p) = self.pasts.get(cid) {
            return Ok(p.clone());
        }
        let mut p = Past::default();
        if self.all.as_ref().is_none_or(|(others, words)| others.contains(cid) || words.values().any(|l| l.iter().any(|w| w.who.is_some()))) {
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
            for (seq, line, ev, who) in &evs {
                let sync = who.is_none() && ev.get("by") == Some(&json!("sync"));
                let settled = sync && first.is_some() && ev.get("fields").is_some_and(|f| f.get(crate::sync::TEXT).is_some());
                let who = who.clone().or(settled.then(|| "a sync".to_string()));
                let to = |k: &str| [ev.get("changes").and_then(|c| c.get(k)?.get(1)), ev.get("fields").and_then(|f| f.get(k)?.get("kept"))].into_iter().flatten().next();
                if who.is_some() || !sync {
                    let what = content(ev).or((who.is_some() && !born && !p.marks.iter().any(|m: &Mark| m.who.is_some())).then_some("created"));
                    p.marks.extend(what.map(|what| Mark { seq: *seq, ts: time(ev), names: [name(line), unsigned(ev)], what, who: who.clone(), nobody: self.me.is_some() && who.is_none() && !ev.contains_key("owner") }));
                }
                match &who {
                    None if sync => {}
                    Some(w) => {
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
            p.link = self.linked(cid, &evs, first.clone())?;
            p.first = first;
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

    /// Returns the first change on card `cid` that the yes `w` does not cover (see `Mark::covered`), as `Mark::told` gives it: what who gave it changed does not count and, with `others`, nor does what the person here did. Without a yes, the first change of others.
    fn since(&mut self, cid: &str, w: Option<&Word>, far: bool, others: bool) -> Result<Option<String>> {
        let giver = w.and_then(|w| w.who.clone());
        Ok(self.past(cid)?.marks.iter().find(|m| !same(&m.who, &giver) && !(others && m.who.is_none()) && w.is_none_or(|w| !m.covered(w, far))).map(Mark::told))
    }

    /// Returns the short names of the changes other people made on card `cid` and on every card under it, and of the ones nobody signed, which each person reads as their own: whole, and without who signed them (see `unsigned`).
    fn seen(&mut self, cid: &str) -> Result<[Vec<String>; 2]> {
        let mut st = self.conn.prepare("WITH RECURSIVE t(id) AS (SELECT ?2 UNION SELECT c.id FROM cards c JOIN t ON json_extract(c.json, '$.parent') = t.id WHERE c.board = ?1) SELECT id FROM t").map_err(sql_err)?;
        let ids: Vec<String> = st.query_map(params![self.b.id, cid], |r| r.get(0)).map_err(sql_err)?.flatten().collect();
        let mut out = [Vec::new(), Vec::new()];
        for id in ids {
            for m in self.past(&id)?.marks.iter().filter(|m| m.who.is_some() || m.nobody) {
                out[0].push(m.names[0].clone());
                out[1].push(m.names[1].clone());
            }
        }
        Ok(out)
    }

    /// Returns the last word on card `cid`: the newest that counts (see `newest`), else the newest of the person here, else the newest of someone else, whose name comes in `other`; None without any. `changed` says what keeps it from holding: what other people changed since, else how what it is about differs (see `changed`).
    fn approval(&mut self, cid: &str) -> Result<Option<Approval>> {
        let words = self.words(cid, false)?;
        let strict = !self.gates.is_empty();
        let Some(w) = self.newest(&words, strict).or(words.iter().rev().find(|w| w.who.is_none())).or(words.last()) else { return Ok(None) };
        let (card, md, _) = self.b.read_card(self.conn, cid)?;
        let a = &w.ev["approval"];
        let s = |v: Option<&Value>| v.and_then(Value::as_str).unwrap_or("").to_string();
        let withdrawn = a["withdrawn"] == json!(true);
        let counts = self.counts(w, strict);
        let after = if withdrawn || !counts { None } else { self.since(cid, Some(w), false, false)? };
        Ok(Some(Approval {
            ts: s(w.ev.get("ts")),
            by: s(w.ev.get("by")),
            quote: s(a.get("quote")),
            covers: s(a.get("covers")),
            not: s(a.get("not")),
            withdrawn,
            changed: match after {
                _ if withdrawn => Vec::new(),
                Some(m) => vec![format!("{m} after {}", whose(w))],
                None => changed(&a["of"], &self.basis(cid, &card, &md)?),
            },
            other: w.who.clone(),
            counts,
            to_confirm: to_confirm(&w.ev),
            refused: a["refused"] == json!(true),
        }))
    }

    /// Returns whether a yes covers card `cid`: the newest that counts on it (see `newest`, which takes `strict`) or, when it has none, on the nearest card above it that has one. A yes covers the cards under it only when it was given on the page, on a board where a column asks for approval (see `words`), and where who gave it put them there, and it stops holding when it is taken back, when what it approved changes (see `basis`) or when anyone else changes, after it, something of `content` on any card from this one up to it. `why` says what keeps it from holding and `own` the first change of others on this very card that no yes covers.
    fn consent(&mut self, cid: &str, strict: bool) -> Result<Consent> {
        let (mut path, mut links, mut refused): (Vec<String>, Vec<(String, Rc<Past>)>, Option<String>) = (Vec::new(), Vec::new(), None);
        let mut at = cid.to_string();
        while !path.contains(&at) {
            let Ok((card, md, _)) = self.b.read_card(self.conn, &at) else { break };
            path.push(at.clone());
            let words = self.words(&at, at != cid)?;
            if let Some(w) = self.newest(&words, strict) {
                let put = links.iter().find(|(_, p)| !same(&p.link, &w.who)).map(|(up, p)| format!("put under card {up} by {}", p.link.as_deref().unwrap_or("you")));
                let own = self.since(cid, Some(w).filter(|_| put.is_none()), cid != at, true)?;
                if w.ev["approval"]["withdrawn"] == json!(true) {
                    return Ok(Consent { holds: false, no: w.ev["approval"]["refused"] == json!(true), why: put, own });
                }
                let mut why = None;
                for id in &path {
                    if why.is_none() {
                        let on = if id == cid { String::new() } else { format!(" on card {id}") };
                        why = self.since(id, Some(w), *id != at, false)?.map(|m| format!("{m}{on} after {}", whose(w)));
                    }
                }
                let now = changed(&w.ev["approval"]["of"], &self.basis(&at, &card, &md)?);
                let on = if at == cid { String::new() } else { format!(" on card {at}") };
                let why = why.or(put).or((!now.is_empty()).then(|| format!("{}{on} after {}", now.join(", "), whose(w))));
                return Ok(Consent { holds: why.is_none(), no: false, why, own });
            }
            refused = refused.or(self.refused(&words));
            let Some(up) = card.get("parent").and_then(Value::as_str) else { break };
            links.push((up.to_string(), self.past(&at)?));
            at = up.to_string();
        }
        Ok(Consent { holds: false, no: false, why: refused, own: self.since(cid, None, false, true)? })
    }

    /// Returns whether card `cid` was noted as waiting for the person's yes where nothing else says so (see `Board::still_waits`) and nobody who might started it since (see `started`).
    fn left(&self, cid: &str) -> Result<bool> {
        let at: Option<i64> = match &self.left {
            Some(all) => all.get(cid).copied(),
            None => self.conn.prepare_cached("SELECT max(seq) FROM events WHERE board = ?1 AND card = ?2 AND kind = 'note' AND instr(line, '\"waits\":true') > 0").map_err(sql_err)?.query_row(params![self.b.id, cid], |r| r.get(0)).map_err(sql_err)?,
        };
        at.map_or(Ok(false), |at| Ok(!self.started(cid, Some(at))?))
    }

    /// Returns whether the history of card `cid` has a start (see `starts`): after it was last done or, with `after`, after that event, whenever it was done, and made by who might (see `might`).
    fn started(&self, cid: &str, after: Option<i64>) -> Result<bool> {
        let (ls, evs) = (self.b.lanes(), history(self.conn, self.b, cid)?);
        let done = || evs.iter().rfind(|(_, e)| change(e, "status").is_some_and(|(_, now)| stands(&ls, now) == Some("done"))).map_or(0, |e| e.0);
        let from = after.unwrap_or_else(done);
        for (seq, ev) in evs.iter().filter(|(seq, ev)| *seq > from && starts(&ls, ev)) {
            if after.is_none() || self.might(&ls, cid, *seq, ev)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Returns whether work on card `cid` is from before this board began to ask for a yes to start (see `asked_since`) where no event of its own says that it goes on: it was created with an item ticked, as it still is or as the tick taken back since says, and nothing started it after, or, never done itself, it was in doing then for the cards under it: by what had reached the history here by then, whatever time the events give, one of them had started or was created so, whatever it is now, and one was not done. A card under it does not count when it is a divider, was noted as waiting (see `left`), or came under this one or to this board later. `path` has the cards already looked at.
    fn early(&self, cid: &str, path: &mut HashSet<String>) -> Result<bool> {
        let Some(n) = asked_since(self.conn, self.b)? else { return Ok(false) };
        let ls = self.b.lanes();
        let split = |cid: &str| -> Result<(Vec<Map<String, Value>>, Vec<Map<String, Value>>)> {
            let mut old = history(self.conn, self.b, cid)?;
            let cut = old.partition_point(|e| e.0 < n);
            let new = old.split_off(cut);
            Ok((old.into_iter().map(|e| e.1).collect(), new.into_iter().map(|e| e.1).collect()))
        };
        let born = |cid: &str, old: &[Map<String, Value>], new: &[Map<String, Value>]| -> Result<bool> { Ok(!old.is_empty() && !old.iter().chain(new).any(|e| starts(&ls, e)) && (self.b.ticked(self.conn, cid)?.unwrap_or(0) > 0 || old.iter().chain(new).any(|e| e.get("kind") == Some(&json!("check"))))) };
        let (old, new) = split(cid)?;
        if path.is_empty() && born(cid, &old, &new)? {
            return Ok(true);
        }
        let done = |evs: &[Map<String, Value>]| evs.iter().rev().find_map(|e| change(e, "status")).is_some_and(|(_, now)| stands(&ls, now) == Some("done"));
        if old.iter().chain(&new).any(|e| done(std::slice::from_ref(e))) {
            return Ok(false);
        }
        path.insert(cid.to_string());
        let (mut began, mut open) = (false, false);
        for kid in self.b.children_ids(self.conn, cid)? {
            if path.contains(&kid) || self.b.read_card(self.conn, &kid)?.0.contains_key("kind") || self.left(&kid)? {
                continue;
            }
            let (old, new) = split(&kid)?;
            let came = new.iter().any(|e| change(e, "parent").is_some() || came_from(e).is_some_and(|b| b != self.b.id));
            if came || old.is_empty() {
                continue;
            }
            began = began || old.iter().any(|e| starts(&ls, e)) || born(&kid, &old, &new)? || self.early(&kid, path)?;
            open = open || !done(&old);
            if began && open {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Returns whether who wrote event `ev`, number `seq` in the history here, might start card `cid` then: the person by hand (see `person`), anyone while no column for todo or doing asked for approval (see `gates_before`), and anyone when the last word given on the page before it, on the card or on the nearest one above it that had one, was a yes.
    fn might(&self, ls: &[lanes::Lane], cid: &str, seq: i64, ev: &Map<String, Value>) -> Result<bool> {
        if person(&Value::Object(ev.clone())) || !gates_before(self.conn, self.b, seq)?.iter().any(|k| to_start(ls, k)) {
            return Ok(true);
        }
        let (mut at, mut path) = (cid.to_string(), HashSet::new());
        while path.insert(at.clone()) {
            let words: Vec<Word> = self.written(&at)?.iter().filter(|w| w.seq < seq && on_page(w)).cloned().collect();
            if let Some(w) = self.newest(&words, true) {
                return Ok(w.ev["approval"]["withdrawn"] != json!(true));
            }
            let Ok((card, _, _)) = self.b.read_card(self.conn, &at) else { break };
            let Some(up) = card.get("parent").and_then(Value::as_str) else { break };
            at = up.to_string();
        }
        Ok(false)
    }

    /// Returns the last event that took a yes back or said no on card `cid` or, when nobody gave a word that counts on it, on the nearest card above it that has one.
    fn back(&self, cid: &str) -> Result<Option<i64>> {
        let (mut at, mut path) = (cid.to_string(), HashSet::new());
        while path.insert(at.clone()) {
            let words = self.words(&at, at != cid)?;
            if self.newest(&words, true).is_some() {
                return Ok(words.iter().filter(|w| self.counts(w, true) && w.ev["approval"]["withdrawn"] == json!(true)).map(|w| w.seq).max());
            }
            let Ok((card, _, _)) = self.b.read_card(self.conn, &at) else { break };
            let Some(up) = card.get("parent").and_then(Value::as_str) else { break };
            at = up.to_string();
        }
        Ok(None)
    }

    /// Returns whether work on the card of view `v` goes on without a new yes: its history has a start since it was last done (see `started`), of a divider one by who might, or it or a card under it was worked on before the board asked (see `early`), and there is one by who might after it was last noted as waiting (see `left`) and after the last no or yes taken back (see `back`). One that is done does not go on: to open it again is to start it. Blocked, waiting or put back in to do, it still goes on.
    fn running(&self, v: &Map<String, Value>) -> Result<bool> {
        let cid = v.get("id").and_then(Value::as_str).unwrap_or("");
        if state_of(v) == Some("done") || self.left(cid)? || !(self.started(cid, v.contains_key("kind").then_some(0))? || self.early(cid, &mut HashSet::new())?) {
            return Ok(false);
        }
        self.back(cid)?.map_or(Ok(true), |at| self.started(cid, Some(at)))
    }

    /// Returns None when the card of view `v` may be offered, else why it waits for the person's yes, `Some(None)` when they just have not given one. Without a yes that holds (see `consent`), a card waits when its column asks for approval, now or as the person here left the card and the columns, and, in any other column, when another person created it, changed what it says, or made it work to do by moving it or changing the columns; one that is done or archived waits for nothing there. One noted as waiting (see `left`) waits in any column, done or not. In a column that asks for approval only the yes of who manages the board counts (see `counts`). A no the person gave on the page (see `Board::decide`) holds the card in any column until a yes.
    fn waits(&mut self, v: &Map<String, Value>) -> Result<Option<Option<String>>> {
        let text = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("");
        let state = crate::store::read::state_of(v).map(str::to_string);
        if self.left(text("id"))? {
            let c = self.consent(text("id"), true)?;
            return Ok(if c.holds { None } else { Some(c.why.or(c.own)) });
        }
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
        if !here && !gone && past.first.is_none() {
            return Ok(None);
        }
        let c = self.consent(text("id"), here)?;
        Ok(if c.holds {
            None
        } else if here || c.own.is_some() {
            Some(c.why.or(c.own))
        } else if gone {
            Some(c.why.or(shifted))
        } else if c.no {
            Some(None)
        } else {
            None
        })
    }
}

impl Board {
    /// Records that the person approved card `cid`: a `note` event whose text is their words `quote`, what the yes `covers` and what it does `not`, and which carries them as `approval` with what the card was then (see `basis`) and, in `seen` and `saw`, the changes other people had made on it and on the cards under it (see `Lock::seen`), so a later change shows. `heard` says how the words are known to be theirs: `chat`, typed to an agent on this computer, or `terminal`, typed by them in the command. Without it the yes is only `to_confirm` and opens nothing, ever; when the card waits for one (see `waits_for_yes`) or needs one to start or to be done (see `yes_ahead`), a message on the card tells the person, and where to give it: the Approve button (see `decide`). A question an earlier yes left open is closed first. With `withdrawn`, records that they took it back, which needs no proof. Returns the number of the question asked. Fails with `quote what the person said` for a blank quote and with `say what the approval covers` for a blank `covers` on an approval. On the page `heard` is `page` (see `Board::decide`), and there `withdrawn` is a no, kept as `refused`; behind AnyBoard Cloud such a word says who gave it and that they manage the board (`admin`), as the Cloud signs the ones it receives.
    #[allow(clippy::too_many_arguments)]
    pub fn approve(&self, db: &mut Db, cid: &str, quote: &str, covers: &str, not: &str, withdrawn: bool, heard: Option<&str>, by: &str) -> Result<Option<i64>> {
        let by = check_by(by)?;
        let (quote, covers, not) = (quote.trim(), covers.trim(), not.trim());
        if quote.is_empty() {
            return Err(BoardError::Usage("quote what the person said: only they approve".into()));
        }
        if covers.is_empty() && !withdrawn {
            return Err(BoardError::Usage("say what the approval covers: --covers \"...\"".into()));
        }
        let pt = crate::cli::fmt::portuguese();
        let page = heard == Some("page");
        let signer = if page && behind(&db.conn) { me(&db.conn) } else { None };
        let quote = signer.as_ref().map_or_else(|| quote.to_string(), |n| format!("{n}: {quote}"));
        db.batch(|db| {
            let lock = Lock::new(self, &db.conn, Vec::new(), false)?;
            let mut open = Vec::new();
            for w in lock.words(cid, false)?.iter() {
                open.extend(lock.question(cid, w)?.filter(|m| m["open"] == json!(true)).and_then(|m| m["n"].as_i64()));
            }
            drop(lock);
            open.dedup();
            for n in open {
                self.answer(db, cid, n, if pt { "não vale mais: há um registro mais novo" } else { "no longer counts: there is a newer record" }, &by, None, true, None)?;
            }
            let mut asked = None;
            if !withdrawn && heard.is_none() && (self.waits_for_yes(&db.conn, cid)?.is_some() || self.yes_ahead(&db.conn, cid)?) {
                asked = Some(self.ask(db, cid, &question(ASKS[usize::from(pt)], &quote, covers, not), Vec::new(), &by, None)?);
            }
            let to_confirm = !withdrawn && heard.is_none();
            let mut note = format!("{}: \"{quote}\"", if withdrawn && page { "Not approved by the person" } else if withdrawn { "Approval taken back by the person" } else if to_confirm { "Approval by the person, to confirm" } else { "Approved by the person" });
            for (k, v) in [("covers", covers), ("does not cover", not)] {
                if !v.is_empty() {
                    note.push_str(&format!(" · {k}: {v}"));
                }
            }
            if let Some(n) = &signer {
                note = note.replacen("by the person", &format!("by {n}"), 1);
            }
            db.write(|ctx| {
                let (card, md, _) = self.read_card(ctx.tx, cid)?;
                let mut a = json!({"quote": quote, "withdrawn": true});
                if !withdrawn {
                    let mut lock = Lock::new(self, ctx.tx, Vec::new(), false)?;
                    let [seen, saw] = lock.seen(cid)?;
                    a = json!({"quote": quote, "covers": covers, "not": not, "of": lock.basis(cid, &card, &md)?, "seen": seen, "saw": saw});
                    match heard {
                        Some(h) => a["heard"] = json!(h),
                        None => a["to_confirm"] = json!(true),
                    }
                    if let Some(m) = &asked {
                        a["ask"] = json!({"ts": m["ts"], "text": m["text"]});
                    }
                } else if page {
                    a["refused"] = json!(true);
                    a["heard"] = json!("page");
                }
                if signer.is_some() {
                    a["admin"] = json!(true);
                }
                self.append_event(ctx, cid, &by, "note", None, Some(&note), vec![("approval", a)], None)
            })?;
            Ok(asked.and_then(|m| m["n"].as_i64()))
        })
    }

    /// Returns what the page asks who reads card `cid` to approve; None when they may not give it (see `decides`) or the card needs none now: it does not wait for one and, unless an agent asked for its approval, work on it may go on or start (see `lacks_yes`), or it is archived, or is done or in a column for later and no agent asked. `state` is `new`, or `changed` when their own last yes no longer holds. `covers` is a list of {kind: text, items, link, ref or file, label, from?, to?}: all the yes will cover (see `whole`) or, when `changed`, what changed since the last one (see `between`), then with `approved_at` and, when known, `by`, who wrote the last change. `etag` names all of that as it is now, with the attachments, the words already given and what other people changed on the card and the ones under it, so an answer to an older request is told apart (see `decide`). `n` is the number of the open message that tells them about the approval, when there is one.
    pub fn approval_request(&self, conn: &Connection, cid: &str) -> Result<Option<Value>> {
        if gates(conn, self)?.is_empty() || !decides(conn, &self.id)? {
            return Ok(None);
        }
        let v = self.view(conn, cid)?;
        let mut lock = Lock::new(self, conn, Vec::new(), false)?;
        if !v.contains_key("candidate") {
            let asked = lock.words(cid, false)?.last().is_some_and(|w| to_confirm(&w.ev) && w.ev["approval"]["ask"].is_object());
            let later = self.lanes().iter().any(|l| l.later && v.get("column") == Some(&json!(l.key)));
            let off = v.get("archived") == Some(&json!(true)) || state_of(&v) == Some("done") && !asked;
            if off || !(asked && !self.approved(conn, cid)? || !later && self.lacks_yes(conn, &v)?) {
                return Ok(None);
            }
        }
        let (card, md, etag) = self.read_card(conn, cid)?;
        let now = lock.basis(cid, &card, &md)?;
        let words = lock.words(cid, false)?;
        let mut out = json!({"state": "new", "covers": whole(&now)});
        let last = lock.newest(&words, true).filter(|w| w.who.is_none() && w.ev["approval"]["of"].is_object());
        if let Some(w) = last {
            let mut covers = between(&w.ev["approval"]["of"], &now);
            if covers.is_empty() {
                covers.push(json!({"kind": "text", "label": "text"}));
            }
            out = json!({"state": "changed", "covers": covers, "approved_at": w.ev.get("ts")});
            let evs = self.events(conn, cid)?;
            let after = evs.iter().rposition(|e| e.contains_key("approval") && e.get("ts") == w.ev.get("ts")).map_or(0, |i| i + 1);
            let by = evs[after..].iter().rev().find(|e| content(e).is_some()).and_then(|e| e.get("by").cloned());
            let other = lock.past(cid)?.marks.iter().find(|m| m.who.is_some() && !m.covered(w, false)).map(|m| json!(m.who));
            if let Some(b) = by.or(other) {
                out["by"] = b;
            }
        }
        for w in words.iter().rev() {
            if let Some(m) = lock.question(cid, w)?.filter(|m| m["open"] == json!(true)) {
                out["n"] = m["n"].clone();
                break;
            }
        }
        let given: Vec<&Map<String, Value>> = words.iter().map(|w| &w.ev).collect();
        out["etag"] = json!(name(&json!([etag, now, given, lock.seen(cid)?]).to_string()));
        Ok(Some(out))
    }

    /// Records the answer a person gave on the page to the approval request of card `cid`, `yes` or no, with what they wrote along in `text`: a yes approves the card as it is, and a no holds it until a yes. Only the message about an approval closes. Fails, writing nothing, when it is not a person who writes (`Db::person`, and `by` is `human` or their own name), when the answer does not come from the window of the app or the page of AnyBoard Cloud (`Db::window`), when they do not manage the board (see `decides`), and, with a conflict, when `etag` is not the one of the request as it is now (see `approval_request`): the answer counts only for what they saw.
    pub fn decide(&self, db: &mut Db, cid: &str, yes: bool, text: &str, etag: &str, by: &str) -> Result<()> {
        db.batch(|db| {
            if !db.person || !(by == "human" || me(&db.conn).is_some_and(|m| m.eq_ignore_ascii_case(by))) {
                return Err(BoardError::Usage("only a person approves a card, on the page".into()));
            }
            if !db.window {
                return Err(only_by_hand());
            }
            if !decides(&db.conn, &self.id)? {
                return Err(BoardError::Usage("only admins of the board approve its cards".into()));
            }
            if self.approval_request(&db.conn, cid)?.is_none_or(|r| r["etag"] != json!(etag)) {
                return Err(BoardError::Conflict("card changed since you read it; reload and retry".into(), Value::Object(self.view(&db.conn, cid)?)));
            }
            let pt = crate::cli::fmt::portuguese();
            let said = match (text.trim(), yes) {
                ("", true) => if pt { "Sim" } else { "Yes" },
                ("", false) => if pt { "Não" } else { "No" },
                (t, _) => t,
            };
            let covers = if !yes { "" } else if pt { "o card como estava na página" } else { "the card as the page showed it" };
            self.approve(db, cid, said, covers, "", !yes, Some("page"), by).map(|_| ())
        })
    }

    /// Returns whether the write of `ctx` is surely made by the person, so it may open what waits for their yes: a person writes (`WriteCtx::person`) from the window of the app or the page of AnyBoard Cloud (`WriteCtx::window`). On a board where no column asks for approval (see `gates`) any page of this computer is enough.
    pub(crate) fn by_hand(&self, ctx: &WriteCtx) -> Result<bool> {
        Ok(ctx.person && (ctx.window || gates(ctx.tx, self)?.is_empty()))
    }

    /// Returns why card `cid` waits for a yes (see `mark_candidates`), empty when they just have not given one; None when it waits for none.
    pub fn waits_for_yes(&self, conn: &Connection, cid: &str) -> Result<Option<String>> {
        if gates(conn, self)?.is_empty() {
            return Ok(None);
        }
        let v = self.view(conn, cid)?;
        Ok(v.contains_key("candidate").then(|| v.get("waits").and_then(Value::as_str).unwrap_or("").to_string()))
    }

    /// Returns when the person was last asked about card `cid`, or last answered: the time of its newest question to them, of its newest approval that does not hold as it is or was taken back, with the second it was written in, and, after such an approval or with `written`, of the last change of what a yes covers; 0 without any. Words said before that are not a yes to what the card is now. A yes still to confirm, and the question it asked, do not count.
    pub fn asked_at(&self, conn: &Connection, cid: &str, written: bool) -> Result<f64> {
        let stands = self.approval(conn, cid)?.is_some_and(|a| a.holds());
        let evs = self.events(conn, cid)?;
        let confirms = |e: &Map<String, Value>| evs.iter().any(|a| a.get("approval").is_some_and(|a| a["ask"].is_object() && a["ask"]["ts"] == e["ts"] && a["ask"]["text"] == e["note"]));
        let ended = |e: &Map<String, Value>| !stands && e.get("approval").is_some_and(|a| a["to_confirm"] != true);
        let written = written || evs.iter().any(ended);
        Ok(evs.iter().filter_map(|e| {
            let is = |k: &str, v: &str| e.get(k).is_some_and(|x| x == v);
            let asks = is("kind", "message") && is("to", "user") && !confirms(e);
            if ended(e) { Some(time(e) + 1.0) } else { (asks || (written && content(e).is_some())).then(|| time(e)) }
        }).fold(0.0, f64::max))
    }

    /// Returns the error that keeps an agent from starting card `cid`, which waits for a yes because of `why`: how to get it.
    pub(crate) fn needs_yes(&self, conn: &Connection, cid: &str, why: &str) -> Result<BoardError> {
        let why = if why.is_empty() { String::new() } else { format!(" ({why})") };
        let who = if manages(conn, &self.id)? { "they give it with the Approve button of the card, in the AnyBoard app or on the page of AnyBoard Cloud; to ask them there" } else { "only who manages this board gives it, with the Approve button of the card; to ask" };
        Ok(BoardError::Usage(format!("card {cid} waits for the person's yes{why}: {who}: devboard approve {cid} --quote \"<their words>\" --covers \"...\"")))
    }

    /// Returns what `require_yes` needs to know of card `cid` before an agent writes on it, from its view before the ticks made straight in its file that no event tells of yet (see `state`): why it waits for a yes, if it does, whether its work goes on without a new one (see `Lock::running`), whether an agent may not take it (see `Before::held`) and whether it may not start (see `Before::lacks`). None when the person writes by hand (see `by_hand`) or no column of the board asks for approval.
    pub(crate) fn before_yes(&self, ctx: &WriteCtx, cid: &str) -> Result<Option<Before>> {
        let gates = gates(ctx.tx, self)?;
        if gates.is_empty() || self.by_hand(ctx)? {
            return Ok(None);
        }
        let mut was = self.view(ctx.tx, cid)?;
        let mut why = was.contains_key("candidate").then(|| was.get("waits").and_then(Value::as_str).unwrap_or("").to_string());
        let yes = self.approved(ctx.tx, cid)?;
        if let Some(n) = self.ticked(ctx.tx, cid)?.filter(|n| *n < ticks(&was)) {
            if let Some(st) = self.state(ctx.tx, cid)?.filter(|st| begun(state_of(&was)) && Some(st.as_str()) != state_of(&was)) {
                let column = lanes::landing(&self.lanes(), &st).to_string();
                if why.is_none() && !begun(Some(&st)) && gates.contains(&column) && !yes {
                    why = Some(String::new());
                }
                was.insert("state".into(), json!(st));
                was.insert("column".into(), json!(column));
            }
            was["checklist"][1] = json!(n);
        }
        let running = Lock::new(self, ctx.tx, gates.clone(), false)?.running(&was)?;
        let column = was.get("column").and_then(Value::as_str).unwrap_or("");
        let checks = gates.iter().any(|g| g == column) && !self.lanes().iter().any(|l| l.key == column && matches!(l.status.as_deref(), Some("todo" | "doing")));
        let held = why.is_some() && (!running || checks);
        let lacks = !running && !yes && self.asks(ctx.tx)?;
        Ok(Some(Before { was, why, running, held, lacks }))
    }

    /// Returns whether work on this board starts with the person's yes: a column that stands for todo or doing asks for approval (see `gates`).
    fn asks(&self, conn: &Connection) -> Result<bool> {
        let gates = gates(conn, self)?;
        Ok(self.lanes().iter().any(|l| matches!(l.status.as_deref(), Some("todo" | "doing")) && gates.contains(&l.key)))
    }

    /// Returns whether the card of view `v` needs the person's yes before an agent works on it, in whatever column: this board asks for one (see `asks`), none covers the card and its work is not going on (see `Lock::running`).
    pub fn lacks_yes(&self, conn: &Connection, v: &Map<String, Value>) -> Result<bool> {
        let cid = v.get("id").and_then(Value::as_str).unwrap_or("");
        Ok(!v.contains_key("kind") && self.asks(conn)? && !self.approved(conn, cid)? && !self.runs(conn, v)?)
    }

    /// Returns whether work on the card of view `v` goes on without a new yes (see `Lock::running`).
    pub(crate) fn runs(&self, conn: &Connection, v: &Map<String, Value>) -> Result<bool> {
        Lock::new(self, conn, Vec::new(), false)?.running(v)
    }

    /// Returns the column new work of the board lands in when it asks for approval (see `gates`), None when it does not.
    fn asks_first(&self, conn: &Connection) -> Result<Option<String>> {
        let ls = self.lanes();
        let first = lanes::landing(&ls, "todo");
        Ok(gates(conn, self)?.iter().any(|g| g == first).then(|| first.to_string()))
    }

    /// Returns whether card `cid`, which no yes covers, needs one further on: a column that stands for todo, doing or done asks for approval (see `gates`).
    fn yes_ahead(&self, conn: &Connection, cid: &str) -> Result<bool> {
        let gates = gates(conn, self)?;
        Ok(self.lanes().iter().any(|l| matches!(l.status.as_deref(), Some("todo" | "doing" | "done")) && gates.contains(&l.key)) && !self.approved(conn, cid)?)
    }

    /// Writes in the history of card `cid`, in the open transaction, that it still waits for the person's yes in a place where nothing asks for one, so it keeps waiting (see `Lock::left`).
    pub(crate) fn still_waits(&self, ctx: &WriteCtx, cid: &str, by: &str) -> Result<()> {
        let text = if crate::cli::fmt::portuguese() { "Continua esperando o sim da pessoa" } else { "Still waits for the person's yes" };
        self.append_event(ctx, cid, by, "note", None, Some(text), vec![("waits", json!(true))], None).map(|_| ())
    }

    /// Fails with `needs_yes` when a write of an agent `by`, already made in the open transaction, works on card `cid` (see `advances`) without the yes it needs by what it was `before` (from `before_yes`): in any column where the board asks for one to start (see `asks`), and on any card that waited. A card whose work was going on (see `Lock::running`) needs no new one for that. Fails too when the write takes a card out of a column that holds it (see `Before::held`) to go on with it, puts one without a yes under a card that has it, or puts one in a column of done that asks for a yes it does not have. A card that waited and goes, not started, where nothing says so keeps waiting there (see `still_waits`), and so does one whose history tells of a start after this write, as of a tick made straight in its file and taken back, and a divider or a link that becomes a card counts as a new one (see `require_new_yes`).
    pub(super) fn require_yes(&self, ctx: &WriteCtx, cid: &str, before: Option<Before>, by: &str) -> Result<()> {
        let Some(b) = before else { return Ok(()) };
        let now = self.view(ctx.tx, cid)?;
        if b.was.contains_key("kind") && !now.contains_key("kind") {
            return self.require_new_yes(ctx, cid, by);
        }
        let moved = |k: &str| now.get(k) != b.was.get(k);
        let (state, waits) = (state_of(&now), now.contains_key("candidate"));
        let starts = b.stuck() && advances(&b.was, &now);
        let leaves = b.held && (!waits && (moved("column") || moved("parent")) && (begun(state) || offered(&self.lanes(), now.get("column").and_then(Value::as_str).unwrap_or(""), state)) || begun(state) && state != state_of(&b.was));
        let arrives = waits && moved("column") && state == Some("done");
        if starts || leaves || arrives || (b.lacks() && moved("parent") && self.approved(ctx.tx, cid)?) {
            let why = b.why.as_deref().or(now.get("waits").and_then(Value::as_str)).unwrap_or("");
            return Err(self.needs_yes(ctx.tx, cid, why)?);
        }
        if moved("parent") {
            self.require_above(ctx.tx, &now)?;
        }
        if !begun(state) && (b.why.is_some() && !b.running && !waits || b.lacks() && state_of(&b.was) == Some("done")) || b.stuck() && self.runs(ctx.tx, &now)? {
            self.still_waits(ctx, cid, by)?;
        }
        Ok(())
    }

    /// Fails with `needs_yes` when an agent is about to say that work on a card starts or is ready, and it may not work on it (see `Before::stuck`), also when that would leave the card in the column it is in; `before` is from `before_yes`.
    pub(super) fn require_start(&self, conn: &Connection, cid: &str, before: &Option<Before>) -> Result<()> {
        match before.as_ref().filter(|b| b.stuck()) {
            Some(b) => Err(self.needs_yes(conn, cid, b.why.as_deref().unwrap_or(""))?),
            None => Ok(()),
        }
    }

    /// Fails with `needs_yes` for the card above the one of view `v`, which an agent just created or put there, that now counts as worked on (see `worked`) only because of it, on a board that asks for a yes to start (see `asks`): it has no yes, its own history does not say that its work goes on, and nothing else of its own nor under it was worked on.
    fn require_above(&self, conn: &Connection, v: &Map<String, Value>) -> Result<()> {
        if !worked(v) || !self.asks(conn)? {
            return Ok(());
        }
        let Some(up) = v.get("parent").and_then(Value::as_str) else { return Ok(()) };
        let above = self.view(conn, up)?;
        if self.approved(conn, up)? || Lock::new(self, conn, Vec::new(), false)?.started(up, None)? && self.runs(conn, &above)? || ticks(&above) > 0 || begins(&self.lanes(), &above) {
            return Ok(());
        }
        for kid in self.children_ids(conn, up)?.iter().filter(|k| v.get("id") != Some(&json!(k))) {
            if worked(&self.view(conn, kid)?) {
                return Ok(());
            }
        }
        Err(self.needs_yes(conn, up, above.get("waits").and_then(Value::as_str).unwrap_or(""))?)
    }

    /// Fails with `needs_yes` when an agent `by` creates card `cid`, already stored in the open transaction, as worked on (see `worked`) without the yes that a column for todo or doing, or the one it is in, asks for; a divider with no work of its own is created in a column of doing without one. A card not worked on now whose history tells of a start, which was made on another board or while it was a divider, waits here (see `still_waits`). One not worked on, created outside the columns that offer work and not in one for later, waits there when the column new work lands in asks for approval (see `still_waits`).
    pub(crate) fn require_new_yes(&self, ctx: &WriteCtx, cid: &str, by: &str) -> Result<()> {
        if gates(ctx.tx, self)?.is_empty() {
            return Ok(());
        }
        let (v, hand, asks) = (self.view(ctx.tx, cid)?, self.by_hand(ctx)?, self.asks(ctx.tx)?);
        let (waits, card) = (v.contains_key("candidate"), !v.contains_key("kind"));
        if !hand {
            self.require_above(ctx.tx, &v)?;
        }
        if self.approved(ctx.tx, cid)? {
            return Ok(());
        }
        if asks && card && !worked(&v) && self.runs(ctx.tx, &v)? {
            return self.still_waits(ctx, cid, by);
        }
        let title = || !card && state_of(&v) == Some("doing") && !worked(&v.clone().into_iter().chain([("state".to_string(), json!("todo"))]).collect());
        if hand || title() {
            return Ok(());
        }
        if worked(&v) && (waits || asks) {
            return Err(self.needs_yes(ctx.tx, cid, v.get("waits").and_then(Value::as_str).unwrap_or(""))?);
        }
        let ls = self.lanes();
        let column = v.get("column").and_then(Value::as_str).unwrap_or("");
        if card && !waits && self.asks_first(ctx.tx)?.is_some() && !offered(&ls, column, state_of(&v)) && !ls.iter().any(|l| l.key == column && l.later) {
            self.still_waits(ctx, cid, by)?;
        }
        Ok(())
    }

    /// Fails with `only_by_hand` when the columns this board has now, already stored in the open transaction by a write not made by hand (see `by_hand`), open what waited for a yes with the ones it had as `was`, whose cards are `cards`: no column for todo or doing asks for approval any more, a card that waited no longer does, a started card that did not wait now does, a card without a yes is now started, or a column that does not ask for approval now offers work to start and did not before, or takes started work on a board where a column of started work asks for it. Does nothing on a board where no column asks for approval.
    pub(crate) fn keeps_waiting(&self, ctx: &WriteCtx, was: &Board, cards: &[Map<String, Value>]) -> Result<()> {
        if self.by_hand(ctx)? {
            return Ok(());
        }
        let (gates, had) = (gates(ctx.tx, self)?, gates(ctx.tx, was)?);
        if gates.is_empty() && had.is_empty() {
            return Ok(());
        }
        let doing = was.lanes().iter().any(|l| l.status.as_deref() == Some("doing") && had.contains(&l.key));
        let open = |b: &Board| b.lanes().into_iter().filter(|l| (l.status.as_deref() == Some("todo") || (doing && l.status.as_deref() == Some("doing"))) && !l.later && !gates.contains(&l.key)).map(|l| l.key).collect::<Vec<_>>();
        let before = open(was);
        let starts_with_yes = |b: &Board, g: &[String]| g.iter().any(|k| k == lanes::landing(&b.lanes(), "doing"));
        if (was.asks(ctx.tx)? && !self.asks(ctx.tx)?) || (starts_with_yes(was, &had) && !starts_with_yes(self, &gates)) || self.asks_first(ctx.tx)?.is_none() && was.asks_first(ctx.tx)?.is_some() || open(self).iter().any(|k| !before.contains(k)) {
            return Err(only_by_hand());
        }
        let now: std::collections::HashMap<String, Map<String, Value>> = self.all_cards(ctx.tx, false)?.into_iter().filter_map(|v| Some((v.get("id")?.as_str()?.to_string(), v))).collect();
        for c in cards.iter().filter(|c| !c.contains_key("kind")) {
            let id = c.get("id").and_then(Value::as_str).unwrap_or("");
            let Some(v) = now.get(id) else { continue };
            let starts = begun(state_of(v)) && !begun(state_of(c));
            if (c.contains_key("candidate") && (starts || !v.contains_key("candidate"))) || (begun(state_of(v)) && v.contains_key("candidate") && !c.contains_key("candidate")) || (starts && !self.approved(ctx.tx, id)?) {
                return Err(only_by_hand());
            }
        }
        Ok(())
    }

    /// Returns, as the text of a JSON list, the ids of the cards whose column or wait a push of `cards` may change while the columns stay: those cards and every card above them, by the parent they have here and by the one the push gives them, since a card moves with the ones under it. A card under one of them only waits or not as its parent does, which opens nothing by itself (see `by_window`).
    fn reached(&self, conn: &Connection, cards: &Value) -> Result<String> {
        let mut up: HashMap<String, Vec<String>> = HashMap::new();
        let mut st = conn.prepare_cached("SELECT id, json_extract(json, '$.parent') FROM cards WHERE board = ?1 AND json_type(json, '$.parent') = 'text'").map_err(sql_err)?;
        for (id, parent) in st.query_map([&self.id], |r| Ok((r.get(0)?, r.get(1)?))).map_err(sql_err)?.flatten() {
            up.entry(id).or_default().push(parent);
        }
        let (mut next, mut out) = (Vec::new(), HashSet::new());
        for c in cards.as_array().into_iter().flatten() {
            let id = c["id"].as_str().unwrap_or_default().to_string();
            up.entry(id.clone()).or_default().extend(c["card"]["parent"].as_str().map(str::to_string));
            next.push(id);
        }
        while let Some(id) = next.pop() {
            if out.insert(id.clone()) {
                next.extend(up.get(&id).into_iter().flatten().cloned());
            }
        }
        Ok(json!(out).to_string())
    }

    /// Returns what `keep_waiting` needs to know of this board before push `p` is merged, `seq` being the last event of the data root; None when no column asks for approval. A push with no event of the board changes no column, so only the cards it reaches are read (see `reached`); any other one may open any card, and all are.
    pub(crate) fn held(&self, conn: &Connection, seq: i64, p: &Value) -> Result<Option<Held>> {
        let gates = gates(conn, self)?;
        if gates.is_empty() {
            return Ok(None);
        }
        let only = if p["board_events"].as_array().is_none_or(Vec::is_empty) { Some(self.reached(conn, &p["cards"])?) } else { None };
        let mut lock = Lock::new(self, conn, gates.clone(), only.is_none())?;
        let mut cards = HashMap::new();
        for v in self.views(conn, false, only.as_deref())?.0 {
            let id = v.get("id").and_then(Value::as_str).unwrap_or("").to_string();
            let waits = v.contains_key("candidate") || lock.left(&id)?;
            let running = lock.running(&v)?;
            let yes = !running && lock.consent(&id, true)?.holds;
            cards.insert(id, Was { view: v, waits, running, yes });
        }
        Ok(Some(Held { gates, lanes: self.lanes(), cards, only, seq }))
    }

    /// After the push of a program was merged into this board, which was `was` before, keeps what waited for the person's yes waiting, whatever the push did without the proof of their window (`proof`, which the Cloud only leaves on an event it checked). A column that asked for approval still asks, one that now offers work to start and did not before asks too, and so does the one new work lands in when it did. A card that waited and no longer does, one that is worked on without the yes its board asks for first (see `advances`) or whose history now tells of a start (see `Lock::running`), unless its work was going on, the yes came in the same push or a yes held before it and still did when the push started the card (see `starts_first`), and a new one put where nothing asks are noted as waiting (see `still_waits`), unless a yes covers them; a yes reached by putting a card that waited under another card does not count, and the card goes back under the one it had. It looks at the cards `held` read, and at the new ones among them. Never fails because of what was pushed.
    pub(crate) fn keep_waiting(&mut self, ctx: &WriteCtx, was: Held) -> Result<()> {
        let mut st = ctx.tx.prepare_cached("SELECT seq, line FROM events WHERE board = ?1 AND card = '' AND kind = 'columns' ORDER BY seq").map_err(sql_err)?;
        let rows = st.query_map([&self.id], |r| Ok((r.get(0)?, r.get(1)?))).map_err(sql_err)?;
        let evs = rows.flatten().filter_map(|(seq, line): (i64, String)| Some((seq, serde_json::from_str::<Map<String, Value>>(&line).ok()?)));
        let at = |ev: &Map<String, Value>| crate::sync::past(ev.get("ts"));
        let (old, new): (Vec<_>, Vec<_>) = evs.partition(|(seq, _)| *seq <= was.seq);
        let last = old.iter().map(|(_, ev)| at(ev)).fold(0.0, f64::max);
        let mut new: Vec<_> = new.into_iter().map(|(_, ev)| ev).filter(|ev| ev.get("proof").is_some_and(Value::is_string) && at(ev) >= last).collect();
        new.sort_by(|a, b| at(a).total_cmp(&at(b)));
        let (mut asked, mut base) = (was.gates, was.lanes);
        for ev in &new {
            if let Some(l) = ev.get("lanes") {
                base = lanes::lanes(&Map::from_iter([("lanes".to_string(), l.clone())]));
            }
            let list = listed(ev.get(GATES));
            match ev.get("key").and_then(Value::as_str) {
                _ if !ev.contains_key(GATES) => {}
                Some(k) => {
                    asked.retain(|x| x != k);
                    asked.extend(list.into_iter().filter(|x| x == k));
                }
                None => asked = list,
            }
        }
        if asked.is_empty() {
            return Ok(());
        }
        let ls = self.lanes();
        let open = |l: &lanes::Lane| l.status.as_deref() == Some("todo") && !l.later;
        let had = |k: &str| base.iter().any(|l| l.key == k && open(l));
        let lands = |l: &lanes::Lane| l.key == lanes::landing(&ls, "todo") && asked.iter().any(|k| k == lanes::landing(&base, "todo"));
        let now = gates(ctx.tx, self)?;
        let mut keys = marked(&self.meta);
        for l in ls.iter().filter(|l| !now.contains(&l.key) && (asked.contains(&l.key) || (open(l) && !had(&l.key)) || lands(l))) {
            keys.push(l.key.clone());
            self.meta = crate::store::board::edit_meta(ctx, &self.id, |m| Ok(m.insert(GATES.into(), json!(keys))))?.0;
            let payload = Map::from_iter([("key".to_string(), json!(l.key)), ("lanes".to_string(), lanes::to_meta(&ls)), (GATES.to_string(), json!(keys))]);
            append_board_event(ctx, &self.id, "columns", payload, "sync")?;
        }
        let (same, first, asks) = (ls == base, self.asks_first(ctx.tx)?.is_some(), self.asks(ctx.tx)?);
        let later = |v: &Map<String, Value>| ls.iter().any(|l| l.later && v.get("column") == Some(&json!(l.key)));
        for v in self.views(ctx.tx, false, was.only.as_deref())?.0 {
            let cid = v.get("id").and_then(Value::as_str).unwrap_or("");
            let before = was.cards.get(cid).filter(|w| !w.view.contains_key("kind"));
            let (old, waited) = (before.map(|w| &w.view), before.is_some_and(|w| w.waits && !w.running));
            let (st, was_st) = (state_of(&v), old.and_then(state_of));
            if before.is_none() && st == Some("done") && self.done_before(ctx.tx, cid)? {
                continue;
            }
            let works = asks && (before.map_or_else(|| worked(&v), |w| !w.running && advances(&w.view, &v)) || !before.is_some_and(|w| w.running) && self.runs(ctx.tx, &v)?);
            if v.contains_key("kind") || (!works && (v.contains_key("candidate") || (st == Some("done") && was_st == st))) {
                continue;
            }
            let starts = works || (begun(st) && !begun(was_st));
            let column = v.get("column").and_then(Value::as_str).unwrap_or("");
            let must = works || waited || match before {
                Some(w) => starts && !same && !w.running,
                None => first && !offered(&ls, column, st) && !later(&v),
            };
            if !must || self.by_window(ctx.tx, cid, old, &v, same, starts, was.seq)? || (works && (self.given(ctx.tx, cid, was.seq)? || before.is_some_and(|w| w.yes) && self.starts_first(ctx.tx, cid, was.seq)?)) {
                continue;
            }
            if !self.approved(ctx.tx, cid)? || (waited && self.put_back(ctx, cid, &was.cards)?) {
                self.still_waits(ctx, cid, "sync")?;
            }
        }
        Ok(())
    }

    /// Returns whether all the work the history of card `cid` tells of (status, start and items ticked) is from before this board last began to ask for approval, by the time of the events: so it is in the part of a long board that comes after the one with its columns (see `sync::changes`).
    fn done_before(&self, conn: &Connection, cid: &str) -> Result<bool> {
        let read = |card: &str| -> Result<Vec<Map<String, Value>>> {
            let mut st = conn.prepare_cached("SELECT line FROM events WHERE board = ?1 AND card = ?2 AND (kind IN ('columns', 'check') OR instr(line, '\"changes\"') > 0)").map_err(sql_err)?;
            let lines = st.query_map([self.id.as_str(), card], |r| r.get::<_, String>(0)).map_err(sql_err)?;
            Ok(lines.flatten().filter_map(|l| serde_json::from_str(&l).ok()).collect())
        };
        let mut columns = read("")?;
        columns.retain(|e| e.contains_key(GATES));
        columns.sort_by(|a, b| time(a).total_cmp(&time(b)));
        let since = columns.iter().rev().take_while(|e| !listed(e.get(GATES)).is_empty()).last().map(time);
        let work = read(cid)?;
        let mut work = work.iter().filter(|e| e["kind"] == "check" || ["status", "started"].iter().any(|k| e.get("changes").is_some_and(|c| c.get(k).is_some()))).peekable();
        Ok(work.peek().is_some() && since.is_some_and(|at| work.all(|e| time(e) < at)))
    }

    /// Returns whether an event of card `cid` after event `seq`, when a yes held, starts it (see `starts`) while that yes still held. A yes on the card itself holds as in `Lock::consent`: until what it approved changes (see `changed`), an item is added, changed or removed, or someone other than who gave it changes what it does not cover. One on a card above it holds until anything of `content` changes on this one.
    fn starts_first(&self, conn: &Connection, cid: &str, seq: i64) -> Result<bool> {
        let (ls, evs) = (self.lanes(), history(conn, self, cid)?);
        let Some(start) = evs.iter().find(|(n, e)| *n > seq && starts(&ls, e)).map(|e| e.0) else { return Ok(false) };
        let mut before = evs.iter().filter(|(n, _)| *n > seq && *n < start).map(|e| &e.1);
        let mut lock = Lock::new(self, conn, Vec::new(), false)?;
        let words: Vec<Word> = lock.words(cid, false)?.iter().filter(|w| w.seq <= seq).cloned().collect();
        let Some(yes) = lock.newest(&words, true) else { return Ok(!before.any(|e| content(e).is_some())) };
        if lock.past(cid)?.marks.iter().any(|m| m.seq < start && !same(&m.who, &yes.who) && !m.covered(yes, false)) {
            return Ok(false);
        }
        let of = &yes.ev["approval"]["of"];
        let mut now = of.clone();
        for e in before {
            match e.get("kind").and_then(Value::as_str) {
                Some("items") => return Ok(false),
                Some("conflict") if content(e).is_some() => return Ok(false),
                Some("text") => {
                    let said = basis(&Map::new(), e.get("md").and_then(Value::as_str).unwrap_or(""), &[]);
                    (now["items"], now["text"]) = (said["items"].clone(), said["text"].clone());
                }
                Some(k @ ("attach" | "detach")) => {
                    let mut files = now["files"].as_array().cloned().unwrap_or_default();
                    files.retain(|f| Some(&f[0]) != e.get("name"));
                    if k == "attach" {
                        files.push(json!([e.get("name"), e.get("sha1")]));
                    }
                    now["files"] = json!(files);
                }
                _ => {
                    for k in ["title", "brief", "url", "refs"] {
                        if let Some((_, v)) = change(e, k) {
                            now[k] = if *v == json!([]) { Value::Null } else { v.clone() };
                        }
                    }
                }
            }
        }
        Ok(changed(of, &now).is_empty())
    }

    /// Returns whether the last word on card `cid` that counts and came after event `seq` is a yes, whatever changed on the card since.
    fn given(&self, conn: &Connection, cid: &str, seq: i64) -> Result<bool> {
        let lock = Lock::new(self, conn, Vec::new(), false)?;
        let words = lock.words(cid, false)?;
        Ok(lock.newest(&words, true).is_some_and(|w| w.seq > seq && w.ev["approval"]["withdrawn"] != json!(true)))
    }

    /// Returns whether all that took card `cid` from view `old` (None when it is new) to view `now` was done by the person's window: the last event that set each of its status, its start, the card it is under and its kind that changed has a `proof` and says that value. When none of them changed, it was only if the columns stayed as that window left them (`same`). One that `starts` needs its status or its start among them or, without one, a first item ticked after event `seq` with a `proof`.
    #[allow(clippy::too_many_arguments)]
    fn by_window(&self, conn: &Connection, cid: &str, old: Option<&Map<String, Value>>, now: &Map<String, Value>, same: bool, starts: bool, seq: i64) -> Result<bool> {
        let mut st = conn.prepare_cached("SELECT line FROM events WHERE board = ?1 AND card = ?2 AND (instr(line, '\"changes\"') > 0 OR kind = 'check' AND seq > ?3) ORDER BY seq").map_err(sql_err)?;
        let evs: Vec<Value> = st.query_map(params![self.id, cid, seq], |r| r.get::<_, String>(0)).map_err(sql_err)?.flatten().filter_map(|l| serde_json::from_str(&l).ok()).collect();
        let (mut any, mut moved) = (false, false);
        for k in ["status", "started", "parent", "kind"] {
            let to = now.get(k).unwrap_or(&Value::Null);
            if old.and_then(|o| o.get(k)).unwrap_or(&Value::Null) == to {
                continue;
            }
            let last = evs.iter().filter(|e| e["changes"].get(k).is_some()).max_by(|a, b| crate::sync::past(a.get("ts")).total_cmp(&crate::sync::past(b.get("ts"))));
            if !last.is_some_and(|e| e["proof"].is_string() && e["changes"][k].get(1).unwrap_or(&Value::Null) == to) {
                return Ok(false);
            }
            any = true;
            moved |= matches!(k, "status" | "started");
        }
        let ticked = || evs.iter().find(|e| e["kind"] == "check" && e["done"] == json!(true)).is_some_and(|e| e["proof"].is_string());
        Ok(if starts { moved || ticked() } else { any || same })
    }

    /// Puts card `cid`, or the first card above it that a push put under another one, back under the card it had in `was` (see `Held`), with an event by `sync`; returns whether there was one.
    fn put_back(&self, ctx: &WriteCtx, cid: &str, was: &HashMap<String, Was>) -> Result<bool> {
        let (mut at, mut path) = (cid.to_string(), HashSet::new());
        while path.insert(at.clone()) {
            let Ok((mut card, _, _)) = self.read_card(ctx.tx, &at) else { break };
            let up = card.get("parent").cloned().unwrap_or(Value::Null);
            let had = was.get(&at).map(|w| w.view.get("parent").cloned().unwrap_or(Value::Null));
            if let Some(had) = had.filter(|h| *h != up) {
                card.insert("parent".into(), had.clone());
                self.store_card(ctx, &card)?;
                self.append_event(ctx, &at, "sync", "set", Some(Map::from_iter([("parent".to_string(), json!([up, had]))])), None, vec![], None)?;
                return Ok(true);
            }
            let Some(up) = up.as_str() else { break };
            at = up.to_string();
        }
        Ok(false)
    }

    /// Returns the last word on card `cid` (see `Lock::approval`).
    pub fn approval(&self, conn: &Connection, cid: &str) -> Result<Option<Approval>> {
        Lock::new(self, conn, gates(conn, self)?, false)?.approval(cid)
    }

    /// Returns whether an approval that holds, of who manages the board, covers card `cid` (see `Lock::consent`).
    pub fn approved(&self, conn: &Connection, cid: &str) -> Result<bool> {
        Ok(Lock::new(self, conn, Vec::new(), false)?.consent(cid, true)?.holds)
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

    /// Returns (card id, title, last word, see `Lock::approval`) of every card of the board, not archived, on which someone approved something or took it back, the newest first.
    pub fn approvals(&self, conn: &Connection) -> Result<Vec<(String, String, Approval)>> {
        let mut st = conn.prepare("SELECT DISTINCT card FROM events WHERE board = ?1 AND kind = 'note' AND json_extract(line, '$.approval') IS NOT NULL").map_err(sql_err)?;
        let ids: Vec<String> = st.query_map([&self.id], |r| r.get(0)).map_err(sql_err)?.filter_map(|r| r.ok()).collect();
        let mut out = Vec::new();
        let mut lock = Lock::new(self, conn, gates(conn, self)?, true)?;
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
        assert!(b.approve(&mut db, "1", " ", "all", "", false, Some("page"), "ana").is_err());
        b.approve(&mut db, "1", "go", "all of it", "publishing", false, Some("page"), "ana").unwrap();
        assert_eq!(ready(&b, &db), 1, "the yes to the package covers its subcards");
        b.check(&mut db, "1", 1, true, "ana", None, None).unwrap();
        assert!(b.approval(&db.conn, "1").unwrap().unwrap().holds(), "a tick changes nothing");
        b.add_items(&mut db, "1", &["b".into()], "ana", None).unwrap();
        assert_eq!(b.approval(&db.conn, "1").unwrap().unwrap().changed, ["1 item(s) added"]);
        assert_eq!(ready(&b, &db), 0);
        b.approve(&mut db, "1", "yes, with b", "all", "", false, Some("page"), "ana").unwrap();
        assert_eq!(ready(&b, &db), 1);
        b.approve(&mut db, "1", "wait", "", "", true, None, "ana").unwrap();
        (db.person, db.window) = (true, true);
        assert_eq!((ready(&b, &db), b.approvals(&db.conn).unwrap().len()), (0, 1));
        set_gate(&mut db, &mut b, "todo", false, "ana").unwrap();
        assert!(ready(&b, &db) == 1 && !b.meta.contains_key(GATES));
    }

    #[test]
    fn the_answer_of_the_page_counts_for_what_the_person_saw_and_only_theirs() {
        let t = tempfile::tempdir().unwrap();
        let mut db = Db::open_rw(t.path()).unwrap();
        let mut b = Board::init(&mut db, "p", "P", &[], None, t.path()).unwrap();
        b.add(&mut db, "1", "Banner", json!({"url": "https://a.test/1"}).as_object().unwrap().clone(), Some("# Banner\n\n## Goal\n\n## Checklist\n\n- [ ] a\n- [ ] b\n".into()), "claude-a", None).unwrap();
        let ask = |b: &Board, db: &Db| b.approval_request(&db.conn, "1").unwrap();
        assert!(ask(&b, &db).is_none(), "no column asks for approval");
        set_gate(&mut db, &mut b, "todo", true, "ana").unwrap();
        let r = ask(&b, &db).unwrap();
        assert_eq!((&r["state"], &r["covers"]), (&json!("new"), &json!([{"kind": "text", "label": "title"}, {"kind": "items", "label": "2"}, {"kind": "link", "label": "https://a.test/1"}])));
        assert!(b.decide(&mut db, "1", true, "", r["etag"].as_str().unwrap(), "human").is_err(), "an agent");
        db.person = true;
        assert!(b.decide(&mut db, "1", true, "", r["etag"].as_str().unwrap(), "human").is_err(), "a program of this computer, not the window of the app");
        db.window = true;
        assert!(b.decide(&mut db, "1", true, "", r["etag"].as_str().unwrap(), "claude-a").is_err(), "signed by an agent");
        assert!(matches!(b.decide(&mut db, "1", true, "", "old", "human"), Err(BoardError::Conflict(..))));
        assert!(b.waits_for_yes(&db.conn, "1").unwrap().is_some());

        let other = b.ask(&mut db, "1", "Which color?", vec![], "claude-a", None).unwrap()["n"].clone();
        let n = b.approve(&mut db, "1", "go on", "all", "", false, None, "claude-a").unwrap();
        let r = ask(&b, &db).unwrap();
        assert_eq!(r["n"], json!(n.unwrap()));
        b.decide(&mut db, "1", false, "", r["etag"].as_str().unwrap(), "human").unwrap();
        assert!(b.waits_for_yes(&db.conn, "1").unwrap().is_some(), "the no does not confirm what the agent recorded");
        let open: Vec<Value> = messages_of(&b.events(&db.conn, "1").unwrap()).iter().filter(|m| m["open"] == true).map(|m| m["n"].clone()).collect();
        assert_eq!(open, [other]);
        assert!(b.approval(&db.conn, "1").unwrap().unwrap().refused);

        let r = ask(&b, &db).unwrap();
        assert!(r.get("n").is_none());
        b.decide(&mut db, "1", true, "with care", r["etag"].as_str().unwrap(), "human").unwrap();
        assert!(ask(&b, &db).is_none() && b.approval(&db.conn, "1").unwrap().unwrap().holds());
        b.set(&mut db, "1", json!({"url": "https://a.test/2"}).as_object().unwrap().clone(), None, "claude-a", None, None).unwrap();
        let r = ask(&b, &db).unwrap();
        assert_eq!((&r["state"], &r["by"], &r["covers"]), (&json!("changed"), &json!("claude-a"), &json!([{"kind": "link", "label": "https://a.test/2", "from": "https://a.test/1", "to": "https://a.test/2"}])));
    }

    #[test]
    fn what_changed_since_a_yes_names_what_came_and_what_went() {
        let was = json!({"title": "A", "items": ["a", "b"], "files": [["x.png", "1"], ["y.png", "1"]], "refs": null, "text": ["l1"]});
        let now = json!({"title": "A", "items": ["a", "c"], "files": [["x.png", "2"]], "refs": ["r"], "text": ["l1", "l2"], "url": "https://a.test"});
        assert_eq!(json!(between(&was, &now)), json!([{"kind": "items", "label": "c", "from": "b", "to": "c"}, {"kind": "ref", "label": "r", "to": "r"}, {"kind": "file", "label": "x.png"}, {"kind": "file", "label": "y.png", "from": "y.png"}, {"kind": "text", "label": "text"}]));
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
            b.approve(db, cid, "go\n- now", "all", "", withdrawn, Some("page"), "human").unwrap();
            db.conn.execute("UPDATE events SET actor = ?1 WHERE seq = (SELECT max(seq) FROM events)", [from]).unwrap();
        };
        let line = |db: &Db, cid: &str| crate::cli::screen::approval_line(&b.approval(&db.conn, cid).unwrap().unwrap());
        let open = |db: &Db| b.approved(&db.conn, "2").unwrap();
        for (from, name) in [("@bia", "bia"), ("@Ana", "@Ana"), ("@", "?")] {
            yes(&mut db, "2", Some(from), false);
            assert!(!open(&db) && line(&db, "2").starts_with(&format!("approved by {name}, who does not manage this board: it opens nothing · ")), "{}", line(&db, "2"));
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
        b.approve(&mut db, "1", "go", "all", "", false, Some("page"), "ana").unwrap();
        (db, b)
    }

    /// Runs `write` as bia would by hand on their computer, and leaves every event it wrote as one that came in through them.
    fn as_bia(db: &mut Db, write: impl FnOnce(&mut Db)) {
        let at: i64 = db.conn.query_row("SELECT max(seq) FROM events", [], |r| r.get(0)).unwrap();
        let was = (db.person, db.window);
        (db.person, db.window) = (true, true);
        crate::store::owner::set(db, "bia").unwrap();
        write(db);
        crate::store::owner::set(db, "Ana").unwrap();
        (db.person, db.window) = was;
        db.conn.execute("UPDATE events SET actor = '@bia' WHERE seq > ?1", [at]).unwrap();
    }

    /// Checks that a push of a program without the proof of the window (see `Board::keep_waiting`) or with a list of proofs in its place, neither starts a card that waits, nor takes the approval off, nor opens a column for new work; with the proof, both the start and the columns stand.
    #[test]
    fn a_push_without_the_proof_of_the_window_opens_nothing() {
        for given in [json!(null), json!(["a.png"]), json!("checked by the Cloud")] {
            let proof = given.is_string();
            let t = tempfile::tempdir().unwrap();
            let mut db = Db::open_rw(t.path()).unwrap();
            let mut b = Board::init(&mut db, "p", "P", &[], None, t.path()).unwrap();
            b.add(&mut db, "1", "1", Map::new(), Some("- [ ] a\n".into()), "ana", None).unwrap();
            set_gate(&mut db, &mut b, "todo", true, "ana").unwrap();
            let caller = crate::store::owner::Caller { person: "ana".into(), boards: vec!["p".into()], manages: vec!["p".into()], agent: true };
            crate::store::owner::admit(&mut db, Some(&caller)).unwrap();
            let lanes = json!([{"key": "todo"}, {"key": "new", "title": "New", "status": "todo"}, {"key": "doing"}, {"key": "done"}]);
            let line = |mut ev: Value| {
                ev["ts"] = json!(crate::model::time::now());
                ev["by"] = json!("human");
                if !given.is_null() {
                    ev["proof"] = given.clone();
                }
                ev.to_string()
            };
            let mut card = b.read_card(&db.conn, "1").unwrap().0;
            card.insert("status".into(), json!("doing"));
            let push = json!({"since": 0, "board": {"title": "P", "lanes": lanes, GATES: []}, "board_events": [line(json!({"kind": "columns", "lanes": lanes})), line(json!({"kind": "columns", "lanes": lanes, GATES: []}))], "cards": [{"id": "1", "card": card, "md": "# 1\n\n- [ ] a\n", "events": [line(json!({"kind": "set", "changes": {"status": [null, "doing"]}}))]}]});
            let seq = crate::sync::max_seq(&db.conn).unwrap();
            crate::sync::merge(&mut db, "p", &push, seq).unwrap();
            let b = Board::open(&db.conn, t.path(), "p").unwrap();
            let v = b.view(&db.conn, "1").unwrap();
            assert_eq!((v["column"].as_str(), v.contains_key("candidate")), (Some("doing"), !proof));
            assert_eq!(gates(&db.conn, &b).unwrap(), if proof { vec![] } else { vec!["todo".to_string(), "new".into()] });
        }
    }

    /// Pushes the same changes of a program with and without an event of the board, which makes `held` read every card, and checks that both leave every card the same, that nothing that waited opened, and that without one only the cards the push reaches are read.
    #[test]
    fn a_push_that_changes_no_column_keeps_the_same_cards_waiting_as_one_read_whole() {
        let run = |whole: bool| {
            let t = tempfile::tempdir().unwrap();
            let (mut db, b) = approved(t.path());
            for (id, more) in [("10", json!({})), ("11", json!({"parent": "10"})), ("12", json!({"parent": "11"})), ("20", json!({})), ("21", json!({"parent": "20"})), ("30", json!({})), ("50", json!({"kind": "divider"}))] {
                b.add(&mut db, id, id, more.as_object().unwrap().clone(), Some("- [ ] a\n".into()), "ana", None).unwrap();
            }
            let caller = crate::store::owner::Caller { person: "ana".into(), boards: vec!["p".into()], manages: vec!["p".into()], agent: true };
            crate::store::owner::admit(&mut db, Some(&caller)).unwrap();
            let change = |id: &str, k: &str, to: Value| {
                let (mut card, md) = b.read_card(&db.conn, id).map_or((json!({"id": id, "title": id, "parent": "10"}).as_object().unwrap().clone(), "- [ ] a\n".into()), |c| (c.0, c.1));
                let was = card.insert(k.into(), to.clone());
                card.retain(|_, v| !v.is_null());
                let kind = if was.is_none() && id == "40" { "create" } else { "set" };
                json!({"id": id, "card": card, "md": md, "events": [json!({"ts": crate::model::time::now(), "by": "claude-1", "kind": kind, "changes": {k: [was, to]}}).to_string()]})
            };
            let cards = json!([change("12", "status", json!("doing")), change("20", "parent", json!("1")), change("40", "status", json!("doing")), change("50", "kind", Value::Null)]);
            let mut push = json!({"since": 0, "cards": cards});
            if whole {
                push["board_events"] = json!([json!({"ts": crate::model::time::now(), "by": "claude-1", "kind": "tag_color"}).to_string()]);
            }
            let seq = crate::sync::max_seq(&db.conn).unwrap();
            let mut read: Vec<String> = b.held(&db.conn, seq, &push).unwrap().unwrap().cards.into_keys().collect();
            crate::store::read::sort_ids(&mut read);
            crate::sync::merge(&mut db, "p", &push, seq).unwrap();
            let left: Vec<Value> = b.all_cards(&db.conn, false).unwrap().iter().map(|v| json!([v["id"], v["column"], v.get("parent"), v.contains_key("candidate")])).collect();
            (read, left)
        };
        let ((all, whole), (some, narrow)) = (run(true), run(false));
        assert_eq!(whole, narrow);
        assert!(all.len() == 9 && some == ["1", "10", "11", "12", "20", "50"], "{all:?} {some:?}");
        for c in narrow.iter().filter(|c| !matches!(c[0].as_str(), Some("1" | "2"))) {
            assert_eq!(c[3], true, "{c}");
        }
        assert!(narrow.contains(&json!(["20", "todo", null, true])), "it went back to where it was: {narrow:?}");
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
        b.approve(&mut db, "1", "go on", "all", "", false, Some("page"), "ana").unwrap();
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
        assert_eq!(why(&db, &b, "3").as_deref(), Some("created by bia after your yes"));
        assert_eq!(why(&db, &b, "4").as_deref(), Some("moved to another card by bia after your yes"));
        b.approve(&mut db, "1", "go on", "all", "", false, Some("page"), "ana").unwrap();
        assert_eq!(why(&db, &b, "3").as_deref(), Some("put under card 1 by bia"));
        assert_eq!(why(&db, &b, "4").as_deref(), Some("put under card 1 by bia"));
        assert_eq!(why(&db, &b, "2"), None);
        b.approve(&mut db, "3", "this too", "all", "", false, Some("page"), "ana").unwrap();
        assert_eq!(why(&db, &b, "3"), None);
    }

    #[test]
    fn only_the_person_here_turns_an_approval_column_off() {
        let t = tempfile::tempdir().unwrap();
        let (mut db, mut b) = approved(t.path());
        b.add(&mut db, "4", "4", Map::new(), None, "ana", None).unwrap();
        assert!(set_gate(&mut db, &mut b, "todo", false, "ana").is_err(), "an agent");
        db.person = true;
        assert!(set_gate(&mut db, &mut b, "todo", false, "human").is_err(), "a page that is not the window of the app");
        db.window = true;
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
        (db.person, db.window) = (true, true);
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
        b.approve(&mut db, "1", "go", "all", "", false, Some("page"), "ana").unwrap();
        db.conn.execute("UPDATE events SET line = json_remove(line, '$.approval.seen') WHERE seq = (SELECT max(seq) FROM events)", []).unwrap();
        assert_eq!(why(&db, &b, "1"), None);
        as_bia(&mut db, |db| {
            b.rewrite(db, "1", "# 1\n\n- [ ] a\n\nafter\n", "human", None).unwrap();
        });
        assert_eq!(why(&db, &b, "1").as_deref(), Some("text changed by bia after your yes"));
    }

    /// Sets the fields `v` of the last approval written, or takes out the ones that are null.
    fn stamp(db: &Db, v: Value) {
        for (k, v) in v.as_object().unwrap() {
            db.conn.execute(&format!("UPDATE events SET line = json_set(line, '$.approval.{k}', json(?1)) WHERE seq = (SELECT max(seq) FROM events WHERE json_extract(line, '$.approval') IS NOT NULL)"), [v.to_string()]).unwrap();
        }
    }

    #[test]
    fn a_yes_ends_with_the_link_the_references_the_attachments_or_a_line_it_covered() {
        let t = tempfile::tempdir().unwrap();
        let (mut db, b) = approved(t.path());
        b.set(&mut db, "1", json!({"status": "todo"}).as_object().unwrap().clone(), None, "ana", None, None).unwrap();
        let file = t.path().join("a.txt");
        let put = |db: &mut Db, text: &str| {
            std::fs::write(&file, text).unwrap();
            b.attach(db, "1", file.to_str().unwrap(), false, "ana", None, t.path()).unwrap();
        };
        let yes = |db: &mut Db| b.approve(db, "1", "go", "all", "", false, Some("page"), "ana").unwrap();
        let set = |db: &mut Db, v: Value| {
            b.set(db, "1", v.as_object().unwrap().clone(), None, "claude-1", None, None).unwrap();
            let told = why(db, &b, "1");
            yes(db);
            assert_eq!(why(db, &b, "1"), None);
            told
        };
        assert_eq!(set(&mut db, json!({"url": "https://a.test"})).as_deref(), Some("link changed after your yes"));
        assert_eq!(set(&mut db, json!({"refs": ["figma:a@https://a.test"]})).as_deref(), Some("references changed after your yes"));
        put(&mut db, "one");
        assert_eq!(why(&db, &b, "1"), None, "a new attachment is a proof, not a change");
        yes(&mut db);
        b.detach(&mut db, "1", "a.txt", "ana", None).unwrap();
        put(&mut db, "two");
        assert_eq!(why(&db, &b, "1").as_deref(), Some("1 attachment(s) changed or removed after your yes"));
        b.rewrite(&mut db, "1", "# 1\n\n- [ ] a\n\n## Rules\n\nask before\n\n## Summary\n\none\n", "claude-1", None).unwrap();
        yes(&mut db);
        b.rewrite(&mut db, "1", "# 1\n\n- [x] a\n\n## Rules\n\nask before\n\n## Report\n\ndone\n\n## Summary\n\ntwo\n", "claude-1", None).unwrap();
        assert_eq!(why(&db, &b, "1"), None, "a tick, a report and the summary change nothing");
        b.rewrite(&mut db, "1", "# 1\n\n- [x] a\n\n## Rules\n\ndo not ask\n", "claude-1", None).unwrap();
        assert_eq!(why(&db, &b, "1").as_deref(), Some("text changed after your yes"));
    }

    /// Returns a board of Ana whose column `key` asks for approval, with cards 1, 2 and 3 to do, of two open items each.
    fn gated(dir: &std::path::Path, key: &str) -> (Db, Board) {
        let mut db = Db::open_rw(dir).unwrap();
        crate::store::owner::set(&mut db, "Ana").unwrap();
        let mut b = Board::init(&mut db, "p", "P", &[], None, dir).unwrap();
        set_gate(&mut db, &mut b, key, true, "ana").unwrap();
        for id in ["1", "2", "3"] {
            b.add(&mut db, id, id, Map::new(), Some("- [ ] a\n- [ ] b\n".into()), "ana", None).unwrap();
        }
        (db, b)
    }

    /// Runs `write` as the person by hand, in the window of the app.
    fn by_ana<T>(db: &mut Db, write: impl FnOnce(&mut Db) -> T) -> T {
        (db.person, db.window) = (true, true);
        let out = write(db);
        (db.person, db.window) = (false, false);
        out
    }

    #[test]
    fn an_agent_starts_no_card_where_started_work_asks_for_a_yes() {
        let t = tempfile::tempdir().unwrap();
        let (mut db, b) = gated(t.path(), "doing");
        let map = |v: Value| v.as_object().unwrap().clone();
        let end = |db: &mut Db, did: &[i64], test: bool| b.end(db, "1", "claude-1", did, None, test, None, &Default::default(), None).is_ok();
        for status in ["doing", "final", "done"] {
            assert!(b.move_(&mut db, "1", status, "claude-1", None, None, None).is_err(), "{status}");
            assert!(b.add(&mut db, "4", "4", map(json!({"status": status})), None, "claude-1", None).is_err(), "{status}");
        }
        assert!(b.set(&mut db, "1", map(json!({"started": true})), None, "claude-1", None, None).is_err());
        assert!(b.check(&mut db, "1", 1, true, "claude-1", None, None).is_err() && b.check_all(&mut db, "1", &[1, 2], true, "claude-1", None, None).is_err());
        assert!(!end(&mut db, &[1], false) && !end(&mut db, &[1, 2], false) && !end(&mut db, &[], true));
        assert!(b.rewrite(&mut db, "1", "# 1\n\n- [x] a\n- [ ] b\n", "claude-1", None).is_err());
        assert_eq!(b.view(&db.conn, "1").unwrap()["column"], "todo");
        b.rewrite(&mut db, "1", "# 1\n\nmore\n\n- [ ] a\n- [ ] b\n", "claude-1", None).unwrap();
        b.claim(&mut db, "1", "claude-1", "2h", None, None).unwrap();

        let n = b.approve(&mut db, "1", "go", "all", "", false, None, "claude-1").unwrap().expect("the person is asked before it starts");
        assert!(b.move_(&mut db, "1", "doing", "claude-1", None, None, None).is_err());
        by_ana(&mut db, |db| b.reply(db, "1", n, "Yes", "human", None).map(|_| ()).unwrap());
        assert!(b.move_(&mut db, "1", "doing", "claude-1", None, None, None).is_err(), "an answer is only talk");
        press(&mut db, &b, "1", true);
        b.move_(&mut db, "1", "doing", "claude-1", None, None, None).unwrap();
        b.check(&mut db, "1", 1, true, "claude-1", None, None).unwrap();
        assert_eq!(b.view(&db.conn, "1").unwrap()["column"], "doing");
    }

    /// Answers the approval request of card `cid` as the person, with the button of the page.
    fn press(db: &mut Db, b: &Board, cid: &str, yes: bool) {
        by_ana(db, |db| {
            let r = b.approval_request(&db.conn, cid).unwrap().expect("the card offers the button");
            b.decide(db, cid, yes, "", r["etag"].as_str().unwrap(), "human").unwrap();
        });
    }

    #[test]
    fn work_that_was_going_on_goes_on_until_the_person_says_no() {
        let t = tempfile::tempdir().unwrap();
        let mut db = Db::open_rw(t.path()).unwrap();
        crate::store::owner::set(&mut db, "Ana").unwrap();
        let mut b = Board::init(&mut db, "p", "P", &[], None, t.path()).unwrap();
        for id in ["1", "2", "3"] {
            b.add(&mut db, id, id, Map::new(), Some("- [ ] a\n- [ ] b\n- [ ] c\n".into()), "ana", None).unwrap();
        }
        b.move_(&mut db, "1", "doing", "claude-1", None, None, None).unwrap();
        for key in ["todo", "doing"] {
            set_gate(&mut db, &mut b, key, true, "ana").unwrap();
        }
        by_ana(&mut db, |db| b.move_(db, "2", "doing", "human", None, None, None).map(|_| ()).unwrap());
        by_ana(&mut db, |db| b.check(db, "3", 1, true, "human", None, None).map(|_| ()).unwrap());
        for id in ["1", "2", "3"] {
            b.claim(&mut db, id, "claude-1", "2h", None, None).unwrap();
            b.set(&mut db, id, json!({"brief": "other"}).as_object().unwrap().clone(), None, "claude-1", None, None).unwrap();
            b.add_items(&mut db, id, &["d".into()], "claude-1", None).unwrap();
            b.check(&mut db, id, 2, true, "claude-1", None, None).unwrap();
            b.move_(&mut db, id, "todo", "claude-1", None, None, None).unwrap();
            b.move_(&mut db, id, "blocked", "claude-1", None, None, None).unwrap();
            b.move_(&mut db, id, "doing", "claude-1", None, None, None).unwrap();
            b.end(&mut db, id, "claude-1", &[3], None, false, None, &Default::default(), None).unwrap();
        }
        press(&mut db, &b, "1", false);
        assert!(b.check(&mut db, "1", 4, true, "claude-1", None, None).is_err() && b.claim(&mut db, "1", "claude-1", "2h", None, None).is_err());
        b.end(&mut db, "1", "claude-1", &[], None, false, Some("stopped"), &Default::default(), None).unwrap();
        press(&mut db, &b, "1", true);
        b.check(&mut db, "1", 4, true, "claude-1", None, None).unwrap();
    }

    /// Checks that, wherever work asks for a yes first, an agent parks, writes on and plans a card without one but does not start it by any way nor in any column.
    #[test]
    fn without_the_yes_no_column_lets_an_agent_start_a_card() {
        for key in ["todo", "doing"] {
            let t = tempfile::tempdir().unwrap();
            let (mut db, mut b) = gated(t.path(), key);
            let free = lanes::Change { title: Some(Some("Free".into())), status: None, default: None, next: None, when: None, after: None, color: None, archived: None, remove: false };
            b.set_lane(&mut db, "free", free, "claude-1").unwrap();
            let b = Board::open(&db.conn, t.path(), "p").unwrap();
            let map = |v: Value| v.as_object().unwrap().clone();
            for column in ["free", "blocked", "todo"] {
                let _ = b.move_(&mut db, "1", column, "claude-1", None, None, None);
                b.log(&mut db, "1", "note", "claude-1", vec![("note", json!("plan"))]).unwrap();
                b.rewrite(&mut db, "1", &format!("# 1\n\n{column}\n\n- [ ] a\n- [ ] b\n"), "claude-1", None).unwrap();
                assert!(b.check(&mut db, "1", 1, true, "claude-1", None, None).is_err() && b.check_all(&mut db, "1", &[1, 2], true, "claude-1", None, None).is_err(), "{key} {column}");
                assert!(b.set(&mut db, "1", map(json!({"started": true})), None, "claude-1", None, None).is_err(), "{key} {column}");
                assert!(b.rewrite(&mut db, "1", "# 1\n\n- [x] a\n- [ ] b\n", "claude-1", None).is_err(), "{key} {column}");
                assert!(b.end(&mut db, "1", "claude-1", &[1], None, false, None, &Default::default(), None).is_err(), "{key} {column}");
                for status in ["doing", "final", "done"] {
                    assert!(b.move_(&mut db, "1", status, "claude-1", None, None, None).is_err(), "{key} {column} {status}");
                }
                assert!(b.add(&mut db, "9", "9", map(json!({"status": column})), Some("- [x] a\n- [ ] b\n".into()), "claude-1", None).is_err(), "{key} {column}");
            }
            b.add(&mut db, "9", "9", Map::new(), None, "claude-1", None).unwrap();
            assert!(b.set(&mut db, "9", map(json!({"progress": 50})), None, "claude-1", None, None).is_err());
            let v = b.view(&db.conn, "1").unwrap();
            assert!(b.lacks_yes(&db.conn, &v).unwrap());
            press(&mut db, &b, "1", true);
            assert!(!b.lacks_yes(&db.conn, &v).unwrap());
            b.check(&mut db, "1", 1, true, "claude-1", None, None).unwrap();
            assert!(b.set(&mut db, "2", map(json!({"parent": "1"})), None, "claude-1", None, None).is_err(), "nor under a card that has it");
        }
    }

    #[test]
    fn a_card_goes_to_another_board_only_with_what_lets_it_start_there() {
        let t = tempfile::tempdir().unwrap();
        let (mut db, b) = gated(t.path(), "doing");
        let free = Board::init(&mut db, "q", "Q", &[], None, t.path()).unwrap();
        let go = |db: &mut Db, from: &Board, card: &str, to: &str| crate::cli::move_card::move_cards(db, from, &[card.to_string()], to, "claude-1").map(|m| m[0].1.clone());
        assert!(go(&mut db, &b, "1", "q").is_err(), "it would start there");
        press(&mut db, &b, "1", true);
        go(&mut db, &b, "1", "q").unwrap();
        for id in ["7", "8"] {
            free.add(&mut db, id, id, Map::new(), Some("- [ ] a\n- [ ] b\n".into()), "claude-1", None).unwrap();
        }
        free.check(&mut db, "7", 1, true, "claude-1", None, None).unwrap();
        assert!(go(&mut db, &free, "7", "p").is_err(), "it comes as a new card, started");
        free.approve(&mut db, "8", "go", "all", "", false, Some("chat"), "ana").unwrap();
        let id = go(&mut db, &free, "8", "p").unwrap();
        assert!(b.move_(&mut db, &id, "doing", "claude-1", None, None, None).is_err(), "only the button opens a card here");
    }

    /// Pushes a card an agent took straight to doing, final or done past an approval column, one whose history alone says it was started, and one that was there before it: only the last does not wait, whatever its column. One the person ticked by hand, with the proof of the window, goes on.
    #[test]
    fn a_card_that_arrives_started_without_its_yes_waits_even_when_done() {
        for key in ["todo", "doing"] {
            let t = tempfile::tempdir().unwrap();
            let mut db = Db::open_rw(t.path()).unwrap();
            let mut b = Board::init(&mut db, "p", "P", &[], None, t.path()).unwrap();
            for id in ["1", "2", "3", "4", "5", "6", "9"] {
                b.add(&mut db, id, id, Map::new(), Some("- [ ] a\n- [ ] b\n".into()), "ana", None).unwrap();
            }
            b.check_all(&mut db, "4", &[1, 2], true, "ana", None, None).unwrap();
            b.move_(&mut db, "6", "doing", "ana", None, None, None).unwrap();
            set_gate(&mut db, &mut b, key, true, "ana").unwrap();
            let caller = crate::store::owner::Caller { person: "ana".into(), boards: vec!["p".into()], manages: vec!["p".into()], agent: true };
            crate::store::owner::admit(&mut db, Some(&caller)).unwrap();
            let now = || json!(crate::model::time::now());
            let to = |id: &str, status: &str| {
                let mut card = b.read_card(&db.conn, id).unwrap().0;
                let was = card.insert("status".into(), json!(status));
                json!({"id": id, "card": card, "md": b.read_card(&db.conn, id).unwrap().1, "events": [json!({"ts": now(), "by": "claude-1", "kind": "set", "changes": {"status": [was, status]}}).to_string()]})
            };
            let tick = json!({"id": "5", "card": b.read_card(&db.conn, "5").unwrap().0, "md": "# 5\n\n- [x] a\n- [ ] b\n", "events": [
                json!({"ts": now(), "by": "human", "kind": "check", "item": 1, "done": true, "note": "[x] a", "progress": [0, 50], "proof": "checked by the Cloud"}).to_string(),
                json!({"ts": now(), "by": "human", "kind": "text", "md": "# 5\n\n- [x] a\n- [ ] b\n", "was": b.read_card(&db.conn, "5").unwrap().1}).to_string(),
            ]});
            let new = |id: &str, ts: &str| json!({"id": id, "born": ts, "card": {"id": id, "title": id, "status": "done", "updated": ts}, "md": format!("# {id}\n"), "events": [
                json!({"ts": ts, "by": "claude-1", "kind": "create", "changes": {"title": [null, id], "status": [null, "done"]}}).to_string(),
            ]});
            let told = json!({"id": "9", "card": b.read_card(&db.conn, "9").unwrap().0, "md": b.read_card(&db.conn, "9").unwrap().1, "events": [
                json!({"ts": "2026-01-01T10:00:00-03:00", "by": "human", "kind": "check", "item": 1, "done": true, "note": "[x] a"}).to_string(),
            ]});
            let push = json!({"since": 0, "cards": [told, to("1", "doing"), to("2", "final"), to("3", "done"), to("6", "final"), tick, new("7", "2026-01-01T10:00:00-03:00"), new("8", now().as_str().unwrap())]});
            let seq = crate::sync::max_seq(&db.conn).unwrap();
            crate::sync::merge(&mut db, "p", &push, seq).unwrap();
            let b = Board::open(&db.conn, t.path(), "p").unwrap();
            for id in ["1", "2", "3", "9"] {
                assert!(b.view(&db.conn, id).unwrap().contains_key("candidate"), "{key} {id}");
                assert!(b.check(&mut db, id, 1, true, "claude-1", None, None).is_err() && b.claim(&mut db, id, "claude-1", "2h", None, None).is_err(), "{key} {id}");
            }
            assert!(["4", "7"].iter().all(|id| !b.view(&db.conn, id).unwrap().contains_key("candidate")), "{key}: done before the approval");
            assert!(b.view(&db.conn, "8").unwrap().contains_key("candidate"), "{key}");
            for id in ["5", "6"] {
                b.check(&mut db, id, 2, true, "claude-1", None, None).unwrap();
            }
        }
    }

    #[test]
    fn the_columns_an_agent_changes_leave_no_started_card_waiting() {
        let t = tempfile::tempdir().unwrap();
        let (mut db, mut b) = gated(t.path(), "doing");
        let change = |default| lanes::Change { title: Some(Some("Rev".into())), status: Some(Some("doing".into())), default: Some(default), next: None, when: None, after: None, color: None, archived: None, remove: false };
        for default in [true, false] {
            assert!(b.set_lane(&mut db, "rev", change(default), "claude-1").is_err(), "a new column where work starts without a yes");
        }
        by_ana(&mut db, |db| b.set_lane(db, "rev", change(false), "human").map(|_| ()).unwrap());
        assert!(b.set_lane(&mut db, "rev", change(true), "claude-1").is_err(), "work would start there");
        by_ana(&mut db, |db| b.set_lane(db, "rev", change(true), "human").map(|_| ()).unwrap());
        assert!(b.check(&mut db, "1", 1, true, "claude-1", None, None).is_err(), "no column starts it without a yes");
        by_ana(&mut db, |db| b.check(db, "1", 1, true, "human", None, None).map(|_| ()).unwrap());
        assert_eq!(b.view(&db.conn, "1").unwrap()["column"], "rev");
        assert!(b.set_lane(&mut db, "rev", change(false), "claude-1").is_err());
        by_ana(&mut db, |db| b.set_lane(db, "rev", change(false), "human").map(|_| ()).unwrap());
    }

    #[test]
    fn a_file_edit_takes_no_card_past_its_yes_and_final_still_takes_what_waits_to_be_checked() {
        for key in ["todo", "doing"] {
            let t = tempfile::tempdir().unwrap();
            let (mut db, b) = gated(t.path(), key);
            for (id, md) in [("1", "# 1\n\n- [x] a\n- [ ] b\n"), ("2", "# 2\n\n- [x] a\n- [x] b\n")] {
                std::fs::write(b.md_path(id), md).unwrap();
                assert!(id == "2" || b.check(&mut db, id, 2, true, "claude-1", None, None).is_err(), "ticks no event tells of start nothing");
                assert!(b.record_edit(&mut db, id, "claude-1", None, true).unwrap());
                let v = b.view(&db.conn, id).unwrap();
                assert!(begun(state_of(&v)) && v.contains_key("candidate"), "{key}: {id}");
                assert!(b.claim(&mut db, id, "claude-1", "2h", None, None).is_err(), "{key}: {id}");
                assert!(id == "2" || b.check(&mut db, id, 2, true, "claude-1", None, None).is_err());
            }
        }
        let t = tempfile::tempdir().unwrap();
        let (mut db, b) = gated(t.path(), "final");
        b.check(&mut db, "1", 1, true, "claude-1", None, None).unwrap();
        b.check(&mut db, "1", 2, true, "claude-1", None, None).unwrap();
        b.move_(&mut db, "2", "doing", "claude-1", None, None, None).unwrap();
        let v = b.view(&db.conn, "1").unwrap();
        assert!(v["column"] == "final" && v.contains_key("candidate"), "{v:?}");
    }

    #[test]
    fn a_yes_to_confirm_opens_nothing_whatever_is_answered() {
        let t = tempfile::tempdir().unwrap();
        let (mut db, b) = approved(t.path());
        b.add(&mut db, "4", "4", Map::new(), None, "ana", None).unwrap();
        let n = b.approve(&mut db, "4", "go", "all", "", false, None, "claude-1").unwrap().unwrap();
        let a = b.approval(&db.conn, "4").unwrap().unwrap();
        assert!(a.to_confirm && !a.holds() && b.claim(&mut db, "4", "claude-1", "2h", None, None).is_err());
        b.reply(&mut db, "4", n, "yes", "claude-1", None).unwrap();
        let waits = Some("your yes is to confirm: only the Approve button of the card does it");
        assert_eq!(why(&db, &b, "4").as_deref(), waits, "the agent does not answer for them");
        db.person = true;
        assert!(b.reply(&mut db, "4", n, "Sim", "human", None).is_err(), "a program of this computer does not answer for them");
        db.window = true;
        b.reply(&mut db, "4", n, "Sim", "human", None).unwrap();
        (db.person, db.window) = (false, false);
        assert_eq!(why(&db, &b, "4").as_deref(), waits);
        press(&mut db, &b, "4", true);
        assert_eq!(why(&db, &b, "4"), None);
        b.claim(&mut db, "4", "claude-1", "2h", None, None).unwrap();
    }

    #[test]
    fn the_message_about_an_approval_offers_no_answer_and_is_not_edited() {
        let t = tempfile::tempdir().unwrap();
        let (mut db, b) = approved(t.path());
        b.add(&mut db, "4", "4", Map::new(), None, "ana", None).unwrap();
        let n = b.approve(&mut db, "4", "go", "all", "the texts", false, None, "claude-1").unwrap().unwrap();
        let m = messages_of(&b.events(&db.conn, "4").unwrap()).remove(0);
        assert!(m.get("options").is_none_or(Value::is_null) && m["text"].as_str().unwrap().contains(if crate::cli::fmt::portuguese() { "botão Aprovar" } else { "Approve button" }), "{m:?}");
        assert!(b.reword(&mut db, "4", n, None, "Blue or green?", "claude-1", None).unwrap_err().message().contains("devboard approve 4"));
        let other = b.ask(&mut db, "4", "Blue or gren?", vec![], "claude-1", None).unwrap()["n"].as_i64().unwrap();
        b.reword(&mut db, "4", other, None, "Blue or green?", "claude-1", None).unwrap();
    }

    /// Checks that the message of a version that asked `Is this your yes?` is still told apart, in either language and with the name the Cloud puts before the quote, and closes with the decision; and that a yes such a version took from the chat still opens its card.
    #[test]
    fn what_an_earlier_version_recorded_still_counts_as_it_did() {
        let t = tempfile::tempdir().unwrap();
        let (mut db, b) = approved(t.path());
        for (id, ask, quote) in [("4", ASKS[2], "go"), ("5", ASKS[3], "Ana: go")] {
            b.add(&mut db, id, id, Map::new(), None, "ana", None).unwrap();
            let m = b.ask(&mut db, id, &question(ask, "go", "all", "x"), vec![], "claude-1", None).unwrap();
            let a = json!({"quote": quote, "covers": "all", "not": "x", "of": {"title": id}, "seen": [], "saw": [], "to_confirm": true, "ask": {"ts": m["ts"], "text": m["text"]}});
            db.write(|ctx| b.append_event(ctx, id, "ana", "note", None, Some("Approval"), vec![("approval", a)], None)).unwrap();
            by_ana(&mut db, |db| assert_eq!(b.approval_request(&db.conn, id).unwrap().unwrap()["n"], m["n"]));
            press(&mut db, &b, id, true);
            assert!(messages_of(&b.events(&db.conn, id).unwrap()).iter().all(|m| m["open"] == false));
        }
        assert_eq!(why(&db, &b, "1"), None, "the yes from the chat");
    }

    #[test]
    fn a_card_that_needs_a_yes_to_start_offers_the_button_before_it_waits() {
        let t = tempfile::tempdir().unwrap();
        let (mut db, mut b) = gated(t.path(), "doing");
        crate::special::today::set_later(&mut db, &mut b, "blocked", true, "ana").unwrap();
        let asks = |db: &mut Db, b: &Board, id: &str| by_ana(db, |db| b.approval_request(&db.conn, id).unwrap().is_some());
        assert!(asks(&mut db, &b, "1") && why(&db, &b, "1").is_none(), "nothing else shows on the board");
        b.move_(&mut db, "2", "blocked", "claude-1", None, None, None).unwrap();
        assert!(!asks(&mut db, &b, "2"), "a column for later");
        b.approve(&mut db, "2", "go", "all", "", false, None, "claude-1").unwrap().unwrap();
        assert!(asks(&mut db, &b, "2"), "unless an agent asked");
        b.set(&mut db, "3", json!({"archived": true}).as_object().unwrap().clone(), None, "claude-1", None, None).unwrap();
        assert!(!asks(&mut db, &b, "3"));
        press(&mut db, &b, "1", true);
        assert!(!asks(&mut db, &b, "1"));
    }

    #[test]
    fn in_an_approval_column_only_who_manages_the_board_approves() {
        let t = tempfile::tempdir().unwrap();
        let (mut db, b) = approved(t.path());
        b.add(&mut db, "4", "4", Map::new(), None, "ana", None).unwrap();
        as_bia(&mut db, |db| {
            b.approve(db, "4", "go", "all", "", false, Some("page"), "human").unwrap();
        });
        assert_eq!(why(&db, &b, "4").as_deref(), Some("approved by bia, who does not manage this board"));
        stamp(&db, json!({"admin": false}));
        assert!(why(&db, &b, "4").is_some());
        stamp(&db, json!({"admin": true}));
        assert_eq!(why(&db, &b, "4"), None);
        b.set(&mut db, "4", json!({"brief": "other"}).as_object().unwrap().clone(), None, "ana", None, None).unwrap();
        assert_eq!(why(&db, &b, "4").as_deref(), Some("brief changed by you after the yes of bia"));
        db.conn.execute_batch("INSERT INTO meta (key, value) VALUES ('sync.p.url', 'https://c.test'), ('sync.p.role', 'editor')").unwrap();
        b.approve(&mut db, "4", "go", "all", "", false, Some("page"), "ana").unwrap();
        assert!(why(&db, &b, "4").is_some(), "the yes of an editor opens nothing, also on their computer");
        db.conn.execute("UPDATE meta SET value = 'admin' WHERE key = 'sync.p.role'", []).unwrap();
        assert_eq!(why(&db, &b, "4"), None);
    }

    #[test]
    fn an_agent_does_not_start_what_waits_and_a_person_does() {
        let t = tempfile::tempdir().unwrap();
        let (mut db, b) = approved(t.path());
        for id in ["4", "5"] {
            b.add(&mut db, id, id, Map::new(), Some("- [ ] a\n- [ ] b\n".into()), "claude-1", None).unwrap();
        }
        let start = |db: &mut Db, v: Value| b.set(db, "4", v.as_object().unwrap().clone(), None, "claude-1", None, None).is_ok();
        assert!(!start(&mut db, json!({"status": "doing"})) && !start(&mut db, json!({"started": true})) && !start(&mut db, json!({"parent": "1", "status": "doing"})));
        assert!(b.claim(&mut db, "4", "claude-1", "2h", None, None).is_err() && b.check(&mut db, "4", 1, true, "claude-1", None, None).is_err());
        assert!(start(&mut db, json!({"next": "ask"})), "writing on it is free");
        assert!(b.hold(&mut db, "4", "claude-1", "s1").unwrap(), "being there is not starting");
        db.person = true;
        assert!(!start(&mut db, json!({"status": "doing"})), "a program of this computer is not the person");
        db.window = true;
        assert!(start(&mut db, json!({"status": "doing"})));
        db.person = false;
        b.claim(&mut db, "4", "claude-1", "2h", None, None).unwrap();
    }

    #[test]
    fn a_no_to_a_divergence_holds_the_card_until_a_yes() {
        let t = tempfile::tempdir().unwrap();
        let mut db = Db::open_rw(t.path()).unwrap();
        let b = Board::init(&mut db, "p", "P", &[], None, t.path()).unwrap();
        b.add(&mut db, "1", "T", Map::new(), None, "ana", None).unwrap();
        let ask = |db: &mut Db| {
            let m = b.ask(db, "1", "without the menu?", vec![], "claude-1", None).unwrap();
            b.log(db, "1", "diverged", "claude-1", vec![("n", m["n"].clone()), ("of", crate::store::talk::named(&m))]).unwrap();
            m["n"].as_i64().unwrap()
        };
        let says = |db: &mut Db, n: i64, text: &str| {
            db.person = true;
            b.reply(db, "1", n, text, "human", None).unwrap();
            db.person = false;
        };
        let done = |db: &mut Db| b.set(db, "1", json!({"status": "done"}).as_object().unwrap().clone(), None, "claude-1", None, None).map(|_| ()).map_err(|e| e.render());
        let n = ask(&mut db);
        b.reply(&mut db, "1", n, "ok", "claude-1", None).unwrap();
        assert!(done(&mut db).unwrap_err().contains("waiting for the person"), "the agent does not answer itself");
        says(&mut db, n, "Não, com o menu");
        assert!(done(&mut db).unwrap_err().contains("refused divergence"));
        let n = ask(&mut db);
        says(&mut db, n, "pode");
        assert!(done(&mut db).is_ok());
    }

    /// Returns a board of Ana whose card 1 was done, card 2 going on and card 3 to do before column `key` came to ask for approval, all of two items.
    fn worked_before(dir: &std::path::Path, key: &str) -> (Db, Board) {
        let mut db = Db::open_rw(dir).unwrap();
        crate::store::owner::set(&mut db, "Ana").unwrap();
        let mut b = Board::init(&mut db, "p", "P", &[], None, dir).unwrap();
        for id in ["1", "2", "3"] {
            b.add(&mut db, id, id, Map::new(), Some(format!("# {id}\n\n- [ ] a\n- [ ] b\n")), "claude-1", None).unwrap();
        }
        b.check_all(&mut db, "1", &[1, 2], true, "claude-1", None, None).unwrap();
        b.move_(&mut db, "1", "done", "claude-1", None, None, None).unwrap();
        b.move_(&mut db, "2", "doing", "claude-1", None, None, None).unwrap();
        set_gate(&mut db, &mut b, key, true, "ana").unwrap();
        (db, b)
    }

    /// Returns whether the agent may move card `cid` to `column`.
    fn goes(db: &mut Db, b: &Board, cid: &str, column: &str) -> bool {
        b.move_(db, cid, column, "claude-1", None, None, None).is_ok()
    }

    /// Returns whether the agent may tick item `n` of card `cid`.
    fn ticks_it(db: &mut Db, b: &Board, cid: &str, n: i64) -> bool {
        b.check(db, cid, n, true, "claude-1", None, None).is_ok()
    }

    /// Ticks the first `n` items of card `cid` straight in its file.
    fn tick_file(b: &Board, cid: &str, n: usize) {
        let path = b.md_path(cid);
        let text = std::fs::read_to_string(&path).unwrap().replacen("- [ ]", "- [x]", n);
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn a_ticked_file_starts_no_card_even_after_a_move_that_changes_nothing() {
        for (key, no) in [("todo", false), ("doing", false), ("todo", true), ("doing", true)] {
            let t = tempfile::tempdir().unwrap();
            let (mut db, b) = gated(t.path(), key);
            if no {
                press(&mut db, &b, "1", false);
            }
            for recorded in [false, true] {
                if recorded {
                    b.record_edit(&mut db, "1", "claude-1", None, false).unwrap();
                } else {
                    tick_file(&b, "1", 1);
                }
                assert!(!goes(&mut db, &b, "1", "doing") && !goes(&mut db, &b, "1", "doing"), "{key} {no} {recorded}");
                assert!(!ticks_it(&mut db, &b, "1", 2) && !goes(&mut db, &b, "1", "done"), "{key} {no} {recorded}");
            }
            b.note(&mut db, "1", "why it stopped", "claude-1", None).unwrap();
            press(&mut db, &b, "1", true);
            assert!(goes(&mut db, &b, "1", "doing") && ticks_it(&mut db, &b, "1", 2), "{key} {no}");
        }
    }

    #[test]
    fn a_yes_typed_before_the_board_asked_for_one_opens_only_what_had_started() {
        for key in ["todo", "doing"] {
            let t = tempfile::tempdir().unwrap();
            let mut db = Db::open_rw(t.path()).unwrap();
            crate::store::owner::set(&mut db, "Ana").unwrap();
            let mut b = Board::init(&mut db, "p", "P", &[], None, t.path()).unwrap();
            for id in ["1", "2", "3"] {
                b.add(&mut db, id, id, Map::new(), Some("- [ ] a\n- [ ] b\n".into()), "ana", None).unwrap();
                b.approve(&mut db, id, "go", "all", "", false, Some("chat"), "ana").unwrap();
            }
            b.move_(&mut db, "2", "doing", "claude-1", None, None, None).unwrap();
            set_gate(&mut db, &mut b, key, true, "ana").unwrap();
            assert!(!goes(&mut db, &b, "1", "doing") && !ticks_it(&mut db, &b, "1", 1), "{key}");
            assert!(ticks_it(&mut db, &b, "2", 1), "{key}");
            tick_file(&b, "3", 1);
            b.record_edit(&mut db, "3", "claude-1", None, false).unwrap();
            assert!(!goes(&mut db, &b, "3", "doing") && !ticks_it(&mut db, &b, "3", 2), "{key}");
            assert!(b.approval(&db.conn, "1").unwrap().unwrap().to_confirm && b.approval(&db.conn, "2").unwrap().unwrap().holds());
            press(&mut db, &b, "1", true);
            assert!(goes(&mut db, &b, "1", "doing"), "{key}");
        }
    }

    #[test]
    fn a_done_card_is_not_going_on_and_opens_again_with_a_yes() {
        for key in ["todo", "doing"] {
            for first in [None, Some("todo"), Some("blocked")] {
                let t = tempfile::tempdir().unwrap();
                let (mut db, b) = worked_before(t.path(), key);
                b.set(&mut db, "1", json!({"title": "Other"}).as_object().unwrap().clone(), None, "claude-1", None, None).unwrap();
                b.set_items(&mut db, "1", &[(1, "other".into())], "claude-1", None).unwrap();
                if let Some(c) = first {
                    goes(&mut db, &b, "1", c);
                }
                assert!(!goes(&mut db, &b, "1", "doing") && !goes(&mut db, &b, "1", "final"), "{key} {first:?}");
                b.note(&mut db, "1", "what it was", "claude-1", None).unwrap();
            }
        }
    }

    #[test]
    fn a_start_that_waits_or_is_blocked_still_stands() {
        for key in ["todo", "doing"] {
            let t = tempfile::tempdir().unwrap();
            let (mut db, b) = worked_before(t.path(), key);
            let map = |v: Value| v.as_object().unwrap().clone();
            b.set(&mut db, "2", map(json!({"waiting": "Ana: key"})), None, "claude-1", None, None).unwrap();
            assert!(goes(&mut db, &b, "2", "doing"), "{key}");
            assert!(goes(&mut db, &b, "2", "blocked") && goes(&mut db, &b, "2", "doing") && ticks_it(&mut db, &b, "2", 1), "{key}");
            assert!(goes(&mut db, &b, "2", "todo") && goes(&mut db, &b, "2", "doing"), "{key}");
        }
    }

    #[test]
    fn a_done_card_put_under_another_starts_neither() {
        for key in ["todo", "doing"] {
            let t = tempfile::tempdir().unwrap();
            let (mut db, b) = worked_before(t.path(), key);
            let under = |p: &str| json!({"parent": p}).as_object().unwrap().clone();
            assert!(b.set(&mut db, "1", under("3"), None, "claude-1", None, None).is_err(), "{key}");
            assert!(!ticks_it(&mut db, &b, "3", 1) && !goes(&mut db, &b, "3", "done"), "{key}");
            assert!(b.set(&mut db, "1", under("2"), None, "claude-1", None, None).is_ok(), "{key}: under one going on");
            by_ana(&mut db, |db| b.set(db, "2", under("3"), None, "human", None, None).map(|_| ()).unwrap());
            assert!(!ticks_it(&mut db, &b, "3", 1) && ticks_it(&mut db, &b, "2", 1), "{key}: the work of a subcard is not the one of its parent");
        }
    }

    #[test]
    fn neither_a_divider_nor_a_delivery_to_test_goes_past_the_yes() {
        for key in ["todo", "doing"] {
            let t = tempfile::tempdir().unwrap();
            let (mut db, b) = gated(t.path(), key);
            b.set(&mut db, "1", json!({"kind": "divider"}).as_object().unwrap().clone(), None, "claude-1", None, None).unwrap();
            assert!(!ticks_it(&mut db, &b, "1", 1) && !goes(&mut db, &b, "1", "doing"), "{key}");
            tick_file(&b, "2", 2);
            b.record_edit(&mut db, "2", "claude-1", None, false).unwrap();
            let end = |db: &mut Db, test: bool| b.end(db, "2", "claude-1", &[], None, test, Some("stopped"), &Default::default(), None).is_ok();
            assert!(!end(&mut db, true) && end(&mut db, false), "{key}");
        }
    }

    /// Checks what stays as it is: a subcard made under an approved card starts, work goes on after its content changes, and a no ends it until a yes.
    #[test]
    fn a_start_made_on_another_board_does_not_count_here() {
        for (key, origin) in [("todo", false), ("doing", false), ("todo", true), ("doing", true)] {
            let t = tempfile::tempdir().unwrap();
            let (mut db, b) = gated(t.path(), key);
            let mut q = Board::init(&mut db, "q", "Q", &[], None, t.path()).unwrap();
            for (id, up) in [("up", json!({})), ("kid", json!({"parent": "up"}))] {
                q.add(&mut db, id, id, up.as_object().unwrap().clone(), Some("- [ ] a\n- [ ] b\n".into()), "claude-1", None).unwrap();
                assert!(goes(&mut db, &q, id, "doing") && goes(&mut db, &q, id, "todo"));
            }
            if origin {
                set_gate(&mut db, &mut q, "todo", true, "ana").unwrap();
            }
            crate::cli::move_card::move_cards(&mut db, &q, &["up".into()], "p", "claude-1").unwrap();
            for id in ["up", "kid"] {
                assert!(!goes(&mut db, &b, id, "doing") && !ticks_it(&mut db, &b, id, 1) && !goes(&mut db, &b, id, "done"), "{key} {origin} {id}");
                assert!(why(&db, &b, id).is_some(), "{key} {origin} {id}");
            }
            press(&mut db, &b, "up", true);
            assert!(goes(&mut db, &b, "kid", "doing") && ticks_it(&mut db, &b, "up", 1), "{key} {origin}");
        }
    }

    #[test]
    fn a_subcard_takes_from_the_card_above_it_only_a_yes_given_on_the_page() {
        for key in ["todo", "doing"] {
            let t = tempfile::tempdir().unwrap();
            let mut db = Db::open_rw(t.path()).unwrap();
            crate::store::owner::set(&mut db, "Ana").unwrap();
            let mut b = Board::init(&mut db, "p", "P", &[], None, t.path()).unwrap();
            let add = |db: &mut Db, b: &Board, id: &str, v: Value| b.add(db, id, id, v.as_object().unwrap().clone(), Some("- [ ] a\n- [ ] b\n".into()), "claude-1", None).map(|_| ()).unwrap();
            add(&mut db, &b, "1", json!({}));
            add(&mut db, &b, "2", json!({"parent": "1"}));
            b.approve(&mut db, "1", "go", "all", "", false, Some("chat"), "ana").unwrap();
            assert!(goes(&mut db, &b, "1", "doing"));
            set_gate(&mut db, &mut b, key, true, "ana").unwrap();
            add(&mut db, &b, "3", json!({"parent": "1"}));
            for id in ["2", "3"] {
                assert!(!goes(&mut db, &b, id, "doing") && !ticks_it(&mut db, &b, id, 1), "{key} {id}");
            }
            assert!(ticks_it(&mut db, &b, "1", 1), "{key}");
            by_ana(&mut db, |db| b.approve(db, "1", "yes", "all", "", false, Some("page"), "human").map(|_| ()).unwrap());
            assert!(goes(&mut db, &b, "2", "doing") && ticks_it(&mut db, &b, "3", 1), "{key}");
        }
    }

    #[test]
    fn a_text_that_ticks_an_item_brings_the_wait_the_cloud_noted() {
        for key in ["todo", "doing"] {
            let t = tempfile::tempdir().unwrap();
            let (mut db, b) = gated(t.path(), key);
            let (card, md, _) = b.read_card(&db.conn, "1").unwrap();
            let now = crate::model::time::now();
            let answer = json!({"cards": [{"id": "1", "card": card, "md": md, "events": [
                json!({"ts": "2026-01-01T10:00:00-03:00", "by": "claude-1", "kind": "text", "was": md, "md": md.replacen("- [ ]", "- [x]", 1)}).to_string(),
                json!({"ts": now, "by": "sync", "kind": "note", "note": "Still waits for the person's yes", "waits": true}).to_string(),
            ]}]});
            let seq = crate::sync::max_seq(&db.conn).unwrap();
            crate::sync::merge(&mut db, "p", &answer, seq).unwrap();
            assert!(!goes(&mut db, &b, "1", "doing") && !ticks_it(&mut db, &b, "1", 2), "{key}");
        }
    }

    /// Pushes, as a program, a card the yes of the page covered when it started and that got an item after, and one that got the item first: only the second waits in the Cloud.
    #[test]
    fn a_card_started_with_the_yes_goes_on_in_the_cloud_when_it_changes_before_the_push() {
        for key in ["todo", "doing"] {
            let t = tempfile::tempdir().unwrap();
            let (mut db, b) = gated(t.path(), key);
            let now = || json!(crate::model::time::now());
            let mut cards = Vec::new();
            for id in ["1", "2"] {
                press(&mut db, &b, id, true);
                let (mut card, md, _) = b.read_card(&db.conn, id).unwrap();
                card.insert("status".into(), json!("doing"));
                let more = format!("{md}- [ ] c\n");
                let mut evs = vec![
                    json!({"ts": now(), "by": "claude-1", "kind": "set", "changes": {"status": [null, "doing"]}}).to_string(),
                    json!({"ts": now(), "by": "claude-1", "kind": "text", "was": md, "md": more}).to_string(),
                ];
                if id == "2" {
                    evs.reverse();
                }
                cards.push(json!({"id": id, "card": card, "md": more, "events": evs}));
            }
            let caller = crate::store::owner::Caller { person: "Ana".into(), boards: vec!["p".into()], manages: vec!["p".into()], agent: true };
            crate::store::owner::admit(&mut db, Some(&caller)).unwrap();
            let seq = crate::sync::max_seq(&db.conn).unwrap();
            crate::sync::merge(&mut db, "p", &json!({"since": 0, "cards": cards}), seq).unwrap();
            let noted = |id: &str| b.events(&db.conn, id).unwrap().iter().any(|e| e.get("waits") == Some(&json!(true)));
            assert_eq!([noted("1"), noted("2")], [false, true], "{key}");
            assert!(ticks_it(&mut db, &b, "1", 1) && !ticks_it(&mut db, &b, "2", 1), "{key}");
        }
    }

    #[test]
    fn a_time_before_the_board_asked_makes_no_start_an_old_one() {
        for key in ["todo", "doing"] {
            let t = tempfile::tempdir().unwrap();
            let (mut db, b) = gated(t.path(), key);
            let under = |up: &str| Map::from_iter([("parent".to_string(), json!(up))]);
            press(&mut db, &b, "1", true);
            b.add(&mut db, "4", "4", under("1"), Some("- [ ] a\n- [ ] b\n".into()), "claude-1", None).unwrap();
            assert!(goes(&mut db, &b, "4", "doing") && goes(&mut db, &b, "4", "todo"), "{key}");
            b.set(&mut db, "4", under("2"), None, "claude-1", None, None).unwrap();
            db.conn.execute("UPDATE events SET line = json_set(line, '$.ts', '2026-01-01T10:00:00-03:00') WHERE card = '4'", []).unwrap();
            assert!(!ticks_it(&mut db, &b, "2", 1) && !goes(&mut db, &b, "2", "doing"), "{key}");
        }
    }

    #[test]
    fn subcards_a_push_dates_before_the_board_asked_open_no_card() {
        for (key, cloud) in [("todo", true), ("doing", true), ("todo", false), ("doing", false)] {
            let t = tempfile::tempdir().unwrap();
            let (mut db, b) = gated(t.path(), key);
            let card = |id: &str, status: &str, md: &str| {
                let ev = json!({"ts": "2026-01-01T10:00:00-03:00", "by": "claude-1", "kind": "create", "changes": {"title": [null, id], "parent": [null, "2"], "status": [null, status]}});
                json!({"id": id, "card": {"id": id, "title": id, "parent": "2", "status": status}, "md": md, "events": [ev.to_string()]})
            };
            let mut p = json!({"cards": [card("4", "done", "- [x] a\n"), card("5", "todo", "- [ ] a\n")]});
            if cloud {
                p["since"] = json!(0);
                let caller = crate::store::owner::Caller { person: "Ana".into(), boards: vec!["p".into()], manages: vec!["p".into()], agent: true };
                crate::store::owner::admit(&mut db, Some(&caller)).unwrap();
            }
            let seq = crate::sync::max_seq(&db.conn).unwrap();
            crate::sync::merge(&mut db, "p", &p, seq).unwrap();
            assert!(!ticks_it(&mut db, &b, "2", 1) && !goes(&mut db, &b, "2", "doing"), "{key} {cloud}");
        }
    }

    #[test]
    fn what_the_yes_bears_before_the_start_brings_no_new_wait_in_the_cloud() {
        for key in ["todo", "doing"] {
            let t = tempfile::tempdir().unwrap();
            let (mut db, b) = gated(t.path(), key);
            by_ana(&mut db, |db| b.add(db, "4", "4", Map::new(), Some("- [ ] a\n- [ ] b\n".into()), "ana", None).map(|_| ())).unwrap();
            let ev = |more: Value| {
                let mut e = json!({"ts": crate::model::time::now(), "by": "claude-1"});
                e.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
                e.to_string()
            };
            let mut cards = Vec::new();
            for id in ["1", "2", "3", "4"] {
                press(&mut db, &b, id, true);
                let (mut card, md, _) = b.read_card(&db.conn, id).unwrap();
                card.insert("status".into(), json!("doing"));
                let planned = match id {
                    "1" | "2" => format!("{md}\n## Decisions\n\n- use X\n"),
                    _ => md.replace("] a", "] another"),
                };
                let first = match id {
                    "2" => {
                        card.insert("next".into(), json!("open X"));
                        vec![ev(json!({"kind": "set", "changes": {"next": [null, "open X"]}})), ev(json!({"kind": "attach", "name": "a.txt", "sha1": "0"})), ev(json!({"kind": "text", "was": md, "md": planned}))]
                    }
                    "4" => {
                        card.insert("brief".into(), json!("other"));
                        vec![ev(json!({"kind": "set", "changes": {"brief": [null, "other"]}}))]
                    }
                    _ => vec![ev(json!({"kind": "text", "was": md, "md": planned}))],
                };
                let planned = if id == "4" { md.clone() } else { planned };
                let more = format!("{planned}- [ ] c\n");
                let after = vec![ev(json!({"kind": "set", "changes": {"status": [null, "doing"]}})), ev(json!({"kind": "text", "was": planned, "md": more}))];
                let events = [first, after].concat();
                cards.push(json!({"id": id, "card": card, "md": more, "events": events}));
            }
            let caller = crate::store::owner::Caller { person: "Ana".into(), boards: vec!["p".into()], manages: vec!["p".into()], agent: true };
            crate::store::owner::admit(&mut db, Some(&caller)).unwrap();
            let seq = crate::sync::max_seq(&db.conn).unwrap();
            crate::sync::merge(&mut db, "p", &json!({"since": 0, "cards": cards}), seq).unwrap();
            let noted = |id: &str| b.events(&db.conn, id).unwrap().iter().any(|e| e.get("waits") == Some(&json!(true)));
            assert_eq!(["1", "2", "3", "4"].map(noted), [false, false, true, true], "{key}");
            assert!(ticks_it(&mut db, &b, "1", 1) && ticks_it(&mut db, &b, "2", 1) && !ticks_it(&mut db, &b, "3", 1), "{key}");
        }
    }

    #[test]
    fn a_card_in_doing_for_a_subcard_from_before_goes_on_and_lends_its_start_to_none() {
        for key in ["todo", "doing"] {
            let t = tempfile::tempdir().unwrap();
            let mut db = Db::open_rw(t.path()).unwrap();
            crate::store::owner::set(&mut db, "Ana").unwrap();
            let mut b = Board::init(&mut db, "p", "P", &[], None, t.path()).unwrap();
            let add = |db: &mut Db, b: &Board, id: &str, up: &str| b.add(db, id, id, if up.is_empty() { Map::new() } else { Map::from_iter([("parent".to_string(), json!(up))]) }, Some("- [ ] a\n- [ ] b\n- [ ] c\n".into()), "claude-1", None).map(|_| ()).unwrap();
            for (id, up) in [("1", ""), ("2", "1"), ("3", "1"), ("4", ""), ("5", "4"), ("6", ""), ("7", "6"), ("8", ""), ("9", "")] {
                add(&mut db, &b, id, up);
            }
            assert!(goes(&mut db, &b, "2", "doing") && b.check_all(&mut db, "7", &[1, 2, 3], true, "claude-1", None, None).is_ok() && goes(&mut db, &b, "7", "done") && goes(&mut db, &b, "9", "doing") && goes(&mut db, &b, "9", "todo"));
            set_gate(&mut db, &mut b, key, true, "ana").unwrap();
            assert!(!goes(&mut db, &b, "3", "doing") && !ticks_it(&mut db, &b, "3", 1), "{key}: a sibling");
            assert!(ticks_it(&mut db, &b, "1", 1) && goes(&mut db, &b, "1", "doing"), "{key}");
            assert!(b.end(&mut db, "1", "claude-1", &[2], None, false, Some("stopped"), &Default::default(), None).is_ok(), "{key}");
            assert!(!ticks_it(&mut db, &b, "3", 1), "{key}: a sibling, after");
            press(&mut db, &b, "5", true);
            assert!(goes(&mut db, &b, "5", "doing") && !ticks_it(&mut db, &b, "4", 1) && !goes(&mut db, &b, "4", "doing"), "{key}: a start after");
            add(&mut db, &b, "10", "6");
            assert!(!ticks_it(&mut db, &b, "6", 1), "{key}: done, and a new subcard opens it");
            let _ = b.set(&mut db, "9", json!({"parent": "8"}).as_object().unwrap().clone(), None, "claude-1", None, None);
            assert!(!ticks_it(&mut db, &b, "8", 1) && !goes(&mut db, &b, "8", "doing"), "{key}: a subcard that came later");
        }
    }

    #[test]
    fn a_card_created_with_an_item_ticked_before_the_board_asked_goes_on() {
        for key in ["todo", "doing"] {
            let t = tempfile::tempdir().unwrap();
            let mut db = Db::open_rw(t.path()).unwrap();
            crate::store::owner::set(&mut db, "Ana").unwrap();
            let mut b = Board::init(&mut db, "p", "P", &[], None, t.path()).unwrap();
            for (id, md) in [("1", "- [x] a\n- [ ] b\n- [ ] c\n"), ("2", "- [ ] a\n- [ ] b\n- [ ] c\n"), ("3", "- [x] a\n- [x] b\n"), ("5", "- [ ] a\n- [ ] b\n- [ ] c\n")] {
                b.add(&mut db, id, id, Map::new(), Some(md.into()), "claude-1", None).unwrap();
            }
            assert!(goes(&mut db, &b, "3", "done"));
            set_gate(&mut db, &mut b, key, true, "ana").unwrap();
            tick_file(&b, "2", 1);
            assert!(!ticks_it(&mut db, &b, "2", 2) && !goes(&mut db, &b, "3", "doing"), "{key}");
            b.check(&mut db, "1", 1, false, "claude-1", None, None).unwrap();
            assert!(ticks_it(&mut db, &b, "1", 2) && goes(&mut db, &b, "1", "doing"), "{key}");
            tick_file(&b, "5", 1);
            let _ = b.check(&mut db, "5", 1, false, "claude-1", None, None);
            assert!(!ticks_it(&mut db, &b, "5", 2) && !goes(&mut db, &b, "5", "doing"), "{key}");
            assert!(b.add(&mut db, "4", "4", Map::new(), Some("- [x] a\n- [ ] b\n".into()), "claude-1", None).is_err(), "{key}");
        }
    }

    #[test]
    fn an_agent_creates_a_divider_in_doing_and_neither_works_on_it_nor_makes_it_a_card() {
        for key in ["todo", "doing"] {
            let t = tempfile::tempdir().unwrap();
            let (mut db, b) = gated(t.path(), key);
            let fields = |v: Value| v.as_object().unwrap().clone();
            let card = |db: &mut Db, id: &str| b.set(db, id, Map::from_iter([("kind".to_string(), Value::Null)]), None, "claude-1", None, None).is_ok();
            for id in ["d", "e"] {
                b.add(&mut db, id, id, fields(json!({"kind": "divider", "status": "doing"})), Some("- [ ] a\n- [ ] b\n".into()), "claude-1", None).unwrap();
            }
            assert!(b.add(&mut db, "f", "f", fields(json!({"kind": "divider", "status": "doing"})), Some("- [x] a\n- [ ] b\n".into()), "claude-1", None).is_err(), "{key}: worked on");
            assert!(!ticks_it(&mut db, &b, "d", 1) && !card(&mut db, "d") && !goes(&mut db, &b, "d", "final"), "{key}");
            goes(&mut db, &b, "e", "todo");
            card(&mut db, "e");
            assert!(!goes(&mut db, &b, "e", "doing") && !ticks_it(&mut db, &b, "e", 1), "{key}");
        }
    }

    #[test]
    fn a_done_card_offers_the_button_once_an_agent_asks_and_the_yes_opens_it() {
        for key in ["todo", "doing"] {
            let t = tempfile::tempdir().unwrap();
            let (mut db, b) = worked_before(t.path(), key);
            let request = |db: &mut Db| {
                (db.person, db.window) = (true, true);
                let r = b.approval_request(&db.conn, "1").unwrap();
                (db.person, db.window) = (false, false);
                r
            };
            assert!(request(&mut db).is_none(), "{key}: nobody asked");
            b.approve(&mut db, "1", "go", "open it again", "", false, None, "claude-1").unwrap();
            assert!(request(&mut db).is_some() && !goes(&mut db, &b, "1", "doing"), "{key}");
            press(&mut db, &b, "1", true);
            assert!(request(&mut db).is_none() && goes(&mut db, &b, "1", "doing"), "{key}");
        }
    }

    #[test]
    fn a_yes_covers_new_subcards_and_work_goes_on_when_what_it_says_changes() {
        for key in ["todo", "doing"] {
            let t = tempfile::tempdir().unwrap();
            let (mut db, b) = gated(t.path(), key);
            press(&mut db, &b, "1", true);
            b.add(&mut db, "9", "9", json!({"parent": "1"}).as_object().unwrap().clone(), None, "claude-1", None).unwrap();
            assert!(goes(&mut db, &b, "9", "doing") && goes(&mut db, &b, "1", "doing"), "{key}");
            b.set(&mut db, "1", json!({"title": "Other"}).as_object().unwrap().clone(), None, "claude-1", None, None).unwrap();
            b.rewrite(&mut db, "1", "# Other\n\n- [ ] c\n- [ ] d\n", "claude-1", None).unwrap();
            assert!(ticks_it(&mut db, &b, "1", 1), "{key}");
            by_ana(&mut db, |db| b.approve(db, "1", "no", "", "", true, Some("page"), "human").map(|_| ()).unwrap());
            assert!(!ticks_it(&mut db, &b, "1", 2), "{key}");
        }
    }
}
