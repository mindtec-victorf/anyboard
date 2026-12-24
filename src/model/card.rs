use crate::error::{BoardError, Result};
use crate::model::derive::COLUMNS;
use crate::model::ids::normalize_assignee;
use chrono::{NaiveDate, NaiveDateTime};
use serde_json::{Map, Value};

pub const FIELD_ORDER: [&str; 26] = [
    "id", "title", "parent", "status", "started", "progress", "blocked", "waiting", "assignee", "priority", "rank", "tags", "refs", "related", "color", "cover", "kind", "url", "archived",
    "estimate", "spent", "due", "situation", "next", "brief", "updated",
];
pub const TEXT_FIELDS: [&str; 8] = ["title", "blocked", "waiting", "estimate", "spent", "situation", "next", "brief"];

pub const DUE_FORMAT: &str = "due must be a date YYYY-MM-DD or a local date and time YYYY-MM-DDTHH:MM";

/// Returns the sort key of a due date: a date with a time (`YYYY-MM-DDTHH:MM`) as it is, a bare date as that day ending at `T24:00`, so a deadline without a time sorts and compares after every time of its day.
pub fn due_key(due: &str) -> String {
    if due.len() == 10 { format!("{due}T24:00") } else { due.to_string() }
}

/// Returns the card fields a write may change, sorted: every field of FIELD_ORDER except `id` and `updated`.
pub fn allowed_fields() -> Vec<&'static str> {
    let mut v: Vec<&str> = FIELD_ORDER.iter().copied().filter(|f| *f != "id" && *f != "updated").collect();
    v.sort_unstable();
    v
}

/// Returns the card file text: the fields of FIELD_ORDER in that order (unknown keys dropped, null and empty lists dropped) as JSON indented by 2 with non-ASCII kept, followed by a newline; the same card always gives the same bytes.
pub fn canonical(card: &Map<String, Value>) -> String {
    let mut out = Map::new();
    for k in FIELD_ORDER {
        match card.get(k) {
            None | Some(Value::Null) => {}
            Some(Value::Array(a)) if a.is_empty() => {}
            Some(v) => {
                out.insert(k.to_string(), v.clone());
            }
        }
    }
    let mut s = crate::model::text::pretty(&Value::Object(out));
    s.push('\n');
    s
}

/// Returns true when `s` is a delivery reference: `<kind>:<approved screen>@<url>`, an approved screen and the real page to compare with it, with all three parts. The kind is a word of lowercase letters, digits, `+`, `-` and `.` that begins with a letter and tells people and agents where the screen is; no kind has a meaning here, and nothing is run or opened. `check:`, the command of an earlier version, is no reference, like anything else stored on a card: it asks for no proof.
pub fn is_ref(s: &str) -> bool {
    let word = |k: &str| k.starts_with(|c: char| c.is_ascii_lowercase()) && k.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "+-.".contains(c));
    s.split_once(':')
        .filter(|(kind, _)| word(kind) && *kind != "check")
        .and_then(|(_, rest)| rest.split_once('@'))
        .is_some_and(|(screen, url)| !screen.trim().is_empty() && !url.trim().is_empty())
}

/// Returns a color as `#rrggbb` in lowercase, or fails with `<what> must be a color #rrggbb (empty clears)` when `v` is not six hex digits after `#`.
pub fn check_color(what: &str, v: &str) -> Result<String> {
    let t = v.trim();
    let ok = t.len() == 7 && t.starts_with('#') && t[1..].bytes().all(|c| c.is_ascii_hexdigit());
    if ok { Ok(t.to_ascii_lowercase()) } else { Err(BoardError::Usage(format!("{what} must be a color #rrggbb (empty clears)"))) }
}

/// Returns whether a JSON value is an integer (not a bool, not a float) at least `low`.
fn int_at_least(v: &Value, low: i64) -> bool {
    match v {
        Value::Number(n) if !n.is_f64() => n.as_i64().is_some_and(|i| i >= low),
        _ => false,
    }
}

/// Validates and normalises card changes in their given order, failing on the first problem: unknown fields, text fields that are not text (text is stripped and empty becomes null; title may not be empty), status that is not null or a valid id (whether the board has that column is checked by the board), parent that is not null, empty (null) or a valid card id, non-bool started, an archived that is not true/false (false is stored as null), progress outside 0–100, priority below 1, tags that are not non-empty texts (stripped and de-duplicated in order), related that is not a list of `<board>:<card>` (or `<board>/<card>`) refs (stored as `<board>:<card>`, de-duplicated in order), rank that is not a finite number within 1e15, a color that is not `#rrggbb` (lowercased; empty is null), a cover that is not text (stripped; empty is null; whether it names an image attached to the card is checked by the board), a kind that is not `divider` or `link` (empty is null, a regular card), a url that does not start with `http://`, `https://` or `#/` (empty is null), an invalid assignee (normalised, repos resolved against the process directory) and due dates that are not real YYYY-MM-DD dates; every message matches devboard 0.7 word for word.
pub fn validate_changes(changes: Map<String, Value>) -> Result<Map<String, Value>> {
    let cwd = std::env::current_dir().unwrap_or_default();
    let err = |m: String| Err(BoardError::Usage(m));
    let mut out = Map::new();
    for (k, v) in changes {
        let fields = allowed_fields();
        if !fields.contains(&k.as_str()) {
            return err(format!("unknown field {}; allowed: {}", crate::model::text::quoted(&k), fields.join(", ")));
        }
        let value = if TEXT_FIELDS.contains(&k.as_str()) {
            let text = match &v {
                Value::Null => String::new(),
                Value::String(s) => s.clone(),
                _ => return err(format!("{k} must be text")),
            };
            let t = text.trim();
            if t.is_empty() {
                if k == "title" {
                    return err("title cannot be empty".into());
                }
                Value::Null
            } else {
                Value::String(t.to_string())
            }
        } else {
            match k.as_str() {
                "status" => {
                    if !v.is_null() && !v.as_str().is_some_and(|s| COLUMNS.contains(&s) || crate::model::ids::check_id("column", s).is_ok()) {
                        return err("status must be one of todo, blocked, doing, final, done (or null for automatic)".into());
                    }
                    v
                }
                "parent" => match &v {
                    Value::Null => Value::Null,
                    Value::String(s) if s.trim().is_empty() => Value::Null,
                    Value::String(s) => {
                        crate::model::ids::check_id("card", s.trim())?;
                        Value::String(s.trim().to_string())
                    }
                    Value::Number(n) if !n.is_f64() => Value::String(n.to_string()),
                    _ => return err("parent must be a card id or null".into()),
                },
                "color" => match &v {
                    Value::Null => Value::Null,
                    Value::String(s) if s.trim().is_empty() => Value::Null,
                    Value::String(s) => Value::String(check_color("color", s)?),
                    _ => return err("color must be a color #rrggbb (empty clears)".into()),
                },
                "cover" => match &v {
                    Value::Null => Value::Null,
                    Value::String(s) if s.trim().is_empty() => Value::Null,
                    Value::String(s) => Value::String(s.trim().to_string()),
                    _ => return err("cover must be the name of an image attached to the card (empty clears)".into()),
                },
                "kind" => match &v {
                    Value::Null => Value::Null,
                    Value::String(s) if s.trim().is_empty() => Value::Null,
                    Value::String(s) if matches!(s.trim(), "divider" | "link") => Value::String(s.trim().to_string()),
                    _ => return err("kind must be divider or link (empty: a regular card)".into()),
                },
                "url" => match &v {
                    Value::Null => Value::Null,
                    Value::String(s) if s.trim().is_empty() => Value::Null,
                    Value::String(s) if ["http://", "https://", "#/"].iter().any(|p| s.trim().starts_with(p)) => Value::String(s.trim().to_string()),
                    _ => return err("url must start with http://, https:// or #/ (a board or card of this page; empty clears)".into()),
                },
                "archived" => match &v {
                    Value::Bool(true) => v,
                    Value::Bool(false) | Value::Null => Value::Null,
                    _ => return err("archived must be true/false".into()),
                },
                "started" => {
                    if !v.is_boolean() {
                        return err("started must be true/false".into());
                    }
                    v
                }
                "progress" => {
                    if !(v.is_null() || (int_at_least(&v, 0) && v.as_i64().unwrap_or(101) <= 100)) {
                        return err("progress must be an integer 0-100 or null".into());
                    }
                    v
                }
                "priority" => {
                    if !(v.is_null() || int_at_least(&v, 1)) {
                        return err("priority must be an integer >= 1 or null".into());
                    }
                    v
                }
                "tags" => {
                    let bad = || BoardError::Usage("tags must be a list of non-empty texts".into());
                    let list = v.as_array().ok_or_else(bad)?;
                    let mut seen: Vec<String> = Vec::new();
                    for t in list {
                        let s = t.as_str().map(str::trim).filter(|s| !s.is_empty()).ok_or_else(bad)?;
                        if !seen.iter().any(|x| x == s) {
                            seen.push(s.to_string());
                        }
                    }
                    Value::Array(seen.into_iter().map(Value::String).collect())
                }
                "refs" => {
                    let bad = || BoardError::Usage("a reference is an approved screen and its real page: <kind>:<approved screen>@<url>".into());
                    let list = v.as_array().ok_or_else(bad)?;
                    let mut seen: Vec<String> = Vec::new();
                    for r in list {
                        let s = r.as_str().map(str::trim).filter(|s| crate::model::card::is_ref(s)).ok_or_else(bad)?;
                        if !seen.iter().any(|x| x == s) {
                            seen.push(s.to_string());
                        }
                    }
                    Value::Array(seen.into_iter().map(Value::String).collect())
                }
                "related" => {
                    let bad = || BoardError::Usage("related must be a list of <board>:<card>".into());
                    let mut seen: Vec<String> = Vec::new();
                    for r in v.as_array().ok_or_else(bad)? {
                        let r = crate::special::parse_ref(r.as_str().ok_or_else(bad)?.trim()).map_err(|_| bad())?;
                        if !seen.contains(&r) {
                            seen.push(r);
                        }
                    }
                    Value::Array(seen.into_iter().map(Value::String).collect())
                }
                "rank" => {
                    let ok = match &v {
                        Value::Null => true,
                        Value::Number(n) => n.as_f64().is_some_and(|f| f.is_finite() && f.abs() <= 1e15),
                        _ => false,
                    };
                    if !ok {
                        return err("rank must be a number (the card's place in its column; lower goes first) or null".into());
                    }
                    v
                }
                "assignee" => match &v {
                    Value::Null => Value::Null,
                    Value::String(s) if s.is_empty() => Value::Null,
                    Value::String(s) => Value::String(normalize_assignee(s, &cwd)?),
                    other => Value::String(normalize_assignee(&other.to_string(), &cwd)?),
                },
                "due" => {
                    if !v.is_null() {
                        let ok = v.as_str().is_some_and(|s| {
                            let b = s.as_bytes();
                            let shape = |(i, c): (usize, &u8)| match i {
                                4 | 7 => *c == b'-',
                                10 => *c == b'T',
                                13 => *c == b':',
                                _ => c.is_ascii_digit(),
                            };
                            (b.len() == 10 || b.len() == 16)
                                && b.iter().enumerate().all(shape)
                                && (NaiveDate::parse_from_str(s, "%Y-%m-%d").is_ok() || NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M").is_ok())
                        });
                        if !ok {
                            return err(DUE_FORMAT.into());
                        }
                    }
                    v
                }
                _ => v,
            }
        };
        out.insert(k, value);
    }
    Ok(out)
}
