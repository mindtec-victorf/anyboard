use crate::error::{BoardError, Result};
use serde_json::{Map, Value};
use crate::model::card::due_key;

const KEYS: &str = "for, is, col, tag, p, due, claimed, parent, board, has, re";
const RE_MAX: usize = 200;

#[derive(Debug, Clone, PartialEq)]
enum Cmp {
    Eq,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Debug, Clone)]
enum Term {
    For(String),
    Is(String),
    Col(String),
    Tag(String),
    Prio(Cmp, i64),
    Due(Cmp, String),
    Claimed(String),
    Parent(String),
    Board(String),
    Has(String),
    Re(regex::Regex),
    Text(String),
}

#[derive(Debug, Clone)]
pub struct Query {
    terms: Vec<(bool, Term)>,
    done: bool,
}

/// Returns `s` lowercased with the accents of Latin-1 letters removed (`Ação` → `acao`).
pub fn fold(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .map(|c| match c {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => 'a',
            'ç' => 'c',
            'è' | 'é' | 'ê' | 'ë' => 'e',
            'ì' | 'í' | 'î' | 'ï' => 'i',
            'ñ' => 'n',
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' => 'o',
            'ù' | 'ú' | 'û' | 'ü' => 'u',
            'ý' | 'ÿ' => 'y',
            other => other,
        })
        .collect()
}

/// Splits a query into words on whitespace, keeping `"..."` together and dropping the quotes.
fn words(q: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    for c in q.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Splits a leading comparison (`<=`, `>=`, `<`, `>`) off a value.
fn cmp(v: &str) -> (Cmp, &str) {
    for (p, c) in [("<=", Cmp::Le), (">=", Cmp::Ge), ("<", Cmp::Lt), (">", Cmp::Gt)] {
        if let Some(rest) = v.strip_prefix(p) {
            return (c, rest);
        }
    }
    (Cmp::Eq, v)
}

/// Returns the usage error for a value a key does not take.
fn bad(key: &str, v: &str, allowed: &str) -> BoardError {
    BoardError::Usage(format!("unknown value '{v}' for {key}: ({allowed})"))
}

/// Parses one `key:value` word into a term.
fn term(key: &str, v: &str) -> Result<Term> {
    Ok(match key {
        "for" => Term::For(if v == "me" { "user".into() } else { v.to_string() }),
        "is" => match v {
            "blocked" | "waiting" | "open" | "claimed" | "done" | "archived" | "late" => Term::Is(v.into()),
            _ => return Err(bad(key, v, "blocked, waiting, open, claimed, done, archived, late")),
        },
        "col" => Term::Col(v.into()),
        "tag" => Term::Tag(fold(v)),
        "p" => match v {
            "high" => Term::Prio(Cmp::Eq, 1),
            "medium" => Term::Prio(Cmp::Eq, 2),
            "low" => Term::Prio(Cmp::Ge, 3),
            _ => {
                let (c, n) = cmp(v);
                Term::Prio(c, n.parse().map_err(|_| bad(key, v, "N, <=N, >=N, <N, >N, high, medium, low"))?)
            }
        },
        "due" => {
            let (c, d) = cmp(v);
            Term::Due(c, d.to_string())
        }
        "claimed" => Term::Claimed(v.into()),
        "parent" => Term::Parent(v.into()),
        "board" => Term::Board(v.into()),
        "has" => match v {
            "files" | "messages" | "due" => Term::Has(v.into()),
            _ => return Err(bad(key, v, "files, messages, due")),
        },
        "re" if v.chars().count() > RE_MAX => return Err(BoardError::Usage(format!("regex longer than {RE_MAX} characters"))),
        "re" => Term::Re(
            regex::RegexBuilder::new(v).case_insensitive(true).size_limit(1 << 20).dfa_size_limit(1 << 20).build().map_err(|e| BoardError::Usage(format!("invalid regex: {e}")))?,
        ),
        _ => return Err(BoardError::Usage(format!("unknown filter '{key}' ({KEYS})"))),
    })
}

/// Parses a query: words are ANDed, `-word` negates, `key:value` filters on for, is, col (the column or the status it stands for), tag, p, due, claimed, parent (subtasks of a card), board, has and re (a case-insensitive regular expression of at most 200 characters over the same texts as free words, the id aside; values may be `"quoted"`), and other words are free text, looked up in the id (see `id_hit`), title, next, situation and text of the card. `due:` takes a date `YYYY-MM-DD`, compared with the card's day, or a local date and time `YYYY-MM-DDTHH:MM`, compared with the card's moment, a due date without a time lasting to the end of its day; `is:late` holds once a card's due moment has passed. `is:blocked` is every card that is stopped: blocked, waiting or in a blocked column. Aliases: `for:me` = `for:user`; `p:high` = `p:1`, `p:medium` = `p:2`, `p:low` = `p:>=3`. Fails with `unknown filter '<key>' (...)` for an unknown key and `unknown value '<v>' for <key>: (...)` for a value a key does not take.
pub fn parse(q: &str) -> Result<Query> {
    let mut terms = Vec::new();
    for w in words(q) {
        let (neg, w) = match w.strip_prefix('-') {
            Some(rest) if !rest.is_empty() => (true, rest.to_string()),
            _ => (false, w),
        };
        let t = match w.split_once(':') {
            Some((k, v)) => term(k, v)?,
            None => Term::Text(fold(&w)),
        };
        terms.push((neg, t));
    }
    Ok(Query { terms, done: false })
}

impl Query {
    /// Returns whether the query takes done cards, which are otherwise left out: it names them (`is:done` or `col:done`, not negated) or was widened by `with_done`.
    pub fn wants_done(&self) -> bool {
        self.done || self.terms.iter().any(|(n, t)| !n && matches!(t, Term::Is(v) | Term::Col(v) if v == "done"))
    }

    /// Returns the same query taking done cards too.
    pub fn with_done(mut self) -> Query {
        self.done = true;
        self
    }

    /// Returns the free-text words that are not negated, folded (see `fold`).
    pub fn text_words(&self) -> Vec<String> {
        self.terms.iter().filter_map(|(n, t)| match t { Term::Text(w) if !n => Some(w.clone()), _ => None }).collect()
    }

    /// Returns the query without the words of `text_words`.
    pub fn filters(&self) -> Query {
        Query { terms: self.terms.iter().filter(|(n, t)| *n || !matches!(t, Term::Text(_))).cloned().collect(), done: self.done }
    }

    /// Returns whether the query names archived cards (`is:archived`, not negated), which are otherwise left out.
    pub fn wants_archived(&self) -> bool {
        self.terms.iter().any(|(n, t)| !n && matches!(t, Term::Is(v) if v == "archived"))
    }

    /// Returns whether the query names board `id` with a `board:` term that is not negated.
    pub fn names_board(&self, id: &str) -> bool {
        self.terms.iter().any(|(n, t)| !n && matches!(t, Term::Board(b) if b == id))
    }
}

/// Returns the text of a card field, empty when missing.
fn text<'a>(c: &'a Map<String, Value>, k: &str) -> &'a str {
    c.get(k).and_then(Value::as_str).unwrap_or("")
}

/// Returns the number in a card field, 0 when missing.
fn num(c: &Map<String, Value>, k: &str) -> i64 {
    c.get(k).and_then(Value::as_i64).unwrap_or(0)
}

/// Returns whether `a` compares to `b` as `c` says.
fn compare<T: PartialOrd>(c: &Cmp, a: T, b: T) -> bool {
    match c {
        Cmp::Eq => a == b,
        Cmp::Lt => a < b,
        Cmp::Le => a <= b,
        Cmp::Gt => a > b,
        Cmp::Ge => a >= b,
    }
}

/// Returns whether card id `id` answers the folded word `word`: it is that word, or contains it when the word is not just digits (`1` finds card 1, not card 10).
pub fn id_hit(id: &str, word: &str) -> bool {
    let id = fold(id);
    id == word || (!word.bytes().all(|b| b.is_ascii_digit()) && id.contains(word))
}

/// Returns whether one term holds for a card view of board `board` whose text is `md`.
fn holds(t: &Term, board: &str, c: &Map<String, Value>, md: &str) -> bool {
    let assignee = text(c, "assignee");
    match t {
        Term::For(w) if w == "user" => assignee == "user" || assignee.starts_with("user:") || num(c, "requests_open") > 0,
        Term::For(w) if w == "agent" => assignee == "agent" || assignee.starts_with("agent:") || assignee.starts_with("agent@"),
        Term::For(w) => assignee == w,
        Term::Is(s) => match s.as_str() {
            "blocked" => !text(c, "blocked").is_empty() || !text(c, "waiting").is_empty() || crate::store::read::state_of(c) == Some("blocked"),
            "waiting" => !text(c, "waiting").is_empty(),
            "open" => crate::store::read::state_of(c) != Some("done"),
            "claimed" => c.get("claimed_by").is_some_and(|v| !v.is_null()),
            "archived" => c.get("archived").is_some_and(|v| v == &Value::Bool(true)),
            "late" => c.get("due").and_then(Value::as_str).is_some_and(|due| due_key(due).as_str() <= crate::model::time::now().get(..16).unwrap_or("")),
            _ => crate::store::read::state_of(c) == Some("done"),
        },
        Term::Col(col) => text(c, "column") == col || crate::store::read::state_of(c) == Some(col.as_str()),
        Term::Parent(p) => text(c, "parent") == p,
        Term::Tag(tag) => c.get("tags").and_then(Value::as_array).is_some_and(|ts| ts.iter().any(|x| x.as_str().is_some_and(|x| fold(x) == *tag))),
        Term::Prio(cm, n) => c.get("priority").and_then(Value::as_i64).is_some_and(|p| compare(cm, p, *n)),
        Term::Due(cm, d) if d.len() == 10 => c.get("due").and_then(Value::as_str).is_some_and(|due| compare(cm, due.get(..10).unwrap_or(due), d.as_str())),
        Term::Due(cm, d) => c.get("due").and_then(Value::as_str).is_some_and(|due| compare(cm, due_key(due), due_key(d))),
        Term::Claimed(a) => crate::store::read::agents_on(c).contains(&a.as_str()),
        Term::Board(b) => board == b,
        Term::Has(h) if h == "files" => num(c, "files_count") > 0,
        Term::Has(h) if h == "due" => !text(c, "due").is_empty(),
        Term::Has(_) => num(c, "messages_open") + num(c, "requests_open") > 0,
        Term::Re(re) => [text(c, "title"), text(c, "next"), text(c, "situation"), md].iter().any(|f| re.is_match(f)),
        Term::Text(w) => id_hit(text(c, "id"), w) || [text(c, "title"), text(c, "next"), text(c, "situation"), md].iter().any(|f| fold(f).contains(w.as_str())),
    }
}

/// Returns whether a card view of board `board`, whose text is `md`, matches every term (negated terms must not hold); cards in done match only when the query names done (`is:done` or `col:done`). `has:messages` counts open messages and requests.
pub fn matches(q: &Query, board: &str, c: &Map<String, Value>, md: &str) -> bool {
    if crate::store::read::state_of(c) == Some("done") && !q.wants_done() {
        return false;
    }
    q.terms.iter().all(|(neg, t)| holds(t, board, c, md) != *neg)
}

/// Returns (board id, card view) of every card matching the query across the regular boards (only those of `db.only` when set), boards in id order and cards in board order; archived boards are searched only when a `board:` term names them, and archived cards only when the query has `is:archived`.
pub fn search(db: &crate::store::db::Db, q: &Query) -> Result<Vec<(String, Map<String, Value>)>> {
    let mut found: Vec<(String, Map<String, Value>)> = candidates(db, q)?.into_iter().map(|(b, c, _)| (b, c)).collect();
    finish(db, found.iter_mut().map(|(b, c)| (b.as_str(), c)))?;
    Ok(found)
}

/// Adds to each found card (board id, view without them) its `etag` and, when it has some, its `time` (see `Board::mark_time`); cards of one board must come together.
pub fn finish<'a>(db: &crate::store::db::Db, found: impl Iterator<Item = (&'a str, &'a mut Map<String, Value>)>) -> Result<()> {
    let mut open: Option<crate::store::board::Board> = None;
    for (bid, c) in found {
        if open.as_ref().is_none_or(|b| b.id != bid) {
            open = Some(crate::store::board::Board::open(&db.conn, &db.home, bid)?);
        }
        let b = open.as_ref().expect("board");
        let cid = c.get("id").and_then(Value::as_str).unwrap_or("").to_string();
        c.insert("etag".into(), Value::String(b.read_card(&db.conn, &cid)?.2));
        b.mark_time(&db.conn, std::slice::from_mut(c))?;
    }
    Ok(())
}

/// A card a search reads: its board id, its view and its text.
pub type Read = (String, Map<String, Value>, String);

/// Returns the cards `search` finds with their text, with an empty `etag` and no `time` (see `finish`).
pub fn candidates(db: &crate::store::db::Db, q: &Query) -> Result<Vec<Read>> {
    let hidden = crate::store::home::archived(Some(db))?;
    let mut ids: Vec<String> = crate::store::home::list_boards(Some(db))?.into_iter().filter(|(_, k)| k == "board").map(|(b, _)| b).collect();
    ids.sort();
    let mut out = Vec::new();
    for bid in ids {
        if (hidden.contains(&bid) && !q.names_board(&bid)) || bid == crate::store::board::USER_BOARD || db.only.as_ref().is_some_and(|o| !o.contains(&bid)) {
            continue;
        }
        let Ok(b) = crate::store::board::Board::open(&db.conn, &db.home, &bid) else { continue };
        let (cards, texts) = b.cards_and_texts(&db.conn, false)?;
        for (c, md) in cards.into_iter().zip(texts) {
            if (q.wants_archived() || !c.contains_key("archived")) && matches(q, &bid, &c, &md) {
                out.push((bid.clone(), c, md));
            }
        }
    }
    Ok(out)
}

/// Returns a short excerpt of `text` around the first place its folded form contains `word` (a folded word): up to 30 characters before and 60 after, with `…` where it was cut, on one line.
pub fn excerpt(text: &str, word: &str) -> String {
    excerpt_of(text, word, 30, 60)
}

/// Returns what `excerpt` does, with up to `before` characters before the word and `after` after it.
pub fn excerpt_of(text: &str, word: &str, before: usize, after: usize) -> String {
    let folded = fold(text);
    let chars: Vec<char> = text.chars().collect();
    let at = folded.find(word).map(|b| folded[..b].chars().count()).filter(|_| folded.chars().count() == chars.len()).unwrap_or(0);
    let from = at.saturating_sub(before);
    let to = (at + word.chars().count() + after).min(chars.len());
    let mid: String = chars[from..to].iter().collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ");
    format!("{}{mid}{}", if from > 0 { "…" } else { "" }, if to < chars.len() { "…" } else { "" })
}

/// Returns the searchable texts of a card detail (see `Board::detail`) as (place, text, who wrote it and which field changed): `title`; `content` for the card text, next and situation; `message` for each message and each reply in its thread, with its `by`; `event` for the note and the changed values of every event that is not a message, reply or claim, with its `by` and, for a changed value, the `field`; `file` for each attachment name. The third part is a JSON object holding only what is known.
fn places(d: &Map<String, Value>) -> Vec<(&'static str, String, Value)> {
    let s = |v: &Value| v.as_str().map(str::to_string).unwrap_or_else(|| if v.is_null() { String::new() } else { v.to_string() });
    let by = |v: &Value| {
        let mut out: Map<String, Value> = v.get("by").and_then(Value::as_str).map(|b| ("by".to_string(), Value::String(b.into()))).into_iter().collect();
        out.extend(v.as_object().and_then(|v| crate::store::owner::theirs(v).and(v.get("owner").cloned())).map(|o| ("from".to_string(), o)));
        Value::Object(out)
    };
    let none = || serde_json::json!({});
    let mut out = vec![("title", s(d.get("title").unwrap_or(&Value::Null)), none())];
    for k in ["md", "next", "situation"] {
        out.push(("content", s(d.get(k).unwrap_or(&Value::Null)), none()));
    }
    for m in d.get("messages").and_then(Value::as_array).into_iter().flatten() {
        out.push(("message", s(&m["text"]), by(m)));
        for r in m.get("replies").and_then(Value::as_array).into_iter().flatten() {
            out.push(("message", s(&r["text"]), by(r)));
        }
    }
    for e in d.get("events").and_then(Value::as_array).into_iter().flatten() {
        if matches!(e.get("kind").and_then(Value::as_str), Some("message" | "reply" | "reword" | "claim" | "release")) {
            continue;
        }
        out.push(("event", s(e.get("note").unwrap_or(&Value::Null)), by(e)));
        for (field, pair) in e.get("changes").and_then(Value::as_object).into_iter().flatten() {
            let mut who = by(e);
            who["field"] = Value::String(field.clone());
            out.push(("event", pair.as_array().map(|p| p.iter().map(s).collect::<Vec<_>>().join(" → ")).unwrap_or_default(), who));
        }
    }
    for f in d.get("files").and_then(Value::as_array).into_iter().flatten() {
        out.push(("file", s(&f["name"]), none()));
    }
    out.retain(|(_, t, _)| !t.is_empty());
    out
}

/// Returns the first line of the text, next step or situation of card detail `d` that has one of `words`, as `excerpt` gives it, and the other person who wrote it, by `h`, None when it was the person here.
fn written(h: &crate::store::hands::Hands, d: &Map<String, Value>, words: &[String]) -> Option<(String, Option<String>)> {
    let text = |k: &str| d.get(k).and_then(Value::as_str).unwrap_or("");
    let fields = ["next", "situation"].map(|k| (text(k), h.field(k)));
    text("md").lines().map(|l| (l, h.line(l))).chain(fields).find_map(|(l, who)| {
        let folded = fold(l);
        words.iter().find(|w| folded.contains(w.as_str())).map(|w| (excerpt(l, w), who.map(str::to_string)))
    })
}

/// Returns the deep search: like `search`, but the free-text words (not negated) may be found in the id (see `id_hit`), the title, the card text, next and situation, the messages and their replies, the events and the attachment names; every word must be found somewhere. Each hit is (board id, card view, where it was found as [{in: title|content|message|event|file, text: excerpt, by?, field?}], one entry per place in that order, from the first text of that place holding a word; `by` is who wrote that message or event, `field` the card field an event changed); a card found only by its id has no entry.
pub fn search_deep(db: &crate::store::db::Db, q: &Query) -> Result<Vec<(String, Map<String, Value>, Vec<Value>)>> {
    let mut out = deep(db, q, &candidates(db, &q.filters())?)?;
    finish(db, out.iter_mut().map(|(b, c, _)| (b.as_str(), c)))?;
    Ok(out)
}

/// Returns what `search_deep` finds among the cards `pool`, which fit the filters of `q` (see `candidates`), with an empty `etag` and no `time` (see `finish`).
pub fn deep(db: &crate::store::db::Db, q: &Query, pool: &[Read]) -> Result<Vec<(String, Map<String, Value>, Vec<Value>)>> {
    let words = q.text_words();
    let mut open: Option<crate::store::board::Board> = None;
    let mut out = Vec::new();
    for (bid, c, md) in pool {
        let cid = c.get("id").and_then(Value::as_str).unwrap_or("").to_string();
        if open.as_ref().is_none_or(|b| b.id != *bid) {
            open = crate::store::board::Board::open(&db.conn, &db.home, bid).ok();
        }
        let Some(b) = &open else { continue };
        let evs = b.events(&db.conn, &cid)?;
        let hands = crate::store::hands::Hands::of(&evs, c, crate::store::owner::me(&db.conn).as_deref());
        let list = |rows: Vec<Map<String, Value>>| Value::Array(rows.into_iter().map(Value::Object).collect());
        let mut d: Map<String, Value> = ["title", "next", "situation"].iter().filter_map(|k| Some((k.to_string(), c.get(*k)?.clone()))).collect();
        d.insert("md".into(), Value::String(md.clone()));
        d.insert("messages".into(), list(crate::store::read::messages_of(&evs)));
        d.insert("files".into(), list(crate::store::read::files_of(&evs)));
        d.insert("events".into(), list(evs));
        let texts: Vec<_> = places(&d).into_iter().map(|(p, t, who)| (p, fold(&t), t, who)).collect();
        if !words.iter().all(|w| id_hit(&cid, w) || texts.iter().any(|(_, f, ..)| f.contains(w.as_str()))) {
            continue;
        }
        let mut found: Vec<Value> = Vec::new();
        for place in ["title", "content", "message", "event", "file"] {
            let hit = texts.iter().filter(|(p, ..)| *p == place).find_map(|(_, f, t, who)| words.iter().find(|w| f.contains(w.as_str())).map(|w| (excerpt(t, w), who)));
            if let Some((text, who)) = hit {
                let mut f = serde_json::json!({"in": place, "text": text});
                f.as_object_mut().expect("object").extend(who.as_object().cloned().unwrap_or_default());
                if let Some((line, from)) = hands.as_ref().filter(|_| place == "content").and_then(|h| written(h, &d, &words)) {
                    f["text"] = Value::String(line);
                    f.as_object_mut().expect("object").extend(from.map(|n| ("from".to_string(), Value::String(n))));
                }
                found.push(f);
            }
        }
        out.push((bid.clone(), c.clone(), found));
    }
    Ok(out)
}
