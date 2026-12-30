use crate::error::{BoardError, Result};
use crate::model::derive::checklist;
use crate::model::ids::is_agent_name;
use crate::model::lanes::Lane;
use crate::model::text::{quoted, truthy};
use crate::model::time::{iso, now, now_ts, parse_ts};
use crate::special::{today, userboard};
use crate::store::board::Board;
use crate::store::db::Db;
use crate::store::read::{messages_of, state_of};
use regex::Regex;
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::path::Path;

const DAY: f64 = 86_400.0;
const OLD: f64 = 7.0 * DAY;
const SHOWN: usize = 140;

type Fields = Map<String, Value>;

struct Pending {
    board: String,
    card: Fields,
    evs: Vec<Fields>,
    asks: Vec<Fields>,
    kind: &'static str,
    since: f64,
    by: String,
}

/// Returns the text of field `k` of a card or event, empty when it has none.
fn text<'a>(c: &'a Fields, k: &str) -> &'a str {
    c.get(k).and_then(Value::as_str).unwrap_or("")
}

/// Returns the time of event or message `e` in epoch seconds, 0 when it has none.
fn at(e: &Fields) -> f64 {
    parse_ts(text(e, "ts")).unwrap_or(0.0)
}

/// Returns the [old, new] pair event `e` recorded for card field `k`.
fn change<'a>(e: &'a Fields, k: &str) -> Option<(&'a Value, &'a Value)> {
    let pair = e.get("changes")?.get(k)?.as_array()?;
    Some((pair.first()?, pair.get(1)?))
}

/// Returns whether `by` is a person: `human`, `user`, `user:<name>` or `me`, the name the person signs with behind AnyBoard Cloud.
fn is_person(by: &str, me: Option<&str>) -> bool {
    by == "human" || by == "user" || by.starts_with("user:") || Some(by) == me
}

/// Returns the last event that put the card with the person: it was created for or assigned to `user`, entered a column of `lanes` that stands for final, or got a new next action from someone else.
fn arrival<'a>(evs: &'a [Fields], lanes: &[Lane], me: Option<&str>) -> Option<&'a Fields> {
    let last = |v: &Value| v.as_str().is_some_and(|k| lanes.iter().any(|l| l.key == k && l.status.as_deref() == Some("final")));
    evs.iter().rev().find(|e| {
        change(e, "assignee").is_some_and(|(a, b)| b == "user" && a != "user")
            || change(e, "status").is_some_and(|(a, b)| last(b) && !last(a))
            || (change(e, "next").is_some_and(|(_, b)| !b.is_null()) && !is_person(text(e, "by"), me))
    })
}

/// Returns the due date of card `c` when the person was the last to set it, which is how a card is put off to that day.
fn put_off<'a>(c: &'a Fields, evs: &[Fields], me: Option<&str>) -> Option<&'a str> {
    let due = c.get("due")?.as_str()?;
    let e = evs.iter().rev().find(|e| change(e, "due").is_some())?;
    (crate::store::owner::theirs(e).is_none() && is_person(text(e, "by"), me)).then_some(due)
}

/// Returns who gets card back from the person, by its events: the agent it was assigned to before `user`, else the last agent that wrote on it (`agent:<name>`), else `agent`.
fn back(evs: &[Fields], me: Option<&str>) -> String {
    let before = evs.iter().rev().filter_map(|e| change(e, "assignee")).find(|(_, b)| *b == "user").and_then(|(a, _)| a.as_str()).filter(|a| a.starts_with("agent"));
    if let Some(a) = before {
        return a.to_string();
    }
    let wrote = evs.iter().rev().map(|e| text(e, "by")).find(|b| !is_person(b, me) && *b != "agent" && is_agent_name(b));
    wrote.map_or_else(|| "agent".into(), |a| format!("agent:{a}"))
}

/// Returns every card that waits for the person (see `today::waiting`), with its events, its open questions, what the person has to do (`answer` when a question is open, `test` in a column that stands for final, else `do`) and since when, by whom: the latest of its arrival (see `arrival`), its newest open question and the day it was put off to. A card to do that is put off to a later day is left out.
fn pending(db: &Db, me: Option<&str>) -> Result<(HashMap<String, Board>, Vec<Pending>)> {
    let mut boards: HashMap<String, Board> = HashMap::new();
    let mut out = Vec::new();
    let today: String = now().chars().take(10).collect();
    for (bid, card) in today::waiting(db, None)? {
        if !boards.contains_key(&bid) {
            boards.insert(bid.clone(), Board::open(&db.conn, &db.home, &bid)?);
        }
        let b = &boards[&bid];
        let evs = b.events(&db.conn, text(&card, "id"))?;
        let mut asks = messages_of(&evs);
        asks.retain(|m| text(m, "to") == "user" && m.get("open") == Some(&json!(true)));
        let kind = if !asks.is_empty() { "answer" } else if state_of(&card) == Some("final") { "test" } else { "do" };
        let off = put_off(&card, &evs, me).filter(|_| kind == "do");
        if off.is_some_and(|d| d.get(..10).unwrap_or(d) > today.as_str()) {
            continue;
        }
        let came = arrival(&evs, &b.lanes(), me).or(evs.first());
        let (mut since, by) = came.map_or((parse_ts(text(&card, "updated")).unwrap_or(0.0), String::new()), |e| (at(e), text(e, "by").to_string()));
        since = asks.iter().map(at).chain(off.and_then(|d| parse_ts(d.get(..10).unwrap_or(d)))).fold(since, f64::max);
        out.push(Pending { board: bid, card, evs, asks, kind, since, by });
    }
    Ok((boards, out))
}

/// Returns what every row says about its card: board, board_title, id, title, next when it has one, and parent, the title of the card it is under.
fn base(db: &Db, b: &Board, c: &Fields) -> Value {
    let mut r = json!({"board": b.id, "board_title": b.notice_title(), "id": text(c, "id"), "title": text(c, "title")});
    if truthy(c.get("next")) {
        r["next"] = c["next"].clone();
    }
    if let Ok((p, _, _)) = b.read_card(&db.conn, text(c, "parent")) {
        r["parent"] = json!(text(&p, "title"));
    }
    r
}

/// Returns the question `m` as a row over `r` (see `base`): n, text, by, ts, stopped (its asker said nothing that holds meanwhile and has no active claim on any board, `working` being the agents that do), and options, suggest and meanwhile when it has them.
fn question(mut r: Value, m: &Fields, working: &HashSet<String>) -> Value {
    for k in ["n", "text", "by", "ts", "options", "suggest", "meanwhile"] {
        if let Some(v) = m.get(k).filter(|v| !v.is_null()) {
            r[k] = v.clone();
        }
    }
    r["stopped"] = json!(!truthy(m.get("meanwhile")) && !working.contains(text(m, "by")));
    r
}

/// Returns the names of the agents with an active claim on a board the person sees.
fn working(db: &Db) -> Result<HashSet<String>> {
    let mut out = HashSet::new();
    for b in userboard::sources(db)? {
        out.extend(crate::store::claims::active(&db.conn, &b.id)?.into_values().flatten().map(|c| c.agent));
    }
    Ok(out)
}

/// Returns what waits for the person for 7 days at most: {answer, test, do, stopped, old}. `answer` has a row per open question (see `question`), those of stopped agents first and then the oldest first; `test` and `do` a row per card, newest first, with since, by, back (see `back`) and left, how many checklist items are open; `stopped` is how many agents stopped to wait for an answer, and `old` how many cards wait for longer (see `cleanup`). `me` is the name the person signs with behind AnyBoard Cloud.
pub fn gather(db: &Db, me: Option<&str>) -> Result<Value> {
    let (boards, all) = pending(db, me)?;
    let working = working(db)?;
    let limit = now_ts() - OLD;
    let (mut answer, mut test, mut todo, mut old) = (Vec::new(), Vec::new(), Vec::new(), 0);
    for p in &all {
        if p.since < limit {
            old += 1;
            continue;
        }
        let r = base(db, &boards[&p.board], &p.card);
        if p.kind == "answer" {
            answer.extend(p.asks.iter().map(|m| (at(m), question(r.clone(), m, &working))));
            continue;
        }
        let mut r = r;
        r["since"] = json!(iso(p.since));
        r["by"] = json!(p.by);
        r["back"] = json!(back(&p.evs, me));
        if let Some([total, done]) = p.card.get("checklist").and_then(Value::as_array).map(Vec::as_slice) {
            r["left"] = json!(total.as_i64().unwrap_or(0) - done.as_i64().unwrap_or(0));
        }
        if p.kind == "test" { &mut test } else { &mut todo }.push((p.since, r));
    }
    let stopped: HashSet<&str> = answer.iter().filter(|(_, r)| r["stopped"] == true).filter_map(|(_, r)| r["by"].as_str()).collect();
    let stopped = stopped.len();
    answer.sort_by(|a, b| (b.1["stopped"] == true).cmp(&(a.1["stopped"] == true)).then(a.0.total_cmp(&b.0)));
    for l in [&mut test, &mut todo] {
        l.sort_by(|a, b| b.0.total_cmp(&a.0));
    }
    let rows = |l: Vec<(f64, Value)>| l.into_iter().map(|x| x.1).collect::<Vec<_>>();
    Ok(json!({"answer": rows(answer), "test": rows(test), "do": rows(todo), "stopped": stopped, "old": old}))
}

/// Returns the version `x.y.z` written in `s`, as numbers.
fn version(s: &str) -> Option<[u64; 3]> {
    let c = Regex::new(r"\bv?(\d+)\.(\d+)\.(\d+)\b").ok()?.captures(s)?;
    let n = |i: usize| c[i].parse().ok();
    Some([n(1)?, n(2)?, n(3)?])
}

/// Returns whether title `s` asks for a version to go out: it has a word such as ok, release, version, publish, install or ship, in English or Portuguese.
fn asks_release(s: &str) -> bool {
    Regex::new(r"(?i)\b(ok\b|release|vers[aã]o|version|public|publish|lan[cç]a|instal|ship|launch|subir)").is_ok_and(|r| r.is_match(s))
}

/// Returns the versions tagged in the first repository folder of board `b` that has any, none when Git or the folder is missing.
fn tags(b: &Board) -> Vec<[u64; 3]> {
    let repos = b.meta.get("repos").and_then(Value::as_array).cloned().unwrap_or_default();
    repos.iter().filter_map(Value::as_str).map(|r| tags_in(&crate::model::paths::expand_user(r))).find(|t| !t.is_empty()).unwrap_or_default()
}

/// Returns the versions of the `x.y.z` and `vx.y.z` tags of the repository in `dir`.
fn tags_in(dir: &Path) -> Vec<[u64; 3]> {
    if !dir.is_dir() {
        return Vec::new();
    }
    let mut c = std::process::Command::new("git");
    c.arg("-C").arg(dir).args(["tag", "--list"]).stdin(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    let Ok(o) = c.output() else { return Vec::new() };
    String::from_utf8_lossy(&o.stdout).lines().filter(|l| l.trim_start_matches('v').bytes().all(|b| b.is_ascii_digit() || b == b'.')).filter_map(version).collect()
}

/// Returns why card `p` of board `b` can be archived, proven by the history, as (group, reason): its parent card is done (`parent`, with `up`, the title of that card, given only when it is), every item of the list of a card to do is ticked (`ticked`, with n), or the version its title asks to release was tagged and a later one too (`released`, with version and latest, from `tags`), all in `solved`; or nobody touched it since it was created and it has no list, text, next action, message or file (`blank`), in `idle`. None when nothing proves it.
fn proof(db: &Db, b: &Board, p: &Pending, up: Option<&str>, tags: &[[u64; 3]]) -> Option<(&'static str, Value)> {
    let c = &p.card;
    if let Some(up) = up {
        return Some(("solved", json!({"why": "parent", "up": up})));
    }
    let count: Vec<i64> = c.get("checklist").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_i64).collect();
    if let [total, done] = count[..] {
        if p.kind == "do" && total > 0 && total == done {
            return Some(("solved", json!({"why": "ticked", "n": total})));
        }
    }
    let show = |v: [u64; 3]| format!("{}.{}.{}", v[0], v[1], v[2]);
    let title = text(c, "title");
    if let (Some(v), Some(top)) = (version(title).filter(|v| asks_release(title) && tags.contains(v)), tags.iter().max().copied()) {
        if top > v {
            return Some(("solved", json!({"why": "released", "version": show(v), "latest": show(top)})));
        }
    }
    let md = String::from_utf8_lossy(&b.read_md(&db.conn, text(c, "id"))).into_owned();
    let bare = md.lines().all(|l| l.trim().is_empty() || l.trim_start().starts_with('#'));
    let alone = p.evs.iter().all(|e| matches!(text(e, "kind"), "create" | "claim" | "release"));
    let empty = !["next", "children", "files_count"].iter().any(|k| truthy(c.get(*k)));
    (bare && alone && empty).then(|| ("idle", json!({"why": "blank"})))
}

/// Returns the cards that wait for the person for more than 7 days, as {solved, idle, open}, the oldest first in each: `solved` and `idle` have a reason the history proves (see `proof`), `open` has none and says instead what is known of the card: its open questions (`asks`, with n), that it is ready to be tested (`test`), its next action (`next`) or that nothing changed (`silent`). Each row has the fields of `base`, since, why with the fields of its reason, and etag. With `git` false the tags of the repositories are not read.
pub fn cleanup(db: &Db, me: Option<&str>, git: bool) -> Result<Value> {
    let (boards, mut all) = pending(db, me)?;
    let limit = now_ts() - OLD;
    all.retain(|p| p.since < limit);
    all.sort_by(|a, b| a.since.total_cmp(&b.since));
    let mut known: HashMap<String, Vec<[u64; 3]>> = HashMap::new();
    let mut parents: HashMap<(String, String), Option<String>> = HashMap::new();
    let mut out = json!({"solved": [], "idle": [], "open": []});
    for p in &all {
        let b = &boards[&p.board];
        let title = text(&p.card, "title");
        if git && version(title).is_some() && asks_release(title) && !known.contains_key(&p.board) {
            known.insert(p.board.clone(), tags(b));
        }
        let parent = text(&p.card, "parent").to_string();
        let up = (!parent.is_empty()).then(|| {
            parents.entry((p.board.clone(), parent)).or_insert_with_key(|(_, id)| b.view(&db.conn, id).ok().filter(|u| state_of(u) == Some("done")).map(|u| text(&u, "title").to_string()))
        });
        let (group, why) = proof(db, b, p, up.and_then(|u| u.as_deref()), known.get(&p.board).map_or(&[], Vec::as_slice)).unwrap_or_else(|| {
            let why = match p.kind {
                "answer" => json!({"why": "asks", "n": p.asks.len()}),
                "test" => json!({"why": "test"}),
                _ if truthy(p.card.get("next")) => json!({"why": "next"}),
                _ => json!({"why": "silent"}),
            };
            ("open", why)
        });
        let mut r = base(db, b, &p.card);
        r["since"] = json!(iso(p.since));
        if let (Some(r), Value::Object(w)) = (r.as_object_mut(), why) {
            r.extend(w);
        }
        if let Some(l) = out[group].as_array_mut() {
            l.push(r);
        }
    }
    Ok(out)
}

/// Returns whether `line` names the reference `r` whole: nothing that could belong to a longer id comes right before it, and no digit right after.
fn names(line: &str, r: &str) -> bool {
    line.match_indices(r).any(|(i, _)| {
        let before = line[..i].chars().next_back();
        let after = line[i + r.len()..].chars().next();
        !before.is_some_and(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | ':' | '/')) && !after.is_some_and(|c| c.is_ascii_digit())
    })
}

/// Returns line `l` of a card text without its list mark, checkbox and heading marks, cut to `SHOWN` characters with an ellipsis.
fn words(l: &str) -> String {
    let t = l.trim();
    let t = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")).unwrap_or(t).trim_start_matches('#').trim();
    let t = ["[ ]", "[x]", "[X]"].iter().find_map(|m| t.strip_prefix(m)).unwrap_or(t).trim();
    if t.chars().count() <= SHOWN {
        return t.to_string();
    }
    t.chars().take(SHOWN).collect::<String>().trim_end().to_string() + "…"
}

/// Returns the lines of card text `md` that name one of `refs`, as (checklist item number or 0, section, words): an item is one entry, and the other lines of a `## ` section are one entry each.
fn cited(md: &str, refs: &[&str]) -> Vec<(usize, String, String)> {
    let (mut item, mut section, mut out) = (0, String::new(), Vec::new());
    for l in md.lines() {
        if let Some(h) = l.strip_prefix("## ") {
            section = h.trim().to_string();
        }
        let is_item = !checklist(l).is_empty();
        item += usize::from(is_item);
        if refs.iter().any(|r| names(l, r)) {
            out.push((if is_item { item } else { 0 }, section.clone(), words(l)));
        }
    }
    out
}

/// Returns the lines (see `words`) of a card whose text is `md` now as they stood at time `t`, by its events `evs`: those of the text the first later `text` event replaced, without the items added or reworded since.
fn lines_at(md: &str, evs: &[Fields], t: f64) -> HashSet<String> {
    let after = || evs.iter().filter(|e| at(e) > t);
    let was = after().find(|e| text(e, "kind") == "text").map_or(md, |e| text(e, "was"));
    let mut out: HashSet<String> = was.lines().map(words).collect();
    for e in after().filter(|e| text(e, "kind") == "items") {
        for i in e.get("items").and_then(Value::as_array).into_iter().flatten().chain(e.get("text").and_then(|p| p.get(1))) {
            out.remove(&words(i.as_str().unwrap_or("")));
        }
    }
    out
}

/// Returns where question `n` of card `cid` of board `b` is cited, as `<card>#<n>` in a text of the same board or `<board>:<card>#<n>` in a text of any board the person sees: rows {board, board_title, id, title, item (the number of the checklist item) or section, text, lines, old}, one per item and one per section, `lines` being how many lines of the section cite it and `old` whether the line was already there at time `t`, when the current answer came. Archived cards are left out.
fn citations(db: &Db, b: &Board, cid: &str, n: i64, t: f64) -> Result<Vec<Value>> {
    let short = format!("{cid}#{n}");
    let full = format!("{}:{short}", b.id);
    let mut out: Vec<Value> = Vec::new();
    for s in userboard::sources(db)? {
        let refs: Vec<&str> = if s.id == b.id { vec![&full, &short] } else { vec![&full] };
        for id in s.card_ids(&db.conn)? {
            let md = String::from_utf8_lossy(&s.read_md(&db.conn, &id)).into_owned();
            let found = if md.contains(&short) { cited(&md, &refs) } else { Vec::new() };
            let Some(card) = (!found.is_empty()).then(|| s.read_card(&db.conn, &id)).transpose()?.map(|c| c.0).filter(|c| !truthy(c.get("archived"))) else { continue };
            let before = lines_at(&md, &s.events(&db.conn, &id)?, t);
            let first = out.len();
            for (item, section, line) in found {
                let old = before.contains(&line);
                if let Some(r) = out[first..].iter_mut().find(|r| item == 0 && r.get("item").is_none() && r["section"] == section.as_str() && r["old"] == old) {
                    r["lines"] = json!(r["lines"].as_i64().unwrap_or(1) + 1);
                    continue;
                }
                let mut r = json!({"board": s.id, "board_title": s.notice_title(), "id": id, "title": text(&card, "title"), "text": line, "lines": 1, "old": old});
                if item > 0 { r["item"] = json!(item) } else { r["section"] = json!(section) }
                out.push(r);
            }
        }
    }
    Ok(out)
}

/// Returns the decision question `n` of card `cid` led to: the fields of `question`, now (the person's last answer, {text, ts}, null while there is none), old (the answers it replaced, newest first, each {text, ts, until}) and cites (see `citations`). Fails with `question <n> not found on card <repr>` when the card has no such message to the person.
pub fn decision(db: &Db, b: &Board, cid: &str, n: i64, me: Option<&str>) -> Result<Value> {
    let (card, _, _) = b.read_card(&db.conn, cid)?;
    let evs = b.events(&db.conn, cid)?;
    let asked = evs.iter().any(|e| text(e, "kind") == "message" && text(e, "to") == "user" && e.get("n").and_then(Value::as_i64) == Some(n));
    let found = messages_of(&evs).into_iter().find(|m| m.get("n").and_then(Value::as_i64) == Some(n)).filter(|_| asked);
    let m = found.ok_or_else(|| BoardError::NotFound(format!("question {n} not found on card {}", quoted(cid))))?;
    let said: Vec<Fields> = m.get("replies").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_object).filter(|r| crate::store::owner::theirs(r).is_none() && is_person(text(r, "by"), me)).cloned().collect();
    let mut out = question(base(db, b, &card), &m, &working(db)?);
    let now = said.last();
    out["now"] = now.map_or(Value::Null, |r| json!({"text": text(r, "text"), "ts": text(r, "ts")}));
    out["old"] = said.windows(2).rev().map(|w| json!({"text": text(&w[0], "text"), "ts": text(&w[0], "ts"), "until": text(&w[1], "ts")})).collect();
    out["cites"] = json!(citations(db, b, cid, n, now.map_or(f64::MAX, at))?);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(v: Value) -> Fields {
        v.as_object().cloned().unwrap_or_default()
    }

    #[test]
    fn the_card_goes_back_to_who_had_it() {
        let evs = [ev(json!({"by": "agent-b", "kind": "note"})), ev(json!({"by": "human", "changes": {"assignee": ["agent:claude", "user"]}}))];
        assert_eq!(back(&evs, None), "agent:claude");
        assert_eq!(back(&evs[..1], None), "agent:agent-b");
        assert_eq!(back(&[ev(json!({"by": "ana"}))], Some("ana")), "agent");
    }

    #[test]
    fn an_agent_with_something_that_holds_meanwhile_did_not_stop() {
        let stopped = |m: Value, working: &[&str]| question(json!({}), &ev(m), &working.iter().map(|w| w.to_string()).collect())["stopped"].clone();
        assert_eq!(stopped(json!({"by": "a", "text": "Azul?"}), &[]), true);
        assert_eq!(stopped(json!({"by": "a", "text": "Azul?", "meanwhile": ""}), &[]), true);
        assert_eq!(stopped(json!({"by": "a", "text": "Azul?", "meanwhile": "sigo com azul"}), &[]), false);
        assert_eq!(stopped(json!({"by": "a", "text": "Azul?"}), &["a"]), false);
    }

    #[test]
    fn it_waits_since_it_came_to_the_person() {
        let lanes = crate::model::lanes::lanes(&Map::new());
        let evs = [
            ev(json!({"n": 1, "by": "claude", "changes": {"assignee": [null, "user"]}})),
            ev(json!({"n": 2, "by": "claude", "changes": {"status": ["doing", "final"]}})),
            ev(json!({"n": 3, "by": "human", "changes": {"next": [null, "ver"]}})),
            ev(json!({"n": 4, "by": "claude", "kind": "note"})),
        ];
        assert_eq!(arrival(&evs, &lanes, None).map(|e| e["n"].clone()), Some(json!(2)));
        assert_eq!(arrival(&evs[2..], &lanes, None), None);
    }

    #[test]
    fn only_a_day_the_person_set_puts_a_card_off() {
        let card = ev(json!({"due": "2026-12-28"}));
        let set = |by: &str| ev(json!({"by": by, "changes": {"due": [null, "2026-12-28"]}}));
        assert_eq!(put_off(&card, &[set("claude"), set("human")], None), Some("2026-12-28"));
        assert_eq!(put_off(&card, &[set("human"), set("claude")], None), None);
    }

    #[test]
    fn a_title_that_asks_for_a_version_is_told_from_one_that_names_it() {
        assert!(asks_release("Ok para publicar a 1.11.0") && asks_release("Release v2.0.1"));
        assert!(!asks_release("Erro visto na 1.11.0"));
        assert_eq!(version("Ok para a v1.11.0?"), Some([1, 11, 0]));
        assert_eq!(version("Fase 1.2"), None);
    }

    #[test]
    fn a_citation_names_the_question_whole() {
        assert!(names("ver 12#3.", "12#3") && names("(casa:12#3)", "casa:12#3"));
        assert!(!names("ver 12#30", "12#3") && !names("ver 212#3", "12#3") && !names("ver loja:12#3", "12#3"));
    }

    #[test]
    fn a_citation_says_its_item_or_section() {
        let md = "- [ ] um\n- [x] seguir a#1\n## Regra\npela a#1 fica\ne a#1 também\n";
        let got = cited(md, &["a#1"]);
        assert_eq!(got[0], (2, String::new(), "seguir a#1".into()));
        assert_eq!(got[1], (0, "Regra".into(), "pela a#1 fica".into()));
        assert_eq!(got.len(), 3);
    }

    #[test]
    fn a_line_written_after_the_decision_is_not_behind() {
        let ts = |h: u8| format!("2026-12-25T{h:02}:00:00-03:00");
        let evs = [ev(json!({"ts": ts(9), "kind": "text", "was": "- [ ] antiga a#1"})), ev(json!({"ts": ts(10), "kind": "items", "items": ["nova a#1"]}))];
        let t = parse_ts(&ts(8)).unwrap();
        let before = lines_at("- [ ] antiga a#1\n- [ ] nova a#1", &evs, t);
        assert!(before.contains("antiga a#1") && !before.contains("nova a#1"));
        let before = lines_at("- [ ] antiga a#1\n- [ ] nova a#1", &evs[1..], t);
        assert!(before.contains("antiga a#1") && !before.contains("nova a#1"));
    }
}
