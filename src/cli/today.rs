use crate::cli::fmt::plain;
use crate::cli::navigate::arg;
use crate::model::time::{parse_ts, short_time};
use crate::store::db::Db;
use serde_json::Value;

pub const LIMIT: usize = 2000;

const RECENT_DAYS: f64 = 14.0;

const BEHIND_SHOWN: usize = 3;

const HEADINGS: [&str; 4] = ["Waiting for you", "In progress", "Behind", "Finished today"];

/// Returns `s` on one line (runs of spaces and line breaks become one space), cut to `max` characters with `…` as the last one when longer.
pub fn clip(s: &str, max: usize) -> String {
    let one = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() <= max {
        return one;
    }
    one.chars().take(max - 1).collect::<String>().trim_end().to_string() + "…"
}

/// Returns why a card is behind in plain words: `<n> commit(s) since the last note` for `why` commits, else `no news since <time>`.
fn why(stale: &Value) -> String {
    if stale["why"] == "commits" {
        return format!("{} commit(s) since the last note", plain(&stale["commits"]));
    }
    format!("no news since {}", short_time(stale["since"].as_str().unwrap_or("")))
}

/// Returns the line of row `r` in group `g`: `- <title> [<board>:<card>]`, then what matters there: the request or the next action when waiting, the package it is in, every agent on it (their number first when there are several), the progress and the next action when in progress, and why when behind; `+N under it` ends it when it stands for N other cards.
fn line(g: &str, r: &Value) -> String {
    let of = |k: &str| r[k].as_str().filter(|s| !s.is_empty());
    let mut parts = vec![format!("- {} [{}:{}]", clip(of("title").unwrap_or(""), 60), plain(&r["board"]), plain(&r["id"]))];
    match g {
        "waiting" => parts.extend(of("ask").or(of("next")).map(|t| clip(t, 90))),
        "doing" => {
            parts.extend(r["parent"]["title"].as_str().map(|t| format!("in {}", clip(t, 40))));
            let agents: Vec<&str> = r["agents"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            match agents.len() {
                0 => {}
                1 => parts.push(clip(agents[0], 30)),
                n => parts.push(clip(&format!("{n} agents: {}", agents.join(", ")), 90)),
            }
            parts.extend(r["progress"].as_i64().map(|p| format!("{p}%")));
            parts.extend(of("next").map(|t| format!("next: {}", clip(t, 60))));
        }
        "behind" => parts.push(why(&r["stale"])),
        _ => {}
    }
    if let Some(n) = r["more"].as_u64().filter(|n| *n > 0) {
        parts.push(format!("+{n} under it"));
    }
    parts.join(" · ") + "\n"
}

const SWAPS: usize = 5;

/// Returns the changes of the person here that lost to a newer one in a sync (see `conflicts::open`) on board `only`, or on every board For you reads, each with its `board`.
pub fn swaps(db: &Db, only: Option<&str>) -> Vec<Value> {
    let boards = crate::special::userboard::sources(db).unwrap_or_default().into_iter().filter(|b| only.is_none_or(|o| o == b.id));
    let mut out = Vec::new();
    for b in boards {
        for mut x in crate::store::conflicts::open(db, &b.id, &Value::Object(b.meta.clone())).unwrap_or_default() {
            x["board"] = Value::String(b.id.clone());
            out.push(x);
        }
    }
    out
}

/// Returns the part of Today that lists `swaps`, empty without any: how many they are and where to take one back, then up to `SWAPS`, one a line, with what went, what stayed and who kept theirs.
pub fn swapped(swaps: &[Value]) -> String {
    if swaps.is_empty() {
        return String::new();
    }
    let mut s = format!("Changes of yours that lost to a newer one ({}); to take one back: the page, Settings > Cloud\n", swaps.len());
    for x in swaps.iter().take(SWAPS) {
        let place = x["card"].as_str().map_or_else(|| plain(&x["board"]), |c| format!("{} [{}:{c}]", clip(x["card_title"].as_str().unwrap_or_default(), 40), plain(&x["board"])));
        let who = x["kept_by"].as_str().map(|w| format!(" ({})", clip(w, 30))).unwrap_or_default();
        let what = if x["field"] == crate::sync::TEXT && !x["card"].is_null() {
            let kept = x["kept"].as_array().map(Vec::as_slice).unwrap_or_default();
            let gone: Vec<&Value> = x["lost"].as_array().into_iter().flatten().filter(|l| !kept.contains(l)).collect();
            let more = if gone.len() > 1 { format!(" (+{} more lines)", gone.len() - 1) } else { String::new() };
            match gone.iter().map(|l| plain(l)).find(|l| !l.trim().is_empty()) {
                Some(l) => format!("text: yours \"{}\"{more}, theirs stayed{who}", clip(&l, 60)),
                None => format!("text: you took lines out, and they stayed{who}"),
            }
        } else {
            let show = |v: &Value| if v.is_object() || v.as_array().is_some_and(|l| l.iter().any(Value::is_object)) { "…".to_string() } else { clip(&crate::cli::fmt::fmt_value(v), 40) };
            format!("{}: yours \"{}\", stayed \"{}\"{who}", plain(&x["field"]), show(&x["lost"]), show(&x["kept"]))
        };
        s.push_str(&format!("- {place} · {what}\n"));
    }
    if swaps.len() > SWAPS {
        s.push_str(&format!("  +{} more\n", swaps.len() - SWAPS));
    }
    s
}

/// Returns whether row `r` of the day `day` had its last change more than `RECENT_DAYS` before the start of that day; a row or a day without a time has not.
fn is_old(day: &Value, r: &Value) -> bool {
    let at = |v: &Value| v.as_str().and_then(parse_ts);
    matches!((at(&day["date"]), at(&r["updated"])), (Some(d), Some(u)) if u < d - RECENT_DAYS * 86400.0)
}

/// Returns Today with at most `per` rows in each group: first the agents that stopped and wait for another agent, when there are any; then, per group that has rows, its heading with how many cards there are (and in how many fronts, when a row stands for more than one card), the rows, and `  +N more` for those left out; of those that are behind, at most `BEHIND_SHOWN` rows and none for the old ones (see `is_old`), then one line with how many cards are left, how many of them are old and the command that has them all; when the cards that wait for the person are not all on a row of their own, how many they are and the command that lists each one (`requests`, run as `cli`); then `every card: today --json` when some card of any group is not on a row, `<n> blocked by others` when there are any.
fn build(day: &Value, per: usize, cli: &str) -> String {
    let (mut s, mut hidden) = (String::new(), false);
    let calls = day["calls"].as_array().map(Vec::as_slice).unwrap_or_default();
    if !calls.is_empty() {
        s.push_str(&format!("Stopped, waiting for another agent ({})\n", calls.len()));
        for c in calls.iter().take(per) {
            s.push_str(&format!("- {} waits for {} since {} [{}:{}] · {}\n", clip(&plain(&c["by"]), 30), clip(&plain(&c["for"]), 30), short_time(c["since"].as_str().unwrap_or("")), plain(&c["board"]), plain(&c["id"]), clip(&plain(&c["text"]), 90)));
        }
        if calls.len() > per {
            s.push_str(&format!("  +{} more\n", calls.len() - per));
            hidden = true;
        }
    }
    for (g, heading) in crate::special::today::GROUPS.into_iter().zip(HEADINGS) {
        let every = day[g].as_array().map(Vec::as_slice).unwrap_or_default();
        if every.is_empty() {
            continue;
        }
        let (old, rows): (Vec<&Value>, Vec<&Value>) = every.iter().partition(|r| g == "behind" && is_old(day, r));
        let per = if g == "behind" { per.min(BEHIND_SHOWN) } else { per };
        let cards = |rows: &[&Value]| rows.iter().map(|r| 1 + r["more"].as_u64().unwrap_or(0)).sum::<u64>();
        let older = cards(&old);
        let all = cards(&rows) + older;
        let fronts = if all > every.len() as u64 { format!(" cards in {} front{}", every.len(), if every.len() == 1 { "" } else { "s" }) } else { String::new() };
        s.push_str(&format!("{heading} ({all}{fronts})\n"));
        s.extend(rows.iter().take(per).map(|r| line(g, r)));
        let cut = cards(&rows[rows.len().min(per)..]);
        if g == "behind" && cut + older > 0 {
            let scope = day["only"].as_str().map_or(String::new(), |id| format!(" --board {}", arg(id)));
            let quiet = if older > 0 { format!(" ({older} with no change in {RECENT_DAYS} days)") } else { String::new() };
            s.push_str(&format!("  +{} more{quiet}: {cli} today{scope} --json\n", cut + older));
        } else if cut > 0 {
            s.push_str(&format!("  +{cut} more\n"));
        }
        if all - older > rows.len().min(per) as u64 {
            hidden = true;
            if g == "waiting" {
                let scope = day["only"].as_str().map_or("--all".to_string(), |id| format!("--board {}", arg(id)));
                s.push_str(&format!("  all {all}, one by one with the last news: {cli} requests {scope}\n"));
            }
        }
    }
    if hidden {
        s.push_str("every card: today --json\n");
    }
    if let Some(n) = day["blocked"].as_u64().filter(|n| *n > 0) {
        s.push_str(&format!("{n} blocked by others\n"));
    }
    s
}

/// Returns the text of Today (see `special::today::gather`), at most `LIMIT` characters: a line saying whether it covers every board or one (and that nothing was finished today, when so), then every group shows as many rows as fit, the same maximum for all, and counts the rest, with the commands that show it, `cli` being how to run devboard; a day with no rows reads `nothing waiting, in progress, behind or finished today`.
pub fn text(day: &Value, cli: &str) -> String {
    let none = day["finished"].as_array().is_none_or(Vec::is_empty);
    let scope = day["only"].as_str().map_or("Every board".to_string(), |id| format!("Board {id}"));
    let head = format!("{scope}{}\n", if none { " · nothing finished today yet" } else { "" });
    let room = LIMIT - head.chars().count();
    let s = (1..=40).rev().map(|per| build(day, per, cli)).find(|s| s.chars().count() <= room).unwrap_or_else(|| build(day, 0, cli));
    if s.is_empty() { "nothing waiting, in progress, behind or finished today\n".into() } else { format!("{head}{s}") }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn what_lost_in_a_sync_is_listed_with_who_kept_theirs() {
        assert_eq!(swapped(&[]), "");
        let text = json!({"board": "s", "card": "1", "card_title": "Hero", "field": "md", "lost": ["# Hero", "- [ ] from a"], "kept": ["# Hero", "- [ ] from b"], "kept_by": "bia"});
        let title = json!({"board": "s", "card": "1", "card_title": "Hero", "field": "title", "lost": "Hero A", "kept": "Hero", "kept_by": "bia"});
        let said = swapped(&[text, title.clone()]);
        assert!(said.starts_with("Changes of yours that lost to a newer one (2)"), "{said}");
        assert!(said.contains("- Hero [s:1] · text: yours \"- [ ] from a\", theirs stayed (bia)\n- Hero [s:1] · title: yours \"Hero A\", stayed \"Hero\" (bia)\n"), "{said}");
        assert!(swapped(&vec![title; 7]).ends_with("  +2 more\n"));
    }

    #[test]
    fn text_shows_what_matters_in_each_group() {
        let day = json!({
            "date": "2026-12-23",
            "waiting": [{"board": "a", "id": "1", "title": "Pick a name", "ask": "Which\none?", "next": "wait", "more": 2}],
            "doing": [{"board": "a", "id": "2", "title": "Import", "agents": ["claude"], "progress": 40, "next": "the page", "parent": {"id": "9", "title": "Launch"}, "more": 0}, {"board": "a", "id": "4", "title": "Memory", "agents": ["ana", "bia"], "more": 1}],
            "behind": [{"board": "b", "id": "3", "title": "Sync", "stale": {"why": "commits", "commits": 6}, "more": 0}],
            "finished": [],
            "blocked": 73,
        });
        assert_eq!(
            text(&day, "devboard"),
            "Every board · nothing finished today yet\nWaiting for you (3 cards in 1 front)\n- Pick a name [a:1] · Which one? · +2 under it\n  all 3, one by one with the last news: devboard requests --all\nIn progress (3 cards in 2 fronts)\n- Import [a:2] · in Launch · claude · 40% · next: the page\n- Memory [a:4] · 2 agents: ana, bia · +1 under it\nBehind (1)\n- Sync [b:3] · 6 commit(s) since the last note\nevery card: today --json\n73 blocked by others\n"
        );
    }

    #[test]
    fn text_stays_under_the_limit_and_counts_what_was_cut() {
        let rows: Vec<Value> = (0..150).map(|i| json!({"board": "quadro", "id": i.to_string(), "title": "ação ".repeat(40), "ask": "é".repeat(300), "next": "ç".repeat(300), "stale": {"why": "silent", "since": "2026-12-20T10:00:00-03:00"}, "more": 0})).collect();
        let day = json!({"date": "2026-12-23", "waiting": rows, "doing": rows, "behind": rows, "finished": rows});
        let s = text(&day, "devboard");
        assert!(s.chars().count() <= LIMIT, "{}", s.chars().count());
        assert!(HEADINGS.iter().all(|h| s.contains(&format!("{h} (150)\n"))) && s.matches(" more\n").count() == 3 && s.contains("  +147 more: devboard today --json\n") && s.contains("every card: today --json\n"), "{s}");
        assert!(s.contains("  all 150, one by one with the last news: devboard requests --all\n"), "{s}");
    }

    #[test]
    fn behind_shows_the_recent_cards_and_counts_the_old_ones() {
        let row = |id: &str, at: &str, more: u64| json!({"board": "a", "id": id, "title": "T", "updated": at, "stale": {"why": "commits", "commits": 6}, "more": more});
        let mut day = json!({"date": "2026-12-23", "behind": [row("1", "2026-12-20T10:00:00-03:00", 0), row("2", "2026-12-09T10:00:00-03:00", 0), row("3", "2026-12-01T10:00:00-03:00", 1), row("4", "2026-11-01T10:00:00-03:00", 0)]});
        assert_eq!(
            text(&day, "devboard"),
            "Every board · nothing finished today yet\nBehind (5 cards in 4 fronts)\n- T [a:1] · 6 commit(s) since the last note\n- T [a:2] · 6 commit(s) since the last note\n  +3 more (3 with no change in 14 days): devboard today --json\n"
        );
        day["behind"] = (1..=5).map(|i| row(&i.to_string(), "2026-12-20T10:00:00-03:00", 1)).chain([row("6", "2026-11-01T10:00:00-03:00", 0)]).collect();
        let s = text(&day, "devboard");
        assert!(s.contains("Behind (11 cards in 6 fronts)\n") && s.matches("- T [").count() == 3, "{s}");
        assert!(s.ends_with("  +5 more (1 with no change in 14 days): devboard today --json\nevery card: today --json\n"), "{s}");
        day["only"] = json!("a");
        day["behind"] = json!([row("4", "2026-11-01T10:00:00-03:00", 0)]);
        assert!(text(&day, "devboard").ends_with("Behind (1)\n  +1 more (1 with no change in 14 days): devboard today --board a --json\n"));
    }

    #[test]
    fn the_command_that_lists_what_waits_shows_only_when_a_card_is_hidden() {
        let day = |more: u64| json!({"only": "a", "waiting": [{"board": "a", "id": "1", "title": "Pick", "more": more}]});
        assert!(text(&day(1), "devboard").ends_with("  all 2, one by one with the last news: devboard requests --board a\nevery card: today --json\n"));
        assert!(text(&day(0), "devboard").ends_with("- Pick [a:1]\n"));
    }

    #[test]
    fn a_stopped_agent_comes_first() {
        let day = json!({"calls": [{"board": "a", "id": "1", "by": "deploy", "for": "chief", "text": "may I go?", "since": "2026-12-27T16:22:00-03:00"}]});
        let s = text(&day, "devboard");
        assert!(s.contains("Stopped, waiting for another agent (1)\n- deploy waits for chief since ") && s.contains(" [a:1] · may I go?\n"), "{s}");
    }

    #[test]
    fn an_empty_day_says_so() {
        let one = json!({"only": "a", "waiting": [], "doing": [], "behind": [], "finished": [{"board": "a", "id": "1", "title": "Done"}]});
        assert!(text(&one, "devboard").starts_with("Board a\nFinished today (1)\n"), "{}", text(&one, "devboard"));
        assert_eq!(text(&json!({"date": "2026-12-23"}), "devboard"), "nothing waiting, in progress, behind or finished today\n");
    }
}
