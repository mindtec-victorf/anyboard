use crate::cli::hook::cli_invocation;
use crate::model::derive::checklist;
use crate::model::text::plain;
use crate::model::time::short_time;
use crate::store::owner::signed;
use serde_json::{Map, Value};

/// Returns field `k` of a claim as text, empty when it has none.
fn text<'a>(c: &'a Map<String, Value>, k: &str) -> &'a str {
    c.get(k).and_then(Value::as_str).unwrap_or("")
}

/// Returns the claims on a card view: its `claims`, else the one of `claimed_by`.
fn all(view: &Map<String, Value>) -> Vec<&Map<String, Value>> {
    match view.get("claims").and_then(Value::as_array) {
        Some(l) => l.iter().filter_map(Value::as_object).collect(),
        None => view.get("claimed_by").and_then(Value::as_object).into_iter().collect(),
    }
}

/// Returns the place of a claim on its card: `item <n>`, `an item no longer in the checklist`, or nothing for a claim on the whole card or for an agent that is only present.
fn place(c: &Map<String, Value>) -> Option<String> {
    c.get("item").filter(|i| !i.is_null())?;
    Some(c.get("n").filter(|n| !n.is_null()).map_or("an item no longer in the checklist".into(), |n| format!("item {}", plain(n))))
}

/// Returns when the agent of a claim last wrote on the card (see `claims::active`), as `last wrote <time>`; None when it is not known.
pub fn wrote(c: &Map<String, Value>) -> Option<String> {
    Some(text(c, "wrote")).filter(|t| !t.is_empty()).map(|t| format!("last wrote {}", short_time(t)))
}

/// Returns the agents of claims as `<agent> (<item number>, last wrote <time>)` joined by commas, the number left out for an agent that holds no item of the checklist, and the time when it is not known.
fn names<'a>(list: impl Iterator<Item = &'a Map<String, Value>>) -> String {
    list.map(|c| {
        let told: Vec<String> = c.get("n").filter(|n| !n.is_null()).map(plain).into_iter().chain(wrote(c)).collect();
        if told.is_empty() { signed(c, "agent") } else { format!("{} ({})", signed(c, "agent"), told.join(", ")) }
    }).collect::<Vec<_>>().join(", ")
}

/// Returns whether agents divided the card, that is, some claim is on a checklist item.
fn divided(view: &Map<String, Value>) -> bool {
    all(view).iter().any(|c| place(c).is_some())
}

/// Returns who is on a card, as the card line says it: `<agent> (last wrote <time>)` for one agent, `<agent> (item <n>, last wrote <time>)` when it holds an item, and `<agent> (<n>, last wrote <time>)` joined by commas for several; None when nobody is.
pub fn claimed(view: &Map<String, Value>) -> Option<String> {
    let list = all(view);
    match list.as_slice() {
        [] => None,
        [c] => {
            let told: Vec<String> = place(c).into_iter().chain(wrote(c)).collect();
            Some(if told.is_empty() { signed(c, "agent") } else { format!("{} ({})", signed(c, "agent"), told.join(", ")) })
        }
        many => Some(names(many.iter().copied())),
    }
}

/// Returns the agents on a card but `agent`, as `<agent> (<item number>)` joined by commas; None when there is none.
pub fn others(view: &Map<String, Value>, agent: &str) -> Option<String> {
    Some(names(all(view).into_iter().filter(|c| text(c, "agent") != agent))).filter(|s| !s.is_empty())
}

/// Returns the checklist item number `agent` holds on a card.
pub fn item_of(view: &Map<String, Value>, agent: &str) -> Option<i64> {
    all(view).into_iter().find(|c| text(c, "agent") == agent)?.get("n")?.as_i64()
}

/// Returns `  @<agent>` for checklist item `n` of a divided card, the agent being the one that holds it, or `  (free)`; empty on a card nobody divided.
pub fn owner(view: &Map<String, Value>, n: i64) -> String {
    if !divided(view) {
        return String::new();
    }
    match all(view).into_iter().find(|c| c.get("n").and_then(Value::as_i64) == Some(n)) {
        Some(c) => format!("  @{}", signed(c, "agent")),
        None => "  (free)".into(),
    }
}

/// Returns card text `md` with the owner of each open checklist item (see `owner`) at the end of its line; the text of a card nobody divided comes back as it is.
pub fn marked(md: &str, view: &Map<String, Value>) -> String {
    if !divided(view) {
        return md.to_string();
    }
    let mut rows: Vec<String> = md.split('\n').map(str::to_string).collect();
    for (i, (at, done, _)) in checklist(md).into_iter().enumerate() {
        if let Some(row) = rows.get_mut(at).filter(|_| !done) {
            *row = format!("{}{}", row.trim_end(), owner(view, i as i64 + 1));
        }
    }
    rows.join("\n")
}

/// Returns the line that confirms a claim on an item, `claimed item <n> for <agent> until <time>`; empty when `agent` holds no item.
pub fn confirmed(view: &Map<String, Value>, agent: &str) -> String {
    let until = all(view).into_iter().find(|c| text(c, "agent") == agent).map(|c| short_time(text(c, "until"))).unwrap_or_default();
    item_of(view, agent).map(|n| crate::cli::fmt::either(format!("claimed item {n} for {agent} until {until}\n"), format!("item {n} é de {agent} até {until}\n"))).unwrap_or_default()
}

/// Returns how `who`, by the field `key` of the claims (`session` or `agent`), stands on a divided card: `your item: <n> <text>` when it holds one, then `others: ...` with the other agents on the card.
pub fn standing(view: &Map<String, Value>, key: &str, who: &str) -> Vec<String> {
    let (mine, rest): (Vec<_>, Vec<_>) = all(view).into_iter().partition(|c| text(c, key) == who);
    let mut out: Vec<String> = mine.iter().filter_map(|c| c.get("n").filter(|n| !n.is_null()).map(|n| format!("your item: {} {}", plain(n), text(c, "item")))).collect();
    if !rest.is_empty() {
        out.push(format!("others: {}", names(rest.into_iter())));
    }
    out
}

/// Returns (key, line) for each item agent session `session` holds on card view `view` of board `bid` whose text left the checklist, because someone rewrote or removed it: the line tells it to read the card and take an item again. The key is the same while the claim is on that text.
pub fn lost(bid: &str, view: &Map<String, Value>, session: &str) -> Vec<(String, String)> {
    let id = text(view, "id");
    let cli = cli_invocation();
    all(view)
        .into_iter()
        .filter(|c| text(c, "session") == session && place(c).is_some() && c.get("n").is_none_or(Value::is_null))
        .map(|c| {
            let item = text(c, "item");
            let was = crate::cli::context::clip(item, 120);
            let line = format!("your item on card {bid}:{id} changed or left the checklist (\"{was}\"); read it again: {cli} show {id} --board {bid}, then take one: {cli} claim {id} --item <n> --board {bid}");
            (format!("s:{bid}:{id}:item:{item}"), line)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn view() -> Map<String, Value> {
        json!({"id": "12", "claims": [
            {"agent": "pay", "session": "s1", "item": "Pay", "n": 2, "until": "2026-01-02T10:00:00-03:00"},
            {"agent": "tests", "session": "s2", "item": "Old text", "until": "2026-01-02T10:00:00-03:00"},
            {"agent": "guest", "session": "s3", "presence": true}
        ]})
        .as_object()
        .cloned()
        .unwrap()
    }

    #[test]
    fn a_divided_card_says_who_has_what() {
        let v = view();
        assert_eq!(claimed(&v).unwrap(), "pay (2), tests, guest");
        assert_eq!(others(&v, "pay").unwrap(), "tests, guest");
        assert_eq!(marked("- [x] A\n- [ ] Pay\n- [ ] C\n", &v), "- [x] A\n- [ ] Pay  @pay\n- [ ] C  (free)\n");
        assert_eq!(confirmed(&v, "pay"), "claimed item 2 for pay until 2026-01-02 10:00\n");
        assert_eq!(standing(&v, "session", "s1"), ["your item: 2 Pay", "others: tests, guest"]);
        assert!(lost("b", &v, "s1").is_empty() && lost("b", &v, "s3").is_empty());
        assert!(lost("b", &v, "s2")[0].1.contains("Old text"));
    }

    #[test]
    fn a_card_held_whole_reads_as_before() {
        let v = json!({"claimed_by": {"agent": "a1", "session": "s1", "wrote": "2026-01-02T09:10:00-03:00"}}).as_object().cloned().unwrap();
        assert_eq!(claimed(&v).unwrap(), "a1 (last wrote 2026-01-02 09:10)");
        assert_eq!(marked("- [ ] A\n", &v), "- [ ] A\n");
        assert!(standing(&v, "session", "s1").is_empty() && confirmed(&v, "a1").is_empty() && others(&v, "a1").is_none());
        assert!(claimed(&Map::new()).is_none());
    }
}
