use crate::cli::commands::{board_of, by_of, Ctx};
use crate::cli::args::Common;
use crate::cli::fmt::out;
use crate::cli::hook::cli_invocation;
use crate::cli::navigate::arg;
use crate::error::{BoardError, Result};
use crate::model::derive::checklist;
use crate::query::fold;
use std::ops::Range;

/// Returns the bytes of card text `md` under the heading `## <name>`, up to the next `## ` heading or the end; None without that heading. Case and accents of the name do not matter, and headings inside fenced code blocks do not count.
fn section(md: &str, name: &str) -> Option<Range<usize>> {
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

/// Returns card text `md` with `body` as the whole content of section `name` (see `section`), which is created at the end when there is none; everything else stays as it is.
fn with_section(md: &str, name: &str, body: &str) -> String {
    let body = body.trim_matches(['\r', '\n']).trim_end();
    match section(md, name) {
        Some(r) => {
            let rest = &md[r.end..];
            format!("{}\n\n{body}\n{}{rest}", md[..r.start].trim_end(), if rest.is_empty() { "" } else { "\n" })
        }
        None => format!("{}\n\n## {}\n\n{body}\n", md.trim_end(), name.trim_start_matches('#').trim()).trim_start().to_string(),
    }
}

/// Returns how many characters of card text `md` hand something over: those of the lines that are neither blank, a heading, a checklist item nor a line of `template`, the text a card of its board starts with.
pub fn size(md: &str, template: &str) -> usize {
    let items: Vec<usize> = checklist(md).into_iter().map(|i| i.0).collect();
    let given: Vec<&str> = template.lines().map(str::trim).collect();
    let told = |(i, line): (usize, &str)| {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || items.contains(&i) || given.contains(&line) { 0 } else { line.chars().count() }
    };
    md.split('\n').enumerate().map(told).sum()
}

/// Returns the line that says card `cid` of board `bid` has a handoff text of `n` characters and how to read it whole; empty when `n` is 0.
pub fn line(n: usize, cid: &str, bid: &str) -> String {
    if n == 0 { String::new() } else { format!("handoff: {n} characters of context in the card text, read it before you go on: {} text {} --board {}\n", cli_invocation(), arg(cid), arg(bid)) }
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

/// Runs `text`: prints the whole text of a card, or its section `section`, or writes it as `rewritten` says, `set` being `-` for the text on stdin. A write logs a `text` event that keeps the text before it (see `Board::rewrite`). Fails when the section to read does not exist, naming the ones there are.
pub fn text(ctx: &Ctx, c: &Common, card: &str, set: Option<String>, replace: Option<(String, String)>, part: Option<&str>) -> Result<()> {
    let mut db = ctx.rw()?;
    let (tb, tc, _) = board_of(ctx, Some(&db), c)?.target(&db, card)?;
    let (_, cur, _) = tb.read_card(&db.conn, &tc)?;
    let set = match set.as_deref() {
        Some("-") => Some(std::io::read_to_string(std::io::stdin()).map_err(|e| BoardError::Io(e.to_string()))?),
        _ => set,
    };
    let replace = replace.as_ref().map(|(old, with)| (old.as_str(), with.as_str()));
    if let Some(new) = rewritten(&cur, set.as_deref(), replace, part)? {
        tb.rewrite(&mut db, &tc, &new, &by_of(c), None)?;
        out(&format!("text of card {card} saved\n"));
        return Ok(());
    }
    let shown = match part {
        None => cur.as_str(),
        Some(name) => &cur[section(&cur, name).ok_or_else(|| {
            let there: Vec<&str> = cur.lines().filter_map(|l| l.strip_prefix("## ")).map(str::trim).collect();
            BoardError::NotFound(format!("card {card} has no section {name:?}; it has: {}", if there.is_empty() { "none".into() } else { there.join(", ") }))
        })?],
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
}
