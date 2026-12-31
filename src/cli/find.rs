use crate::cli::fmt::json_out;
use crate::cli::navigate::{arg, page_line, page_of};
use crate::error::Result;
use crate::model::text::{plain, truthy};
use crate::query::{candidates, deep, excerpt_of, finish, fold, id_hit, matches, parse, Query, Read};
use crate::store::board::Board;
use crate::store::db::Db;
use crate::store::hands::{credited, Hands};
use crate::store::read::state_of;
use serde_json::{json, Map, Value};
use std::collections::HashSet;

const PAGE: usize = 10;

const SIMILAR: usize = 5;

const DONE_NAMED: usize = 5;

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

/// Returns the turn of a card among those of the same `rank`, by what its column stands for: 0 in progress, 1 to do, blocked or none, 2 final, 3 done.
fn turn(c: &Card) -> u8 {
    match state_of(c) {
        Some("doing") => 0,
        Some("final") => 2,
        Some("done") => 3,
        _ => 1,
    }
}

/// Returns where a card with text `md` has `words`, as `in <place>[: <excerpt>]`, the excerpt by who wrote it when `hands` says it was another person (see `credited`): `in id` or `in title` when these have them all, else the line of the next step (`next`), the situation, the checklist or the text, as `text (<section>)` under a heading, that has the most words; empty when no line has any.
fn place(c: &Card, md: &str, words: &[String], hands: Option<&Hands>) -> String {
    match rank(c, words) {
        0 | 1 => return "in id".into(),
        2 => return "in title".into(),
        _ => {}
    }
    let lines = crate::cli::handoff::rows(md).into_iter().map(|r| match (r.line.trim_start().starts_with("- ["), r.section) {
        (true, _) => ("checklist".to_string(), r.line),
        (_, "") => ("text".to_string(), r.line),
        (_, section) => (format!("text ({section})"), r.line),
    });
    let mut best: Option<(usize, String, &str, &String)> = None;
    for (at, l) in [("next".to_string(), text(c, "next")), ("situation".to_string(), text(c, "situation"))].into_iter().chain(lines) {
        let folded = fold(l);
        let had: Vec<&String> = words.iter().filter(|w| folded.contains(w.as_str())).collect();
        if had.len() > best.as_ref().map_or(0, |b| b.0) {
            best = Some((had.len(), at, l, had[0]));
        }
    }
    let who = |at: &str, l: &str| hands.and_then(|h| if matches!(at, "next" | "situation") { h.field(at) } else { h.line(l) });
    best.map(|(_, at, l, w)| format!("in {at}: {}", credited(&excerpt_of(l, w, 60, 240), who(&at, l)))).unwrap_or_default()
}

/// Returns where a deep search found a card, from its `found` list (see `search_deep`): the first two places other than the title with their excerpt, then ` · also in ...` for the others; empty when only the title has the words.
fn deep_place(found: &[Value]) -> String {
    let rest: Vec<&Value> = found.iter().filter(|f| f["in"] != "title").collect();
    let mut parts: Vec<String> = rest.iter().take(2).map(|f| format!("in {}: {}", plain(&f["in"]), credited(&plain(&f["text"]), f["from"].as_str()))).collect();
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

/// Returns card `c` of board `b` with what another person wrote naming them (see `Board::signed_view`).
fn told_by(db: &Db, b: &str, c: &Card) -> Card {
    Board::open(&db.conn, &db.home, b).map_or_else(|_| c.clone(), |o| o.signed_view(&db.conn, c))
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

const ENDINGS: [&str; 44] = [
    "amento", "imento", "amentos", "imentos", "acoes", "icoes", "ations", "ation", "coes", "acao", "icao", "zido", "zida", "ados", "adas", "idos", "idas", "ando", "endo", "indo",
    "cao", "zir", "ado", "ada", "ido", "ida", "oes", "ing", "ion", "ens", "ais", "ar", "er", "ir", "ao", "em", "al", "ed", "es", "os", "as", "s", "e", "o",
];

const SAME: [&[&str]; 16] = [
    &["i18n", "traduc", "traduz", "translat", "idioma", "locale", "language"],
    &["login", "logon", "autentic", "authent", "auth", "sso"],
    &["busca", "pesquis", "search"],
    &["erro", "error", "falha", "bug", "bugs"],
    &["config", "setting", "ajuste", "preferenc"],
    &["test", "suite", "e2e"],
    &["deploy", "publica", "release", "lancamento"],
    &["tela", "screen", "pagina", "page"],
    &["aviso", "avisa", "notific", "alert"],
    &["lent", "desempenho", "performance", "slow", "rapid"],
    &["apaga", "exclu", "delet", "remov"],
    &["banco", "database", "db"],
    &["usuari", "user", "users"],
    &["quadro", "board"],
    &["agente", "agent"],
    &["memoria", "memory"],
];

/// Returns the folded word `w` without the first of `ENDINGS` that leaves 4 letters or more, the whole word when none does.
fn stem(w: &str) -> &str {
    ENDINGS.iter().filter_map(|e| w.strip_suffix(e)).find(|s| s.chars().count() >= 4).unwrap_or(w)
}

/// Returns whether word `t` begins with `with`, or is that word when it has fewer than 4 letters.
fn begins(t: &str, with: &str) -> bool {
    if with.chars().count() < 4 { t == with } else { t.starts_with(with) }
}

/// Returns the beginnings of the words related to the folded word `w`: its stem and those of every group of `SAME` it belongs to.
fn family(w: &str) -> Vec<&str> {
    std::iter::once(stem(w)).chain(SAME.iter().filter(|g| g.iter().any(|x| begins(w, x))).flat_map(|g| g.iter().copied())).collect()
}

/// Returns the line that says which related words a search for the folded `words` already covered, as `also searched: <beginning>*, ...`, so that no one repeats it with a synonym; nothing when no word has related ones.
fn searched_too(words: &[String]) -> String {
    let mut seen = HashSet::new();
    let also: Vec<String> = words
        .iter()
        .flat_map(|w| family(w).into_iter().skip(1).filter(move |r| !begins(w, r)))
        .filter(|r| seen.insert(r.to_string()))
        .map(|r| format!("{r}*"))
        .collect();
    if also.is_empty() { String::new() } else { format!("also searched: {}\n", also.join(", ")) }
}

/// Returns the words by which a card with text `md` answers `families` (each word of the query with its `family`): the word itself where the card has it, else the first word of the card that begins as one of its family; None when one of them has neither.
fn answers(c: &Card, md: &str, families: &[(&String, Vec<&str>)]) -> Option<Vec<String>> {
    let all = fold(&format!("{}\n{}\n{}\n{}\n{md}", text(c, "id"), text(c, "title"), text(c, "next"), text(c, "situation")));
    families
        .iter()
        .map(|(w, related)| {
            if id_hit(text(c, "id"), w) || (all.contains(w.as_str()) && !w.bytes().all(|b| b.is_ascii_digit())) {
                return Some(w.to_string());
            }
            all.split(|c: char| !c.is_alphanumeric()).find(|t| related.iter().any(|r| begins(t, r))).map(str::to_string)
        })
        .collect()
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

/// Returns how many cards are similar and up to `SIMILAR` of them: cards of `pool` that fit the filters of `q` and whose words are close to its free-text words of 3 letters or more (see `likeness`), the closest first; none when it has no such word.
fn similar(pool: &[Read], q: &Query) -> (usize, Vec<(String, Card)>) {
    let words: Vec<String> = q.text_words().iter().flat_map(|w| tokens(w)).collect();
    if words.is_empty() {
        return (0, Vec::new());
    }
    let filters = q.filters();
    let fit = pool.iter().filter(|(b, c, md)| matches(&filters, b, c, md));
    let mut out: Vec<_> = fit.filter_map(|(b, c, md)| Some((likeness(c, md, &words)?, b, c))).collect();
    out.sort_by_key(|(close, ..)| std::cmp::Reverse(*close));
    (out.len(), out.into_iter().take(SIMILAR).map(|(_, b, c)| (b.clone(), c.clone())).collect())
}

/// Returns the cards of `pool`, which fit the filters of `q`, that answer its free-text words with related ones (see `answers`), with the words they answer by, each once, leaving out those of `but` (found by the words themselves) and, unless the query takes them, the done ones; boards in id order and cards in board order, none when the query has no such words. The views have an empty `etag` and no `time` (see `finish`).
fn related(pool: &[Read], q: &Query, but: &HashSet<(String, String)>) -> Vec<(String, Card, Vec<String>)> {
    let words = q.text_words();
    if words.is_empty() {
        return Vec::new();
    }
    let families: Vec<(&String, Vec<&str>)> = words.iter().map(|w| (w, family(w))).collect();
    let mut out = Vec::new();
    for (bid, c, md) in pool.iter().filter(|(b, c, _)| !but.contains(&(b.clone(), text(c, "id").to_string()))) {
        if let Some(mut by) = answers(c, md, &families) {
            let mut told = HashSet::new();
            by.retain(|w| told.insert(w.clone()));
            out.push((bid.clone(), c.clone(), by));
        }
    }
    out
}

pub struct Ask<'a> {
    pub query: &'a str,
    pub board: Option<&'a str>,
    pub deep: bool,
    pub page: usize,
    pub json: bool,
}

/// Returns the answer of `devboard search`. In JSON: every card found, boards in id order and cards in board order, as [{board, card}], with `found` when deep (see `search_deep`), then the ones found by related words (see `related`), with those words in `related`. In text: `PAGE` cards a page, those with the words themselves first and then those with related ones (see `related`), each part the most likely first (see `rank`) and, among the equally likely, those in progress before the final and done ones (see `turn`) and then by priority, 1 first and none last, each with where it was found or, for a query without words, what holds it (see `standing`); then the page line, and how many done cards also match, which the search leaves out, with the id and title of the first `DONE_NAMED` and the command that shows them all, and the related words it covered (see `searched_too`). When nothing is found, the closest cards (see `similar`), or `nothing found` with what else to try.
pub fn run(mut db: Db, a: &Ask) -> Result<String> {
    let q = parse(a.query)?;
    if let Some(b) = a.board {
        let seen = db.only.as_ref().is_none_or(|o| o.iter().any(|x| x == b));
        db.only = Some(if seen { vec![b.to_string()] } else { Vec::new() });
    }
    let find = |q: &Query, pool: &[Read]| -> Result<Vec<(String, Card, Vec<Value>)>> {
        if a.deep { deep(&db, q, pool) } else { Ok(pool.iter().filter(|(b, c, md)| matches(q, b, c, md)).map(|(b, c, _)| (b.clone(), c.clone(), Vec::new())).collect()) }
    };
    let keys = |hits: &[(String, Card, Vec<Value>)]| hits.iter().map(|(b, c, _)| (b.clone(), text(c, "id").to_string())).collect::<HashSet<_>>();
    if a.json {
        let row = |(b, c, f): (String, Card, Vec<Value>)| if a.deep { json!({"board": b, "card": c, "found": f}) } else { json!({"board": b, "card": c}) };
        let pool = candidates(&db, &q.filters())?;
        let mut hits = find(&q, &pool)?;
        let mut more = related(&pool, &q, &keys(&hits));
        finish(&db, hits.iter_mut().map(|(b, c, _)| (b.as_str(), c)))?;
        finish(&db, more.iter_mut().map(|(b, c, _)| (b.as_str(), c)))?;
        let more = more.into_iter().map(|(b, c, by)| json!({"board": b, "card": c, "related": by}));
        let mut out: Vec<Value> = hits.into_iter().map(row).chain(more).collect();
        for x in &mut out {
            x["card"] = crate::store::hands::named_rows(&db, x["board"].as_str(), std::slice::from_ref(&x["card"])).remove(0);
        }
        return Ok(json_out(&Value::Array(out)));
    }
    let words = q.text_words();
    let wide = q.clone().with_done();
    let pool = candidates(&db, &wide.filters())?;
    let exact = find(&wide, &pool)?;
    let more = related(&pool, &wide, &keys(&exact));
    let own = exact.into_iter().map(|(b, c, f)| (b, c, f, words.clone(), false));
    let mut hits: Vec<(String, Card, Vec<Value>, Vec<String>, bool)> = own.chain(more.into_iter().map(|(b, c, by)| (b, c, Vec::new(), by, true))).collect();
    let all = hits.len();
    hits.sort_by_key(|(_, c, _, by, far)| (*far, rank(c, by), turn(c), c.get("priority").and_then(Value::as_i64).unwrap_or(i64::MAX)));
    let mut ended: Vec<String> = Vec::new();
    if !q.wants_done() {
        let names = hits.iter().filter(|(_, c, ..)| state_of(c) == Some("done")).take(DONE_NAMED);
        ended.extend(names.map(|(_, c, ..)| format!("{} · {}", text(c, "id"), crate::cli::today::clip(text(c, "title"), 60))));
        hits.retain(|(_, c, ..)| state_of(c) != Some("done"));
    }
    let done = all - hits.len();
    let at = a.board.map(|b| format!(" --board {}", arg(b))).unwrap_or_default();
    let deep = if a.deep { " --deep" } else { "" };
    let shown = page_of(hits.len(), a.page, PAGE)?;
    let mut texts = Texts { db: &db, open: None };
    let mut s = String::new();
    for (i, (b, c, found, by, far)) in hits[shown.clone()].iter().enumerate() {
        let told = told_by(&db, b, c);
        let hands = Board::open(&db.conn, &db.home, b).ok().and_then(|o| o.hands(&db.conn, text(c, "id")).ok().flatten());
        let why = if words.is_empty() {
            standing(&told)
        } else if *far {
            format!("related, by {}: {}", by.join(", "), place(c, &texts.md(b, text(c, "id")), by, hands.as_ref()))
        } else if a.deep && rank(c, &words) > 2 {
            deep_place(found)
        } else {
            place(c, &texts.md(b, text(c, "id")), &words, hands.as_ref())
        };
        s.push_str(&hit_text(shown.start + i + 1, b, &told, &why));
    }
    s.push_str(&page_line(&shown, hits.len(), a.page, &format!("search {}{deep}{at}", arg(a.query))));
    if done > 0 {
        s.push_str(&format!("done: {}{}\n", ended.join("; "), if done > ended.len() { "; ..." } else { "" }));
        let lead = if hits.is_empty() { "nothing open found; " } else { "" };
        s.push_str(&format!("{lead}{done} done card(s) left out: search {}{deep}{at}\n", arg(&format!("{} is:done", a.query))));
    }
    if !s.is_empty() {
        return Ok(s + &searched_too(&words));
    }
    let (near, close) = similar(&pool, &q);
    if !close.is_empty() {
        let s = close.iter().enumerate().fold("nothing found; similar cards:\n".to_string(), |s, (i, (b, c))| s + &hit_text(i + 1, b, &told_by(&db, b, c), ""));
        return Ok(if near > close.len() { format!("{s}{} less similar left out: search with one of their words\n", near - close.len()) } else { s });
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

    #[test]
    fn related_words_share_a_stem_or_a_meaning() {
        let hit = |w: &str, t: &str| family(&fold(w)).iter().any(|r| begins(&fold(t), r));
        for (w, t) in [("tradução", "traduzido"), ("tradução", "i18n"), ("i18n", "traduções"), ("publicar", "publicação"), ("cards", "card"), ("banco", "db")] {
            assert!(hit(w, t), "{w} {t}");
        }
        for (w, t) in [("card", "cartaz"), ("db", "dbg"), ("mapa", "mapeado")] {
            assert!(!hit(w, t), "{w} {t}");
        }
    }


    #[test]
    fn a_search_says_the_related_words_it_covered() {
        let s = searched_too(&[fold("tradução")]);
        assert!(s.starts_with("also searched: ") && s.contains("i18n*") && !s.contains("traduc*"), "{s}");
        assert_eq!(searched_too(&["zebra".into()]), "");
    }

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
        assert_eq!(place(&c, md, &words("limite de uso"), None), "in checklist: - [ ] Limite de uso por conta");
        assert_eq!(place(&c, md, &words("cresce"), None), "in text: O uso cresce.");
        assert_eq!(place(&c, &format!("{md}\n## Regras\n\nnunca encolhe\n"), &words("encolhe"), None), "in text (Regras): nunca encolhe");
        assert_eq!(place(&c, md, &words("ver"), None), "in next: ver o uso");
        assert_eq!(place(&c, md, &words("central"), None), "in id");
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
