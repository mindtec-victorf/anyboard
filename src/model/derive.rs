use crate::error::{BoardError, Result};
use crate::model::text::truthy;
use crate::model::time::parse_ts;
use serde_json::{json, Map, Value};

pub const COLUMNS: [&str; 5] = ["todo", "blocked", "doing", "final", "done"];
const BOM: char = '\u{feff}';
const STALE_COMMITS: i64 = 3;
const STALE_SECONDS: f64 = 3.0 * 86400.0;

#[derive(Debug, Default)]
pub struct Pulse {
    commits: i64,
    told: Option<String>,
    last: Option<(f64, String)>,
}

impl Pulse {
    /// Takes in the card's next event, in history order: its kind, the value of its `auto` field when it has one, and its time. A claim, a release or an event about time spent counts for nothing. A `create`, `set`, `check`, `items` or `text`, or a `note` without `auto`, is a deliberate update and starts the commit count over; a note whose `auto` is `commit` adds one to it; every other event only moves the time of the latest event.
    pub fn add(&mut self, kind: &str, auto: Option<&str>, ts: &str) {
        match (kind, auto) {
            ("claim" | "release" | "time" | "time_fix" | "time_use", _) => return,
            ("create" | "set" | "check" | "items" | "text", _) | ("note", None) => {
                self.commits = 0;
                self.told = Some(ts.to_string());
            }
            ("note", Some("commit")) => self.commits += 1,
            _ => {}
        }
        let at = parse_ts(ts).unwrap_or(0.0);
        if self.last.as_ref().is_none_or(|(t, _)| at >= *t) {
            self.last = Some((at, ts.to_string()));
        }
    }

    /// Returns why the card is behind at `now` (epoch seconds), or None when it is current: `{"why": "commits", "commits": N, "since": <time of the last deliberate update>}` with 3 or more commits since that update, else `{"why": "silent", "since": <time of the latest event>}` when nothing but claims and releases happened for 3 days. A card with no event is current.
    pub fn stale(&self, now: f64) -> Option<Value> {
        let (at, last) = self.last.as_ref()?;
        if self.commits >= STALE_COMMITS {
            return Some(json!({"why": "commits", "commits": self.commits, "since": self.told.as_ref().unwrap_or(last)}));
        }
        (now - at >= STALE_SECONDS).then(|| json!({"why": "silent", "since": last}))
    }
}

/// Splits card text like the page does: on `\n` only, after removing a leading BOM, with each line's trailing `\r` removed.
fn lines(md: &str) -> Vec<&str> {
    let body = md.strip_prefix(BOM).unwrap_or(md);
    body.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).collect()
}

/// Matches one checklist line `^([ \t]*[-*][ \t]+)\[( |x|X)\]([ \t][^\n]*)?$` and returns (prefix, done, rest), where rest is everything after `]` (empty or starting with a space or tab).
fn match_item(line: &str) -> Option<(&str, bool, &str)> {
    let b = line.as_bytes();
    let mut i = 0;
    while i < b.len() && (b[i] == b' ' || b[i] == b'\t') {
        i += 1;
    }
    if i >= b.len() || !(b[i] == b'-' || b[i] == b'*') {
        return None;
    }
    i += 1;
    let ws = i;
    while i < b.len() && (b[i] == b' ' || b[i] == b'\t') {
        i += 1;
    }
    if i == ws || b.len() < i + 3 || b[i] != b'[' || b[i + 2] != b']' {
        return None;
    }
    let done = match b[i + 1] {
        b' ' => false,
        b'x' | b'X' => true,
        _ => return None,
    };
    let rest = &line[i + 3..];
    if !(rest.is_empty() || rest.starts_with(' ') || rest.starts_with('\t')) {
        return None;
    }
    Some((&line[..i], done, rest))
}

/// Returns whether a line opens or closes a fenced code block (optional spaces or tabs, then three backticks).
fn is_fence(line: &str) -> bool {
    line.trim_start_matches([' ', '\t']).starts_with("```")
}

/// Returns the checklist items of card text as (line index, done, item text stripped), skipping lines inside fenced code blocks.
pub fn checklist(md: &str) -> Vec<(usize, bool, String)> {
    let mut items = Vec::new();
    let mut fenced = false;
    for (i, line) in lines(md).into_iter().enumerate() {
        if is_fence(line) {
            fenced = !fenced;
            continue;
        }
        if fenced {
            continue;
        }
        if let Some((_, done, rest)) = match_item(line) {
            items.push((i, done, rest.trim().to_string()));
        }
    }
    items
}

/// Returns a value rounded to the nearest integer with ties to even (12.5 → 12, 13.5 → 14).
pub fn round_half_even(x: f64) -> i64 {
    x.round_ties_even() as i64
}

/// Returns the card's progress: ticked items × 100 / items (rounded half to even) when the text has a checklist, else the card's own `progress` integer, else None.
pub fn progress(card: &Map<String, Value>, md: &str) -> Option<i64> {
    let items = checklist(md);
    if !items.is_empty() {
        let done = items.iter().filter(|i| i.1).count();
        return Some(round_half_even(done as f64 * 100.0 / items.len() as f64));
    }
    card.get("progress").and_then(Value::as_i64)
}

/// Returns `checklist` when the card text has checklist items, else `manual`.
pub fn progress_source(md: &str) -> &'static str {
    if checklist(md).is_empty() {
        "manual"
    } else {
        "checklist"
    }
}

/// Returns the card's column: its pinned `status` when it is one of the five columns; else `blocked` when blocked or waiting is set; else `done` at 100, `final` at 90–99, `doing` when started or above 0, and `todo` otherwise.
pub fn column(card: &Map<String, Value>, prog: Option<i64>) -> &'static str {
    if let Some(s) = card.get("status").and_then(Value::as_str) {
        if let Some(c) = COLUMNS.iter().find(|c| **c == s) {
            return c;
        }
    }
    if truthy(card.get("blocked")) || truthy(card.get("waiting")) {
        return "blocked";
    }
    match prog {
        Some(100) => "done",
        Some(p) if p >= 90 => "final",
        _ if truthy(card.get("started")) || prog.unwrap_or(0) > 0 => "doing",
        _ => "todo",
    }
}

/// Returns the `## ` sections of card text `md` in order, as (heading, content); headings inside fenced code blocks do not count, and the text before the first heading is left out.
pub fn sections(md: &str) -> Vec<(&str, String)> {
    let (mut fenced, mut out) = (false, Vec::<(&str, String)>::new());
    for line in md.lines() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        }
        match line.strip_prefix("## ").filter(|_| !fenced) {
            Some(name) => out.push((name.trim(), String::new())),
            None => {
                if let Some((_, body)) = out.last_mut() {
                    body.push_str(line.trim_end());
                    body.push('\n');
                }
            }
        }
    }
    out
}

/// Returns the headings of the `## ` sections that differ between card texts `was` and `now`, blank lines around a section aside: the new and changed ones in the order of `now`, then those that are gone, as `<heading> (removed)`.
pub fn changed_sections(was: &str, now: &str) -> Vec<String> {
    let (old, new) = (sections(was), sections(now));
    let same = |a: &(&str, String), b: &(&str, String)| a.0 == b.0 && a.1.trim() == b.1.trim();
    let changed = new.iter().filter(|n| !old.iter().any(|o| same(o, n))).map(|n| n.0.to_string());
    let gone = old.iter().filter(|o| !new.iter().any(|n| n.0 == o.0)).map(|o| format!("{} (removed)", o.0));
    changed.chain(gone).collect()
}

/// Returns the lines of `a` that `b` does not have, in order; a line that repeats counts once per copy, and one that only changed place is left out.
fn only_in<'a>(a: &'a str, b: &str) -> Vec<&'a str> {
    let mut left: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for l in b.lines() {
        *left.entry(l).or_default() += 1;
    }
    let mut out = Vec::new();
    for l in a.lines() {
        match left.get_mut(l).filter(|n| **n > 0) {
            Some(n) => *n -= 1,
            None => out.push(l),
        }
    }
    out
}

/// Longest line and longest list of lines, in characters, that `edit_note` keeps.
const EDIT_LINE: usize = 200;
const EDIT_LINES: usize = 1200;

/// Returns what an edit changed from card text `was` to `now`: the names of the sections (see `changed_sections`) and `+<added> -<removed> lines`, then one line each for the old lines (`- <line>`) and the new ones (`+ <line>`), blank ones left out. Each is cut to `EDIT_LINE` characters. The old and the new lines have half of `EDIT_LINES` each, and `… <n> more` counts those of either that did not fit.
pub fn edit_note(was: &str, now: &str) -> String {
    let (gone, added) = (only_in(was, now), only_in(now, was));
    let mut head = changed_sections(was, now).join(", ");
    if !head.is_empty() {
        head.push_str(" · ");
    }
    let mut out = format!("{head}+{} -{} lines", added.len(), gone.len());
    for (mark, lines) in [('-', gone), ('+', added)] {
        let lines: Vec<&str> = lines.into_iter().filter(|l| !l.trim().is_empty()).collect();
        let mut room = EDIT_LINES / 2;
        for (i, l) in lines.iter().enumerate() {
            let line = if l.chars().count() > EDIT_LINE { l.chars().take(EDIT_LINE - 1).chain(['…']).collect() } else { l.to_string() };
            let size = line.chars().count();
            if size > room {
                out.push_str(&format!("\n{mark} … {} more", lines.len() - i));
                break;
            }
            room -= size;
            out.push_str(&format!("\n{mark} {line}"));
        }
    }
    out
}

/// Returns card text with one `- [ ] <item>` line per item (trimmed; blank items are skipped) added to its checklist: right after the last checklist item when the text has one, else at the end of the first `## Checklist` section (any case; after a blank line when the section has other text), else in a new `## Checklist` section at the end. Keeps the BOM and writes `\r\n` line ends when the text has any; returns the text unchanged when there is no item to add.
pub fn add_items(md: &str, items: &[String]) -> String {
    let new: Vec<String> = items.iter().map(|i| i.trim()).filter(|i| !i.is_empty()).map(|i| format!("- [ ] {i}")).collect();
    if new.is_empty() {
        return md.to_string();
    }
    let bom = if md.starts_with(BOM) { "\u{feff}" } else { "" };
    let nl = if md.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out: Vec<String> = lines(md).into_iter().map(str::to_string).collect();
    let at = match checklist(md).last() {
        Some((i, _, _)) => Some(i + 1),
        None => out.iter().position(|l| l.trim().eq_ignore_ascii_case("## checklist")).map(|h| {
            let mut end = out[h + 1..].iter().position(|l| l.starts_with("## ")).map_or(out.len(), |p| h + 1 + p);
            while end > h + 1 && out[end - 1].trim().is_empty() {
                end -= 1;
            }
            end
        }),
    };
    match at {
        Some(mut i) => {
            if i > 0 && !out[i - 1].trim().is_empty() && match_item(&out[i - 1]).is_none() {
                out.insert(i, String::new());
                i += 1;
            }
            for (k, l) in new.into_iter().enumerate() {
                out.insert(i + k, l);
            }
        }
        None => {
            while out.last().is_some_and(|l| l.trim().is_empty()) {
                out.pop();
            }
            if !out.is_empty() {
                out.push(String::new());
            }
            out.push("## Checklist".into());
            out.push(String::new());
            out.extend(new);
            out.push(String::new());
        }
    }
    format!("{bom}{}", out.join(nl))
}

/// Returns (new text, item text) with checklist item `n` (1-based) set to done or not done, keeping the BOM, the line's `\r` and everything else byte for byte; fails with `checklist has <N> item(s); got <n>` when `n` is out of range.
pub fn toggle(md: &str, n: i64, done: bool) -> Result<(String, String)> {
    edit_item(md, n, |prefix, _, rest| format!("{prefix}[{}]{rest}", if done { 'x' } else { ' ' }))
}

/// Returns (new text, text the item had) with the text of checklist item `n` (1-based) replaced by `text` (trimmed), its tick and everything else byte for byte as they were; fails with `the text of a checklist item is one line and not empty` for a blank `text` or one with a line break, and like `toggle` when `n` is out of range.
pub fn retext(md: &str, n: i64, text: &str) -> Result<(String, String)> {
    let text = text.trim();
    if text.is_empty() || text.contains(['\n', '\r']) {
        return Err(BoardError::Usage("the text of a checklist item is one line and not empty".into()));
    }
    edit_item(md, n, |prefix, mark, _| format!("{prefix}{mark} {text}"))
}

/// Returns (new text, text the item had) without checklist item `n` (1-based) and the indented lines that continue it, up to a blank line or the next item; everything else stays byte for byte as it was. Fails like `toggle` when `n` is out of range.
pub fn remove_item(md: &str, n: i64) -> Result<(String, String)> {
    let items = checklist(md);
    if n < 1 || n as usize > items.len() {
        return Err(BoardError::Usage(format!("checklist has {} item(s); got {n}", items.len())));
    }
    let (at, _, text) = items[n as usize - 1].clone();
    let bom = if md.starts_with(BOM) { "\u{feff}" } else { "" };
    let mut raw: Vec<&str> = md[bom.len()..].split('\n').collect();
    let deep = |l: &str| l.len() - l.trim_start().len();
    let own = deep(raw[at]);
    let more = raw[at + 1..].iter().take_while(|l| !l.trim().is_empty() && deep(l) > own && match_item(l.trim_end_matches('\r')).is_none()).count();
    raw.drain(at..=at + more);
    Ok((format!("{bom}{}", raw.join("\n")), text))
}

/// Returns card text with its first `# ` heading outside fenced code blocks changed from `old` to `new`, everything else byte for byte as it was; None when it has no such heading or the heading is not `old` (spaces around it aside).
pub fn retitle(md: &str, old: &str, new: &str) -> Option<String> {
    let mut fenced = false;
    let i = lines(md).into_iter().position(|l| {
        fenced ^= is_fence(l);
        !fenced && l.starts_with("# ")
    })?;
    let bom = if md.starts_with(BOM) { "\u{feff}" } else { "" };
    let mut raw: Vec<&str> = md[bom.len()..].split('\n').collect();
    if raw[i][2..].trim() != old.trim() {
        return None;
    }
    let line = format!("# {new}{}", if raw[i].ends_with('\r') { "\r" } else { "" });
    raw[i] = &line;
    Some(format!("{bom}{}", raw.join("\n")))
}

/// Returns (new text, item text) with the line of checklist item `n` (1-based) replaced by what `f` gives for its parts: what comes before the box, the box as written (`[ ]`, `[x]` or `[X]`) and what comes after it. Keeps the BOM, the line's `\r` and every other line; fails with `checklist has <N> item(s); got <n>` when `n` is out of range.
fn edit_item(md: &str, n: i64, f: impl Fn(&str, &str, &str) -> String) -> Result<(String, String)> {
    let items = checklist(md);
    if n < 1 || n as usize > items.len() {
        return Err(BoardError::Usage(format!("checklist has {} item(s); got {n}", items.len())));
    }
    let (idx, _, text) = items[n as usize - 1].clone();
    let bom = if md.starts_with(BOM) { "\u{feff}" } else { "" };
    let mut raw: Vec<String> = md[bom.len()..].split('\n').map(str::to_string).collect();
    let line = raw[idx].clone();
    let cr = if line.ends_with('\r') { "\r" } else { "" };
    let body = &line[..line.len() - cr.len()];
    let (prefix, _, rest) = match_item(body).expect("checklist line");
    raw[idx] = f(prefix, &body[prefix.len()..prefix.len() + 3], rest) + cr;
    Ok((format!("{bom}{}", raw.join("\n")), text))
}

#[cfg(test)]
mod add_items_tests {
    use super::*;

    #[test]
    fn a_new_text_names_the_sections_it_changed() {
        let was = "# T\n\n## Checklist\n\n- [ ] a\n\n## Paths\n\nx\n\n## Old\n\ny\n";
        let now = "# T2\n\n## Checklist\n\n- [ ] a\n\n## Paths\n\nz\n```\n## no\n```\n\n## Report\n\nok\n";
        assert_eq!(changed_sections(was, now), ["Paths", "Report", "Old (removed)"]);
        assert!(changed_sections(was, &was.replace('\n', "\r\n")).is_empty());
    }

    #[test]
    fn items_go_after_the_last_item_or_into_the_checklist_section() {
        let items = vec!["b".to_string(), "  ".to_string(), "c".to_string()];
        assert_eq!(add_items("# T\n\n- [x] a\n\n## Notes\n", &items), "# T\n\n- [x] a\n- [ ] b\n- [ ] c\n\n## Notes\n");
        let tpl = "# T\n\n## Checklist\n\nAdd items here.\n\n## Decisions\n";
        assert_eq!(add_items(tpl, &items), "# T\n\n## Checklist\n\nAdd items here.\n\n- [ ] b\n- [ ] c\n\n## Decisions\n");
        assert_eq!(add_items("# T\r\n", &items), "# T\r\n\r\n## Checklist\r\n\r\n- [ ] b\r\n- [ ] c\r\n");
        assert_eq!(add_items("# T\n", &["".to_string()]), "# T\n");
        assert_eq!(checklist(&add_items(tpl, &items)).len(), 2);
    }

    #[test]
    fn a_heading_follows_the_title_only_when_it_was_the_old_one() {
        assert_eq!(retitle("\u{feff}# Login \r\n\r\n# Login\r\n", "Login", "Entrada").unwrap(), "\u{feff}# Entrada\r\n\r\n# Login\r\n");
        assert_eq!(retitle("```\n# Login\n```\n# Login", "Login", "Entrada").unwrap(), "```\n# Login\n```\n# Entrada");
        for md in ["", "Login", "## Login\n", "# Outro\n# Login\n"] {
            assert_eq!(retitle(md, "Login", "Entrada"), None, "{md:?}");
        }
    }

    #[test]
    fn a_removed_item_takes_its_own_lines_and_nothing_else() {
        let md = "- [x] a\r\n  more of a\r\n  - [ ] under a\r\n- [ ] b\r\n\r\nend";
        assert_eq!(remove_item(md, 1).unwrap(), ("  - [ ] under a\r\n- [ ] b\r\n\r\nend".into(), "a".into()));
        assert_eq!(remove_item(md, 3).unwrap().0, "- [x] a\r\n  more of a\r\n  - [ ] under a\r\n\r\nend");
        assert!(remove_item(md, 4).is_err() && remove_item(md, 0).is_err());
    }

    #[test]
    fn a_new_item_text_keeps_the_tick_and_the_rest() {
        let md = "\u{feff}# T\r\n\r\n  * [X] olá\r\n- [ ] b\r\n";
        assert_eq!(retext(md, 1, " ação ").unwrap(), ("\u{feff}# T\r\n\r\n  * [X] ação\r\n- [ ] b\r\n".to_string(), "olá".to_string()));
        assert_eq!(retext("- [ ]", 1, "a").unwrap().0, "- [ ] a");
        for (n, text) in [(1, " "), (1, "a\nb"), (3, "a"), (0, "a")] {
            assert!(retext(md, n, text).is_err(), "{n} {text:?}");
        }
    }
}

#[cfg(test)]
mod pulse_tests {
    use super::*;

    const T0: &str = "2026-12-01T10:00:00-03:00";
    const T1: &str = "2026-12-01T11:00:00-03:00";

    /// Returns the pulse of a card with these (kind, auto, time) events.
    fn pulse(evs: &[(&str, Option<&str>, &str)]) -> Pulse {
        let mut p = Pulse::default();
        for (kind, auto, ts) in evs {
            p.add(kind, *auto, ts);
        }
        p
    }

    #[test]
    fn three_commits_after_the_last_update_make_a_card_stale() {
        let now = parse_ts(T1).unwrap();
        let commit = ("note", Some("commit"), T1);
        let sub = ("note", Some("subagent"), T1);
        assert_eq!(pulse(&[("create", None, T0), commit, commit, sub]).stale(now), None);
        assert_eq!(pulse(&[("create", None, T0), commit, commit, sub, commit]).stale(now), Some(json!({"why": "commits", "commits": 3, "since": T0})));
        for kind in ["note", "set", "check", "items", "text"] {
            assert_eq!(pulse(&[("create", None, T0), commit, commit, commit, (kind, None, T1)]).stale(now), None, "{kind}");
        }
        assert!(pulse(&[("create", None, T0), commit, commit, commit, ("message", None, T1), ("claim", None, T1)]).stale(now).is_some());
    }

    #[test]
    fn three_quiet_days_make_a_card_stale_and_commits_win() {
        let day = 86400.0;
        let t1 = parse_ts(T1).unwrap();
        let quiet = pulse(&[("create", None, T0), ("message", None, T1), ("claim", None, "2026-12-03T10:00:00-03:00")]);
        assert_eq!(quiet.stale(t1 + 3.0 * day - 1.0), None);
        assert_eq!(quiet.stale(t1 + 3.0 * day), Some(json!({"why": "silent", "since": T1})));
        let commit = ("note", Some("commit"), T1);
        assert_eq!(pulse(&[("create", None, T0), commit, commit, commit]).stale(t1 + 9.0 * day).unwrap()["why"], "commits");
        assert_eq!(Pulse::default().stale(t1), None);
    }
}
