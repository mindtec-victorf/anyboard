use crate::dom::{by_id, el, key, listen, modal, now, prop, window};
use crate::i18n::t;
use serde_json::Value;
use std::cell::Cell;
use std::rc::Rc;
use wasm_bindgen::JsCast;
use web_sys::{Event, HtmlElement};

pub const HELP: [(&str, &str); 12] = [
    ("Ctrl K", "keys.palette"), ("/", "keys.filter"), ("j / k  ↑ / ↓", "keys.cards"), ("h / l  ← / →", "keys.columns"), ("Enter", "keys.open"), ("Esc", "keys.close"),
    ("1 – 5", "keys.move"), ("a", "keys.assign"), ("m", "keys.message"), ("g h", "keys.home"), ("g u", "keys.foryou"), ("?", "keys.help"),
];

pub struct Keys {
    pub palette: Rc<dyn Fn()>,
    pub close: Rc<dyn Fn()>,
    pub filter: Rc<dyn Fn()>,
    pub nav: Rc<dyn Fn(i32, i32)>,
    pub open: Rc<dyn Fn()>,
    pub move_to: Rc<dyn Fn(usize)>,
    pub assign: Rc<dyn Fn()>,
    pub message: Rc<dyn Fn()>,
    pub home: Rc<dyn Fn()>,
    pub foryou: Rc<dyn Fn()>,
    pub help: Rc<dyn Fn()>,
}

/// Returns whether a key event comes from a field where typing goes (input, textarea, select, editable text).
fn typing(e: &Event) -> bool {
    let Some(t) = e.target().and_then(|t| t.dyn_into::<HtmlElement>().ok()) else { return false };
    t.is_content_editable() || ["INPUT", "TEXTAREA", "SELECT"].contains(&t.tag_name().as_str())
}

/// Installs the keyboard map. Ctrl K / ⌘K always opens the palette and Esc always closes; the other keys work only outside text fields and dialogs: `/` filter, j/k/↑/↓ cards, h/l/←/→ columns, Enter open (not on a link or a button other than a card), 1–9 move to the board's first nine columns, a assign, m message, g h home, g u For you, ? help.
pub fn install_keys(on: Keys) {
    let g = Rc::new(Cell::new(0.0));
    listen(&window(), "keydown", false, move |e| {
        let k = key(&e);
        let flag = |name: &str| prop(&e, name).as_bool().unwrap_or(false);
        if (flag("metaKey") || flag("ctrlKey")) && k.to_lowercase() == "k" {
            e.prevent_default();
            return (on.palette)();
        }
        if k == "Escape" {
            return (on.close)();
        }
        let veil_on = by_id("veil").is_some_and(|v| v.class_list().contains("on"));
        if typing(&e) || flag("metaKey") || flag("ctrlKey") || flag("altKey") || veil_on {
            return;
        }
        if now() - g.get() < 1200.0 {
            g.set(0.0);
            if k == "h" {
                e.prevent_default();
                return (on.home)();
            }
            if k == "u" {
                e.prevent_default();
                return (on.foryou)();
            }
        }
        if k.len() == 1 && ('1'..='9').contains(&k.chars().next().unwrap_or(' ')) {
            e.prevent_default();
            return (on.move_to)(k.parse::<usize>().unwrap_or(1) - 1);
        }
        let act: Option<Box<dyn Fn()>> = match k.as_str() {
            "/" => Some(Box::new({ let f = on.filter.clone(); move || f() })),
            "?" => Some(Box::new({ let f = on.help.clone(); move || f() })),
            "g" => Some(Box::new({ let g = g.clone(); move || g.set(now()) })),
            "j" | "ArrowDown" => Some(Box::new({ let f = on.nav.clone(); move || f(0, 1) })),
            "k" | "ArrowUp" => Some(Box::new({ let f = on.nav.clone(); move || f(0, -1) })),
            "h" | "ArrowLeft" => Some(Box::new({ let f = on.nav.clone(); move || f(-1, 0) })),
            "l" | "ArrowRight" => Some(Box::new({ let f = on.nav.clone(); move || f(1, 0) })),
            "Enter" => Some(Box::new({ let f = on.open.clone(); move || f() })),
            "a" => Some(Box::new({ let f = on.assign.clone(); move || f() })),
            "m" => Some(Box::new({ let f = on.message.clone(); move || f() })),
            _ => None,
        };
        let Some(act) = act else { return };
        if k == "Enter" {
            let on = e.target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()).and_then(|t| t.closest("a[href],button,summary,[role=button]").ok().flatten());
            if on.is_some_and(|b| !b.class_list().contains("c")) {
                return;
            }
        }
        e.prevent_default();
        act();
    });
}

/// Shows the list of keys in a dialog.
pub async fn show_help() {
    modal(|close| {
        let list: Vec<_> = HELP.iter().flat_map(|(k, d)| [el("dt").c(el("kbd").c(*k)), el("dd").style("margin:0").c(t(d))]).collect();
        el("div.dialog.help").a("role", "dialog").a("aria-modal", "true").a("aria-label", t("keys.title"))
            .c(el("h3").c(t("keys.title"))).c(el("dl").c(list))
            .c(el("div.acts").c(el("button.btn").on("click", move |_| close(Value::Null)).c(t("ui.close"))))
            .e()
    })
    .await;
}
