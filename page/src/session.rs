use crate::dom::{el, icon, window, El};
use crate::i18n::t;
use crate::ui::toast;
use crate::val::s;
use serde_json::Value;
use wasm_bindgen::JsCast;
use web_sys::Element;

const RECENTS: &str = "devboard.recents";
const RECENTS_MAX: usize = 5;

/// Returns the ids of a recent-boards list after a visit to `board`: `board` first, the others after it in their order without it repeated, at most `max`.
fn front(list: Vec<String>, board: &str, max: usize) -> Vec<String> {
    std::iter::once(board.to_string()).chain(list.into_iter().filter(|b| b != board)).take(max).collect()
}

/// Returns the recent-boards list after a visit to `board`: `board` first, the others after it in their order without it repeated, at most five.
pub fn visit(list: Vec<String>, board: &str) -> Vec<String> {
    front(list, board, RECENTS_MAX)
}

/// Returns the recent boards, each (id, time of its last visit in ms since 1970), after a visit to `board` at `at`: the board first with `at`, the others after it with their own times, the current board plus five others at most (the menu leaves the current one out and shows five).
pub fn touch(list: Vec<(String, f64)>, board: &str, at: f64) -> Vec<(String, f64)> {
    let ids = front(list.iter().map(|(id, _)| id.clone()).collect(), board, RECENTS_MAX + 1);
    ids.into_iter().map(|id| if id == board { (id, at) } else { let t = list.iter().find(|(x, _)| *x == id).map_or(0.0, |(_, t)| *t); (id, t) }).collect()
}

/// Reads a saved recent-boards value: a list of {id, at} or the older list of plain ids, which gets the time 0 (unknown); anything else gives an empty list.
pub fn parse_recents(raw: &str) -> Vec<(String, f64)> {
    let Ok(Value::Array(a)) = serde_json::from_str::<Value>(raw) else { return vec![] };
    a.iter().filter_map(|v| match v {
        Value::String(id) => Some((id.clone(), 0.0)),
        _ => Some((v.get("id")?.as_str()?.to_string(), v.get("at").and_then(Value::as_f64).unwrap_or(0.0))),
    }).collect()
}

/// Returns the recent boards of this browser, the latest first, each (id, time of the last visit in ms, 0 when unknown), read from `localStorage` (see `parse_recents`).
pub fn recents() -> Vec<(String, f64)> {
    crate::dom::local_get(RECENTS).map(|v| parse_recents(&v)).unwrap_or_default()
}

/// Remembers a visit to `board`, now, in the recent-boards list of this browser (see `touch`).
pub fn remember(board: &str) {
    let list: Vec<Value> = touch(recents(), board, crate::dom::now()).into_iter().map(|(id, at)| serde_json::json!({"id": id, "at": at})).collect();
    crate::dom::local_set(RECENTS, &Value::Array(list).to_string());
}

#[derive(Clone, PartialEq, Debug)]
pub enum Go {
    Open(String),
    Copy(String),
}

/// Returns where the agent session of a claim runs and the ways back to it, in menu order, each (label key, icon, Go): `Go::Open` is a link to open, `Go::Copy` a command to copy. A `host` of `local_…` is a session of the Claude desktop app: "back.open_app" with `claude://code/continue?session=<host>`. A `host` of `session_…` or `cse_…` is a claude.ai/code session: "back.open_app" with `claude://code/<host>` and "back.open_web" with `https://claude.ai/code/<host>`. Any other claim with a `session` ran in a terminal: "back.copy" with `codex resume <session>` when the agent's name starts with `codex`, else `claude --resume <session>`. The place is "back.app", "back.web" or "back.terminal"; a claim without a session gives None. A `session` or `host` with anything but ASCII letters, digits, `_` and `-` counts as none, since it goes into a command and a link.
pub fn ways(claim: &Value) -> Option<(&'static str, Vec<(&'static str, &'static str, Go)>)> {
    let id = |v: &String| !v.is_empty() && v.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    let host = Some(s(claim, "host")).filter(id).unwrap_or_default();
    let session = Some(s(claim, "session")).filter(id).unwrap_or_default();
    if host.starts_with("local_") {
        return Some(("back.app", vec![("back.open_app", "monitor", Go::Open(format!("claude://code/continue?session={host}")))]));
    }
    if host.starts_with("session_") || host.starts_with("cse_") {
        return Some((
            "back.web",
            vec![
                ("back.open_app", "monitor", Go::Open(format!("claude://code/{host}"))),
                ("back.open_web", "globe", Go::Open(format!("https://claude.ai/code/{host}"))),
            ],
        ));
    }
    if session.is_empty() {
        return None;
    }
    let cmd = if s(claim, "agent").starts_with("codex") { format!("codex resume {session}") } else { format!("claude --resume {session}") };
    Some(("back.terminal", vec![("back.copy", "copy", Go::Copy(cmd))]))
}

/// Returns the "back to the session" button of something an agent session wrote (`src`: an event, a message or an answer carrying `session` and `host`; `by`: who wrote it): an icon button titled "Back to the session" that opens the menu of `open_menu` under itself; None when `src` names no session.
pub fn back_button(src: &Value, by: &str) -> Option<El> {
    let mut claim = src.clone();
    if let Some(o) = claim.as_object_mut() {
        o.insert("agent".into(), Value::String(by.to_string()));
    }
    ways(&claim)?;
    let tip = t("back.title");
    Some(el("button.bk").a("type", "button").a("title", tip.clone()).a("aria-label", tip).a("aria-haspopup", "menu").on("click", move |e| {
        e.stop_propagation();
        if let Some(b) = e.current_target().and_then(|t| t.dyn_into::<Element>().ok()) {
            open_menu(&b, &claim);
        }
    }).c(icon("back")))
}

/// Opens the "back to the session" menu of a claim under `anchor` (see `menu::open_under`): a heading with where the session runs, then one item per way back (see `ways`); a copy item shows its command under it. Choosing an item opens its link in a new window, or copies its command and says so. Does nothing for a claim without a session.
pub fn open_menu(anchor: &Element, claim: &Value) {
    use crate::menu::{hint_act, icon_act, Item};
    let Some((place, ways)) = ways(claim) else { return };
    let mut items = vec![Item::Head(t(place))];
    items.extend(ways.into_iter().map(|(label, ic, go)| match go {
        Go::Open(url) => icon_act(ic, t(label), move || {
            let _ = window().open_with_url_and_target(&url, "_blank");
        }),
        Go::Copy(text) => hint_act(ic, t(label), text.clone(), move || {
            crate::dom::copy(&text);
            toast(&t("back.copied"));
        }),
    }));
    crate::menu::open_under(anchor, items);
    if let Some(m) = crate::menu::current() {
        let _ = m.class_list().add_1("sess");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_session_id_that_could_run_a_command_gives_no_way_back() {
        for bad in ["s1; calc", "s1 && calc", "s1\ncalc", "$(calc)"] {
            assert_eq!(ways(&json!({"agent": "claude", "session": bad})), None);
            assert_eq!(ways(&json!({"agent": "claude", "session": bad, "host": format!("local_{bad}")})), None);
        }
        assert!(ways(&json!({"agent": "claude", "session": "0a1b-2c_3"})).is_some());
    }

    #[test]
    fn recents_keep_the_last_five_without_repeats() {
        assert_eq!(visit(vec!["a".into(), "b".into()], "b"), ["b", "a"]);
        let l = ["1", "2", "3", "4", "5", "6"].iter().fold(vec![], |l, b| visit(l, b));
        assert_eq!(l, ["6", "5", "4", "3", "2"]);
    }

    #[test]
    fn a_visit_keeps_the_time_and_five_others() {
        let l = ["1", "2", "3", "4", "5", "6", "7"].iter().enumerate().fold(vec![], |l, (i, b)| touch(l, b, i as f64 + 1.0));
        assert_eq!(l.len(), 6);
        assert_eq!(l[0], ("7".to_string(), 7.0));
        assert_eq!(l[5], ("2".to_string(), 2.0));
        let l = touch(l, "4", 99.0);
        assert_eq!(l[0], ("4".to_string(), 99.0));
        assert_eq!(l[1], ("7".to_string(), 7.0));
    }

    #[test]
    fn old_recents_of_plain_ids_are_read_with_an_unknown_time() {
        assert_eq!(parse_recents(r#"["a","b"]"#), vec![("a".to_string(), 0.0), ("b".to_string(), 0.0)]);
        assert_eq!(parse_recents(r#"[{"id":"a","at":5.0},{"id":"b"},{"x":1}]"#), vec![("a".to_string(), 5.0), ("b".to_string(), 0.0)]);
        assert!(parse_recents("nope").is_empty());
    }

    #[test]
    fn app_session_opens_in_the_app() {
        let (place, w) = ways(&json!({"agent": "claude-3402a324", "session": "3402a324", "host": "local_abc"})).unwrap();
        assert_eq!(place, "back.app");
        assert_eq!(w, vec![("back.open_app", "monitor", Go::Open("claude://code/continue?session=local_abc".into()))]);
    }

    #[test]
    fn web_session_opens_in_the_app_or_the_browser() {
        let (place, w) = ways(&json!({"agent": "claude-web", "session": "session_01H", "host": "session_01H"})).unwrap();
        assert_eq!(place, "back.web");
        assert_eq!(w[0].2, Go::Open("claude://code/session_01H".into()));
        assert_eq!(w[1].2, Go::Open("https://claude.ai/code/session_01H".into()));
    }

    #[test]
    fn terminal_session_copies_the_agents_resume_command() {
        let (_, w) = ways(&json!({"agent": "codex", "session": "9f1c"})).unwrap();
        assert_eq!(w[0].2, Go::Copy("codex resume 9f1c".into()));
        let (place, w) = ways(&json!({"agent": "claude-1", "session": "9f1c"})).unwrap();
        assert_eq!(place, "back.terminal");
        assert_eq!(w[0].2, Go::Copy("claude --resume 9f1c".into()));
    }

    #[test]
    fn claim_without_session_has_no_way_back() {
        assert!(ways(&json!({"agent": "claude-1"})).is_none());
    }
}
