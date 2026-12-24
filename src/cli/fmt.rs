use crate::model::text::pretty;
use crate::model::text::truthy;
use crate::model::time::short_time;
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

/// Returns a value as devboard prints it in history and show: `—` for null or an empty list, a list joined with `, `, anything else through `plain`.
pub fn fmt_value(v: &Value) -> String {
    match v {
        Value::Null => "—".into(),
        Value::Array(a) if a.is_empty() => "—".into(),
        Value::Array(a) => a.iter().map(plain).collect::<Vec<_>>().join(", "),
        other => plain(other),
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

/// Returns the one-line form of a card: `{id:>4} {column:<7} {pct:>4} {prio:<3} {title}`, then ` | subtask of: <parent>`, ` | subtasks: <done>/<total> done`, ` | for: …`, ` | blocked: …`, ` | waiting: …`, ` | next: …` (left out for a card that is done), ` | inbox: N`, ` | asked the user: N`, ` | files: N`, ` | archived`, ` | stale` (a card behind the work, see `derive::Pulse::stale`) and ` | claimed: <agent> (until <short time>)` for each one that is set.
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
        plain(get("title"))
    );
    if truthy(c.get("parent")) {
        s.push_str(&format!(" | subtask of: {}", plain(get("parent"))));
    }
    if let Some([t, d]) = c.get("children").and_then(Value::as_array).map(Vec::as_slice) {
        s.push_str(&format!(" | subtasks: {}/{} done", plain(d), plain(t)));
    }
    for key in ["assignee", "blocked", "waiting", "next"] {
        if truthy(c.get(key)) && !(key == "next" && state_of(c) == Some("done")) {
            let label = if key == "assignee" { "for" } else { key };
            s.push_str(&format!(" | {label}: {}", plain(get(key))));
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
    if truthy(c.get("stale")) {
        s.push_str(" | stale");
    }
    if let Some(Value::Object(cl)) = c.get("claimed_by") {
        let until = cl.get("until").map(plain).unwrap_or_default();
        s.push_str(&format!(" | claimed: {} (until {})", cl.get("agent").map(plain).unwrap_or_default(), short_time(&until)));
    }
    s
}

/// Returns the one-line form of an event: the first 16 characters of its time with `T` as a space, `#<card>` when the event carries a card, who, the kind, the changes as `k: old → new` joined by `; `, the note and, when it has one, `(back: <way back to the agent session>)`, joined by single spaces.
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
    head.push(e.get("by").map(plain).unwrap_or_default());
    head.push(e.get("kind").map(plain).unwrap_or_default());
    if !changes.is_empty() {
        head.push(changes);
    }
    if let Some(n) = e.get("note").filter(|n| truthy(Some(n))) {
        head.push(plain(n));
    }
    if let Some(b) = e.get("back").and_then(Value::as_str) {
        head.push(format!("(back: {b})"));
    }
    head.join(" ")
}

/// Returns JSON indented by 2 with non-ASCII kept, followed by a newline.
pub fn json_out(v: &Value) -> String {
    pretty(v) + "\n"
}
