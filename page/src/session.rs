use crate::dom::{el, icon, window, El};
use crate::i18n::t;
use crate::ui::toast;
use crate::val::s;
use serde_json::Value;
use wasm_bindgen::JsCast;
use web_sys::Element;

const RECENTS: &str = "devboard.recents";
const RECENTS_MAX: usize = 5;

/// Returns the recent-boards list after a visit to `board`: `board` first, the others after it in their order without it repeated, at most five.
pub fn visit(list: Vec<String>, board: &str) -> Vec<String> {
    std::iter::once(board.to_string()).chain(list.into_iter().filter(|b| b != board)).take(RECENTS_MAX).collect()
}

/// Returns the recent boards of this browser, the latest first, read from `localStorage` (empty when none was saved or the saved value is not a list of ids).
pub fn recents() -> Vec<String> {
    crate::dom::local_get(RECENTS).and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default()
}

/// Remembers a visit to `board` in the recent-boards list of this browser (see `visit`).
pub fn remember(board: &str) {
    if let Ok(v) = serde_json::to_string(&visit(recents(), board)) {
        crate::dom::local_set(RECENTS, &v);
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum Go {
    Open(String),
    Copy(String),
}

/// Returns where the agent session of a claim runs and the ways back to it, in menu order, each (label key, icon, Go): `Go::Open` is a link to open, `Go::Copy` a command to copy. A `host` of `local_…` is a session of the Claude desktop app: "back.open_app" with `claude://code/continue?session=<host>`. A `host` of `session_…` or `cse_…` is a claude.ai/code session: "back.open_app" with `claude://code/<host>` and "back.open_web" with `https://claude.ai/code/<host>`. Any other claim with a `session` ran in a terminal: "back.copy" with `codex resume <session>` when the agent's name starts with `codex`, else `claude --resume <session>`. The place is "back.app", "back.web" or "back.terminal"; a claim without a session gives None.
pub fn ways(claim: &Value) -> Option<(&'static str, Vec<(&'static str, &'static str, Go)>)> {
    let host = s(claim, "host");
    let session = s(claim, "session");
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
    fn recents_keep_the_last_five_without_repeats() {
        assert_eq!(visit(vec!["a".into(), "b".into()], "b"), ["b", "a"]);
        let l = ["1", "2", "3", "4", "5", "6"].iter().fold(vec![], |l, b| visit(l, b));
        assert_eq!(l, ["6", "5", "4", "3", "2"]);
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
