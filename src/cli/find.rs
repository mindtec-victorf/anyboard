use crate::cli::fmt::json_out;
use crate::cli::navigate::{arg, page_line, page_of};
use crate::error::Result;
use crate::model::text::{plain, truthy};
use crate::query::{excerpt, fold, id_hit, parse, search, search_deep, Query};
use crate::store::board::Board;
use crate::store::db::Db;
use crate::store::read::state_of;
use serde_json::{json, Map, Value};
use std::collections::HashSet;

const PAGE: usize = 10;

const SIMILAR: usize = 5;

type Card = Map<String, Value>;

/// Returns a text field of a card, empty when missing.
fn text<'a>(c: &'a Card, k: &str) -> &'a str {
    c.get(k).and_then(Value::as_str).unwrap_or("")
}

/// Returns how far from the top a card found by `words` (folded) goes, 0 first: its id is the word, the id has every word, the id and title have every word, they have some word, or the words are elsewhere. Without words every card is 0.
fn rank(c: &Card, words: &[String]) -> u8 {
    let (id, title) = (text(c, "id"), fold(text(c, "title")));
    let head = |w: &String| id_hit(id, w) || title.contains(w.as_str());
    if words.is_empty() || (words.len() == 1 && fold(id) == words[0]) {
        0
    } else if words.iter().all(|w| id_hit(id, w)) {
        1
    } else if words.iter().all(head) {
        2
    } else if words.iter().any(head) {
        3
    } else {
        4
    }
}

/// Returns where a card with text `md` has `words`, as `in <place>[: <excerpt>]`: `in id` or `in title` when these have them all, else the line of the next step (`next`), the situation, the checklist or the text that has the most words; empty when no line has any.
fn place(c: &Card, md: &str, words: &[String]) -> String {
    match rank(c, words) {
        0 | 1 => return "in id".into(),
        2 => return "in title".into(),
        _ => {}
    }
    let lines = md.lines().map(|l| (if l.trim_start().starts_with("- [") { "checklist" } else { "text" }, l));
    let mut best: Option<(usize, &str, &str, &String)> = None;
    for (at, l) in [("next", text(c, "next")), ("situation", text(c, "situation"))].into_iter().chain(lines) {
        let folded = fold(l);
        let had: Vec<&String> = words.iter().filter(|w| folded.contains(w.as_str())).collect();
        if had.len() > best.map_or(0, |b| b.0) {
            best = Some((had.len(), at, l, had[0]));
        }
    }
    best.map(|(_, at, l, w)| format!("in {at}: {}", excerpt(l, w))).unwrap_or_default()
}

/// Returns where a deep search found a card, from its `found` list (see `search_deep`): the first two places other than the title with their excerpt, then ` · also in ...` for the others; empty when only the title has the words.
fn deep_place(found: &[Value]) -> String {
    let rest: Vec<&Value> = found.iter().filter(|f| f["in"] != "title").collect();
    let mut parts: Vec<String> = rest.iter().take(2).map(|f| format!("in {}: {}", plain(&f["in"]), plain(&f["text"]))).collect();
    if rest.len() > 2 {
        parts.push(format!("also in {}", rest[2..].iter().map(|f| plain(&f["in"])).collect::<Vec<_>>().join(", ")));
    }
    parts.join(" · ")
}

/// Returns what holds a card or comes next on it, for a search without words: `blocked: ...`, else `waiting: ...`, else `next: ...` of a card that is not done, cut to 120 characters; empty when none is set.
fn standing(c: &Card) -> String {
    let done = state_of(c) == Some("done");
    let Some(k) = ["blocked", "waiting", "next"].into_iter().find(|k| truthy(c.get(*k)) && !(*k == "next" && done)) else { return String::new() };
    let one: Vec<char> = text(c, k).split_whitespace().collect::<Vec<_>>().join(" ").chars().collect();
    let cut = if one.len() > 120 { "…" } else { "" };
    format!("{k}: {}{cut}", one.iter().take(120).collect::<String>())
}

/// Returns a result of the search as two lines, or three when `why` is not empty: ` <n> <id> · <title>`, `<board> · <column> <progress>` and `why`.
fn hit_text(n: usize, board: &str, c: &Card, why: &str) -> String {
    let progress = c.get("progress").and_then(Value::as_i64).map(|p| format!(" {p}%")).unwrap_or_default();
    let why = if why.is_empty() { String::new() } else { format!("    {why}\n") };
    format!("{n:>2} {} · {}\n    {board} · {}{progress}\n{why}", text(c, "id"), text(c, "title"), text(c, "column"))
}

/// Returns whether `b` is close to `a`, both folded words: it contains `a`, or at most 1 letter (2 when `a` has 6 or more) was added, dropped or changed.
fn near(a: &str, b: &str) -> bool {
    if b.contains(a) {
        return true;
    }
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let max = if a.len() < 6 { 1 } else { 2 };
    if a.len().abs_diff(b.len()) > max {
        return false;
    }
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = (diagonal + usize::from(x != y)).min(above + 1).min(row[j] + 1);
            diagonal = above;
        }
    }
    row[b.len()] <= max
}

/// Returns the distinct words of 3 letters or more of `s`, folded.
fn tokens(s: &str) -> HashSet<String> {
    fold(s).split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().count() > 2).map(str::to_string).collect()
}

/// Returns how close a card with text `md` is to `words`, as (words with a near one, points: 3 for a word near the id or title, 1 for one near the rest), or None when fewer than half of the words have a near one.
fn likeness(c: &Card, md: &str, words: &[String]) -> Option<(usize, usize)> {
    let head = tokens(&format!("{} {}", text(c, "id"), text(c, "title")));
    let body = tokens(&format!("{} {} {md}", text(c, "next"), text(c, "situation")));
    let points: Vec<usize> = words
        .iter()
        .map(|w| if head.iter().any(|t| near(w, t)) { 3 } else { usize::from(body.iter().any(|t| near(w, t))) })
        .filter(|p| *p > 0)
        .collect();
    (!points.is_empty() && points.len() * 2 >= words.len()).then(|| (points.len(), points.iter().sum()))
}

/// Reads card texts, keeping the last board open.
struct Texts<'a> {
    db: &'a Db,
    open: Option<Board>,
}

impl Texts<'_> {
    /// Returns the text of card `cid` of board `bid`, empty when it cannot be read.
    fn md(&mut self, bid: &str, cid: &str) -> String {
        if self.open.as_ref().is_none_or(|b| b.id != bid) {
            self.open = Board::open(&self.db.conn, &self.db.home, bid).ok();
        }
        self.open.as_ref().map(|b| String::from_utf8_lossy(&b.read_md(&self.db.conn, cid)).into_owned()).unwrap_or_default()
    }
}

/// Returns up to `SIMILAR` cards that fit the filters of `q` and whose words are close to its free-text words of 3 letters or more (see `likeness`), the closest first; none when it has no such word.
fn similar(db: &Db, q: &Query) -> Result<Vec<(String, Card)>> {
    let words: Vec<String> = q.text_words().iter().flat_map(|w| tokens(w)).collect();
    if words.is_empty() {
        return Ok(Vec::new());
    }
    let mut texts = Texts { db, open: None };
    let mut out = Vec::new();
    for (bid, c) in search(db, &q.filters())? {
        let md = texts.md(&bid, text(&c, "id"));
        if let Some(close) = likeness(&c, &md, &words) {
            out.push((close, bid, c));
        }
    }
    out.sort_by_key(|(close, ..)| std::cmp::Reverse(*close));
    Ok(out.into_iter().take(SIMILAR).map(|(_, b, c)| (b, c)).collect())
}

/// What `devboard search` was asked for: the query, the only board to look on, whether to look in messages, events and files too, the page (from 1) and whether to answer in JSON.
pub struct Ask<'a> {
    pub query: &'a str,
    pub board: Option<&'a str>,
    pub deep: bool,
    pub page: usize,
    pub json: bool,
}

/// Returns the answer of `devboard search`. In JSON: every card found, boards in id order and cards in board order, as [{board, card}], with `found` when deep (see `search_deep`). In text: `PAGE` cards a page, the most likely first (see `rank`), each with where it was found or, for a query without words, what holds it (see `standing`); then the page line, and how many done cards also match, which the search leaves out, with the command that shows them. When nothing is found, the closest cards (see `similar`), or `nothing found` with what else to try.
pub fn run(mut db: Db, a: &Ask) -> Result<String> {
    let q = parse(a.query)?;
    if let Some(b) = a.board {
        let seen = db.only.as_ref().is_none_or(|o| o.iter().any(|x| x == b));
        db.only = Some(if seen { vec![b.to_string()] } else { Vec::new() });
    }
    let find = |q: &Query| -> Result<Vec<(String, Card, Vec<Value>)>> {
        if a.deep { search_deep(&db, q) } else { Ok(search(&db, q)?.into_iter().map(|(b, c)| (b, c, Vec::new())).collect()) }
    };
    if a.json {
        let row = |(b, c, f): (String, Card, Vec<Value>)| if a.deep { json!({"board": b, "card": c, "found": f}) } else { json!({"board": b, "card": c}) };
        return Ok(json_out(&Value::Array(find(&q)?.into_iter().map(row).collect())));
    }
    let words = q.text_words();
    let (mut hits, mut done) = (find(&q.clone().with_done())?, 0);
    if !q.wants_done() {
        let all = hits.len();
        hits.retain(|(_, c, _)| state_of(c) != Some("done"));
        done = all - hits.len();
    }
    hits.sort_by_key(|(_, c, _)| rank(c, &words));
    let at = a.board.map(|b| format!(" --board {}", arg(b))).unwrap_or_default();
    let deep = if a.deep { " --deep" } else { "" };
    let shown = page_of(hits.len(), a.page, PAGE)?;
    let mut texts = Texts { db: &db, open: None };
    let mut s = String::new();
    for (i, (b, c, found)) in hits[shown.clone()].iter().enumerate() {
        let why = if words.is_empty() {
            standing(c)
        } else if a.deep && rank(c, &words) > 2 {
            deep_place(found)
        } else {
            place(c, &texts.md(b, text(c, "id")), &words)
        };
        s.push_str(&hit_text(shown.start + i + 1, b, c, &why));
    }
    s.push_str(&page_line(&shown, hits.len(), a.page, &format!("search {}{deep}{at}", arg(a.query))));
    if done > 0 {
        let lead = if hits.is_empty() { "nothing open found; " } else { "" };
        s.push_str(&format!("{lead}{done} done card(s) left out: search {}{deep}{at}\n", arg(&format!("{} is:done", a.query))));
    }
    if !s.is_empty() {
        return Ok(s);
    }
    let close = similar(&db, &q)?;
    if !close.is_empty() {
        return Ok(close.iter().enumerate().fold("nothing found; similar cards:\n".to_string(), |s, (i, (b, c))| s + &hit_text(i + 1, b, c, "")));
    }
    let mut tries = Vec::new();
    if !a.deep && !words.is_empty() {
        tries.push("--deep also looks in messages, events and files");
    }
    if a.board.is_some() {
        tries.push("without --board it looks on every board");
    }
    Ok(if tries.is_empty() { "nothing found\n".into() } else { format!("nothing found ({})\n", tries.join("; ")) })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Returns a card view built from JSON.
    fn card(v: Value) -> Card {
        v.as_object().cloned().unwrap()
    }

    /// Returns `s` as the folded words of a query.
    fn words(s: &str) -> Vec<String> {
        s.split(' ').map(fold).collect()
    }

    #[test]
    fn the_id_comes_before_the_title_and_the_title_before_the_rest() {
        let ranks = |q: &str| {
            [("limite", "Uso"), ("limite-uso", "Outra"), ("a", "Limite de uso"), ("b", "Limite"), ("c", "Central")]
                .map(|(id, title)| rank(&card(json!({"id": id, "title": title})), &words(q)))
        };
        assert_eq!(ranks("limite"), [0, 1, 2, 2, 4]);
        assert_eq!(ranks("limite uso"), [2, 1, 2, 3, 4]);
        assert_eq!(rank(&card(json!({"id": "10", "title": "Ten"})), &words("1")), 4);
    }

    #[test]
    fn a_result_says_where_the_words_are() {
        let c = card(json!({"id": "seguranca-central", "title": "Segurança", "next": "ver o uso"}));
        let md = "# Segurança\n\nO uso cresce.\n\n- [ ] Limite de uso por conta\n";
        assert_eq!(place(&c, md, &words("limite de uso")), "in checklist: - [ ] Limite de uso por conta");
        assert_eq!(place(&c, md, &words("cresce")), "in text: O uso cresce.");
        assert_eq!(place(&c, md, &words("ver")), "in next: ver o uso");
        assert_eq!(place(&c, md, &words("central")), "in id");
        assert_eq!(hit_text(1, "shell", &c, "in id"), " 1 seguranca-central · Segurança\n    shell · \n    in id\n");
    }

    #[test]
    fn a_deep_result_shows_two_places_and_names_the_others() {
        let found = [json!({"in": "title", "text": "t"}), json!({"in": "content", "text": "a"}), json!({"in": "message", "text": "b"}), json!({"in": "file", "text": "c"})];
        assert_eq!(deep_place(&found), "in content: a · in message: b · also in file");
        assert_eq!(deep_place(&found[..1]), "");
    }

    #[test]
    fn typos_are_near_and_other_words_are_not() {
        assert!(near("limte", "limite") && near("uzo", "uso") && near("seguransa", "seguranca") && near("segur", "seguranca"));
        assert!(!near("uso", "conta") && !near("limite", "cliente") && !near("quadro", "card"));
    }

    #[test]
    fn a_card_is_similar_when_half_of_the_words_are_near() {
        let c = card(json!({"id": "seguranca-central", "title": "Segurança"}));
        let md = "- [ ] Limite de uso por conta";
        assert_eq!(likeness(&c, md, &words("limte uzo")), Some((2, 2)));
        assert_eq!(likeness(&c, md, &words("seguransa zebra")), Some((1, 3)));
        assert_eq!(likeness(&c, md, &words("zebra girafa seguranca")), None);
    }
}
