use crate::api::ops;
use crate::dom::{by_id, el, focus, icon, key, listen, q, set_timeout, spawn, target_value, window, El};
use crate::i18n::{t, tf};
use crate::sites::{host, icon_for, ICONS};
use crate::ui::toast;
use crate::val::{arr, s};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::rc::Rc;
use wasm_bindgen::JsCast;
use web_sys::{Element, HtmlElement, HtmlInputElement};

const COLORS: [&str; 6] = ["#16a34a", "#7b61ff", "#2563eb", "#22a06b", "#ea580c", "#64748b"];

#[derive(Default)]
struct St {
    board: String,
    links: Vec<Value>,
    manage: bool,
    adding: bool,
    icon: Option<String>,
}

type Done = Rc<dyn Fn()>;

/// Returns whether `url` is an http or https address, the only links the page opens.
fn web(url: &str) -> bool {
    let l = url.trim_start().to_ascii_lowercase();
    l.starts_with("https://") || l.starts_with("http://")
}

/// Returns a board's links (`bookmarks` of its metadata) that are http or https addresses, favorites first, each group in the order it was added.
pub fn links(meta: &Value) -> Vec<Value> {
    let mut l: Vec<Value> = arr(meta, "bookmarks").iter().filter(|b| web(&s(b, "url"))).cloned().collect();
    l.sort_by_key(|b| b["pinned"] != true);
    l
}

/// Returns the glyph of link icon `name` in its color, without a box around it.
fn glyph(name: &str) -> El {
    let i = ICONS.iter().position(|k| *k == name).unwrap_or(ICONS.len() - 1);
    el("span.lk-i").style(format!("color:{}", COLORS[i])).c(icon(ICONS[i]))
}

/// Returns a link that opens `url` in a new tab without giving it this page.
fn out(url: &str) -> El {
    el("a").a("href", url).a("target", "_blank").a("rel", "noopener noreferrer")
}

/// Returns the top-bar parts of a board's links: the Links button with how many there are, which opens the links menu under it, and one button per favorite that opens it.
pub fn top(board: String, meta: &Value, done: Done) -> Vec<El> {
    let list = links(meta);
    let n = list.len();
    let l2 = list.clone();
    let mut parts = vec![el("button.pill#links-btn").a("aria-haspopup", "true").on("click", move |e| {
        e.stop_propagation();
        if let Some(a) = e.current_target().and_then(|t| t.dyn_into::<Element>().ok()) {
            open(&a, board.clone(), l2.clone(), done.clone());
        }
    }).c(icon("link")).c(t("links.title")).c((n > 0).then(|| el("span.cnt").c(n.to_string())))];
    for b in list.iter().filter(|b| b["pinned"] == true) {
        parts.push(out(&s(b, "url")).cls("pill fav").a("title", s(b, "name")).a("aria-label", s(b, "name")).c(glyph(&s(b, "icon"))));
    }
    parts
}

/// Closes the links menu.
fn close() {
    if let Some(m) = by_id("links-menu") {
        m.remove();
    }
}

/// Opens the links menu of `board` under `anchor`, fixed on the page and kept inside the window, without a veil: the links with a star that makes one a favorite, Add link (the form opens in the same menu) and Manage (a remove button on each). Esc or a click elsewhere closes it; opening it again closes it. Each change writes a `bookmark` or `unbookmark` op and calls `done`.
pub fn open(anchor: &Element, board: String, list: Vec<Value>, done: Done) {
    if by_id("links-menu").is_some() {
        return close();
    }
    let Some(body) = crate::dom::doc().body() else { return };
    let a2 = anchor.clone();
    let menu = el("div.lk#links-menu").a("role", "dialog").a("aria-label", t("links.title")).on("click", |e| e.stop_propagation()).on("keydown", move |ev| {
        if key(&ev) == "Escape" {
            close();
            focus(&a2);
        }
    }).e();
    let _ = body.append_child(&menu);
    let st = Rc::new(RefCell::new(St { board, links: list, ..St::default() }));
    draw(&st, &done);
    let r = anchor.get_bounding_client_rect();
    let w = menu.dyn_ref::<HtmlElement>().map(|h| h.offset_width() as f64).unwrap_or(340.0);
    let vw = window().inner_width().ok().and_then(|v| v.as_f64()).unwrap_or(1440.0);
    let left = r.left().min(vw - w - 8.0).max(8.0);
    let _ = menu.set_attribute("style", &format!("left:{left}px;top:{}px", r.bottom() + 6.0));
    let f: Rc<RefCell<wasm_bindgen::JsValue>> = Rc::default();
    let f2 = f.clone();
    set_timeout(0, move || {
        *f2.borrow_mut() = listen(&window(), "click", false, move |_| {
            close();
            let h = f.borrow().clone();
            let _ = window().remove_event_listener_with_callback("click", h.unchecked_ref());
        });
    });
}

/// Writes `op`, then keeps `next` as the menu's links and redraws it; a refused write says why and leaves the links as they were.
fn write(st: &Rc<RefCell<St>>, done: &Done, op: Value, next: Vec<Value>) {
    let (st, done) = (st.clone(), done.clone());
    let board = st.borrow().board.clone();
    spawn(async move {
        match ops(&board, vec![op]).await {
            Ok(_) => {
                let mut l = next;
                l.sort_by_key(|b| b["pinned"] != true);
                {
                    let mut s = st.borrow_mut();
                    s.links = l;
                    s.adding = false;
                }
                draw(&st, &done);
                done();
            }
            Err(e) => toast(&tf("toast.fail", &[("err", &e.msg())])),
        }
    });
}

/// Redraws the menu from its state: the link list, or the Add link form.
fn draw(st: &Rc<RefCell<St>>, done: &Done) {
    let Some(menu) = by_id("links-menu") else { return };
    menu.replace_children_with_node_0();
    let adding = st.borrow().adding;
    let _ = menu.class_list().toggle_with_force("form", adding);
    let parts = if adding { form(st, done) } else { list(st, done) };
    crate::dom::add(&menu, parts.into());
    if let Some(i) = q(&menu, if adding { "input" } else { "a,button" }) {
        focus(&i);
    }
}

/// Returns the link list: per link its icon, name and site (opening it), a star that makes it a favorite or not, and an open button, or in Manage a remove button; then the favorites hint, Add link and Manage.
fn list(st: &Rc<RefCell<St>>, done: &Done) -> Vec<El> {
    let (links, manage) = { let s = st.borrow(); (s.links.clone(), s.manage) };
    let mut rows: Vec<El> = Vec::new();
    for (i, b) in links.iter().enumerate() {
        let url = s(b, "url");
        let pinned = b["pinned"] == true;
        let (st1, d1, l1) = (st.clone(), done.clone(), links.clone());
        let star = el("button.star").cls(if pinned { "on" } else { "" }).a("aria-pressed", if pinned { "true" } else { "false" }).a("aria-label", t("links.favorite")).a("title", t("links.favorite")).on("click", move |_| {
            let mut next = l1.clone();
            next[i]["pinned"] = json!(!pinned);
            let u = s(&next[i], "url");
            write(&st1, &d1, json!({"op": "bookmark", "url": u, "pinned": !pinned}), next);
        }).c(icon("star"));
        let end = if manage {
            let (st2, d2, l2, u) = (st.clone(), done.clone(), links.clone(), url.clone());
            el("button.rm").a("aria-label", tf("links.remove", &[("name", &s(b, "name"))])).a("title", t("links.remove_short")).on("click", move |_| {
                let next: Vec<Value> = l2.iter().filter(|x| s(x, "url") != u).cloned().collect();
                write(&st2, &d2, json!({"op": "unbookmark", "url": u}), next);
            }).c(icon("x"))
        } else {
            out(&url).cls("ext").a("aria-label", t("links.open")).a("tabindex", "-1").c(icon("ext"))
        };
        let go = out(&url).cls("go").c(glyph(&s(b, "icon"))).c(el("span.t").c(el("span").c(s(b, "name"))).c(el("small").c(host(&url))));
        rows.push(el("div.it").c(go).c(star).c(end));
    }
    if links.is_empty() {
        rows.push(el("p.h").c(t("links.empty")));
    } else {
        rows.push(el("p.h").c(t("links.hint")));
    }
    let (st3, d3) = (st.clone(), done.clone());
    let add = el("button.pri").on("click", move |_| {
        {
            let mut s = st3.borrow_mut();
            s.adding = true;
            s.icon = None;
        }
        draw(&st3, &d3);
    }).c(icon("plus")).c(t("links.add"));
    let (st4, d4) = (st.clone(), done.clone());
    let manage_btn = el("button.alt").a("aria-pressed", if manage { "true" } else { "false" }).on("click", move |_| {
        let m = !st4.borrow().manage;
        st4.borrow_mut().manage = m;
        draw(&st4, &d4);
    }).c(if manage { t("links.manage_done") } else { t("links.manage") });
    rows.push(el("hr"));
    rows.push(el("div.ft").c(add).c((!links.is_empty()).then_some(manage_btn)));
    rows
}

/// Returns the Add link form: Link, Name and the icon choice (the one the site suggests is picked as the address is typed, until the person picks one), then Add and Cancel. Add refuses an address that is not http or https; a blank name becomes the site.
fn form(st: &Rc<RefCell<St>>, done: &Done) -> Vec<El> {
    let url: HtmlInputElement = el("input#lk-url").a("type", "url").a("placeholder", "https://").a("autocomplete", "off").e().unchecked_into();
    let name: HtmlInputElement = el("input#lk-name").a("type", "text").a("maxlength", "120").a("autocomplete", "off").e().unchecked_into();
    let picks: Vec<Element> = ICONS
        .iter()
        .enumerate()
        .map(|(i, k)| {
            let st = st.clone();
            el("button.pick").a("type", "button").data("icon", k).a("aria-label", t(&format!("links.icon.{k}"))).a("title", t(&format!("links.icon.{k}"))).style(format!("color:{}", COLORS[i])).on("click", move |e| {
                st.borrow_mut().icon = Some(k.to_string());
                mark(&e, k);
            }).c(icon(k)).e()
        })
        .collect();
    let row = el("div.picks").a("role", "group").a("aria-label", t("links.icon")).c(picks.clone()).e();
    let suggest = {
        let (st, row) = (st.clone(), row.clone());
        move |u: &str| {
            if st.borrow().icon.is_none() {
                set_on(&row, icon_for(u));
            }
        }
    };
    suggest("");
    crate::dom::listen(&url, "input", false, move |e| suggest(&target_value(&e)));
    let submit = {
        let (st, done, url, name, row) = (st.clone(), done.clone(), url.clone(), name.clone(), row.clone());
        move || {
            let u = url.value().trim().to_string();
            if !web(&u) || host(&u).is_empty() {
                toast(&t("links.bad_url"));
                focus(&url);
                return;
            }
            let ic = q(&row, ".pick.on").and_then(|p| p.get_attribute("data-icon")).unwrap_or_else(|| icon_for(&u).to_string());
            let nm = Some(name.value().trim().to_string()).filter(|n| !n.is_empty()).unwrap_or_else(|| host(&u));
            let mut next: Vec<Value> = st.borrow().links.clone();
            let link = json!({"url": u, "name": nm, "icon": ic, "pinned": next.iter().any(|x| s(x, "url") == u && x["pinned"] == true)});
            match next.iter().position(|x| s(x, "url") == u) {
                Some(i) => next[i] = link,
                None => next.push(link),
            }
            write(&st, &done, json!({"op": "bookmark", "url": u, "name": nm, "icon": ic}), next);
        }
    };
    let enter = {
        let submit = submit.clone();
        move |e: web_sys::Event| {
            if key(&e) == "Enter" {
                e.prevent_default();
                submit();
            }
        }
    };
    crate::dom::listen(&url, "keydown", false, enter.clone());
    crate::dom::listen(&name, "keydown", false, enter);
    let (st2, d2) = (st.clone(), done.clone());
    let field = |label: String, input: Element| el("label.fld").c(el("span").c(label)).c(input);
    vec![
        el("h4").c(t("links.add")),
        field(t("links.url"), url.into()),
        field(t("links.name"), name.into()),
        el("div.fld").c(el("span").c(t("links.icon"))).c(row).c(el("small").c(t("links.suggest"))),
        el("hr"),
        el("div.ft").c(el("button.pri").on("click", move |_| submit()).c(t("links.add_short"))).c(el("button.alt").on("click", move |_| {
            st2.borrow_mut().adding = false;
            draw(&st2, &d2);
        }).c(t("links.cancel"))),
    ]
}

/// Marks icon `k` as the chosen one in the icon row of click `e`.
fn mark(e: &web_sys::Event, k: &str) {
    if let Some(row) = e.current_target().and_then(|t| t.dyn_into::<Element>().ok()).and_then(|b| b.parent_element()) {
        set_on(&row, k);
    }
}

/// Picks icon `k` in icon row `row`.
fn set_on(row: &Element, k: &str) {
    for p in crate::dom::qsa(row, ".pick") {
        let on = p.get_attribute("data-icon").as_deref() == Some(k);
        let _ = p.class_list().toggle_with_force("on", on);
        let _ = p.set_attribute("aria-pressed", if on { "true" } else { "false" });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_web_links_show_and_favorites_come_first() {
        let meta = json!({"bookmarks": [
            {"url": "https://a.com", "name": "A"},
            {"url": "javascript:alert(1)", "name": "X", "pinned": true},
            {"url": "HTTP://b.com", "name": "B", "pinned": true},
        ]});
        let names: Vec<String> = links(&meta).iter().map(|b| s(b, "name")).collect();
        assert_eq!(names, vec!["B", "A"]);
        assert!(links(&json!({})).is_empty());
    }
}
