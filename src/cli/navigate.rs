use crate::cli::args::{Cmd, Common, TimeCmd};
use crate::cli::context::{focus, held_as, Focus, OwnCard};
use crate::cli::fmt::json_out;
use crate::cli::hook::cli_invocation;
use crate::error::{BoardError, Result};
use crate::model::derive::COLUMNS;
use crate::model::ids::assignee_for;
use crate::model::lanes;
use crate::model::text::{plain, quoted, truthy};
use crate::query::fold;
use crate::special::{open, AnyBoard};
use crate::store::board::{Board, USER_BOARD};
use crate::store::db::{sql_err, Db};
use crate::store::hands::{named_rows, signed_rows};
use crate::store::home::{archived, pick, resolve};
use crate::store::read::{agents_on, state_of};
use serde_json::{json, Map, Value};
use std::ops::Range;
use std::path::Path;

const PAGE: usize = 20;

const FEW: usize = 5;

const MINE: usize = 10;

/// Returns `s` as one argument of a command line: as is when it has only letters, digits and `-_.:/@`, else in double quotes, or, when it has a character the shell reads inside those (a double quote, `$`, a backquote, a backslash or `!`), in single quotes, with its own single quotes as `'\''`.
pub fn arg(s: &str) -> String {
    if !s.is_empty() && s.chars().all(|c| c.is_alphanumeric() || "-_.:/@".contains(c)) {
        s.to_string()
    } else if s.contains(['"', '$', '`', '\\', '!']) {
        format!("'{}'", s.replace('\'', r"'\''"))
    } else {
        format!("\"{s}\"")
    }
}

/// Returns the positions of page `page` (from 1) of `total` rows, `size` a page; no rows make one empty page. Fails with `page <n> does not exist: <total> result(s) make <pages> page(s)` past the last one.
pub fn page_of(total: usize, page: usize, size: usize) -> Result<Range<usize>> {
    let pages = total.div_ceil(size).max(1);
    if page == 0 || page > pages {
        return Err(BoardError::Usage(format!("page {page} does not exist: {total} result(s) make {pages} page(s)")));
    }
    let from = (page - 1) * size;
    Ok(from..(from + size).min(total))
}

/// Returns the line that ends a page: `<shown> of <total>`, the shown rows as `<first>-<last>` after page 1, then ` · more: <cmd> --page <next>` when rows follow; empty when the page holds every row.
pub fn page_line(shown: &Range<usize>, total: usize, page: usize, cmd: &str) -> String {
    if shown.len() == total {
        return String::new();
    }
    let rows = if shown.start == 0 { shown.end.to_string() } else { format!("{}-{}", shown.start + 1, shown.end) };
    let more = if shown.end < total { format!(" · more: {cmd} --page {}", page + 1) } else { String::new() };
    format!("{rows} of {total}{more}\n")
}

/// Returns a field of a card as text, empty when missing or null.
fn get(c: &Value, k: &str) -> String {
    c.get(k).filter(|v| !v.is_null()).map(plain).unwrap_or_default()
}

/// Returns a card's progress as `<n>%`, or `—` when it has none.
fn percent(c: &Value) -> String {
    c.get("progress").and_then(Value::as_i64).map_or_else(|| "—".into(), |p| format!("{p}%"))
}

/// Returns the agents on card `c` joined by commas, or None when nobody is.
fn with(c: &Value) -> Option<String> {
    c.as_object().map(|c| agents_on(c).join(", ")).filter(|a| !a.is_empty())
}

/// Returns one line per card, ids and progress aligned: `  <id>  <progress>  <title>`, then ` · <column>` when it is not `column`, ` · blocked`, ` · waiting`, ` · candidate` for one that waits for the person's approval and ` · with <agents>` for a claimed card.
fn rows(cards: &[Value], column: &str) -> String {
    let width = cards.iter().map(|c| get(c, "id").chars().count()).max().unwrap_or(0);
    let mut s = String::new();
    for c in cards {
        s.push_str(&format!("  {:<width$}  {:>4}  {}", get(c, "id"), percent(c), get(c, "title")));
        if get(c, "column") != column {
            s.push_str(&format!(" · {}", get(c, "column")));
        }
        for k in ["blocked", "waiting", "candidate"] {
            if truthy(c.get(k)) {
                s.push_str(&format!(" · {k}"));
            }
        }
        if let Some(a) = with(c) {
            s.push_str(&format!(" · with {a}"));
        }
        s.push('\n');
    }
    s
}

pub struct Listing<'a> {
    pub what: &'a str,
    pub column: bool,
    pub card: bool,
    pub page: usize,
    pub json: bool,
    pub board: Option<&'a str>,
}

/// Returns the column of a board that `what` names: its key, else its title (case and accents aside), else a base status that columns stand for; None when nothing matches.
fn column_named(meta: &Map<String, Value>, what: &str) -> Option<String> {
    let keys = lanes::keys(meta);
    if keys.iter().any(|k| k == what) {
        return Some(what.to_string());
    }
    let titled = lanes::lanes(meta).into_iter().find(|l| keys.contains(&l.key) && l.title.as_deref().is_some_and(|t| fold(t) == fold(what)));
    titled.map(|l| l.key).or_else(|| COLUMNS.contains(&what).then(|| what.to_string()))
}

/// Returns the text of one page of a list: `<head> · <summary>`, the rows (see `rows`) and the page line; `cmd` is the command that lists it.
fn list_text(db: &Db, board: &str, head: &str, cards: &[Value], column: &str, page: usize, cmd: &str) -> Result<String> {
    let shown = page_of(cards.len(), page, PAGE)?;
    Ok(format!("{head}\n{}{}", rows(&signed_rows(db, Some(board), &cards[shown.clone()]), column), page_line(&shown, cards.len(), page, cmd)))
}

/// Returns how many of `cards` have each value `of` gives them, the most first, as `<value> <n>` joined by ` · `; past `most` values the rest are summed as `other <n>`.
fn tally(cards: &[Value], most: usize, of: impl Fn(&Value) -> String) -> String {
    let mut found: Vec<(String, usize)> = Vec::new();
    for c in cards {
        let v = of(c);
        match found.iter_mut().find(|f| fold(&f.0) == fold(&v)) {
            Some(f) => f.1 += 1,
            None => found.push((v, 1)),
        }
    }
    found.sort_by_key(|f| std::cmp::Reverse(f.1));
    let rest: usize = found.iter().skip(most).map(|f| f.1).sum();
    found.truncate(most);
    if rest > 0 {
        found.push(("other".into(), rest));
    }
    found.iter().map(|(v, n)| format!("{v} {n}")).collect::<Vec<_>>().join(" · ")
}

/// Returns the group a card's situation counts in: its first words, up to a `:`, `;`, `,`, `(`, a dash between spaces or a full stop, cut to 40 characters; `commit` for one that starts with a commit, and `no situation` for none.
fn situation(c: &Value) -> String {
    let s = get(c, "situation");
    let mut end = s.find([':', ';', ',', '(', '\n']).unwrap_or(s.len());
    for mark in [". ", " - ", " – ", " — "] {
        end = end.min(s.find(mark).unwrap_or(end));
    }
    let first = s[..end].trim().trim_end_matches('.');
    if first.is_empty() {
        return "no situation".into();
    }
    if fold(first).split_whitespace().next() == Some("commit") { "commit".into() } else { crate::cli::context::clip(first, 40) }
}

/// Returns the last note an agent or a person left among a card's events, on its own or with a release, as `<time> <who>: <note>` cut to 160 characters; None when there is none.
fn last_note(events: Vec<Map<String, Value>>) -> Option<String> {
    let get = |e: &Map<String, Value>, k: &str| e.get(k).map(plain).unwrap_or_default();
    let events = crate::store::read::with_fixes(events);
    let e = events.iter().rev().find(|e| matches!(get(e, "kind").as_str(), "note" | "release") && !e.contains_key("auto") && !matches!(get(e, "note").trim(), "" | "session ended"))?;
    Some(crate::cli::context::clip(&format!("{} {}: {}", crate::model::time::short_time(&get(e, "ts")), crate::store::owner::signed(e, "by"), get(e, "note")), 160))
}

/// Returns the cards of a column or the subcards of a card of board `b`, `PAGE` a page. A column (its key or title) also lists the cards of other columns that stand for the same status, like `summary --column`; a card lists its own subcards, not the ones under them, after how many are in each column and in each situation, with the last note of each. JSON has every card, whatever the page: {board, column, cards} or {board, card: {id, title}, cards}. Fails when the name is both a column and a card, saying how to choose, and with `<name> is not a column or a card of board <id>; columns: ...` when it is neither.
pub fn list(db: &Db, b: &AnyBoard, l: &Listing) -> Result<String> {
    let meta = b.meta(db);
    let column = if l.card { None } else { column_named(&meta, l.what) };
    let card = if l.column {
        None
    } else {
        match b.detail(db, l.what, 1) {
            Ok(d) => Some(Value::Object(d)),
            Err(BoardError::NotFound(_) | BoardError::Usage(_)) => None,
            Err(e) => return Err(e),
        }
    };
    let at = l.board.map(|x| format!(" --board {}", arg(x))).unwrap_or_default();
    let name = arg(l.what);
    match (column, card) {
        (Some(_), Some(_)) => Err(BoardError::Usage(format!(
            "{} is a column and a card of board {}; choose one:\n  the column  list {name} --column{at}\n  the card    list {name} --card{at}",
            quoted(l.what),
            quoted(&b.id())
        ))),
        (Some(key), None) => {
            let mut cards = b.cards_with(db, l.json)?;
            cards.retain(|c| c.get("column").and_then(Value::as_str) == Some(key.as_str()) || state_of(c) == Some(key.as_str()));
            let cards: Vec<Value> = cards.into_iter().map(Value::Object).collect();
            if l.json {
                return Ok(json_out(&json!({"board": b.id(), "column": key, "cards": named_rows(db, Some(&b.id()), &cards)})));
            }
            let title = lanes::lanes(&meta).into_iter().find(|x| x.key == key).and_then(|x| x.title).map(|t| format!(" · {t}")).unwrap_or_default();
            let flag = if l.column { " --column" } else { "" };
            list_text(db, &b.id(), &format!("{key}{title} · {} card(s)", cards.len()), &cards, &key, l.page, &format!("list {name}{flag}{at}"))
        }
        (None, Some(d)) => {
            let kids: Vec<Value> = d["subtasks"].as_array().into_iter().flatten().filter(|k| k["depth"] == 0).cloned().collect();
            if l.json {
                return Ok(json_out(&json!({"board": b.id(), "card": {"id": d["id"], "title": d["title"]}, "cards": named_rows(db, Some(&b.id()), &kids)})));
            }
            if kids.is_empty() {
                return Ok(format!("{} · {} · no subcards (show {name}{at} has the card)\n", get(&d, "id"), get(&d, "title")));
            }
            let done = d["children"].get(1).and_then(Value::as_i64).unwrap_or(0);
            let flag = if l.card { " --card" } else { "" };
            let views: Vec<Value> = b.cards_with(db, false)?.into_iter().map(Value::Object).collect();
            let d = signed_rows(db, Some(&b.id()), &[d]).remove(0);
            let kids: Vec<Value> = kids.into_iter().map(|k| views.iter().find(|v| v["id"] == k["id"]).cloned().unwrap_or(k)).collect();
            let shown = page_of(kids.len(), l.page, PAGE)?;
            let mut s = format!("{} · {} · {} subcard(s), {done} done\n", get(&d, "id"), get(&d, "title"), kids.len());
            s.push_str(&format!("  columns: {}\n  situations: {}\n", tally(&kids, usize::MAX, |k| get(k, "column")), tally(&kids, 6, situation)));
            let own = b.writable().ok();
            for (row, k) in rows(&signed_rows(db, Some(&b.id()), &kids[shown.clone()]), "").lines().zip(&kids[shown.clone()]) {
                s.push_str(&format!("{row}\n"));
                if let Some(note) = own.map(|o| o.events(&db.conn, &get(k, "id"))).transpose()?.and_then(last_note) {
                    s.push_str(&format!("      {note}\n"));
                }
            }
            Ok(s + &page_line(&shown, kids.len(), l.page, &format!("list {name}{flag}{at}")))
        }
        (None, None) => Err(BoardError::NotFound(format!("{} is not a column or a card of board {}; columns: {}", quoted(l.what), quoted(&b.id()), lanes::keys(&meta).join(", ")))),
    }
}

/// Returns the line of card `c` in the overview of a board: `  <id> · <title>` (70 characters at most), then what it has of: progress above 0, `P1` or `P2`, `for the user`, `with <agent>`, `blocked`, `waiting`, `behind` and `+<kids> under it`.
fn glance(c: &Value, kids: usize) -> String {
    let title = get(c, "title");
    let cut: String = title.chars().take(70).collect();
    let mut s = format!("  {} · {}{}", get(c, "id"), cut.trim_end(), if title.chars().count() > 70 { "…" } else { "" });
    let mut add = |x: String| s.push_str(&format!(" · {x}"));
    if let Some(p) = c.get("progress").and_then(Value::as_i64).filter(|p| *p > 0) {
        add(format!("{p}%"));
    }
    if let Some(p) = c.get("priority").and_then(Value::as_i64).filter(|p| (1..=2).contains(p)) {
        add(format!("P{p}"));
    }
    if get(c, "assignee") == "user" || truthy(c.get("requests_open")) {
        add("for the user".into());
    }
    if let Some(a) = with(c) {
        add(format!("with {a}"));
    }
    for (k, name) in [("blocked", "blocked"), ("waiting", "waiting"), ("stale", "behind")] {
        if truthy(c.get(k)) {
            add(name.into());
        }
    }
    if kids > 0 {
        add(format!("+{kids} under it"));
    }
    s + "\n"
}

const GLANCE: usize = 4000;

/// Returns board `b` as a person sees it, what `devboard list` prints without a name: a line with its title and id, then each column in order as `<title> [<key>] · <cards>` with its cards (see `glance`) in board order. A card whose parent is in the same column is only counted on the top-most card above it there; dividers and archived cards are left out; a done column has only its count and the command that lists it. Every column shows the same number of cards at most, as many as fit in `GLANCE` characters, and says how many it left out and the command that lists them. With `json`, {board, title, columns: [{key, title, status, later, cards}]} with every card in full. `at` is the board as the command named it.
pub fn overview(db: &Db, b: &AnyBoard, json: bool, at: Option<&str>) -> Result<String> {
    let meta = b.meta(db);
    let keys = lanes::keys(&meta);
    let columns: Vec<lanes::Lane> = lanes::lanes(&meta).into_iter().filter(|l| keys.contains(&l.key)).collect();
    let cards: Vec<Value> = b.cards_with(db, json)?.into_iter().map(Value::Object).collect();
    let cards = if json { named_rows(db, Some(&b.id()), &cards) } else { signed_rows(db, Some(&b.id()), &cards) };
    let title = |l: &lanes::Lane| l.title.clone().unwrap_or_else(|| l.key.clone());
    let of = |l: &lanes::Lane| cards.iter().filter(|c| get(c, "column") == l.key).collect::<Vec<_>>();
    if json {
        let cols: Vec<Value> = columns.iter().map(|l| json!({"key": l.key, "title": title(l), "status": l.status, "later": l.later, "cards": of(l)})).collect();
        return Ok(json_out(&json!({"board": b.id(), "title": meta.get("title"), "columns": cols})));
    }
    let at = at.map(|x| format!(" --board {}", arg(x))).unwrap_or_default();
    let parts: Vec<(String, String, Vec<String>, Vec<usize>)> = columns
        .iter()
        .map(|l| {
            let mine: Vec<&Value> = of(l).into_iter().filter(|c| get(c, "kind") != "divider").collect();
            let head = format!("{} [{}] · {}{}", title(l), l.key, mine.len(), if l.later { " · ideas for later" } else { "" });
            if l.status.as_deref() == Some("done") {
                let see = if mine.is_empty() { String::new() } else { format!(": list {}{at}", arg(&l.key)) };
                return (head + &see, l.key.clone(), Vec::new(), Vec::new());
            }
            let up: std::collections::HashMap<String, String> = mine.iter().map(|c| (get(c, "id"), get(c, "parent"))).collect();
            let root = |id: String| {
                let mut top = id;
                for _ in 0..up.len() {
                    match up.get(&top).filter(|p| up.contains_key(*p)) {
                        Some(p) => top = p.clone(),
                        None => break,
                    }
                }
                top
            };
            let tops: Vec<String> = mine.iter().map(|c| root(get(c, "id"))).collect();
            let (mut lines, mut sizes) = (Vec::new(), Vec::new());
            for c in &mine {
                let size = tops.iter().filter(|t| **t == get(c, "id")).count();
                if size > 0 {
                    lines.push(glance(c, size - 1));
                    sizes.push(size);
                }
            }
            (head, l.key.clone(), lines, sizes)
        })
        .collect();
    let build = |per: usize| {
        let mut s = format!("{} [{}]\n", get(&Value::Object(meta.clone()), "title"), b.id());
        for (head, key, lines, sizes) in &parts {
            s.push_str(&format!("{head}\n{}", lines.iter().take(per).cloned().collect::<String>()));
            if lines.len() > per {
                s.push_str(&format!("  +{} more: list {}{at}\n", sizes[per..].iter().sum::<usize>(), arg(key)));
            }
        }
        s
    };
    Ok((2..=30).rev().map(build).find(|s| s.chars().count() <= GLANCE).unwrap_or_else(|| build(1)))
}

/// Returns the line of a card near another one: `glance`, then its column, a priority `glance` leaves out and its due date.
fn near(c: &Value) -> String {
    let mut s = format!("{} · {}", glance(c, 0).trim_end(), get(c, "column"));
    if let Some(p) = c.get("priority").and_then(Value::as_i64).filter(|p| *p > 2) {
        s.push_str(&format!(" · P{p}"));
    }
    if truthy(c.get("due")) {
        s.push_str(&format!(" · due {}", get(c, "due")));
    }
    s + "\n"
}

const NEAR: usize = 8;

/// Returns what is around card `cid` of `b`, titles and basic facts only, what `where <card>` prints: the card, its parent, its own subcards, its related cards of any board, the other cards of its column and how many cards each column has, each card in one line (see `near`), at most `NEAR` a group with the open ones first, how many stayed out and the command that lists them, and at the end the command that reads the whole card. With `json`, {board, card, parent, subcards, related, column: [cards], columns: [{key, title, cards}]} without cuts.
pub fn surroundings(db: &Db, b: &AnyBoard, cid: &str, json: bool) -> Result<String> {
    let d = Value::Object(b.detail(db, cid, 1)?);
    let (id, meta) = (get(&d, "id"), b.meta(db));
    let cards: Vec<Value> = b.cards_with(db, false)?.into_iter().map(Value::Object).filter(|c| get(c, "kind") != "divider").collect();
    let done = |c: &Value| c.as_object().and_then(state_of) == Some("done");
    let pick = |f: &dyn Fn(&Value) -> bool| {
        let (mut open, closed): (Vec<Value>, Vec<Value>) = cards.iter().filter(|c| f(c)).cloned().partition(|c| !done(c));
        open.extend(closed);
        open
    };
    let parent = pick(&|c| truthy(d.get("parent")) && get(c, "id") == get(&d, "parent"));
    let kids = pick(&|c| get(c, "parent") == id);
    let beside = pick(&|c| get(c, "column") == get(&d, "column") && get(c, "id") != id && get(c, "parent") != id);
    let related: Vec<Value> = d["related_cards"].as_array().into_iter().flatten().filter(|r| truthy(r.get("title"))).map(|r| {
        let mut c = Board::open(&db.conn, &db.home, &get(r, "board")).and_then(|o| o.view(&db.conn, &get(r, "id"))).map(Value::Object).unwrap_or_else(|_| r.clone());
        c["id"] = json!(format!("{}:{}", get(r, "board"), get(r, "id")));
        c
    }).collect();
    let keys = lanes::keys(&meta);
    let columns: Vec<(String, String, usize)> = lanes::lanes(&meta).into_iter().filter(|l| keys.contains(&l.key)).map(|l| {
        let n = cards.iter().filter(|c| get(c, "column") == l.key).count();
        (l.title.unwrap_or_else(|| l.key.clone()), l.key, n)
    }).collect();
    if json {
        let cols: Vec<Value> = columns.iter().map(|(title, key, n)| json!({"key": key, "title": title, "cards": n})).collect();
        let named = |rows: Vec<Value>| named_rows(db, Some(&b.id()), &rows);
        return Ok(json_out(&json!({"board": b.id(), "card": d, "parent": named(parent.into_iter().take(1).collect()).first(), "subcards": named(kids), "related": named(related), "column": named(beside), "columns": cols})));
    }
    let at = format!(" --board {}", arg(&b.id()));
    let bid = b.id();
    let near = |c: &Value| near(&signed_rows(db, Some(&bid), std::slice::from_ref(c))[0]);
    let mut s = near(&d).trim_start().to_string();
    let column = get(&d, "column");
    for (name, list, all) in [("parent", &parent, id.as_str()), ("subcards", &kids, id.as_str()), ("related", &related, id.as_str()), ("same column", &beside, column.as_str())] {
        if list.is_empty() {
            continue;
        }
        s.push_str(&format!("{name}{}:\n", if name == "parent" { String::new() } else { format!(" ({})", list.len()) }));
        s.extend(list.iter().take(NEAR).map(near));
        if list.len() > NEAR {
            let see = if name == "related" { format!("show {}", arg(all)) } else { format!("list {}", arg(all)) };
            s.push_str(&format!("  +{} more: {see}{at}\n", list.len() - NEAR));
        }
    }
    let counts: Vec<String> = columns.iter().map(|(title, _, n)| format!("{title} {n}")).collect();
    Ok(s + &format!("columns: {} (all their cards: list{at})\nwhole card: show {}{at}\n", counts.join(" · "), arg(&id)))
}

/// Returns a card of the session as `where` answers it: {board, id, title, column, progress, priority, next, handoff: how many characters its handoff text has (see `handoff::size`), as: the name that holds it when it is not `agent`, else null, item: its first open checklist item as {n, text} or null, parent: {id, title, handoff: how many characters its text has} or null, siblings: the cards beside it, under the same parent}.
fn around(db: &Db, card: &OwnCard, agent: Option<&str>) -> Result<Value> {
    let v = Value::Object(card.view.clone());
    let short = |c: &Value| json!({"id": c["id"], "title": c["title"], "column": c["column"], "progress": c["progress"]});
    let mut out = short(&v);
    out["board"] = json!(card.board);
    out["handoff"] = json!(card.handoff);
    out["as"] = json!(card.names.first().filter(|_| agent.is_some_and(|me| !card.names.iter().any(|n| n == me))));
    out["next"] = v.get("next").cloned().unwrap_or(Value::Null);
    out["priority"] = v.get("priority").cloned().unwrap_or(Value::Null);
    out["item"] = card.items.first().map_or(Value::Null, |(n, t)| json!({"n": n, "text": t}));
    out["parent"] = Value::Null;
    out["siblings"] = json!([]);
    if let Some(p) = v.get("parent").and_then(Value::as_str).filter(|p| !p.is_empty()) {
        let cards = Board::open(&db.conn, &db.home, &card.board)?.cards_with(&db.conn, false)?;
        let title = cards.iter().find(|c| c.get("id").and_then(Value::as_str) == Some(p)).and_then(|c| c.get("title").cloned());
        let (_, md, _) = Board::open(&db.conn, &db.home, &card.board)?.read_card(&db.conn, p).unwrap_or_default();
        let template = Board::open(&db.conn, &db.home, &card.board)?.render_template(title.as_ref().and_then(Value::as_str).unwrap_or(""));
        out["parent"] = json!({"id": p, "title": title, "handoff": crate::cli::handoff::size(&md, &template)});
        let beside = cards.into_iter().filter(|c| c.get("parent").and_then(Value::as_str) == Some(p) && c.get("id") != v.get("id"));
        out["siblings"] = beside.map(|c| short(&Value::Object(c))).collect();
    }
    Ok(out)
}

/// Returns the cards of a regular board that agent `agent` in folder `cwd` can take now, as {id, title, column, progress}, the most urgent priority first: cards in a todo column that is not for later, neither blocked, waiting, claimed, asking the person nor without their approval (see `Board::mark_candidates`), and for nobody or for this agent (see `assignee_for`). Other boards have none.
fn free(db: &Db, b: &AnyBoard, cwd: &Path, agent: Option<&str>) -> Result<Vec<Value>> {
    let AnyBoard::Board(b) = b else { return Ok(Vec::new()) };
    let later: Vec<String> = b.lanes().into_iter().filter(|l| l.later).map(|l| l.key).collect();
    let mut cards = b.cards_with(&db.conn, false)?;
    cards.retain(|c| {
        let who = c.get("assignee").and_then(Value::as_str).filter(|a| !a.is_empty());
        state_of(c) == Some("todo")
            && !["kind", "blocked", "waiting", "claimed_by", "requests_open", "candidate"].iter().any(|k| truthy(c.get(*k)))
            && !c.get("column").and_then(Value::as_str).is_some_and(|k| later.iter().any(|l| l == k))
            && (who.is_none() || assignee_for(who, cwd, agent))
    });
    cards.sort_by_key(|c| c.get("priority").and_then(Value::as_i64).filter(|p| *p > 0).unwrap_or(i64::MAX));
    Ok(cards.iter().map(|c| json!({"id": c.get("id"), "title": c.get("title"), "column": c.get("column"), "progress": c.get("progress")})).collect())
}

/// Returns where session `session` stands, as {board: {id, title}, held, cards, free}: all the cards it holds (see `focus` and `around`), those claimed by its agent `agent` first and then those it claimed with another name, only those of `board` when given; with `named`, the cards `agent` holds in any session instead (see `held_as`); without a card, the board (`board`, else the one the session last wrote on, else the one of folder `cwd`) and the cards free to take on it (see `free`). A reader limited to some boards (`db.only`) has no session or folder here, so it always gets the board view. Fails like `pick` when there is no board.
pub fn gather(db: &Db, session: &str, board: Option<&str>, cwd: &Path, agent: Option<&str>, named: bool) -> Result<Value> {
    let mut f = match agent.filter(|_| named) {
        _ if db.only.is_some() => Focus::default(),
        Some(a) => held_as(db, a)?,
        None => focus(db, session, usize::MAX)?,
    };
    if let Some(b) = board {
        f.cards.retain(|c| c.board == b);
    }
    let mine = |c: &OwnCard| c.names.iter().any(|n| Some(n.as_str()) == agent);
    f.cards.sort_by_key(|c| !mine(c));
    let head = |b: &AnyBoard| json!({"id": b.id(), "title": b.meta(db).get("title")});
    if let Some(first) = f.cards.first() {
        let cards = f.cards.iter().map(|c| around(db, c, agent)).collect::<Result<Vec<_>>>()?;
        return Ok(json!({"board": head(&open(db, &first.board)?), "held": f.held, "cards": cards, "free": []}));
    }
    let b = match (board, f.boards.first()) {
        (None, Some(b)) => open(db, &b.id)?,
        _ => pick(Some(db), board, cwd)?,
    };
    Ok(json!({"board": head(&b), "held": false, "cards": [], "free": free(db, &b, cwd, agent)?}))
}

/// Returns the line with the next step of a card from `around`: its `next`, else its first open checklist item, nothing when it has neither.
fn next_line(c: &Value) -> String {
    if truthy(c.get("next")) {
        return format!("Next {}\n", get(c, "next"));
    }
    if c["item"].is_object() { format!("Next, the first open item: #{} {}\n", c["item"]["n"], get(&c["item"], "text")) } else { String::new() }
}

/// Returns the line of `where` with the command that reads the handoff text of a card from `around`, `at` being the `--board` part; empty for a card without one.
fn handoff_line(c: &Value, at: &str) -> String {
    let n = c["handoff"].as_u64().unwrap_or(0);
    if n == 0 { String::new() } else { format!("  its handoff text {}{at} ({n} characters of context, read it whole)\n", arg(&get(c, "id"))) }
}

/// Returns the line of `where` with the command that reads the parent of a card from `around` and every open card under it, when that parent has a handoff text; empty otherwise. `at` is the `--board` part.
fn package_line(c: &Value, at: &str) -> String {
    if c["parent"]["handoff"].as_u64().unwrap_or(0) == 0 { String::new() } else { format!("  the package  text {} --tree{at}  (its handoff and every open card, one read)\n", arg(&get(&c["parent"], "id"))) }
}

/// Returns how a card from `around` that was claimed with another name of the session is told: ` · as <name> · to free it: release <card> --as <name>` with the `--board` part `at`; empty for a card of the current name.
fn other_name(c: &Value, at: &str) -> String {
    let name = get(c, "as");
    if name.is_empty() { String::new() } else { format!(" · as {name} · to free it: release {} --as {}{at}", arg(&get(c, "id")), arg(&name)) }
}

/// Returns the cards of a session that has several, from `around`, and the first of them: how many they are, then one group per board and parent, its line with how many other cards are beside them and the command that lists those, and one line per card with its title, column, progress, priority and other name (see `other_name`). The cards of the current name come before those claimed with another one, in groups of their own. Cards go by priority inside a group (1 first, none last) and groups by their first card, ties in the order given. At most `MINE` cards are shown, then how many are left and the command that has them all. `at` gives the `--board` part of a command.
fn several<'a>(cards: &'a [Value], at: &dyn Fn(&str) -> String) -> (String, &'a Value) {
    let urgency = |c: &Value| c["priority"].as_i64().filter(|p| *p > 0).unwrap_or(i64::MAX);
    let mut mine: Vec<&Value> = cards.iter().collect();
    mine.sort_by_key(|c| (c["as"].is_string(), urgency(c)));
    let front = |c: &Value| (get(c, "board"), get(&c["parent"], "id"), c["as"].is_string());
    let mut fronts: Vec<((String, String, bool), Vec<&Value>)> = Vec::new();
    for c in mine {
        match fronts.iter_mut().find(|f| f.0 == front(c)) {
            Some(f) => f.1.push(c),
            None => fronts.push((front(c), vec![c])),
        }
    }
    let whose = if cards.iter().any(|c| c["as"].is_string()) { "this session" } else { "yours" };
    let mut s = format!("{} cards of {whose}\n", cards.len());
    let mut room = MINE;
    for ((bid, parent, _), group) in &fronts {
        if room == 0 {
            break;
        }
        s.push_str(&format!("Board {bid}"));
        if !parent.is_empty() {
            s.push_str(&format!(" · in {parent} · {}", get(&group[0]["parent"], "title")));
            let others = (group[0]["siblings"].as_array().map_or(0, Vec::len) + 1).saturating_sub(cards.iter().filter(|c| get(c, "board") == *bid && get(&c["parent"], "id") == *parent).count());
            if others > 0 {
                s.push_str(&format!(" · +{others} beside: list {}{}", arg(parent), at(bid)));
            }
        }
        s.push('\n');
        for c in group.iter().take(room) {
            let priority = c["priority"].as_i64().filter(|p| *p > 0).map(|p| format!(" · P{p}")).unwrap_or_default();
            s.push_str(&format!("  {} · {} · {} {}{priority}{}\n", get(c, "id"), get(c, "title"), get(c, "column"), percent(c), other_name(c, &at(bid))));
        }
        room -= group.len().min(room);
    }
    if cards.len() > MINE {
        s.push_str(&format!("  +{} more: where --json\n", cards.len() - MINE));
    }
    (s, fronts[0].1[0])
}

/// Returns the text of `where` from what `gather` returned. With one card: its board, title, column, progress, parent, up to `FEW` siblings, next step (see `next_line`) and the commands to go on. With several: the list of `several`, then the next step and the commands of the first one. Without a card, the board, up to `FEW` free cards and the commands. What is left out is counted with the command that shows it. `here` is the board commands find on their own, the others get `--board`; `cli` is how to run devboard.
pub fn where_text(w: &Value, here: Option<&str>, cli: &str) -> String {
    let at = |b: &str| if here == Some(b) { String::new() } else { format!(" --board {}", arg(b)) };
    let cards = w["cards"].as_array().map(Vec::as_slice).unwrap_or_default();
    if cards.len() > 1 {
        let (list, c) = several(cards, &at);
        let (id, parent, at) = (get(c, "id"), get(&c["parent"], "id"), at(&get(c, "board")));
        let up = if parent.is_empty() { String::new() } else { format!("  its parent  show {}{at}\n{}", arg(&parent), package_line(c, &at)) };
        return format!("{list}\nCard {id} · {}\n{}Go to ({cli} ...)\n{}  the card    show {}{at}\n{up}  the column  list {}{at}\n", get(c, "title"), next_line(c), handoff_line(c, &at), arg(&id), arg(&get(c, "column")));
    }
    let mut s = String::new();
    if let Some(c) = cards.first() {
        let (bid, id) = (get(c, "board"), get(c, "id"));
        let (at, column) = (at(&bid), get(c, "column"));
        let lead = if w["held"] == true { "Card" } else { "Last card (not held now)" };
        s.push_str(&format!("Board {bid}\n{lead} {id} · {} · {column} {}{}\n", get(c, "title"), percent(c), other_name(c, &at)));
        let mut go = format!("{}  the card    show {}{at}\n", handoff_line(c, &at), arg(&id));
        let parent = get(&c["parent"], "id");
        if !parent.is_empty() {
            s.push_str(&format!("In {parent} · {}\n", get(&c["parent"], "title")));
            go.push_str(&format!("  its parent  show {}{at}\n{}", arg(&parent), package_line(c, &at)));
            let beside: Vec<String> = c["siblings"].as_array().into_iter().flatten().map(|x| get(x, "id")).collect();
            if !beside.is_empty() {
                let more = if beside.len() > FEW { format!(" · +{} more: list {}{at}", beside.len() - FEW, arg(&parent)) } else { String::new() };
                s.push_str(&format!("Beside {}{more}\n", beside.iter().take(FEW).cloned().collect::<Vec<_>>().join(", ")));
            }
        }
        s.push_str(&next_line(c));
        s.push_str(&format!("Go to ({cli} ...)\n{go}  the column  list {}{at}\n", arg(&column)));
    }
    if !s.is_empty() {
        return s;
    }
    let bid = get(&w["board"], "id");
    let at = at(&bid);
    let free = w["free"].as_array().map(Vec::as_slice).unwrap_or_default();
    s.push_str(&format!("Board {bid} · {}\nNo card of yours\n", get(&w["board"], "title")));
    if free.is_empty() {
        s.push_str("Nothing free to take\n");
    } else {
        s.push_str(&format!("Free to take ({})\n{}", free.len(), rows(&free[..free.len().min(FEW)], "todo")));
        if free.len() > FEW {
            s.push_str(&format!("  +{} more: list todo{at}\n", free.len() - FEW));
        }
    }
    s + &format!("Go to ({cli} ...)\n  how it is   today --board {}\n  a card      show <card>{at}\n  your notes  text <card> --section \"Decisions\" --add \"...\"{at}  (as you work, on the card)\n  the column  list doing{at}\n  the board   list{at}\n", arg(&bid))
}

/// Runs `devboard where` (see `gather`) for the agent `as_`, else the session and agent of the environment, and returns what it prints: the text, with what the parent holds (see `screen::above`) and where to write on the card when there is only one (see `handoff::hint`), or every card with `json`.
pub fn whereabouts(db: &Db, board: Option<&str>, cwd: &Path, json: bool, as_: Option<&str>) -> Result<String> {
    let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    let w = gather(db, &env("DEVBOARD_SESSION").unwrap_or_default(), board, cwd, as_.or(env("DEVBOARD_AGENT").as_deref()), as_.is_some())?;
    let mut w = w;
    let bid = get(&w["board"], "id");
    if json {
        for k in ["cards", "free"] {
            w[k] = Value::Array(named_rows(db, Some(&bid), w[k].as_array().map(Vec::as_slice).unwrap_or_default()));
        }
        return Ok(json_out(&w));
    }
    for k in ["cards", "free"] {
        let mut list = signed_rows(db, Some(&bid), w[k].as_array().map(Vec::as_slice).unwrap_or_default());
        for c in list.iter_mut().filter(|c| c["parent"].is_object()) {
            c["parent"] = signed_rows(db, c["board"].as_str(), std::slice::from_ref(&c["parent"])).remove(0);
        }
        w[k] = Value::Array(list);
    }
    let here = if db.only.is_some() { None } else { resolve(Some(db), cwd)? };
    let hint = match w["cards"].as_array().map(Vec::as_slice) {
        Some([c]) => {
            let (b, id) = (Board::open(&db.conn, &db.home, &get(c, "board"))?, get(c, "id"));
            crate::cli::screen::above(db, &b, &id) + &crate::cli::handoff::hint(db, &b, &id, false)
        }
        _ => String::new(),
    };
    Ok(where_text(&w, here.as_deref(), &cli_invocation()) + &hint)
}

pub struct Asked {
    pub verb: &'static str,
    pub card: String,
    pub board: Option<String>,
    pub read: bool,
    pub json: bool,
    pub fixed: bool,
}

/// Returns the card a command reads or writes, or None for a command that names no existing card.
pub fn asked(cmd: &Cmd) -> Option<Asked> {
    let make = |verb: &'static str, c: &Common, card: &str, read: bool| {
        Some(Asked { verb, card: card.to_string(), board: c.board.clone().filter(|b| !b.is_empty()), read, json: c.json, fixed: false })
    };
    match cmd {
        Cmd::Show { c, at, .. } => make("show", c, at.last()?, true),
        Cmd::Files { c, card } => make("files", c, card, true),
        Cmd::Where { c, card: Some(card), .. } => make("where", c, card, true),
        Cmd::List { c, what: Some(what), column: false, .. } => make("list", c, what, true),
        Cmd::Brief { c, card: Some(card), set, replace, .. } => make("brief", c, card, set.is_none() && replace.is_none()),
        Cmd::Text { c, card, set, add, replace, summary, move_to, .. } => make("text", c, card, move_to.is_none() && set.is_none() && add.is_none() && replace.is_none() && summary.as_deref().is_none_or(str::is_empty)),
        Cmd::Set { c, card, .. } => make("set", c, card, false),
        Cmd::Item { c, card, .. } => make("item", c, card, false),
        Cmd::Note { c, card, .. } => make("note", c, card, false),
        Cmd::Check { c, card, .. } => make("check", c, card, false),
        Cmd::Move { c, at, under: None, to: None, .. } if at.len() == 2 => make("move", c, &at[0], false),
        Cmd::Advance { c, card } => make("advance", c, card, false),
        Cmd::Approve { c, card, .. } => make("approve", c, card, false),
        Cmd::Diverge { c, card, .. } => make("diverge", c, card, false),
        Cmd::Verify { c, card, .. } => make("verify", c, card, false),
        Cmd::Claim { c, card, .. } => make("claim", c, card, false),
        Cmd::Time { what: TimeCmd::Add { c, card, .. } } => make("time add", c, card, false),
        Cmd::Release { c, card, .. } => make("release", c, card, false),
        Cmd::Finish { c, card: Some(card), .. } => make("finish", c, card, false),
        Cmd::Ask { c, card, .. } => make("ask", c, card, false),
        Cmd::Reply { c, card, .. } => make("reply", c, card, false),
        Cmd::Reword { c, card, .. } => make("reword", c, card, false),
        Cmd::Attach { c, card, .. } => make("attach", c, card, false),
        Cmd::Detach { c, card, .. } => make("detach", c, card, false),
        Cmd::Relate { c, card, .. } => make("relate", c, card, false),
        Cmd::Unrelate { c, card, .. } => make("unrelate", c, card, false),
        Cmd::Archive { c, card: Some(card), .. } => make("archive --card", c, card, false),
        Cmd::Restore { c, card: Some(card), .. } => make("restore --card", c, card, false),
        _ => None,
    }
}

/// Returns (board, card view) of every card with id `cid` on the regular boards other than `current`, in board order, archived boards and those outside `db.only` left out.
fn others(db: &Db, cid: &str, current: Option<&str>) -> Result<Vec<(String, Value)>> {
    let hidden = archived(Some(db))?;
    let mut st = db.conn.prepare_cached("SELECT board FROM cards WHERE id = ?1 ORDER BY board").map_err(sql_err)?;
    let ids: Vec<String> = st.query_map([cid], |r| r.get(0)).map_err(sql_err)?.flatten().collect();
    let seen = |b: &String| Some(b.as_str()) != current && b != USER_BOARD && !hidden.contains(b) && db.only.as_ref().is_none_or(|o| o.contains(b));
    let view = |b: String| Board::open(&db.conn, &db.home, &b).and_then(|x| x.view(&db.conn, cid)).ok().map(|v| (b, Value::Object(v)));
    Ok(ids.into_iter().filter(seen).filter_map(view).collect())
}

/// Returns the lines that say on which boards a card is, each with its title, column, progress and the command to run there, at most `FEW` of them, the rest counted.
fn options(a: &Asked, found: &[(String, Value)]) -> String {
    let lead = match (a.read, found.len()) {
        (true, 1) => "it is on another board:".to_string(),
        (true, n) => format!("it is on {n} other boards; choose one:"),
        (false, 1) => "nothing was written; it is on another board:".to_string(),
        (false, n) => format!("nothing was written; it is on {n} other boards, choose one:"),
    };
    let rest = if a.read { "" } else { " ..." };
    let mut s = lead;
    for (b, v) in found.iter().take(FEW) {
        s.push_str(&format!("\n  {b} · {} · {} {} → {} {}{rest} --board {}", get(v, "title"), get(v, "column"), percent(v), a.verb, arg(&a.card), arg(b)));
    }
    if found.len() > FEW {
        s.push_str(&format!("\n  +{} more: search {}", found.len() - FEW, arg(&a.card)));
    }
    s
}

/// Decides what follows when a command on a card failed with `e`. The card must be missing from its regular board, or the folder must have no board, and other boards must have a card with that id; else the answer is `e` itself. A command in text without `--board` whose card is on one other board returns that board, to run there; a write only when the id has a letter, since a plain number names a different card on many boards, and never when it is `fixed` to its board. Every other case fails telling the boards that have the card and the command for each (see `options`).
pub fn elsewhere(db: &Db, cwd: &Path, a: &Asked, e: BoardError) -> Result<String> {
    let current = match &a.board {
        Some(b) => Some(b.clone()),
        None => resolve(Some(db), cwd)?,
    };
    let lost = current.is_none() && matches!(e, BoardError::Usage(_));
    let missing = matches!(e, BoardError::NotFound(_))
        && current.as_deref().is_some_and(|b| matches!(open(db, b), Ok(AnyBoard::Board(x)) if x.read_card(&db.conn, &a.card).is_err()));
    if !lost && !missing {
        return Err(e);
    }
    let found = others(db, &a.card, current.as_deref())?;
    match found.as_slice() {
        [] => Err(e),
        [(b, _)] if !a.json && a.board.is_none() && (a.read || !a.fixed && a.card.contains(char::is_alphabetic)) => Ok(b.clone()),
        _ => {
            let head = if lost { format!("no board for {}", cwd.display()) } else { e.message() };
            Err(BoardError::NotFound(format!("{head}\n{}", options(a, &found))))
        }
    }
}

/// Moves the board that `show <board> <card>...` names first, one for which `known` is true, to `--board`, leaving the cards in `at`, and returns whether several cards are left; fails with `two boards named: ...` when `--board` names another. Any other command stays as it is.
pub fn board_first(cmd: &mut Cmd, known: impl Fn(&str) -> Result<bool>) -> Result<bool> {
    let Cmd::Show { c, at, .. } = cmd else { return Ok(false) };
    if at.len() < 2 || !known(&at[0])? {
        return Ok(at.len() > 1);
    }
    let board = at.remove(0);
    if let Some(other) = c.board.as_ref().filter(|b| !b.is_empty() && **b != board) {
        return Err(crate::error::BoardError::Usage(format!("two boards named: {board} and --board {other}")));
    }
    c.board = Some(board);
    Ok(at.len() > 1)
}

/// Returns the common options of a command that names a card (see `asked`), or None for any other.
fn common(cmd: &mut Cmd) -> Option<&mut Common> {
    match cmd {
        Cmd::Show { c, .. } | Cmd::Files { c, .. } | Cmd::Where { c, .. } | Cmd::List { c, .. } | Cmd::Brief { c, .. } | Cmd::Text { c, .. } | Cmd::Set { c, .. } | Cmd::Item { c, .. } | Cmd::Note { c, .. } | Cmd::Check { c, .. }
        | Cmd::Move { c, .. } | Cmd::Advance { c, .. } | Cmd::Approve { c, .. } | Cmd::Diverge { c, .. } | Cmd::Verify { c, .. } | Cmd::Claim { c, .. } | Cmd::Time { what: TimeCmd::Add { c, .. } } | Cmd::Release { c, .. }
        | Cmd::Finish { c, .. } | Cmd::Ask { c, .. } | Cmd::Reply { c, .. } | Cmd::Reword { c, .. } | Cmd::Attach { c, .. } | Cmd::Detach { c, .. } | Cmd::Relate { c, .. } | Cmd::Unrelate { c, .. } | Cmd::Archive { c, .. }
        | Cmd::Restore { c, .. } => Some(c),
        _ => None,
    }
}

/// Returns the name that signs the writes of `cmd`: `--by`, else the default one.
pub fn signer(mut cmd: Cmd) -> String {
    common(&mut cmd).and_then(|c| c.by.clone()).unwrap_or_else(crate::cli::args::default_by)
}

/// Turns each card `cmd` names as `<board>:<card>` or `<board>/<card>` into the card alone, on that board: the board becomes `--board`. A `move` whose cards are not all named on one board keeps them as they are: each goes on its own (see `move_many`), and with `--to` or `--under` they are refused, a card without a board being on that of the folder. A command with another `--board` stays as it is, since the cards of For you and the linked ones are named so there.
pub fn addressed(cmd: &mut Cmd) {
    if let Cmd::Move { at, under, to, .. } = &*cmd {
        let cards = &at[..at.len().saturating_sub(usize::from(to.is_none()))];
        let named = |card: &String| crate::special::parse_ref(card).ok().and_then(|r| r.split_once(':').map(|(b, _)| b.to_string()));
        let boards: std::collections::HashSet<Option<String>> = cards.iter().chain(under).map(named).collect();
        if boards.len() > 1 {
            return;
        }
    }
    let (c, cards): (&mut Common, Vec<&mut String>) = match cmd {
        Cmd::Show { c, at, .. } if at.len() == 1 => (c, at.iter_mut().collect()),
        Cmd::Move { c, at, under, .. } => (c, at.iter_mut().chain(under.as_mut()).collect()),
        Cmd::Brief { c, card, .. } | Cmd::Finish { c, card, .. } | Cmd::Where { c, card, .. } | Cmd::History { c, card, .. } | Cmd::Archive { c, card, .. } | Cmd::Restore { c, card, .. } => (c, card.iter_mut().collect()),
        Cmd::List { c, what, column: false, .. } => (c, what.iter_mut().collect()),
        Cmd::Add { c, card, .. } | Cmd::Files { c, card } | Cmd::Text { c, card, .. } | Cmd::Set { c, card, .. } | Cmd::Item { c, card, .. } | Cmd::Note { c, card, .. } | Cmd::Check { c, card, .. }
        | Cmd::Advance { c, card } | Cmd::Approve { c, card, .. } | Cmd::Diverge { c, card, .. } | Cmd::Verify { c, card, .. } | Cmd::Claim { c, card, .. } | Cmd::Time { what: TimeCmd::Add { c, card, .. } } | Cmd::Release { c, card, .. }
        | Cmd::Ask { c, card, .. } | Cmd::Reply { c, card, .. } | Cmd::Reword { c, card, .. } | Cmd::Attach { c, card, .. } | Cmd::Detach { c, card, .. } | Cmd::Relate { c, card, .. } | Cmd::Unrelate { c, card, .. } => (c, vec![card]),
        _ => return,
    };
    for card in cards {
        let Some((board, id)) = crate::special::parse_ref(card).ok().and_then(|r| r.split_once(':').map(|(b, i)| (b.to_string(), i.to_string()))) else { continue };
        if c.board.as_ref().is_none_or(|b| b.is_empty() || *b == board) {
            c.board = Some(board);
            *card = id;
        }
    }
}

/// Points a command on a card to board `board` (see `elsewhere`); any other command stays as it is.
pub fn on_board(cmd: &mut Cmd, board: &str) {
    if let Some(c) = common(cmd) {
        c.board = Some(board.to_string());
    }
}

/// Signs the write `cmd` on the card of `a` with the name this agent session (`DEVBOARD_SESSION`, else `CLAUDE_CODE_SESSION_ID`) holds that card under, when `--by` and `--as` are not given: only where `DEVBOARD_AGENT` is empty or the session's automatic name (`claude-` and its first 8 characters), that name does not hold the card and exactly one other name of the session does. Any other command stays as it is.
pub fn sign(cmd: &mut Cmd, a: &Asked) -> Result<()> {
    let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    let Some(session) = env("DEVBOARD_SESSION").or_else(|| env("CLAUDE_CODE_SESSION_ID")) else { return Ok(()) };
    let own = format!("claude-{}", session.chars().take(8).collect::<String>());
    if env("DEVBOARD_AGENT").is_some_and(|n| n != own) || matches!(cmd, Cmd::Claim { .. }) {
        return Ok(());
    }
    let Some(db) = Db::open_quick(&crate::store::db::home())? else { return Ok(()) };
    let mut st = db.conn.prepare("SELECT DISTINCT agent FROM holds WHERE session = ?1 AND card = ?2 AND until_ts > ?3 AND (?4 IS NULL OR board = ?4)").map_err(sql_err)?;
    let names: Vec<String> = st.query_map(rusqlite::params![session, a.card, crate::model::time::now_ts(), a.board], |r| r.get(0)).map_err(sql_err)?.flatten().collect();
    let [name] = names.as_slice() else { return Ok(()) };
    if let Cmd::Finish { as_, .. } | Cmd::Release { as_, .. } = cmd {
        as_.get_or_insert_with(|| name.clone());
    }
    if let Some(c) = common(cmd) {
        c.by.get_or_insert_with(|| name.clone());
    }
    Ok(())
}

/// Returns the line that says how many of a card's or board's events were left out and the command that shows all, or nothing when none was.
pub fn left_out(n: usize, cmd: &str) -> String {
    if n == 0 { String::new() } else { format!("  {n} event(s) left out: {cmd}\n") }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Returns `n` cards of column doing with ids `c1`, `c2`, ...
    fn cards(n: usize) -> Vec<Value> {
        (1..=n).map(|i| json!({"id": format!("c{i}"), "title": format!("Card {i}"), "column": "doing", "progress": i})).collect()
    }

    #[test]
    fn a_page_says_the_total_and_the_next_command() {
        let t = tempfile::tempdir().unwrap();
        let db = Db::open_rw(t.path()).unwrap();
        let list_text = |head: &str, cards: &[Value], page: usize, cmd: &str| super::list_text(&db, "p", head, cards, "doing", page, cmd);
        let s = list_text("doing · 45 card(s)", &cards(45), 1, "list doing").unwrap();
        assert!(s.starts_with("doing · 45 card(s)\n  c1     1%  Card 1\n"), "{s}");
        assert!(s.ends_with("20 of 45 · more: list doing --page 2\n"), "{s}");
        assert!(list_text("d", &cards(45), 3, "list doing").unwrap().ends_with("41-45 of 45\n"));
        assert!(!list_text("d", &cards(20), 1, "list doing").unwrap().contains(" of "));
        assert_eq!(list_text("d", &cards(3), 2, "x").err().unwrap().message(), "page 2 does not exist: 3 result(s) make 1 page(s)");
        assert_eq!(page_of(0, 1, 20).unwrap(), 0..0);
    }

    #[test]
    fn a_row_tells_what_holds_the_card() {
        let c = json!({"id": "1", "title": "Import", "column": "review", "progress": null, "blocked": "DBA", "claimed_by": {"agent": "claude-a"}});
        assert_eq!(rows(&[c], "doing"), "  1     —  Import · review · blocked · with claude-a\n");
    }

    #[test]
    fn a_column_is_found_by_key_title_or_status() {
        let meta = json!({"lanes": [{"key": "todo"}, {"key": "revisao", "title": "Revisão", "status": "final"}]}).as_object().cloned().unwrap();
        assert_eq!(column_named(&meta, "revisao").as_deref(), Some("revisao"));
        assert_eq!(column_named(&meta, "REVISÃO").as_deref(), Some("revisao"));
        assert_eq!(column_named(&meta, "final").as_deref(), Some("final"));
        assert_eq!(column_named(&meta, "qm-hoje"), None);
    }

    #[test]
    fn where_places_the_card_and_gives_the_commands() {
        let beside: Vec<Value> = cards(7);
        let w = json!({"board": {"id": "a", "title": "A"}, "held": true, "free": [], "cards": [
            {"board": "a", "id": "hoje", "title": "Tela", "column": "doing", "progress": 40, "next": "a página", "parent": {"id": "pai", "title": "Pacote"}, "siblings": beside}]});
        assert_eq!(
            where_text(&w, Some("a"), "devboard"),
            "Board a\nCard hoje · Tela · doing 40%\nIn pai · Pacote\nBeside c1, c2, c3, c4, c5 · +2 more: list pai\nNext a página\nGo to (devboard ...)\n  the card    show hoje\n  its parent  show pai\n  the column  list doing\n"
        );
        assert!(where_text(&w, Some("b"), "devboard").contains("show hoje --board a\n"));
    }

    #[test]
    fn where_suggests_the_first_open_item_when_there_is_no_next_step() {
        let mut w = json!({"board": {"id": "a"}, "held": true, "cards": [{"board": "a", "id": "1", "title": "Tela", "column": "doing", "next": "", "item": {"n": 3, "text": "Medir"}}]});
        assert!(where_text(&w, Some("a"), "devboard").contains("\nNext, the first open item: #3 Medir\n"));
        w["cards"][0]["next"] = json!("a página");
        let s = where_text(&w, Some("a"), "devboard");
        assert!(s.contains("\nNext a página\n") && !s.contains("Medir"), "{s}");
    }

    /// Returns `n` cards under the parent `pai` as `gather` gives them, the last one with priority 1.
    fn held(n: usize) -> Vec<Value> {
        (1..=n)
            .map(|i| json!({"board": "a", "id": format!("c{i}"), "title": format!("Card {i}"), "column": "doing", "progress": i, "priority": if i == n { json!(1) } else { Value::Null }, "next": format!("passo {i}"), "parent": {"id": "pai", "title": "Pacote"}, "siblings": cards(n + 1)}))
            .collect()
    }

    #[test]
    fn where_with_several_cards_lists_them_all_by_front_and_priority() {
        let w = json!({"board": {"id": "a"}, "held": true, "free": [], "cards": held(5)});
        assert_eq!(
            where_text(&w, Some("a"), "devboard"),
            "5 cards of yours\nBoard a · in pai · Pacote · +2 beside: list pai\n  c5 · Card 5 · doing 5% · P1\n  c1 · Card 1 · doing 1%\n  c2 · Card 2 · doing 2%\n  c3 · Card 3 · doing 3%\n  c4 · Card 4 · doing 4%\n\nCard c5 · Card 5\nNext passo 5\nGo to (devboard ...)\n  the card    show c5\n  its parent  show pai\n  the column  list doing\n"
        );
        let mut two = held(2);
        two.push(json!({"board": "b", "id": "x", "title": "Solto", "column": "todo", "priority": 2, "parent": null}));
        let s = where_text(&json!({"held": true, "cards": two}), Some("a"), "devboard");
        assert!(s.contains("  c2 · Card 2 · doing 2% · P1\n  c1 · Card 1 · doing 1%\nBoard b\n  x · Solto · todo "), "{s}");
    }

    #[test]
    fn where_puts_the_cards_of_another_name_last_with_the_command_to_free_them() {
        let mut both = held(3);
        both[2]["as"] = json!("codex-1");
        let s = where_text(&json!({"held": true, "cards": both}), Some("a"), "devboard");
        assert!(s.starts_with("3 cards of this session\nBoard a · in pai · Pacote · +2 beside: list pai\n  c1 · Card 1 · doing 1%\n  c2 · Card 2 · doing 2%\nBoard a · in pai · Pacote · +2 beside: list pai\n  c3 · Card 3 · doing 3% · P1 · as codex-1 · to free it: release c3 --as codex-1\n\nCard c1 "), "{s}");
        let one = where_text(&json!({"held": true, "cards": [both[2]]}), None, "devboard");
        assert!(one.contains("Card c3 · Card 3 · doing 3% · as codex-1 · to free it: release c3 --as codex-1 --board a\n"), "{one}");
    }

    #[test]
    fn where_with_more_than_ten_cards_says_how_many_are_left() {
        let s = where_text(&json!({"held": true, "cards": held(12)}), Some("a"), "devboard");
        assert!(s.contains("  c12 · ") && s.contains("\n  +2 more: where --json\n") && s.matches(" · doing ").count() == 10, "{s}");
    }

    #[test]
    fn where_without_a_card_shows_what_is_free() {
        let mut w = json!({"board": {"id": "a", "title": "A"}, "held": false, "cards": [], "free": cards(7)});
        let s = where_text(&w, Some("a"), "devboard");
        assert!(s.starts_with("Board a · A\nNo card of yours\nFree to take (7)\n") && s.contains("  +2 more: list todo\n"), "{s}");
        w["free"] = json!([]);
        assert!(where_text(&w, None, "devboard").contains("Nothing free to take\n"));
    }

    #[test]
    fn a_write_is_refused_with_the_right_command() {
        let found = vec![("shell".to_string(), json!({"title": "Pacote 2", "column": "doing", "progress": 60}))];
        let mut a = Asked { verb: "note", card: "pacote-2".into(), board: None, read: false, json: false, fixed: true };
        assert_eq!(options(&a, &found), "nothing was written; it is on another board:\n  shell · Pacote 2 · doing 60% → note pacote-2 ... --board shell");
        a.read = true;
        a.verb = "show";
        let many: Vec<_> = (0..7).map(|i| (format!("b{i}"), found[0].1.clone())).collect();
        let s = options(&a, &many);
        assert!(s.starts_with("it is on 7 other boards; choose one:\n  b0 · ") && s.ends_with("\n  +2 more: search pacote-2"), "{s}");
    }

    #[test]
    fn an_argument_is_quoted_only_when_needed() {
        assert_eq!((arg("qm-hoje"), arg("limite de uso"), arg("tag:\"fase 0\"")), ("qm-hoje".into(), "\"limite de uso\"".into(), "'tag:\"fase 0\"'".into()));
    }
}
