use crate::dom::{call, el, focus, icon, key, listen, prop, q, set_timeout, window, El};
use crate::i18n::t;
use crate::ui::toast;
use crate::val::s;
use serde_json::Value;
use std::cell::RefCell;
use std::rc::Rc;
use wasm_bindgen::JsCast;
use web_sys::{Element, HtmlElement};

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

/// Opens the "back to the session" menu of a claim under `anchor`, fixed on the page body and kept inside the window: a heading with where the session runs, then one item per way back (see `ways`); a copy item shows its command under it. Choosing an item opens its link in a new window, or copies its command and says so; the menu closes on a choice, Esc (focus returns to `anchor`) or a click elsewhere, and opening it again replaces the old one. Does nothing for a claim without a session.
pub fn open_menu(anchor: &Element, claim: &Value) {
    let Some((place, items)) = ways(claim) else { return };
    let Some(body) = crate::dom::doc().body() else { return };
    let body: Element = body.into();
    if let Some(old) = q(&body, ".menu.sess") {
        old.remove();
    }
    let m: Rc<RefCell<Option<Element>>> = Rc::default();
    let close_fn: Rc<RefCell<wasm_bindgen::JsValue>> = Rc::default();
    let close: Rc<dyn Fn()> = {
        let (m, close_fn) = (m.clone(), close_fn.clone());
        Rc::new(move || {
            if let Some(x) = m.borrow().as_ref() {
                x.remove();
            }
            let f = close_fn.borrow().clone();
            let _ = window().remove_event_listener_with_callback("click", f.unchecked_ref());
        })
    };
    let rows: Vec<El> = items
        .into_iter()
        .map(|(label, ic, go)| {
            let close = close.clone();
            let cmd = match &go {
                Go::Copy(c) => Some(el("code").c(c)),
                Go::Open(_) => None,
            };
            let item = el("button").a("role", "menuitem").on("click", move |e| {
                e.stop_propagation();
                close();
                match &go {
                    Go::Open(url) => {
                        let _ = window().open_with_url_and_target(url, "_blank");
                    }
                    Go::Copy(text) => {
                        let clip = prop(&window().navigator(), "clipboard");
                        if !clip.is_undefined() {
                            call(&clip, "writeText", &[text.as_str().into()]);
                        }
                        toast(&t("back.copied"));
                    }
                }
            }).c(icon(ic)).c(t(label));
            el("div").c(item).c(cmd)
        })
        .collect();
    let (c2, a2) = (close.clone(), anchor.clone());
    let menu = el("div.menu.sess").a("role", "menu").on("click", |e| e.stop_propagation()).on("keydown", move |ev| {
        if key(&ev) == "Escape" {
            c2();
            focus(&a2);
        }
    }).c(el("div.mh").c(t(place))).c(rows).e();
    *m.borrow_mut() = Some(menu.clone());
    let _ = body.append_child(&menu);
    let r = anchor.get_bounding_client_rect();
    let w = menu.dyn_ref::<HtmlElement>().map(|h| h.offset_width() as f64).unwrap_or(260.0);
    let vw = window().inner_width().ok().and_then(|v| v.as_f64()).unwrap_or(1440.0);
    let left = r.left().min(vw - w - 8.0).max(8.0);
    let _ = menu.set_attribute("style", &format!("position:fixed;left:{left}px;top:{}px;right:auto", r.bottom() + 6.0));
    if let Some(first) = q(&menu, "button") {
        focus(&first);
    }
    set_timeout(0, move || {
        let c3 = close.clone();
        *close_fn.borrow_mut() = listen(&window(), "click", false, move |_| c3());
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
