use crate::cli::today::clip;
use crate::model::text::{flat, pretty};
use crate::model::text::truthy;
use crate::store::read::state_of;
use serde_json::{Map, Value};
use std::io::Write;

thread_local! {
    static CAPTURE: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// Appends `text` to this thread's capture buffer and returns true while `capture` runs on this thread; returns false otherwise.
fn captured(text: &str) -> bool {
    CAPTURE.with(|c| c.borrow_mut().as_mut().map(|b| b.push_str(text)).is_some())
}

/// Runs `f` with everything `out` and `warn` write on this thread collected instead of printed, and returns `f`'s result with the collected text. Nested calls collect into the innermost buffer.
pub fn capture<T>(f: impl FnOnce() -> T) -> (T, String) {
    let outer = CAPTURE.with(|c| c.borrow_mut().replace(String::new()));
    let r = f();
    let text = CAPTURE.with(|c| std::mem::replace(&mut *c.borrow_mut(), outer)).unwrap_or_default();
    (r, text)
}

/// Returns whether `DEVBOARD_LANG` asks for Portuguese; every other value, and none, means English.
pub fn portuguese() -> bool {
    std::env::var("DEVBOARD_LANG").is_ok_and(|l| l.to_lowercase().starts_with("pt"))
}

/// Returns whether what this command prints is in Portuguese: `DEVBOARD_LANG` asks for it (see `portuguese`), whoever runs the command, and no program reads the text, which is so with `--json`, whole or shortened, and while `capture` runs, as for MCP.
fn speaks_portuguese() -> bool {
    portuguese() && !CAPTURE.with(|c| c.borrow().is_some()) && !std::env::args_os().any(|a| a.to_str().is_some_and(|a| a.len() > 2 && "--json".starts_with(a)))
}

/// Returns `pt` when this command answers in Portuguese (see `speaks_portuguese`), else `en`.
pub fn either(en: impl Into<String>, pt: impl Into<String>) -> String {
    if speaks_portuguese() { pt.into() } else { en.into() }
}

/// Returns error `e` as the terminal shows it, empty for one that shows nothing. In English it is `BoardError::render`. When the command answers in Portuguese (see `speaks_portuguese`) it starts with `erro: ` or `conflito: ` and the error, and what helps comes after: the words of the terminal (see `codes::terminal`), else those of the page with the original message on the next line, else the message in English. A failure of the Cloud is told in the words of the page (see `codes::cloud`) in both languages.
pub fn error_text(e: &crate::error::BoardError) -> String {
    use crate::error::BoardError::{Claimed, Conflict};
    use crate::server::codes;
    let pt = speaks_portuguese();
    let told = codes::cloud(e, pt);
    if !pt {
        return told.map_or_else(|| e.render(), |t| format!("error: {t}"));
    }
    let text = e.message();
    if text.is_empty() {
        return text;
    }
    let head = if matches!(e, Claimed(_) | Conflict(..)) { "conflito" } else { "erro" };
    let said = told.or_else(|| codes::terminal(&text)).or_else(|| codes::portuguese(&text).map(|pt| format!("{pt}\n{text}")));
    format!("{head}: {}", said.unwrap_or(text))
}

/// Writes one warning line to stderr, or into the buffer of a running `capture`.
pub fn warn(line: &str) {
    if !captured(&format!("{line}
")) {
        eprintln!("{line}");
    }
}

/// Writes text to stdout as is, ignoring a closed pipe, or into the buffer of a running `capture`.
pub fn out(text: &str) {
    let _ = say(text);
}

/// Writes text like `out` and returns the error of a stdout nobody reads any more.
pub fn say(text: &str) -> std::io::Result<()> {
    if captured(text) {
        return Ok(());
    }
    let mut o = std::io::stdout().lock();
    o.write_all(text.as_bytes())?;
    o.flush()
}

pub use crate::model::text::plain;

/// Returns a value as devboard prints it in history and show: `—` for null or an empty list, a list joined with `, `, anything else through `flat`.
pub fn fmt_value(v: &Value) -> String {
    match v {
        Value::Null => "—".into(),
        Value::Array(a) if a.is_empty() => "—".into(),
        Value::Array(a) => a.iter().map(flat).collect::<Vec<_>>().join(", "),
        other => flat(other),
    }
}

/// Returns `s` right-aligned to `width` characters, or unchanged when longer.
fn rjust(s: &str, width: usize) -> String {
    let n = s.chars().count();
    if n >= width { s.to_string() } else { format!("{}{s}", " ".repeat(width - n)) }
}

/// Returns `s` left-aligned to `width` characters, or unchanged when longer.
fn ljust(s: &str, width: usize) -> String {
    let n = s.chars().count();
    if n >= width { s.to_string() } else { format!("{s}{}", " ".repeat(width - n)) }
}

/// Returns the one-line form of a card: `{id:>4} {column:<7} {pct:>4} {prio:<3} {title}`, then ` | subtask of: <parent>`, ` | subtasks: <done>/<total> done` with `, <n> delivered and to be checked` when some are (see `Board::build_view`) and, when the card has a checklist too, ` | own items: <done>/<total>`, ` | for: …`, ` | blocked: …`, ` | waiting: …`, ` | next: …` (left out for a card that is done), ` | inbox: N`, ` | asked the user: N`, ` | files: N`, ` | archived`, ` | stale` (a card behind the work, see `derive::Pulse::stale`) and ` | claimed: <agent> (until <short time>)` for each one that is set.
pub fn line(c: &Map<String, Value>) -> String {
    let get = |k: &str| c.get(k).unwrap_or(&Value::Null);
    let pct = match get("progress") {
        Value::Null => "—".to_string(),
        v => format!("{}%", plain(v)),
    };
    let prio = if truthy(c.get("priority")) { format!("P{}", plain(get("priority"))) } else { "-".into() };
    let mut s = format!(
        "{} {} {} {} {}",
        rjust(&plain(get("id")), 4),
        ljust(&plain(get("column")), 7),
        rjust(&pct, 4),
        ljust(&prio, 3),
        flat(get("title"))
    );
    if truthy(c.get("parent")) {
        s.push_str(&format!(" | subtask of: {}", plain(get("parent"))));
    }
    if let Some([t, d]) = c.get("children").and_then(Value::as_array).map(Vec::as_slice) {
        s.push_str(&format!(" | subtasks: {}/{} done", plain(d), plain(t)));
        if truthy(c.get("to_check")) {
            s.push_str(&format!(", {} delivered and to be checked", plain(get("to_check"))));
        }
        if let Some([t, d]) = c.get("checklist").and_then(Value::as_array).map(Vec::as_slice) {
            s.push_str(&format!(" | own items: {}/{}", plain(d), plain(t)));
        }
    }
    for key in ["assignee", "blocked", "waiting", "next"] {
        if truthy(c.get(key)) && !(key == "next" && state_of(c) == Some("done")) {
            let label = if key == "assignee" { "for" } else { key };
            s.push_str(&format!(" | {label}: {}", flat(get(key))));
        }
    }
    if truthy(c.get("messages_open")) {
        s.push_str(&format!(" | inbox: {}", plain(get("messages_open"))));
    }
    if truthy(c.get("requests_open")) {
        s.push_str(&format!(" | asked the user: {}", plain(get("requests_open"))));
    }
    if truthy(c.get("files_count")) {
        s.push_str(&format!(" | files: {}", plain(get("files_count"))));
    }
    if truthy(c.get("archived")) {
        s.push_str(" | archived");
    }
    if truthy(c.get("candidate")) {
        s.push_str(&match c.get("waits") {
            Some(why) => format!(" | waits for the person's yes: {}", flat(why)),
            None => " | candidate, not approved".to_string(),
        });
    }
    if truthy(c.get("stale")) {
        s.push_str(" | stale");
    }
    if let Some(who) = crate::cli::crew::claimed(c) {
        s.push_str(&format!(" | claimed: {who}"));
    }
    s
}

/// Returns the one-line answer of a write on a card whose view went from `was` to `now`: `saved`, each field that changed as `<field>: <new value>`, or only its name when the value has more than 20 characters, `column <a> → <b>` and the texts of `more`, joined by ` · `; `nothing changed` when there is none of these; in Portuguese when the command answers in it (see `either`). The fields that only put the card in its column are left out when the column changed.
pub fn told(was: &Map<String, Value>, now: &Map<String, Value>, more: &[String]) -> String {
    let get = |m: &Map<String, Value>, k: &str| m.get(k).filter(|v| truthy(Some(v))).cloned().unwrap_or(Value::Null);
    let moved = get(was, "column") != get(now, "column");
    let mut parts = Vec::new();
    for k in crate::model::card::allowed_fields() {
        let new = get(now, k);
        if k != "progress" && get(was, k) != new && !(moved && matches!(k, "status" | "started")) {
            let new = fmt_value(&new);
            parts.push(if new.chars().count() > 20 { k.to_string() } else { format!("{k}: {new}") });
        }
    }
    if moved {
        parts.push(format!("{} {} → {}", either("column", "coluna"), plain(&get(was, "column")), plain(&get(now, "column"))));
    }
    parts.extend(more.iter().cloned());
    if parts.is_empty() {
        return either("nothing changed", "nada mudou");
    }
    format!("{} · {}", either("saved", "salvo"), parts.join(" · "))
}

/// Returns what field `k` lost in a sync, by `x` ({kept, lost}, and for the text `gone`, the lines that went), each value cut to 60 characters: `k: "<lost>" went, "<kept>" stayed`, or for the text how many lines went and the first of them.
fn left(k: &str, x: &Value) -> String {
    if k != crate::sync::TEXT {
        return format!("{k}: \"{}\" went, \"{}\" stayed", clip(&fmt_value(&x["lost"]), 60), clip(&fmt_value(&x["kept"]), 60));
    }
    let gone = x["gone"].as_array().map(Vec::as_slice).unwrap_or_default();
    match gone.first() {
        Some(l) => format!("text: \"{}\" went{}", clip(&plain(l), 60), if gone.len() > 1 { format!(" (+{} more lines)", gone.len() - 1) } else { String::new() }),
        None => "text: the older version went".into(),
    }
}

/// Returns the one-line form of an event, but for the lines a `text` event lists: the first 16 characters of its time with `T` as a space, `#<card>` when the event carries a card, who, the kind, the changes as `k: old → new` joined by `; `, what a `conflict` left out (see `left`), the note, with ` (corrects "<old text>")` when it corrects another (see `Board::renote`) and, when it has one, `(back: <way back to the agent session>)`, joined by single spaces.
pub fn ev_line(e: &Map<String, Value>) -> String {
    let changes = match e.get("changes") {
        Some(Value::Object(ch)) => ch
            .iter()
            .map(|(k, p)| {
                let pair = p.as_array().cloned().unwrap_or_default();
                let old = pair.first().cloned().unwrap_or(Value::Null);
                let new = pair.get(1).cloned().unwrap_or(Value::Null);
                format!("{k}: {} → {}", fmt_value(&old), fmt_value(&new))
            })
            .collect::<Vec<_>>()
            .join("; "),
        _ => String::new(),
    };
    let ts: String = e.get("ts").and_then(Value::as_str).unwrap_or("").chars().take(16).collect::<String>().replace('T', " ");
    let mut head = vec![ts];
    if let Some(card) = e.get("card").filter(|c| !c.is_null()) {
        head.push(format!("#{}", plain(card)));
    }
    head.push(crate::store::owner::signed(e, "by"));
    head.push(e.get("kind").map(plain).unwrap_or_default());
    if !changes.is_empty() {
        head.push(changes);
    }
    head.extend(e.get("fields").and_then(Value::as_object).filter(|_| e.get("kind").is_some_and(|k| k == "conflict")).map(|f| f.iter().map(|(k, x)| left(k, x)).collect::<Vec<_>>().join("; ")));
    if let Some(n) = e.get("note").filter(|n| truthy(Some(n))) {
        head.push(if e.get("kind").is_some_and(|k| k == "text") { plain(n) } else { flat(n) });
    }
    if let Some(was) = e.get("was").filter(|_| e.contains_key("fixes")) {
        head.push(format!("(corrects \"{}\")", flat(was)));
    }
    if let Some(b) = e.get("back").and_then(Value::as_str) {
        head.push(format!("(back: {b})"));
    }
    head.join(" ")
}

/// Returns who wrote event `e` of person `owner`: that name when the person wrote it themself, else the agent followed by ` (agent)`.
pub fn signed_name(e: &Map<String, Value>, owner: &str) -> String {
    let by = e.get("by").map(plain).unwrap_or_default();
    if matches!(by.as_str(), "human" | "user") || by.trim_start_matches("user:").eq_ignore_ascii_case(owner) { owner.to_string() } else { format!("{by} (agent)") }
}

/// Returns `ev_line` of an event on one line of at most `max` characters, and whether anything was cut: each side of a change is cut to 60 characters, so the old and the new value both show, then the line before `(back: …)`, which stays whole and counts in `max`.
pub fn ev_short(e: &Map<String, Value>, max: usize) -> (String, bool) {
    let mut e = e.clone();
    let whole = ev_line(&e).split_whitespace().collect::<Vec<_>>().join(" ");
    let back = e.remove("back").and_then(|b| b.as_str().map(|b| format!(" (back: {b})"))).unwrap_or_default();
    if let Some(Value::Object(ch)) = e.get_mut("changes") {
        for v in ch.values_mut().filter_map(Value::as_array_mut).flatten() {
            *v = Value::String(clip(&fmt_value(v), 60));
        }
    }
    let line = clip(&ev_line(&e), max.saturating_sub(back.chars().count()).max(60)) + &back;
    let cut = line != whole;
    (line, cut)
}

/// Returns JSON indented by 2 with non-ASCII kept, followed by a newline.
pub fn json_out(v: &Value) -> String {
    pretty(v) + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_long_event_becomes_one_short_line_with_both_values_and_its_way_back() {
        let ev = |v: Value| v.as_object().cloned().unwrap();
        let (old, new) = (format!("antigo\n{}", "ção ".repeat(200)), format!("novo {}", "x".repeat(900)));
        let long = ev(json!({"ts": "2026-12-24T10:00:00-03:00", "by": "ana", "kind": "set", "changes": {"brief": [old, new]}, "note": "n ".repeat(300), "back": "claude --resume s1"}));
        let (line, cut) = ev_short(&long, 158);
        assert!(cut && line.chars().count() <= 158 && !line.contains('\n'), "{line}");
        assert!(line.starts_with("2026-12-24 10:00 ana set brief: antigo ção") && line.contains(" → novo x") && line.ends_with("… (back: claude --resume s1)"), "{line}");
        let short = ev(json!({"ts": "2026-12-24T10:00:00-03:00", "by": "ana", "kind": "set", "changes": {"next": [null, "a"], "tags": [[], ["x", "y"]]}}));
        assert_eq!(ev_short(&short, 158), (ev_line(&short), false));
    }
}
