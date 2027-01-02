use crate::cli::commands::{board_of, by_of, Ctx};
use crate::cli::args::Common;
use crate::cli::fmt::{line as card_line, out, warn};
use crate::cli::hook::cli_invocation;
use crate::cli::navigate::arg;
use crate::cli::screen::{binds, held, reports};
use crate::error::{BoardError, Result};
use crate::model::derive::{changed_sections, checklist, sections};
use crate::query::fold;
use crate::store::board::Board;
use crate::store::db::Db;
use crate::store::hands::{by_line, credited, Hands};
use crate::store::read::state_of;
use serde_json::{json, Map, Value};
use std::collections::HashSet;
use std::ops::Range;
use std::sync::LazyLock;

const NO_WHY: &str = "no why given";

static WHY: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"\b(?:because|since|reasons?|why|due to|owing to|so that|given that|porque|por que|pois|motivos?|razao|razoes|por causa|por isso|ja que|visto que|dado que|uma vez que|devido)\b").expect("reason pattern"));

static OVER: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"\b(?:replaces|supersedes|overrides|no longer holds|substitui|vale sobre|nao vale mais|em lugar d[aeo]|revoga)\b").expect("replacing pattern"));

/// Returns the bytes of card text `md` under the heading `## <name>`, up to the next `## ` heading or the end; None without that heading. Case and accents of the name do not matter, and headings inside fenced code blocks do not count.
pub fn section(md: &str, name: &str) -> Option<Range<usize>> {
    let name = fold(name.trim_start_matches('#').trim());
    let (mut at, mut fenced, mut start) = (0, false, None);
    for line in md.split_inclusive('\n') {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        } else if let Some(title) = line.strip_prefix("## ").filter(|_| !fenced) {
            if let Some(s) = start {
                return Some(s..at);
            }
            if fold(title.trim()) == name {
                start = Some(at + line.len());
            }
        }
        at += line.len();
    }
    start.map(|s| s..md.len())
}

pub const SUMMARY: usize = 600;

/// Returns whether `name` is the heading of the summary of a card text: `Summary` or `Resumo`, in any case.
pub fn is_summary(name: &str) -> bool {
    matches!(fold(name.trim()).as_str(), "summary" | "resumo")
}

/// Returns the summary of card text `md`, trimmed: the content of its section `Summary` or `Resumo`; None without one or with a blank one.
pub fn summary(md: &str) -> Option<String> {
    sections(md).into_iter().find(|(n, _)| is_summary(n)).map(|(_, body)| body.trim().to_string()).filter(|b| !b.is_empty())
}

/// Returns the sections of card text `md` that hand something over (see `prose`), other than its summary, in order, as (heading, characters).
pub fn parts(md: &str, template: &str) -> Vec<(String, usize)> {
    sections(md).into_iter().filter(|(n, _)| !is_summary(n)).map(|(n, body)| (n.to_string(), size(&body, template))).filter(|p| p.1 > 0).collect()
}

/// Returns how many characters differ between two lines: what is left of the longer one without the beginning and the end both share.
fn apart(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let start = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let end = a[start..].iter().rev().zip(b[start..].iter().rev()).take_while(|(x, y)| x == y).count();
    a.len().max(b.len()) - start - end
}

/// Returns how many characters changed from lines `old` to lines `new`: the lines both have do not count, and the others are compared in order (see `apart`).
fn changed(old: &[String], new: &[String]) -> usize {
    let only = |a: &[String], b: &[String]| a.iter().filter(|l| !b.contains(l)).cloned().collect::<Vec<_>>();
    let (gone, added) = (only(old, new), only(new, old));
    let at = |l: &[String], i: usize| l.get(i).cloned().unwrap_or_default();
    (0..gone.len().max(added.len())).map(|i| apart(&at(&gone, i), &at(&added, i))).sum()
}

/// Returns the heading of the section of `md`, the text of card `cid` of board `bid`, that leaves its summary behind: a section that hands something over (see `prose`) and did not when the summary was last written or, when more than `SUMMARY` characters changed in the sections since then, the one that changed most. None while the summary holds, or when no `text` event tells. Only the last 50 of those events are read.
pub fn newer(db: &Db, bid: &str, cid: &str, md: &str, template: &str) -> Option<String> {
    let mut st = db.conn.prepare("SELECT line FROM events WHERE board = ?1 AND card = ?2 AND kind = 'text' ORDER BY seq").ok()?;
    let mut evs: Vec<Map<String, Value>> = st.query_map([bid, cid], |r| r.get::<_, String>(0)).ok()?.flatten().filter_map(|l| serde_json::from_str(&l).ok()).collect();
    crate::store::diff::unpack(&mut evs);
    let get = |e: &Map<String, Value>, k: &str| e.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
    evs.reverse();
    evs.sort_by_key(|e| std::cmp::Reverse(get(e, "ts")));
    let mut then = None;
    for e in evs.iter().take(50) {
        let (was, md) = (get(e, "was"), e.get("md")?.as_str()?.to_string());
        if changed_sections(&was, &md).iter().any(|n| is_summary(n)) {
            then = Some(md);
            break;
        }
        then = Some(was);
    }
    let then = then?;
    let told = |md: &str| -> Vec<(String, Vec<String>)> { sections(md).into_iter().filter(|(n, _)| !is_summary(n)).map(|(n, body)| (n.to_string(), prose(&body, template))).filter(|s| !s.1.is_empty()).collect() };
    let (old, new) = (told(&then), told(md));
    let find = |list: &[(String, Vec<String>)], name: &str| list.iter().find(|s| fold(&s.0) == fold(name)).map(|s| s.1.clone());
    if let Some((name, _)) = new.iter().find(|s| find(&old, &s.0).is_none()) {
        return Some(name.clone());
    }
    let sizes: Vec<(usize, String)> = old.iter().map(|(n, lines)| (changed(lines, &find(&new, n).unwrap_or_default()), n.clone())).collect();
    let all: usize = sizes.iter().map(|s| s.0).sum();
    sizes.into_iter().max_by_key(|s| s.0).filter(|_| all > SUMMARY).map(|s| s.1)
}

/// Returns the lines of `md` that start with a number and `.` or `)`, trimmed and without that number; those inside fenced code blocks do not count.
fn enumerated(md: &str) -> Vec<String> {
    let mut fenced = false;
    let mut out = Vec::new();
    for line in md.lines().map(str::trim) {
        if line.starts_with("```") {
            fenced = !fenced;
        }
        let rest = line.trim_start_matches(|c: char| c.is_ascii_digit());
        if let Some(text) = rest.strip_prefix(['.', ')']).filter(|t| !fenced && rest.len() < line.len() && t.starts_with(' ')) {
            out.push(text.trim().to_string());
        }
    }
    out
}

/// Returns the line that says how to turn a numbered list into checklist items, when card `cid` of board `bid` has none and the write that took its text from `was` to `now` brought a line of that list; empty otherwise, and for a list of one line.
pub fn unlisted(was: &str, now: &str, cid: &str, bid: &str) -> String {
    let (old, new) = (enumerated(was), enumerated(now));
    if new.len() < 2 || !checklist(now).is_empty() || new.iter().all(|l| old.contains(l)) {
        return String::new();
    }
    let first = crate::cli::context::clip(&new[0], 60).replace('"', "'");
    format!("  {} numbered lines and no checklist: make each one an item, so none is lost: {} item {} \"{first}\" \"...\" --board {}\n", new.len(), cli_invocation(), arg(cid), arg(bid))
}

/// Returns card text `md` with `body` as the whole content of section `name` (see `section`), which is created at the end when there is none; everything else stays as it is.
pub fn with_section(md: &str, name: &str, body: &str) -> String {
    let body = body.trim_matches(['\r', '\n']).trim_end();
    match section(md, name) {
        Some(r) => {
            let rest = &md[r.end..];
            format!("{}\n\n{body}\n{}{rest}", md[..r.start].trim_end(), if rest.is_empty() { "" } else { "\n" })
        }
        None => format!("{}\n\n## {}\n\n{body}\n", md.trim_end(), name.trim_start_matches('#').trim()).trim_start().to_string(),
    }
}

/// Returns the bytes of section `name` of card text `md` (see `section`); fails with `the card has no section <name>; it has: ...` without it.
fn within(md: &str, name: &str) -> Result<Range<usize>> {
    section(md, name).ok_or_else(|| {
        let there: Vec<&str> = md.lines().filter_map(|l| l.strip_prefix("## ")).map(str::trim).collect();
        BoardError::NotFound(format!("the card has no section {name:?}; it has: {}", if there.is_empty() { "none".into() } else { there.join(", ") }))
    })
}

pub struct Row<'a> {
    pub n: usize,
    pub at: Range<usize>,
    pub section: &'a str,
    pub line: &'a str,
}

/// Returns the lines of card text `md`, each with its number in the file (1 for the first), its bytes, the `## ` heading it is under (empty before the first; the heading itself is in its section) and its text; headings inside fenced code blocks do not count.
pub fn rows(md: &str) -> Vec<Row<'_>> {
    let (mut at, mut fenced, mut section) = (0, false, "");
    md.split_inclusive('\n')
        .enumerate()
        .map(|(i, l)| {
            if l.trim_start().starts_with("```") {
                fenced = !fenced;
            } else if let Some(title) = l.strip_prefix("## ").filter(|_| !fenced) {
                section = title.trim();
            }
            at += l.len();
            Row { n: i + 1, at: at - l.len()..at, section, line: l.trim_end() }
        })
        .collect()
}

/// Returns the lines of `md`, only those of section `name` when given, that have every word of `said`, case and accents aside. Fails without that section and for a blank `said`.
fn having<'a>(md: &'a str, name: Option<&str>, said: &str) -> Result<Vec<Row<'a>>> {
    let range = name.map_or(Ok(0..md.len()), |n| within(md, n))?;
    let words: Vec<String> = said.split_whitespace().map(fold).collect();
    if words.is_empty() {
        return Err(BoardError::Usage("say what the line has in it".into()));
    }
    let has = |r: &Row| {
        let line = fold(r.line);
        words.iter().all(|w| line.contains(w.as_str()))
    };
    Ok(rows(md).into_iter().filter(|r| range.contains(&r.at.start) && has(r)).collect())
}

/// Returns `list` on one line, at most 6 lines of the text, each as `<number> [<section>] <line, cut to 80>`.
fn told_rows(list: &[Row]) -> String {
    let one = |r: &Row| format!("{} [{}] {}", r.n, r.section, crate::cli::context::clip(r.line, 80));
    let more = if list.len() > 6 { format!("; +{} more", list.len() - 6) } else { String::new() };
    list.iter().take(6).map(one).collect::<Vec<_>>().join("; ") + &more
}

/// Returns the lines of `md`, inside section `name` when given, that have some word of `said` with 3 letters or more, the ones with the most first.
fn closest<'a>(md: &'a str, name: Option<&str>, said: &str) -> Result<Vec<Row<'a>>> {
    let range = name.map_or(Ok(0..md.len()), |n| within(md, n))?;
    let words: Vec<String> = said.split_whitespace().map(fold).filter(|w| w.chars().count() > 2).collect();
    let score = |r: &Row| words.iter().filter(|w| fold(r.line).contains(w.as_str())).count();
    let mut near: Vec<Row> = rows(md).into_iter().filter(|r| range.contains(&r.at.start) && score(r) > 0).collect();
    near.sort_by_key(|r| std::cmp::Reverse(score(r)));
    Ok(near)
}

/// Returns the error of a line of `md` that nobody finds by `said`, with the closest ones (see `closest`).
fn no_line(md: &str, name: Option<&str>, said: &str) -> BoardError {
    let near = closest(md, name, said).map(|n| told_rows(&n)).unwrap_or_default();
    BoardError::NotFound(format!("no line has {said:?}{}", if near.is_empty() { String::new() } else { format!("; closest: {near}") }))
}

/// Returns card text `md` with `body` as `added` puts it or, with `near`, as lines of its own right after (true) or before (false) the only line that has the text `near.1`, looked for in section `name` when given. Fails with the candidate lines, their number and section, when no line or more than one has it.
pub fn put(md: &str, name: Option<&str>, body: &str, near: Option<(bool, &str)>) -> Result<String> {
    let Some((after, said)) = near else { return added(md, name, body) };
    let body = body.trim_matches(['\r', '\n']).trim_end();
    if body.is_empty() || said.trim().is_empty() {
        return Err(BoardError::Usage("there is nothing to add, or no line named: the text is blank".into()));
    }
    let range = name.map_or(Ok(0..md.len()), |n| within(md, n))?;
    let found: Vec<Row> = rows(md).into_iter().filter(|r| range.contains(&r.at.start) && r.line.contains(said.trim())).collect();
    let r = match found.as_slice() {
        [one] => one,
        [] => return Err(no_line(md, name, said)),
        many => return Err(BoardError::Usage(format!("{} lines have {said:?}, name one with more of its text: {}", many.len(), told_rows(many)))),
    };
    let at = if after { r.at.end } else { r.at.start };
    let gap = if md[..at].is_empty() || md[..at].ends_with('\n') { "" } else { "\n" };
    Ok(format!("{}{gap}{body}\n{}", &md[..at], &md[at..]))
}

/// Returns what kind of row `line` is: 1 for a table row, 2 for a list entry, 3 for a numbered one, 0 for anything else.
fn row(line: &str) -> u8 {
    let l = line.trim_start();
    let rest = l.trim_start_matches(|c: char| c.is_ascii_digit());
    match l {
        _ if l.starts_with('|') => 1,
        _ if ["- ", "* ", "+ "].iter().any(|m| l.starts_with(m)) => 2,
        _ if rest.len() < l.len() && [". ", ") "].iter().any(|m| rest.starts_with(m)) => 3,
        _ => 0,
    }
}

/// Returns whether section content `body` has nothing but list entries that are no checklist items, with what is indented under them; true for an empty one.
fn listed(body: &str) -> bool {
    body.lines().filter(|l| !l.trim().is_empty() && !l.starts_with([' ', '\t'])).all(|l| row(l) == 2 && !l[2..].starts_with('['))
}

/// Returns whether `body` is a single line of plain words: no list entry, table row, heading, quote or code.
fn loose(body: &str) -> bool {
    !body.trim().is_empty() && body.lines().count() == 1 && row(body) == 0 && !body.trim_start().starts_with(['#', '>', '`'])
}

/// Returns card text `md` with `body` after the last line of section `name`, which is created at the end when there is none, or after the last line of the text without a `name`; everything that was there stays. A loose line for a section that is empty or has only list entries, other than the summary, becomes one of them (see `listed`). A list entry goes right under one of the same kind, and a table row under a table row (see `row`); anything else starts a paragraph. Fails when `body` is blank.
pub fn added(md: &str, name: Option<&str>, body: &str) -> Result<String> {
    let body = body.trim_matches(['\r', '\n']).trim_end();
    let there = name.map(|n| section(md, n).map_or("", |r| &md[r]));
    let item = format!("- {}", body.trim_start());
    let body = if name.is_some_and(|n| !is_summary(n)) && there.is_some_and(listed) && loose(body) { item.as_str() } else { body };
    if body.is_empty() {
        return Err(BoardError::Usage("there is nothing to add: the text is blank".into()));
    }
    let at = match name {
        Some(n) => match section(md, n) {
            Some(r) => r.end,
            None => return Ok(with_section(md, n, body)),
        },
        None => md.len(),
    };
    let (before, rest) = (md[..at].trim_end(), &md[at..]);
    let kind = |l: Option<&str>| l.map_or(0, row);
    let last = kind(before.lines().rev().find(|l| !l.trim().is_empty() && !l.starts_with([' ', '\t'])));
    let gap = if before.is_empty() { "" } else if last > 0 && last == kind(body.lines().next()) { "\n" } else { "\n\n" };
    Ok(format!("{before}{gap}{body}\n{}{rest}", if rest.is_empty() { "" } else { "\n" }))
}

/// Returns the lines of card text `md` that hand something over, trimmed: those that are neither blank, a heading, a checklist item nor a line of `template`, the text a card of its board starts with.
pub fn prose(md: &str, template: &str) -> Vec<String> {
    let items: Vec<usize> = checklist(md).into_iter().map(|i| i.0).collect();
    let given: Vec<&str> = template.lines().map(str::trim).collect();
    let told = |(i, line): (usize, &str)| {
        let line = line.trim();
        (!line.is_empty() && !line.starts_with('#') && !items.contains(&i) && !given.contains(&line)).then(|| line.to_string())
    };
    md.split('\n').enumerate().filter_map(told).collect()
}

/// Returns how many characters of card text `md` hand something over (see `prose`).
pub fn size(md: &str, template: &str) -> usize {
    prose(md, template).iter().map(|l| l.chars().count()).sum()
}

/// Returns card text `md` without what nobody wrote: the lines of `template` other than its headings, and each `## ` section left with nothing in it. Fenced code blocks stay as they are, and blank lines at the ends go.
pub fn tidy(md: &str, template: &str) -> String {
    let given: Vec<&str> = template.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).collect();
    let (mut parts, mut fenced) = (vec![String::new()], false);
    for line in md.lines() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        } else if !fenced && given.contains(&line.trim()) {
            continue;
        } else if !fenced && line.starts_with("## ") {
            parts.push(String::new());
        }
        parts.last_mut().expect("a part").push_str(&format!("{line}\n"));
    }
    let kept = parts.iter().enumerate().filter(|(i, p)| *i == 0 || p.lines().skip(1).any(|l| !l.trim().is_empty()));
    kept.map(|(_, p)| p.trim()).filter(|p| !p.is_empty()).collect::<Vec<_>>().join("\n\n")
}

/// Returns card text `md` with the number of each checklist item, the one `check` and `set --item-text` take, before its words: `- [ ] #2 words`.
pub fn numbered(md: &str) -> String {
    let mut rows: Vec<String> = md.split('\n').map(str::to_string).collect();
    for (i, (at, _, _)) in checklist(md).into_iter().enumerate() {
        if let Some(end) = rows[at].find(']') {
            rows[at].insert_str(end + 1, &format!(" #{}", i + 1));
        }
    }
    rows.join("\n")
}

/// Returns what one reads to take up card `cid`, for `text --tree`: the card and then every card under it that is neither done nor archived, depth first, each as its line with column, progress and next step, its brief, its open messages and questions to the person, and its text without what nobody wrote (see `tidy`), with its items numbered (see `numbered`).
fn tree(db: &Db, b: &Board, cid: &str) -> Result<String> {
    let cards = b.cards_with(&db.conn, false)?;
    let get = |c: &Map<String, Value>, k: &str| c.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let said: Vec<Map<String, Value>> = [b.inbox(&db.conn, "user")?, b.inbox(&db.conn, "agent")?].concat();
    let (mut todo, mut met, mut out) = (vec![cid.to_string()], HashSet::new(), Vec::new());
    while let Some(id) = todo.pop() {
        if !met.insert(id.clone()) {
            continue;
        }
        todo.extend(cards.iter().rev().filter(|c| get(c, "parent") == id).map(|c| get(c, "id")));
        let view = match cards.iter().find(|c| get(c, "id") == id) {
            Some(c) => c.clone(),
            None => b.view(&db.conn, &id)?,
        };
        if id != cid && state_of(&view) == Some("done") {
            continue;
        }
        let (_, md, _) = b.read_card(&db.conn, &id)?;
        let (hands, told) = (b.hands(&db.conn, &id)?, b.signed_view(&db.conn, &view));
        let mut part = format!("=== {}\n", card_line(&told).trim());
        if !get(&view, "brief").is_empty() {
            part.push_str(&format!("brief: {}\n", get(&told, "brief")));
        }
        for m in said.iter().filter(|m| get(m, "card") == id) {
            let what = if get(m, "to") == "user" { "question to the person" } else { "message for you" };
            part.push_str(&format!("{what} #{} from {}: {}\n", m.get("n").and_then(Value::as_i64).unwrap_or(0), crate::store::owner::signed(m, "by"), m.get("text").map(crate::model::text::flat).unwrap_or_default()));
        }
        let kept = tidy(&md, &b.render_template(&get(&view, "title")));
        let shown = numbered(&kept);
        out.push(part + &hands.map_or(shown.clone(), |h| h.text(&kept, &shown)));
    }
    Ok(out.iter().map(|p| p.trim_end()).collect::<Vec<_>>().join("\n\n"))
}

/// Returns the line that ends every summary of a card, with the command that gives the whole text; `at` is the card and its board as the commands take them.
pub fn tail(at: &str) -> String {
    format!("whole text: {} text {at}", cli_invocation())
}

/// Returns the whole text `md` of a card as one reads it to start or to close the work: without what nobody wrote (see `tidy`), its items with their numbers (see `numbered`) and, on a card agents divided, their owners, by the card view `view`, and with what other people wrote marked, by `hands` (see `Hands::text`); empty when it hands nothing over beyond its items (see `size`).
pub fn whole(md: &str, view: &Map<String, Value>, template: &str, hands: Option<&Hands>) -> String {
    if size(md, template) == 0 {
        return String::new();
    }
    let kept = tidy(md, template);
    let shown = numbered(&crate::cli::crew::marked(&kept, view));
    format!("{}\n", hands.map_or(shown.clone(), |h| h.text(&kept, &shown)).trim())
}

/// Returns the file with the text of card `cid` of `b`, as the shell of the caller takes the path.
pub fn path(b: &Board, cid: &str) -> String {
    crate::model::paths::in_shell(&b.md_path(cid), std::env::var("DEVBOARD_WSL_DISTRO").ok().as_deref())
}

/// Returns the line that says where the text of card `cid` of `b` is, as the shell of the caller takes the path.
pub fn file_line(b: &Board, cid: &str) -> String {
    format!("the card is this file, to edit: {}", path(b, cid))
}

/// Returns what tells someone who has not taken card `cid` of `b` yet where to write, for `where` and `show`: the line of `place` the first time in the session, and after it only `file_line` with `file`; empty for a card that is done, for a reader limited to some boards and, but for the file, outside a session (see `notice::once`).
pub fn hint(db: &Db, b: &Board, cid: &str, file: bool) -> String {
    if db.only.is_some() || b.view(&db.conn, cid).map_or(true, |v| state_of(&v) == Some("done")) {
        return String::new();
    }
    match crate::cli::notice::once(&db.home, &format!("add:here:{}:{cid}", b.id)) {
        Some(true) => place(b, cid, true, false) + "\n",
        _ if file => file_line(b, cid) + "\n",
        _ => String::new(),
    }
}

/// Returns the line that says what one decides while working on card `cid` of `b` goes in the card text, with the command that adds a line to a section and, for a `local` caller, the file of the card (see `file_line`). With `first`, for a card taken with no decision yet (see `undecided`), it asks for the rules of the task before the decisions.
pub fn place(b: &Board, cid: &str, local: bool, first: bool) -> String {
    let file = if local { format!(". {}", file_line(b, cid).replacen('t', "T", 1)) } else { String::new() };
    let write = format!("{} text {} --section \"Decisions\" --add \"<rule>, because <why>\" --board {}", cli_invocation(), arg(cid), arg(&b.id));
    if first {
        return format!("first write the rules the task gives you, whole, then each decision with its why: {write}{file}");
    }
    format!("write decisions, rules and values here, each with its why: {write}{file}")
}

/// Returns the two lines that say what else who works on card `at` (`<board>:<card>`) records, for one that reads no page of the skill: an item done with its proof, an idea from outside the card and the doubt it stops with.
pub fn duties(at: &str) -> String {
    format!("item done: {} check {at} <n> --proof \"...\"\nother idea: add <id> \"...\" · stopping in doubt: note <card> \"<why>\"", cli_invocation())
}

/// Returns whether card text `md`, of a card whose text started as `template`, has no decision, limit or rule yet (see `screen::held`).
pub fn undecided(md: &str, template: &str) -> bool {
    held(md, template).is_empty()
}

/// Returns the text that replaces `cur`: `set` as the whole text, or as the content of `section` when given (see `with_section`), or `cur` with its only copy of `replace.0`, looked for only inside `section` when given, changed to `replace.1`; None when nothing asks for a change. Fails when the part to replace is not there exactly once, when a whole new text is blank, and when the change would leave a card that has a checklist without one.
fn rewritten(cur: &str, set: Option<&str>, replace: Option<(&str, &str)>, section: Option<&str>) -> Result<Option<String>> {
    let new = match (set, replace) {
        (Some(t), _) => match section {
            Some(name) => with_section(cur, name, t),
            None if t.trim().is_empty() => return Err(BoardError::Usage("the new text is blank".into())),
            None => format!("{}\n", t.trim_end()),
        },
        (None, Some((old, with))) => {
            let at = section.map_or(Ok(0..cur.len()), |name| within(cur, name))?;
            let n = if old.is_empty() { 0 } else { cur[at.clone()].matches(old).count() };
            if n != 1 {
                let place = section.map_or("the text".to_string(), |name| format!("section {name:?}"));
                return Err(BoardError::Usage(format!("{place} has {n} copies of {old:?}; --replace needs exactly one")));
            }
            format!("{}{}{}", &cur[..at.start], cur[at.clone()].replacen(old, with, 1), &cur[at.end..])
        }
        (None, None) => return Ok(None),
    };
    let items = checklist(cur).len();
    if items > 0 && checklist(&new).is_empty() {
        return Err(BoardError::Usage(format!("this would erase the {items} checklist item(s) of the card: keep them in the text, or write one part with --section \"<heading>\"")));
    }
    Ok(Some(new))
}

/// Returns how many lines that are not blank `body`, the content of `name`, has, as `<name>, <n> lines`.
pub fn counted(name: &str, body: &str) -> String {
    let n = body.lines().filter(|l| !l.trim().is_empty()).count();
    format!("{name}, {n} line{}", if n == 1 { "" } else { "s" })
}

/// Returns whether changing a card text from `cur` to `new` wrote a decision, rule or value without its reason: a section that keeps them has lines it did not have, and no word of those lines gives a reason (see `WHY`), case and accents aside. The sections that keep them are those `screen::binds` names and those that are only a list of loose lines (`- ...`), as `added` creates them, but for a report, the summary and the sections of the text `template` a new card starts with.
fn unreasoned(cur: &str, new: &str, template: &str) -> bool {
    let (was, own) = (sections(cur), sections(template));
    let there = |all: &[(&str, String)], name: &str| all.iter().find(|s| fold(s.0) == fold(name)).map(|s| s.1.clone());
    sections(new).into_iter().any(|(name, body)| {
        let old = there(&was, name).unwrap_or_default();
        let fresh: Vec<&str> = body.lines().filter(|l| !l.trim().is_empty() && !old.lines().any(|o| o == *l)).collect();
        let loose = body.lines().filter(|l| !l.trim().is_empty()).all(|l| l.starts_with("- ") && !l.starts_with("- ["));
        let keeps = binds(name) || (loose && !reports(name) && !is_summary(name) && there(&own, name).is_none());
        keeps && !fresh.is_empty() && !WHY.is_match(&fold(&fresh.join("\n")))
    })
}

/// Returns the sections that writing `body` under the heading `name` leaves in a card text, each as `section "<heading>" (<n> characters)`: the one of `name` and one more for each `## ` heading of `body` (see `derive::sections`).
fn written(name: &str, body: &str) -> Vec<String> {
    let text = format!("## {}\n{body}", name.trim_start_matches('#').trim());
    sections(&text).into_iter().map(|(n, b)| format!("section {n:?} ({} characters)", b.trim().chars().count())).collect()
}

const LARGE: usize = 30_000;

/// Returns what to tell who writes on card `cid` of board `bid`, whose text is `md` now, when the text passed `LARGE` characters: its size, the command that gives a front its own subcard, its largest section without checklist items and the command that takes that section out; None below that.
fn bloated(md: &str, cid: &str, bid: &str) -> Option<String> {
    let size = md.chars().count();
    let all = sections(md);
    let (name, len) = all.iter().filter(|(n, b)| checklist(b).is_empty() && !is_summary(n)).map(|(n, b)| (*n, b.chars().count())).max_by_key(|s| s.1).filter(|_| size > LARGE)?;
    Some(format!("the card has {size} characters in {} sections, too much to read; when it holds more than one front, give each its own subcard and write there: add {} --title \"<front>\" --parent {} --board {}; take the old sections out, the largest first ({len}): text {} --section {} --move-to {} --board {}", all.len(), arg(&format!("{cid}-<front>")), arg(cid), arg(bid), arg(cid), arg(name), arg(&format!("{cid}-old")), arg(bid)))
}

/// Runs `text --section <name> --move-to <to>`: appends the section to card `to` of the same board, created archived and related to this one when there is none, with what another person wrote told as `Hands::text` tells it, then leaves a line with its link in its place. The copy is written first, so a
/// failure in between leaves the section in both. Refuses a section with checklist items, which count for the card.
pub fn shed(ctx: &Ctx, c: &Common, card: &str, name: &str, to: &str) -> Result<()> {
    let mut db = ctx.rw()?;
    let (tb, tc, _) = board_of(ctx, Some(&db), c)?.target(&db, card)?;
    if to == tc {
        return Err(BoardError::Usage("the section is already in this card".into()));
    }
    let by = by_of(c);
    let (fields, cur, _) = tb.read_card(&db.conn, &tc)?;
    let body = cur[within(&cur, name)?].trim().to_string();
    if body.is_empty() || !checklist(&body).is_empty() {
        return Err(BoardError::Usage(format!("section {name:?} {}", if body.is_empty() { "is empty" } else { "has checklist items, which count for this card" })));
    }
    let title = fields.get("title").and_then(Value::as_str).unwrap_or(&tc);
    let name = name.trim_start_matches('#').trim();
    let kept = format!("## {name}\n\n{}\n", by_line(tb.hands(&db.conn, &tc)?.as_ref(), &body));
    if tb.read_card(&db.conn, to).is_ok() {
        tb.rewrite_with(&mut db, to, &by, None, None, |md| Ok(format!("{}\n\n{kept}", md.trim_end()).trim_start().to_string()))?;
    } else {
        tb.add(&mut db, to, &format!("{title} (old sections)"), Map::new(), Some(kept), &by, None)?;
        tb.set(&mut db, to, Map::from_iter([("archived".to_string(), json!(true))]), None, &by, None, None)?;
        tb.relate(&mut db, &tc, &format!("{}:{to}", tb.id), true, &by, None)?;
    }
    let link = format!("Moved to {}:{to}: devboard text {} --section {} --board {}", tb.id, arg(to), arg(name), arg(&tb.id));
    tb.rewrite_with(&mut db, &tc, &by, None, None, |md| {
        if md[within(md, name)?].trim() != body {
            return Err(BoardError::Usage(format!("section {name:?} changed meanwhile; it is copied in {to}, run it again")));
        }
        Ok(with_section(md, name, &link))
    })?;
    out(&format!("moved · section {name:?} ({} characters) to {}:{to}\n", body.chars().count(), tb.id));
    Ok(())
}

/// Fails when summary `short` has more than `SUMMARY` characters, saying what goes in one.
pub fn check_summary(short: Option<&str>) -> Result<()> {
    match short.map(|s| s.trim().chars().count()).filter(|n| *n > SUMMARY) {
        Some(n) => Err(BoardError::Usage(format!("a summary has up to {SUMMARY} characters, got {n}: what was decided and why, where it stands, what to avoid; the detail stays in its sections"))),
        None => Ok(()),
    }
}

/// Returns the heading of the summary of card text `md`: the one it has, else `Resumo` when `DEVBOARD_LANG` is Portuguese and `Summary` in any other language.
fn summed(md: &str) -> String {
    let own = sections(md).into_iter().map(|s| s.0.to_string()).find(|n| is_summary(n));
    own.unwrap_or_else(|| if std::env::var("DEVBOARD_LANG").is_ok_and(|l| l.starts_with("pt")) { "Resumo".into() } else { "Summary".into() })
}

/// Writes `short` as the summary of the text of card `cid` of `b`, signed `by`, in the place of the one it has.
pub fn summarize(b: &Board, db: &mut Db, cid: &str, by: &str, short: &str) -> Result<()> {
    b.rewrite_with(db, cid, by, None, None, |cur| Ok(with_section(cur, &summed(cur), short.trim()))).map(|_| ())
}

/// Runs `text`: a reading, but with `--json`, first tells on stderr, apart from the text, that the parent card has decisions and rules that hold here too and what other people wrote on the card (see `screen::above`). With `find`, prints the lines that have every word of it, each as `<number in the file> · <section> · <line>`; else prints the text of a card without what nobody wrote (see `tidy`), or its section `part` as it is, or with `under` the card and the open ones under it (see `tree`); a card whose text hands nothing over yet starts with its brief. Or writes the text as `rewritten` says, or with `add` puts those lines at the end of the text or of `part` (see `put`, for `near`), `set` or `add` being `-` for the text on stdin, and with `next` the card's next step too. A write logs a `text` event that keeps the text before it (see `Board::rewrite`). With a blank `short` and nothing to write, prints the summary and its `tail`. With any other `short` it also writes the summary of the card, up to `SUMMARY` characters, in the section the text has for it or a new one; the answer to a write is one line that names every section it wrote, with its size: a `## ` heading inside the new content makes one of its own. After a write other than `add` that leaves a text longer than that without a summary, or with an older one, the line says how to write it, each once per session and card. The text is read and written in one transaction. Fails when the section to read does not exist, naming the ones there are, and for `next` without a text to write.
#[allow(clippy::too_many_arguments)]
pub fn text(ctx: &Ctx, c: &Common, card: &str, set: Option<String>, add: Option<String>, near: Option<(bool, String)>, replace: Option<(String, String)>, part: Option<&str>, next: Option<&str>, under: bool, short: Option<&str>, find: Option<&str>) -> Result<()> {
    check_summary(short)?;
    if next.is_some() && set.is_none() && add.is_none() && replace.is_none() && short.is_none() {
        return Err(BoardError::Usage("--next goes with a new text (--add, --set, --replace or --summary); alone, use set <card> --next".into()));
    }
    let mut db = ctx.rw()?;
    let (tb, tc, _) = board_of(ctx, Some(&db), c)?.target(&db, card)?;
    let writes = set.is_some() || add.is_some() || replace.is_some() || short.is_some_and(|s| !s.trim().is_empty());
    if !c.json && (under || !writes) {
        let above = crate::cli::screen::above(&db, &tb, &tc);
        if !above.is_empty() {
            warn(above.trim_end());
        }
    }
    if under {
        out(&format!("{}\n", tree(&db, &tb, &tc)?));
        return Ok(());
    }
    let (fields, cur, _) = tb.read_card(&db.conn, &tc)?;
    let hands = if writes { None } else { tb.hands(&db.conn, &tc)? };
    if let Some(said) = find {
        let found = having(&cur, part, said)?;
        if found.is_empty() {
            return Err(no_line(&cur, part, said));
        }
        out(&found.iter().map(|r| format!("{} · {}{}\n", r.n, if r.section.is_empty() { String::new() } else { format!("{} · ", r.section) }, credited(r.line, hands.as_ref().and_then(|h| h.line(r.line))))).collect::<String>());
        return Ok(());
    }
    if short.is_some_and(|s| s.trim().is_empty()) && set.is_none() && add.is_none() && replace.is_none() {
        let told = summary(&cur).map(|s| by_line(hands.as_ref(), &s)).unwrap_or_else(|| "no summary yet; write one: --summary \"...\"".into());
        out(&format!("{told}\n{}\n", tail(&format!("{} --board {}", arg(&tc), arg(&tb.id)))));
        return Ok(());
    }
    let short = short.filter(|s| !s.trim().is_empty());
    let typed = |t: Option<String>| match t.as_deref() {
        Some("-") => std::io::read_to_string(std::io::stdin()).map(Some).map_err(|e| BoardError::Io(e.to_string())),
        _ => Ok(t),
    };
    let (set, add) = (typed(set)?, typed(add)?);
    let replace = replace.as_ref().map(|(old, with)| (old.as_str(), with.as_str()));
    if set.is_some() || add.is_some() || replace.is_some() || short.is_some() {
        let read = set.is_some().then(|| crate::cli::notice::read_at(&ctx.home, &tb.id, &tc, part));
        let (cur, new) = tb.rewrite_with(&mut db, &tc, &by_of(c), None, read, |cur| {
            let new = match add.as_deref() {
                Some(body) => put(cur, part, body, near.as_ref().map(|(after, said)| (*after, said.as_str())))?,
                None => rewritten(cur, set.as_deref(), replace, part)?.unwrap_or_else(|| cur.to_string()),
            };
            Ok(short.map(|s| with_section(&new, &summed(&new), s)).unwrap_or(new))
        })?;
        if set.is_some() {
            crate::cli::notice::read_now(&ctx.home, &tb.id, &tc, part, tb.text_seq(&db.conn, &tc)?);
        }
        let named = short.map(|_| summed(&new));
        if let Some(n) = next {
            tb.set(&mut db, &tc, Map::from_iter([("next".to_string(), json!(n))]), None, &by_of(c), None, None)?;
        }
        crate::cli::commands::auto_claim(&tb, &mut db, &tc, &by_of(c), false);
        let wrote = match (part, set.as_deref(), add.as_deref()) {
            (Some(p), Some(body), _) => written(p, body),
            (Some(p), _, Some(_)) => {
                vec![counted(p.trim_start_matches('#').trim(), &new[section(&new, p).unwrap_or_default()])]
            }
            (None, _, Some(_)) => vec![counted("text", &new)],
            (Some(p), ..) if replace.is_some() => vec![format!("section {p:?}")],
            _ if set.is_some() || replace.is_some() => vec!["text".into()],
            _ => Vec::new(),
        };
        let mut told: Vec<String> = wrote.into_iter().chain(named.as_deref().zip(short).into_iter().flat_map(|(n, s)| written(n, s))).collect();
        told.extend(next.map(|_| "next".to_string()));
        let template = tb.render_template(fields.get("title").and_then(Value::as_str).unwrap_or(""));
        let bare = (add.is_some() || replace.is_some()) && unreasoned(&cur, &new, &template);
        let large = bloated(&new, &tc, &tb.id).filter(|_| crate::cli::notice::once(&ctx.home, &format!("large:{}:{tc}", tb.id)) != Some(false));
        if let Some(a) = add.as_deref() {
            if part.is_some_and(binds) && !sections(&cur).iter().any(|(n, b)| part.is_some_and(|p| fold(n) == fold(p)) && b.trim().is_empty()) && OVER.is_match(&fold(a)) {
                told.push(format!("does it replace an earlier one? Take that one out, the history keeps it: text {} --replace \"<old line>\" --with \"\" --board {}", arg(&tc), arg(&tb.id)));
            }
            told.extend(bare.then(|| NO_WHY.to_string()).into_iter().chain(large));
            out(&format!("saved · {}\n", told.join(" · ")));
            return Ok(());
        }
        let all = parts(&new, &template);
        let none = summary(&new).is_none();
        if all.iter().map(|p| p.1).sum::<usize>() > SUMMARY && (none || newer(&db, &tb.id, &tc, &new, &template).is_some()) && crate::cli::notice::once(&ctx.home, &format!("sum:{}:{}:{tc}", if none { "none" } else { "old" }, tb.id)) != Some(false) {
            let why = if none { "has no summary" } else { "has a summary older than this" };
            told.push(format!("the card {why}; write it, up to {SUMMARY} characters: text {} --summary \"...\" --board {}", arg(&tc), arg(&tb.id)));
        }
        told.extend(bare.then(|| NO_WHY.to_string()).into_iter().chain(large));
        out(&format!("saved · {}\n{}", told.join(" · "), unlisted(&cur, &new, &tc, &tb.id)));
        return Ok(());
    }
    crate::cli::notice::read_now(&ctx.home, &tb.id, &tc, part, tb.text_seq(&db.conn, &tc)?);
    let shown = match part {
        None => {
            let field = |k: &str| fields.get(k).and_then(Value::as_str).unwrap_or("");
            let template = tb.render_template(field("title"));
            let brief = Some(field("brief")).filter(|b| !b.is_empty() && size(&cur, &template) == 0);
            brief.map(|b| format!("brief: {}\n\n", credited(b, hands.as_ref().and_then(|h| h.field("brief"))))).unwrap_or_default() + &by_line(hands.as_ref(), &tidy(&cur, &template))
        }
        Some(name) => by_line(hands.as_ref(), &cur[within(&cur, name)?]),
    };
    out(&format!("{}\n", shown.trim_end().trim_start_matches(['\r', '\n'])));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MD: &str = "# T\n\n## Checklist\n\n- [ ] a\n\n## Decisões\n\nold\n\n```\n## not a heading\n```\n\n## End\n\nx\n";

    #[test]
    fn a_section_is_replaced_alone_and_created_when_missing() {
        let s = with_section(MD, "decisoes", "- new, because of y\n");
        assert_eq!(s, "# T\n\n## Checklist\n\n- [ ] a\n\n## Decisões\n\n- new, because of y\n\n## End\n\nx\n");
        assert_eq!(with_section(MD, "END", "z"), MD.replace("\nx\n", "\nz\n"));
        assert_eq!(with_section("# T\n", "Paths", "src/a.rs"), "# T\n\n## Paths\n\nsrc/a.rs\n");
        assert_eq!(with_section("", "Paths", "src/a.rs"), "## Paths\n\nsrc/a.rs\n");
    }

    #[test]
    fn a_line_is_added_and_the_rest_stays() {
        let one = added(MD, Some("decisoes"), "- a").unwrap();
        assert_eq!(one, MD.replace("a heading\n```\n", "a heading\n```\n\n- a\n"));
        assert_eq!(added(&one, Some("Decisões"), "- b\n").unwrap(), one.replace("\n- a\n", "\n- a\n- b\n"));
        assert_eq!(added("# T\n", Some("Rules"), "keep it").unwrap(), "# T\n\n## Rules\n\n- keep it\n");
        assert_eq!(added("## A\n\n## B\n", Some("A"), "x").unwrap(), "## A\n\n- x\n\n## B\n");
        assert_eq!(added("## A\n\n- x\n  because\n", Some("A"), "y").unwrap(), "## A\n\n- x\n  because\n- y\n");
        assert_eq!(added("## A\n\nwords\n", Some("A"), "y").unwrap(), "## A\n\nwords\n\ny\n");
        assert_eq!(added("## A\n\n- [ ] x\n", Some("A"), "y").unwrap(), "## A\n\n- [ ] x\n\ny\n");
        assert_eq!(added("## Summary\n", Some("Summary"), "y").unwrap(), "## Summary\n\ny\n");
        assert_eq!(added("# T\n", Some("A"), "y\nz").unwrap(), "# T\n\n## A\n\ny\nz\n");
        assert_eq!(added("- [ ] a\n", None, "plain").unwrap(), "- [ ] a\n\nplain\n");
        assert_eq!(added("", None, "x").unwrap(), "x\n");
        assert!(added(MD, None, " \n").is_err());
    }

    #[test]
    fn a_line_goes_right_by_the_one_named() {
        let md = "## A\n\n- one\n- two\n\n## B\n\n- one more";
        assert_eq!(put(md, None, "- x", Some((true, "two"))).unwrap(), md.replace("- two\n", "- two\n- x\n"));
        assert_eq!(put(md, Some("a"), "- x", Some((false, "- one"))).unwrap(), md.replace("- one\n- two", "- x\n- one\n- two"));
        assert_eq!(put(md, Some("B"), "- x", Some((true, "one"))).unwrap(), format!("{md}\n- x\n"));
        let err = put(md, None, "- x", Some((true, "one"))).unwrap_err().render();
        assert!(err.contains("2 lines have \"one\"") && err.contains("3 [A] - one; 8 [B] - one more"), "{err}");
        let err = put(md, None, "- x", Some((true, "more than one"))).unwrap_err().render();
        assert!(err.contains("no line has") && err.contains("closest: 8 [B] - one more; 3 [A] - one"), "{err}");
        assert!(put(md, Some("C"), "- x", Some((true, "one"))).is_err());
        assert_eq!(having(md, None, "ONE more").unwrap().iter().map(|r| (r.n, r.section)).collect::<Vec<_>>(), [(8, "B")]);
    }

    #[test]
    fn a_rule_or_a_value_without_a_reason_is_noticed() {
        let template = "# T\n\n## Goal\n\n## Decisions\n";
        let bare = |section: &str, line: &str| unreasoned(template, &added(template, Some(section), line).unwrap(), template);
        for (section, line) in [("Decisions", "the limit is 80"), ("Regras da casa", "- sempre em reais"), ("Limites", "duas telas"), ("Accounts", "north: 12-3")] {
            assert!(bare(section, line), "{section}: {line}");
        }
        for (section, line) in [("Decisions", "the limit is 80, because the field is short"), ("Decisões", "em reais, JÁ QUE o cliente lê assim"), ("Accounts", "north: 12-3 (motivo: a antiga fechou)"), ("Report", "ran it, all green"), ("Summary", "two screens"), ("Goal", "one screen"), ("Plan", "first this\nthen that")] {
            assert!(!bare(section, line), "{section}: {line}");
        }
        let was = "## Decisions\n\n- north: 12-3\n- south: 4-5, because it moved\n";
        assert!(unreasoned(was, &was.replace("12-3", "67-8"), template));
        assert!(!unreasoned(was, &was.replace("12-3", "67-8, since the old one closed"), template));
        assert!(!unreasoned(was, &was.replace("- north: 12-3\n", ""), template), "nothing new was written");
        assert!(undecided(template, template) && !undecided(was, template));
    }

    #[test]
    fn a_part_is_replaced_only_inside_its_section() {
        let md = "## A\n\none\n\n## B\n\none\n";
        assert_eq!(rewritten(md, None, Some(("one", "two")), Some("b")).unwrap().unwrap(), "## A\n\none\n\n## B\n\ntwo\n");
        assert!(rewritten(md, None, Some(("one", "two")), None).is_err());
        assert!(rewritten(md, None, Some(("one", "two")), Some("C")).unwrap_err().render().contains("no section \"C\"; it has: A, B"));
    }

    #[test]
    fn a_change_never_erases_the_checklist() {
        assert!(rewritten(MD, Some("# T\n\nonly this"), None, None).is_err());
        assert!(rewritten(MD, Some("nothing"), None, Some("Checklist")).is_err());
        assert!(rewritten(MD, None, Some(("- [ ] a", "a")), None).is_err());
        assert!(rewritten(MD, Some(" \n"), None, None).is_err() && rewritten(MD, None, Some(("nope", "a")), None).is_err());
        assert_eq!(rewritten(MD, None, Some(("old", "new")), None).unwrap().unwrap(), MD.replace("old", "new"));
        assert_eq!(rewritten("", Some("# T\n\nall"), None, None).unwrap().unwrap(), "# T\n\nall\n");
        assert!(rewritten(MD, None, None, Some("End")).unwrap().is_none());
    }

    #[test]
    fn only_what_someone_wrote_counts_as_handoff() {
        let template = "# T\n\n## Goal\n\n## Checklist\n\nAdd items here.\n";
        assert_eq!(size(template, template), 0);
        assert_eq!(size("# T\n\n## Goal\n\nShip\n\n## Checklist\n\nAdd items here.\n- [ ] a long item\n", template), 4);
    }

    #[test]
    fn a_text_is_read_without_what_nobody_wrote() {
        let template = "# T\n\n## Goal\n\n## Checklist\n\nAdd items here.\n\n## Decisions\n";
        assert_eq!(tidy(template, template), "# T");
        let md = "# T\n\n## Goal\n\n## Checklist\n\nAdd items here.\n- [ ] a\n\n## Decisions\n\n```\n## in code\n\nAdd items here.\n```\n";
        assert_eq!(tidy(md, template), "# T\n\n## Checklist\n\n- [ ] a\n\n## Decisions\n\n```\n## in code\n\nAdd items here.\n```");
    }

    #[test]
    fn a_small_change_is_measured_by_what_differs() {
        let l = |t: &str| t.lines().map(str::to_string).collect::<Vec<_>>();
        assert_eq!(changed(&l("one long line\nsame"), &l("one lone line\nsame")), 1);
        assert_eq!(changed(&l("a"), &l("a\nadded")), 5);
        assert_eq!((apart("aa", "aaa"), apart("abc", "xyz"), apart("", "ab")), (1, 3, 2));
    }

    #[test]
    fn a_numbered_list_without_items_says_how_to_make_them() {
        let s = unlisted("", "# T\n\n1. swap the \"tab\"\n2) close it\n", "7", "p");
        assert!(s.starts_with("  2 numbered lines") && s.contains(" item 7 \"swap the 'tab'\" \"...\" --board p") && s.lines().count() == 1, "{s}");
        for (was, now) in [("1. a\n2. b", "1. a\n2. b\nmore"), ("", "1. a"), ("", "1. a\n2. b\n- [ ] c"), ("", "```\n1. a\n2. b\n```"), ("", "1.5 x\n2.5 y")] {
            assert_eq!(unlisted(was, now, "7", "p"), "", "{now}");
        }
    }

    #[test]
    fn items_carry_their_number() {
        assert_eq!(numbered("- [x] a [b]\n\ntext\n  - [ ] c\n"), "- [x] #1 a [b]\n\ntext\n  - [ ] #2 c\n");
    }
}
