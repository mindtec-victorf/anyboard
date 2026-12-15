use crate::dom::{by_id, doc, el, focus, icon, key, listen, qsa, window, El};
use crate::i18n::t;
use std::cell::RefCell;
use std::rc::Rc;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Element, Event};

pub struct Head {
    pub icon: Option<Element>,
    pub title: String,
    pub back: Option<Rc<dyn Fn()>>,
    pub actions: Vec<El>,
    pub on_close: Rc<dyn Fn()>,
}

pub struct Tab {
    pub key: &'static str,
    pub label: String,
    pub count: usize,
}

thread_local! {
    static OPEN: RefCell<Option<(String, JsValue, Option<Element>)>> = const { RefCell::new(None) };
}

/// Returns the one-line bar of a side panel: a back button when `h.back` is set, the icon, the title (cut with an ellipsis, its full text on hover), the actions, a button that toggles full width on the panel holding the bar, and the close button that calls `h.on_close`.
pub fn bar(h: Head) -> El {
    let back = h.back.map(|b| el("button.ib.back").a("aria-label", t("panel.back")).a("title", t("panel.back")).on("click", move |_| b()).c(icon("chev")));
    let on_close = h.on_close;
    el("div.dbar")
        .c(back)
        .c(h.icon.map(|i| el("span.pico").c(i)))
        .c(el("h1.ttl").a("title", &h.title).c(h.title))
        .c(h.actions)
        .c(el("button.ib").a("aria-label", t("drawer.expand")).a("title", t("drawer.expand")).on("click", |e: Event| {
            if let Some(p) = e.current_target().and_then(|b| b.dyn_into::<Element>().ok()).and_then(|b| b.closest(".drawer").ok().flatten()) {
                let _ = p.class_list().toggle("wide");
            }
        }).c(icon("exp")))
        .c(el("button.ib").a("aria-label", t("drawer.close")).a("title", t("drawer.close")).on("click", move |_| on_close()).c(icon("x")))
}

/// Returns the tab row of a side panel: one button per tab with its label and, when above zero, its count; the tab whose key is `on` is selected, and a click on any tab calls `pick` with its key.
pub fn tabs(list: Vec<Tab>, on: &str, pick: Rc<dyn Fn(&'static str)>) -> El {
    let buttons: Vec<El> = list
        .into_iter()
        .map(|tb| {
            let sel = tb.key == on;
            let (k, pick) = (tb.key, pick.clone());
            el("button").a("role", "tab").a("aria-selected", if sel { "true" } else { "false" }).cls(if sel { "on" } else { "" }).data("tab", k)
                .on("click", move |_| pick(k))
                .c(tb.label)
                .c((tb.count > 0).then(|| el("span.k").c(tb.count)))
        })
        .collect();
    el("div.tabs").a("role", "tablist").c(buttons)
}

/// Opens side panel `aside.drawer.side#<id>` labelled `label` and returns it, creating it at the end of the page the first time. Any other open side panel closes, and an open card leaves its route (see `drawer::leave`), so only one side panel shows at a time. A panel that was closed takes the focus and remembers the element that had it (when that element sat in a panel or in the drawer, the one the panel it replaces remembered); while it is open, Escape anywhere on the page that no dialog or menu stopped closes it.
pub fn open(id: &str, label: &str) -> Element {
    let prior = OPEN.with(|o| o.borrow().as_ref().and_then(|(_, _, t)| t.clone()));
    let active = doc().active_element();
    let trigger = if active.as_ref().is_some_and(|a| a.closest(".drawer").ok().flatten().is_some()) { prior } else { active };
    for p in qsa(&doc().into(), "aside.side.on") {
        if p.id() != id {
            close(&p.id());
        }
    }
    if crate::drawer::drawer_open() {
        crate::drawer::leave();
    }
    let p: Element = by_id(id).map(Into::into).unwrap_or_else(|| {
        let p = el("aside.drawer.side").a("id", id).a("tabindex", "-1").e();
        let _ = doc().body().map(|b| b.append_child(&p));
        p
    });
    let _ = p.set_attribute("aria-label", label);
    if !p.class_list().contains("on") {
        let pid = id.to_string();
        let on_key = listen(&window(), "keydown", false, move |e| {
            if key(&e) == "Escape" {
                close(&pid);
            }
        });
        OPEN.with(|o| *o.borrow_mut() = Some((id.to_string(), on_key, trigger)));
        let _ = p.class_list().add_1("on");
        focus(&p);
    }
    p
}

/// Puts the content of side panel `panel` in place of what it had: `head` in the panel head, `body` in its scrolling body, and `foot`, when given, in a footer pinned to the bottom.
pub fn fill(panel: &Element, head: El, body: El, foot: Option<El>) {
    panel.replace_children_with_node_0();
    crate::dom::add(panel, vec![el("div.dh").c(head), el("div.db").c(body)].into());
    if let Some(f) = foot {
        crate::dom::add(panel, el("div.pfoot").c(f).into());
    }
}

/// Closes side panel `id` when it is open: it slides out empty, its Escape listener goes away and the focus returns to the element that had it when the panel opened.
pub fn close(id: &str) {
    let Some(p) = by_id(id).filter(|p| p.class_list().contains("on")) else { return };
    let _ = p.class_list().remove_2("on", "wide");
    p.replace_children_with_node_0();
    let slot = OPEN.with(|o| {
        let mut o = o.borrow_mut();
        if o.as_ref().is_some_and(|(open, _, _)| open == id) { o.take() } else { None }
    });
    if let Some((_, on_key, trigger)) = slot {
        let _ = window().remove_event_listener_with_callback("keydown", on_key.unchecked_ref());
        if let Some(t) = trigger {
            focus(&t);
        }
    }
}

/// Closes every open side panel (see `close`).
pub fn close_all() {
    for p in qsa(&doc().into(), "aside.side.on") {
        close(&p.id());
    }
}
