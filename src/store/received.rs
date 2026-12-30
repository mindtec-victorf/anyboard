use crate::model::card::{allowed_fields, check_color, validate_changes};
use crate::model::ids::is_id;
use serde_json::{json, Map, Value};

/// Returns whether field `k` of a card that came from another machine may hold `v`: null, or what a write here accepts (see `validate_changes`). The person or agent a card is for may name a folder of the other machine, so any text on one line is accepted there, and the references of an earlier version stay, as any list of texts. A field this version does not know is accepted as it came.
fn fits(k: &str, v: &Value) -> bool {
    match k {
        "title" => v.as_str().is_some_and(|t| !t.trim().is_empty()),
        _ if v.is_null() => true,
        "assignee" => v.as_str().is_some_and(|a| !a.chars().any(char::is_control)),
        "refs" => v.as_array().is_some_and(|l| l.iter().all(Value::is_string)),
        _ if !allowed_fields().contains(&k) => true,
        _ => validate_changes(Map::from_iter([(k.to_string(), v.clone())])).is_ok(),
    }
}

/// Puts in place of each field of the received card `fields` whose value does not fit (see `fits`) the one the card has here in `mine`, or leaves it out when there is none, so the other fields still count and nothing is taken as changed; a card with no title gets its id as title. `updated` stays as text only.
pub fn card(fields: &mut Map<String, Value>, mine: Option<&Map<String, Value>>, id: &str) {
    let bad: Vec<String> = fields.iter().filter(|(k, v)| if *k == "updated" { !v.is_string() } else { *k != "id" && !fits(k, v) }).map(|(k, _)| k.clone()).collect();
    for k in bad {
        match mine.and_then(|m| m.get(&k)) {
            Some(v) => fields.insert(k, v.clone()),
            None => fields.remove(&k),
        };
    }
    fields.entry("title").or_insert_with(|| mine.and_then(|m| m.get("title")).cloned().unwrap_or(json!(id)));
}

/// Returns column or column template `o` without a color that is not `#rrggbb`; None when it is not an object or its text field `name` is missing or not accepted by `ok`.
fn colored(o: &Value, name: &str, ok: impl Fn(&str) -> bool) -> Option<Value> {
    let mut o = o.as_object()?.clone();
    o.get(name).and_then(Value::as_str).filter(|n| ok(n))?;
    if o.get("color").is_some_and(|c| !c.as_str().is_some_and(|c| check_color("color", c).is_ok())) {
        o.remove("color");
    }
    Some(Value::Object(o))
}

/// Returns setting `k` of a board that came from another machine as it may be kept here, without the parts a write here refuses: a column with no valid id, a color that is not `#rrggbb`, a link that is not a web address, a name or icon a link cannot have, a card of another board that is no `<board>:<card>`. None when nothing of the value can be used. A setting this version does not check is returned as it came.
pub fn setting(k: &str, v: &Value) -> Option<Value> {
    let each = |f: &dyn Fn(&Value) -> Option<Value>| v.as_array().map(|l| Value::Array(l.iter().filter_map(f).collect()));
    let text = |v: &Value| v.as_str().map(str::to_string);
    match k {
        "title" => text(v).filter(|t| !t.trim().is_empty()).map(Value::String),
        "brief" | "home_group" => (v.is_null() || v.is_string()).then(|| v.clone()),
        "lanes" => each(&|l| colored(l, "key", is_id)),
        "column_templates" => each(&|t| colored(t, "name", |n| !n.trim().is_empty())),
        "approval_columns" => each(&|c| text(c).filter(|c| is_id(c)).map(Value::String)),
        "links" => each(&|r| text(r).filter(|r| crate::special::parse_ref(r).is_ok()).map(Value::String)),
        "tag_colors" => v.as_object().map(|m| Value::Object(m.iter().filter(|(_, c)| c.as_str().is_some_and(|c| check_color("color", c).is_ok())).map(|(t, c)| (t.clone(), c.clone())).collect())),
        "background" => {
            let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default();
            (v.is_null() || (matches!(s("kind"), "builtin" | "gradient" | "upload") && is_id(s("id"))) || (s("kind") == "color" && (is_id(s("id")) || check_color("color", s("id")).is_ok()))).then(|| v.clone())
        }
        "bookmarks" => each(&|b| {
            let mut b = b.as_object()?.clone();
            crate::store::bookmarks::check_url(b.get("url")?.as_str()?).ok()?;
            for (k, is) in [("name", (|t| crate::store::bookmarks::check(Some(t), None).is_ok()) as fn(&str) -> bool), ("icon", |t| crate::store::bookmarks::check(None, Some(t)).is_ok())] {
                if b.get(k).is_some_and(|x| !x.as_str().is_some_and(is)) {
                    b.remove(k);
                }
            }
            Some(Value::Object(b))
        }),
        _ => Some(v.clone()),
    }
}

/// Passes each setting of the received board metadata `theirs` through `setting`; one that cannot be used keeps the value of `mine`, the board here, or stays out when there is none.
pub fn board(theirs: Map<String, Value>, mine: Option<&Map<String, Value>>) -> Map<String, Value> {
    theirs.into_iter().filter_map(|(k, v)| Some((setting(&k, &v).or_else(|| mine?.get(&k).cloned())?, k))).map(|(v, k)| (k, v)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(v: Value) -> Map<String, Value> {
        v.as_object().cloned().unwrap()
    }

    #[test]
    fn a_field_that_does_not_fit_stays_out_and_the_others_count() {
        let mut c = map(json!({"id": "1", "title": "A", "color": "red;x", "url": "javascript:0", "due": "soon", "next": "go", "assignee": "agent@C:/x", "refs": ["check:x"], "later_field": {"a": 1}, "updated": "2026-01-01"}));
        card(&mut c, Some(&map(json!({"title": "A", "color": "#112233"}))), "1");
        assert_eq!(Value::Object(c), json!({"id": "1", "title": "A", "color": "#112233", "next": "go", "assignee": "agent@C:/x", "refs": ["check:x"], "later_field": {"a": 1}, "updated": "2026-01-01"}));
        let mut c = map(json!({"id": "7", "title": 3}));
        card(&mut c, None, "7");
        assert_eq!(c["title"], "7");
    }

    #[test]
    fn the_settings_of_a_board_lose_only_what_does_not_fit() {
        let b = board(map(json!({
            "title": "Site", "lanes": [{"key": "todo", "color": "red;x"}, {"key": "Bad key"}, {"key": "doing", "color": "#112233", "later": true}], "tag_colors": {"a": "#112233", "b": "x"},
            "bookmarks": [{"url": "javascript:0"}, {"url": "https://a.test", "icon": "zzz", "name": "A"}], "background": {"kind": "builtin", "id": "p1\""}, "links": ["p:1", 3], "other": [1],
        })), Some(&map(json!({"background": {"kind": "builtin", "id": "p2"}}))));
        assert_eq!(Value::Object(b.clone()), json!({
            "title": "Site", "lanes": [{"key": "todo"}, {"key": "doing", "color": "#112233", "later": true}], "tag_colors": {"a": "#112233"},
            "bookmarks": [{"url": "https://a.test", "name": "A"}], "background": {"kind": "builtin", "id": "p2"}, "links": ["p:1"], "other": [1],
        }));
        assert_eq!(board(b.clone(), None), b, "what fits comes back the same");
    }
}
