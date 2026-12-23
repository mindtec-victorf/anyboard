use crate::cli::fmt::plain;
use crate::model::time::short_time;
use serde_json::Value;

/// The most characters `text` returns.
pub const LIMIT: usize = 2000;

/// The heading of each group of `special::today::GROUPS`, in the same order.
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

/// Returns the line of row `r` in group `g`: `- <title> [<board>:<card>]`, then what matters there: the request or the next action when waiting, every agent on it (their number first when there are several), the progress and the next action when in progress, and why when behind; `+N under it` ends it when it stands for N other cards.
fn line(g: &str, r: &Value) -> String {
    let of = |k: &str| r[k].as_str().filter(|s| !s.is_empty());
    let mut parts = vec![format!("- {} [{}:{}]", clip(of("title").unwrap_or(""), 60), plain(&r["board"]), plain(&r["id"]))];
    match g {
        "waiting" => parts.extend(of("ask").or(of("next")).map(|t| clip(t, 90))),
        "doing" => {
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

/// Returns Today with at most `per` rows in each group: per group that has rows, its heading with how many cards there are (and in how many fronts, when a row stands for more than one card), the rows, and `  +N more` for those left out; then `every card: today --json` when some were, `<n> blocked by others` when there are any.
fn build(day: &Value, per: usize) -> String {
    let (mut s, mut cut) = (String::new(), false);
    for (g, heading) in crate::special::today::GROUPS.into_iter().zip(HEADINGS) {
        let rows = day[g].as_array().map(Vec::as_slice).unwrap_or_default();
        if rows.is_empty() {
            continue;
        }
        let cards = |rows: &[Value]| rows.iter().map(|r| 1 + r["more"].as_u64().unwrap_or(0)).sum::<u64>();
        let all = cards(rows);
        let fronts = if all > rows.len() as u64 { format!(" cards in {} front{}", rows.len(), if rows.len() == 1 { "" } else { "s" }) } else { String::new() };
        s.push_str(&format!("{heading} ({all}{fronts})\n"));
        s.extend(rows.iter().take(per).map(|r| line(g, r)));
        if rows.len() > per {
            s.push_str(&format!("  +{} more\n", cards(&rows[per..])));
            cut = true;
        }
    }
    if cut {
        s.push_str("what waits for you, with the last news: requests · every card: today --json\n");
    }
    if let Some(n) = day["blocked"].as_u64().filter(|n| *n > 0) {
        s.push_str(&format!("{n} blocked by others\n"));
    }
    s
}

/// Returns the text of Today (see `special::today::gather`), at most `LIMIT` characters: a line saying whether it covers every board or one (and that nothing was finished today, when so), then every group shows as many rows as fit, the same maximum for all, and counts the rest; a day with no rows reads `nothing waiting, in progress, behind or finished today`.
pub fn text(day: &Value) -> String {
    let none = day["finished"].as_array().is_none_or(Vec::is_empty);
    let scope = day["only"].as_str().map_or("Every board".to_string(), |id| format!("Board {id}"));
    let head = format!("{scope}{}\n", if none { " · nothing finished today yet" } else { "" });
    let room = LIMIT - head.chars().count();
    let s = (1..=40).rev().map(|per| build(day, per)).find(|s| s.chars().count() <= room).unwrap_or_else(|| build(day, 0));
    if s.is_empty() { "nothing waiting, in progress, behind or finished today\n".into() } else { format!("{head}{s}") }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn text_shows_what_matters_in_each_group() {
        let day = json!({
            "date": "2026-12-23",
            "waiting": [{"board": "a", "id": "1", "title": "Pick a name", "ask": "Which\none?", "next": "wait", "more": 2}],
            "doing": [{"board": "a", "id": "2", "title": "Import", "agents": ["claude"], "progress": 40, "next": "the page", "more": 0}, {"board": "a", "id": "4", "title": "Memory", "agents": ["ana", "bia"], "more": 1}],
            "behind": [{"board": "b", "id": "3", "title": "Sync", "stale": {"why": "commits", "commits": 6}, "more": 0}],
            "finished": [],
            "blocked": 73,
        });
        assert_eq!(
            text(&day),
            "Every board · nothing finished today yet\nWaiting for you (3 cards in 1 front)\n- Pick a name [a:1] · Which one? · +2 under it\nIn progress (3 cards in 2 fronts)\n- Import [a:2] · claude · 40% · next: the page\n- Memory [a:4] · 2 agents: ana, bia · +1 under it\nBehind (1)\n- Sync [b:3] · 6 commit(s) since the last note\n73 blocked by others\n"
        );
    }

    #[test]
    fn text_stays_under_the_limit_and_counts_what_was_cut() {
        let rows: Vec<Value> = (0..150).map(|i| json!({"board": "quadro", "id": i.to_string(), "title": "ação ".repeat(40), "ask": "é".repeat(300), "next": "ç".repeat(300), "stale": {"why": "silent", "since": "2026-12-20T10:00:00-03:00"}, "more": 0})).collect();
        let day = json!({"date": "2026-12-23", "waiting": rows, "doing": rows, "behind": rows, "finished": rows});
        let s = text(&day);
        assert!(s.chars().count() <= LIMIT, "{}", s.chars().count());
        assert!(HEADINGS.iter().all(|h| s.contains(&format!("{h} (150)\n"))) && s.matches(" more\n").count() == 4 && s.contains("every card: today --json\n"), "{s}");
    }

    #[test]
    fn an_empty_day_says_so() {
        let one = json!({"only": "a", "waiting": [], "doing": [], "behind": [], "finished": [{"board": "a", "id": "1", "title": "Done"}]});
        assert!(text(&one).starts_with("Board a\nFinished today (1)\n"), "{}", text(&one));
        assert_eq!(text(&json!({"date": "2026-12-23"})), "nothing waiting, in progress, behind or finished today\n");
    }
}
