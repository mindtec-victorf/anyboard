use crate::cli::commands::{board_of, by_of, Ctx};
use crate::cli::args::Common;
use crate::cli::fmt::{line as card_line, out};
use crate::cli::hook::cli_invocation;
use crate::cli::navigate::arg;
use crate::error::{BoardError, Result};
use crate::model::derive::{changed_sections, checklist, sections};
use crate::query::fold;
use crate::store::board::Board;
use crate::store::db::Db;
use crate::store::read::state_of;
use serde_json::{json, Map, Value};
use std::collections::HashSet;
use std::ops::Range;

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
fn is_summary(name: &str) -> bool {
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

/// Returns the heading of the section among `parts` that was written after the summary of card `cid` of board `bid`, by the last `text` events of the card; None when the summary is the newest or no event tells.
pub fn newer(db: &Db, bid: &str, cid: &str, parts: &[(String, usize)]) -> Option<String> {
    let mut st = db.conn.prepare("SELECT json_extract(line, '$.was'), json_extract(line, '$.md') FROM events WHERE board = ?1 AND card = ?2 AND kind = 'text' ORDER BY ts DESC, rowid DESC LIMIT 5").ok()?;
    let rows: Vec<(Option<String>, Option<String>)> = st.query_map([bid, cid], |r| Ok((r.get(0)?, r.get(1)?))).ok()?.flatten().collect();
    for (was, md) in rows {
        let changed = changed_sections(&was.unwrap_or_default(), &md?);
        if changed.iter().any(|n| is_summary(n)) {
            return None;
        }
        if let Some(n) = changed.into_iter().rev().find(|n| parts.iter().any(|p| p.0 == *n)) {
            return Some(n);
        }
    }
    None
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
        let mut part = format!("=== {}\n", card_line(&view).trim());
        if !get(&view, "brief").is_empty() {
            part.push_str(&format!("brief: {}\n", get(&view, "brief")));
        }
        for m in said.iter().filter(|m| get(m, "card") == id) {
            let what = if get(m, "to") == "user" { "question to the person" } else { "message for you" };
            part.push_str(&format!("{what} #{} from {}: {}\n", m.get("n").and_then(Value::as_i64).unwrap_or(0), get(m, "by"), get(m, "text")));
        }
        out.push(part + &numbered(&tidy(&md, &b.render_template(&get(&view, "title")))));
    }
    Ok(out.iter().map(|p| p.trim_end()).collect::<Vec<_>>().join("\n\n"))
}

/// Returns the line that says card `cid` of board `bid` has a handoff text of `n` characters and how to read it whole; empty when `n` is 0.
pub fn line(n: usize, cid: &str, bid: &str) -> String {
    if n == 0 { String::new() } else { format!("handoff: {n} characters of context in the card text, read it before you go on: {} text {} --board {}\n", cli_invocation(), arg(cid), arg(bid)) }
}

/// Returns the line that ends every summary of a card: that it is one, the command that gives the whole text, or one part of it, the one that shows what is around the card, and that a report goes in that text; `at` is the card and its board as the commands take them.
pub fn tail(at: &str) -> String {
    let cli = cli_invocation();
    format!("This is a summary. Whole text: {cli} text {at} (one part: --section \"<name>\"). Around it (parent, subcards, related, columns): {cli} where {at}. A report goes in that text, not in a file: --section \"Report\" --set - < file")
}

/// Returns the whole text `md` of a card as one reads it to start or to close the work: without what nobody wrote (see `tidy`), its items with their numbers (see `numbered`) and, on a card agents divided, their owners, by the card view `view`; empty when it hands nothing over beyond its items (see `size`).
pub fn whole(md: &str, view: &Map<String, Value>, template: &str) -> String {
    if size(md, template) == 0 { String::new() } else { format!("{}\n", numbered(&crate::cli::crew::marked(&tidy(md, template), view)).trim()) }
}

/// Returns the line that says a report or a handoff about card `cid` of board `bid` goes in the card text, with the command that writes one section and leaves the rest as it is.
pub fn place(cid: &str, bid: &str) -> String {
    format!("a report or handoff goes in the card text, not in a file: {} text {} --section \"Report\" --set - --board {} < file", cli_invocation(), arg(cid), arg(bid))
}

/// Returns the text that replaces `cur`: `set` as the whole text, or as the content of `section` when given (see `with_section`), or `cur` with its only copy of `replace.0` changed to `replace.1`; None when nothing asks for a change. Fails when the part to replace is not there exactly once, when a whole new text is blank, and when the change would leave a card that has a checklist without one.
fn rewritten(cur: &str, set: Option<&str>, replace: Option<(&str, &str)>, section: Option<&str>) -> Result<Option<String>> {
    let new = match (set, replace) {
        (Some(t), _) => match section {
            Some(name) => with_section(cur, name, t),
            None if t.trim().is_empty() => return Err(BoardError::Usage("the new text is blank".into())),
            None => format!("{}\n", t.trim_end()),
        },
        (None, Some((old, with))) => {
            let n = if old.is_empty() { 0 } else { cur.matches(old).count() };
            if n != 1 {
                return Err(BoardError::Usage(format!("the text has {n} copies of {old:?}; --replace needs exactly one")));
            }
            cur.replacen(old, with, 1)
        }
        (None, None) => return Ok(None),
    };
    let items = checklist(cur).len();
    if items > 0 && checklist(&new).is_empty() {
        return Err(BoardError::Usage(format!("this would erase the {items} checklist item(s) of the card: keep them in the text, or write one part with --section \"<heading>\"")));
    }
    Ok(Some(new))
}

/// Runs `text`: prints the text of a card without what nobody wrote (see `tidy`), or its section `part` as it is, or with `under` the card and the open ones under it (see `tree`); a card whose text hands nothing over yet starts with its brief. Or writes the text as `rewritten` says, `set` being `-` for the text on stdin, and with `next` the card's next step too. A write logs a `text` event that keeps the text before it (see `Board::rewrite`). With a blank `short` and nothing to write, prints the summary and its `tail`. With any other `short` it also writes the summary of the card, up to `SUMMARY` characters, in the section the text has for it or a new one; after any write that leaves a text longer than that without a summary, or with an older one, it says how to write it. Fails when the section to read does not exist, naming the ones there are, and for `next` without a text to write.
#[allow(clippy::too_many_arguments)]
pub fn text(ctx: &Ctx, c: &Common, card: &str, set: Option<String>, replace: Option<(String, String)>, part: Option<&str>, next: Option<&str>, under: bool, short: Option<&str>) -> Result<()> {
    if let Some(n) = short.map(|s| s.trim().chars().count()).filter(|n| *n > SUMMARY) {
        return Err(BoardError::Usage(format!("a summary has up to {SUMMARY} characters, got {n}: what was decided and why, where it stands, what to avoid; the detail stays in its sections")));
    }
    if next.is_some() && set.is_none() && replace.is_none() && short.is_none() {
        return Err(BoardError::Usage("--next goes with a new text (--set, --replace or --summary); alone, use set <card> --next".into()));
    }
    let mut db = ctx.rw()?;
    let (tb, tc, _) = board_of(ctx, Some(&db), c)?.target(&db, card)?;
    if under {
        out(&format!("{}\n", tree(&db, &tb, &tc)?));
        return Ok(());
    }
    let (fields, cur, _) = tb.read_card(&db.conn, &tc)?;
    if short.is_some_and(|s| s.trim().is_empty()) && set.is_none() && replace.is_none() {
        let told = summary(&cur).unwrap_or_else(|| "no summary yet; write one: --summary \"...\"".into());
        out(&format!("{told}\n{}\n", tail(&format!("{} --board {}", arg(&tc), arg(&tb.id)))));
        return Ok(());
    }
    let short = short.filter(|s| !s.trim().is_empty());
    let set = match set.as_deref() {
        Some("-") => Some(std::io::read_to_string(std::io::stdin()).map_err(|e| BoardError::Io(e.to_string()))?),
        _ => set,
    };
    let replace = replace.as_ref().map(|(old, with)| (old.as_str(), with.as_str()));
    let named = short.map(|_| sections(&cur).into_iter().map(|s| s.0.to_string()).find(|n| is_summary(n)).unwrap_or_else(|| if std::env::var("DEVBOARD_LANG").is_ok_and(|l| l.starts_with("pt")) { "Resumo".into() } else { "Summary".into() }));
    let changed = rewritten(&cur, set.as_deref(), replace, part)?;
    let new = match (&named, short) {
        (Some(name), Some(s)) => Some(with_section(changed.as_deref().unwrap_or(&cur), name, s)),
        _ => changed,
    };
    if let Some(new) = new {
        tb.rewrite(&mut db, &tc, &new, &by_of(c), None)?;
        if let Some(n) = next {
            tb.set(&mut db, &tc, Map::from_iter([("next".to_string(), json!(n))]), None, &by_of(c), None, None)?;
        }
        let part = part.or(named.as_deref().filter(|_| set.is_none() && replace.is_none()));
        let what = part.map_or("text".to_string(), |p| format!("section {:?} ({} characters)", p.trim_start_matches('#').trim(), section(&new, p).map_or(0, |r| new[r].trim().chars().count())));
        let fix = if part.is_some() && set.is_some() && section(&cur, part.unwrap_or("")).is_some() { "; to change only a piece of it: --replace \"<old>\" --with \"<new>\"" } else { "" };
        out(&format!("{what} of card {card} saved{}{fix}\n", if next.is_some() { ", next step too" } else { "" }));
        let told = parts(&new, &tb.render_template(fields.get("title").and_then(Value::as_str).unwrap_or("")));
        if told.iter().map(|p| p.1).sum::<usize>() > SUMMARY && (summary(&new).is_none() || newer(&db, &tb.id, &tc, &told).is_some()) {
            let why = if summary(&new).is_none() { "has no summary" } else { "has a summary older than this" };
            out(&format!("  the card {why}; it is what the next session reads first, whole. Write it now, up to {SUMMARY} characters (decided and why, where it stands, what to avoid): text {} --summary \"...\" --board {}\n", arg(&tc), arg(&tb.id)));
        }
        return Ok(());
    }
    let shown = match part {
        None => {
            let field = |k: &str| fields.get(k).and_then(Value::as_str).unwrap_or("");
            let template = tb.render_template(field("title"));
            let brief = Some(field("brief")).filter(|b| !b.is_empty() && size(&cur, &template) == 0);
            brief.map(|b| format!("brief: {b}\n\n")).unwrap_or_default() + &tidy(&cur, &template)
        }
        Some(name) => cur[section(&cur, name).ok_or_else(|| {
            let there: Vec<&str> = cur.lines().filter_map(|l| l.strip_prefix("## ")).map(str::trim).collect();
            BoardError::NotFound(format!("card {card} has no section {name:?}; it has: {}", if there.is_empty() { "none".into() } else { there.join(", ") }))
        })?]
        .to_string(),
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
        assert_eq!(line(0, "1", "p"), "");
    }

    #[test]
    fn a_text_is_read_without_what_nobody_wrote() {
        let template = "# T\n\n## Goal\n\n## Checklist\n\nAdd items here.\n\n## Decisions\n";
        assert_eq!(tidy(template, template), "# T");
        let md = "# T\n\n## Goal\n\n## Checklist\n\nAdd items here.\n- [ ] a\n\n## Decisions\n\n```\n## in code\n\nAdd items here.\n```\n";
        assert_eq!(tidy(md, template), "# T\n\n## Checklist\n\n- [ ] a\n\n## Decisions\n\n```\n## in code\n\nAdd items here.\n```");
    }

    #[test]
    fn items_carry_their_number() {
        assert_eq!(numbered("- [x] a [b]\n\ntext\n  - [ ] c\n"), "- [x] #1 a [b]\n\ntext\n  - [ ] #2 c\n");
    }
}
