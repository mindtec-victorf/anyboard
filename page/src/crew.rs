use crate::i18n::{t, tf};
use crate::val::{arr, get, has, n, num_text, s};
use serde_json::{json, Value};

/// Returns the claims of the agents on card view `c`, in the order they came: its `claims`, else the one in `claimed_by`.
pub fn agents(c: &Value) -> Vec<Value> {
    match arr(c, "claims") {
        [] if has(c, "claimed_by") => vec![get(c, "claimed_by").clone()],
        l => l.to_vec(),
    }
}

/// Returns how field `key` of `v` (a claim, an event, a message or an answer) names an agent: its name, or "Agent of Ana" when it is someone else's (`theirs`, with the person in `owner`).
pub fn called(v: &Value, key: &str) -> String {
    if has(v, "theirs") { tf("crew.of", &[("who", &s(v, "owner"))]) } else { s(v, key).trim_start_matches("agent:").to_string() }
}

/// Returns the names of the agents on card view `c` (see `agents`), joined by commas; empty when nobody is on it.
pub fn names(c: &Value) -> String {
    agents(c).iter().map(|a| called(a, "agent")).collect::<Vec<_>>().join(", ")
}

/// Returns whether agents divided card view `c` among themselves: at least one holds a checklist item.
pub fn divided(c: &Value) -> bool {
    agents(c).iter().any(|a| has(a, "item"))
}

/// Returns what claim `a` holds, in words: "Item 2: <text>", that its item was rewritten or removed, that the agent is on the card without an item, or the whole card.
pub fn what(a: &Value) -> String {
    if has(a, "n") {
        tf("crew.item", &[("n", &num_text(n(a, "n").unwrap_or(0.0))), ("text", &s(a, "item"))])
    } else if has(a, "item") {
        tf("crew.gone", &[("text", &s(a, "item"))])
    } else if has(a, "presence") {
        t("crew.presence")
    } else {
        t("crew.whole")
    }
}

/// Returns until when claim `a` holds ("until 16:40"), or "" when it does not say.
pub fn until(a: &Value) -> String {
    let hm: String = s(a, "until").chars().skip(11).take(5).collect();
    if hm.is_empty() { hm } else { tf("drawer.until", &[("time", &hm)]) }
}

/// Returns the tooltip row of claim `a` (see `card::tipped`): its agent, what it holds and until when, plus "back to the session" when a click leads there.
pub fn tip(a: &Value) -> Value {
    let back = crate::session::ways(a).map(|_| t("back.title"));
    let small: Vec<String> = [until(a)].into_iter().chain(back).filter(|x| !x.is_empty()).collect();
    json!({"b": called(a, "agent"), "t": what(a), "s": small.join(" · ")})
}

#[cfg(test)]
mod tests {
    use super::{agents, divided, names};
    use serde_json::json;

    #[test]
    fn a_card_of_an_older_server_still_has_its_agent() {
        let old = json!({"claimed_by": {"agent": "a"}});
        assert_eq!((names(&old), divided(&old)), ("a".to_string(), false));
        let new = json!({"claimed_by": {"agent": "a"}, "claims": [{"agent": "a", "item": "x", "n": 1}, {"agent": "b", "presence": true}]});
        assert_eq!((names(&new), divided(&new)), ("a, b".to_string(), true));
        assert!(agents(&json!({"claimed_by": null})).is_empty());
    }
}
