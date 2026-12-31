use crate::dom::{by_id, clear_timeout, el, focus, icon, key, listen, q, set_timeout, window, El, Spot};
use std::cell::RefCell;
use std::rc::Rc;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Element, MouseEvent, NodeList};

pub enum Item {
    Act { icon: Option<&'static str>, tint: Option<String>, label: String, kbd: Option<String>, hint: Option<String>, run: Rc<dyn Fn()> },
    Sub { icon: Option<&'static str>, label: String, hint: Option<String>, items: Vec<Item> },
    Head(String),
    Sep,
    Raw(El),
}

pub type Close = Rc<dyn Fn()>;

const MENU: &str = "ctx-menu";

thread_local! {
    static OPEN: RefCell<Vec<(String, Element, Close)>> = RefCell::default();
}

/// Returns an action item without an icon or shortcut: a choice that runs `run` and closes the menu.
pub fn act(label: impl Into<String>, run: impl Fn() + 'static) -> Item {
    Item::Act { icon: None, tint: None, label: label.into(), kbd: None, hint: None, run: Rc::new(run) }
}

/// Returns an action item with a glyph (drawn without a coloured box; its color comes from the glyph name in the page CSS): a choice that runs `run` and closes the menu.
pub fn icon_act(icon: &'static str, label: impl Into<String>, run: impl Fn() + 'static) -> Item {
    Item::Act { icon: Some(icon), tint: None, label: label.into(), kbd: None, hint: None, run: Rc::new(run) }
}

/// Returns an action item with a glyph and a short muted line under its label; see `icon_act`.
pub fn hint_act(icon: &'static str, label: impl Into<String>, hint: impl Into<String>, run: impl Fn() + 'static) -> Item {
    Item::Act { icon: Some(icon), tint: None, label: label.into(), kbd: None, hint: Some(hint.into()), run: Rc::new(run) }
}

/// Returns an action item with a glyph and its keyboard shortcut shown muted at the right end (`kbd`, as the person types it, e.g. "Ctrl L"); see `icon_act`.
#[allow(dead_code)]
pub fn kbd_act(icon: &'static str, label: impl Into<String>, kbd: impl Into<String>, run: impl Fn() + 'static) -> Item {
    Item::Act { icon: Some(icon), tint: None, label: label.into(), kbd: Some(kbd.into()), hint: None, run: Rc::new(run) }
}

/// Returns an action item led by a small dot of `color` (any CSS color) in place of a glyph, close to its label: a choice that runs `run` and closes the menu.
pub fn dot_act(color: impl Into<String>, label: impl Into<String>, run: impl Fn() + 'static) -> Item {
    Item::Act { icon: None, tint: Some(color.into()), label: label.into(), kbd: None, hint: None, run: Rc::new(run) }
}

/// Returns a row of round color swatches, one per entry of `colors` (`#rrggbb`), the one equal to `current` (case aside) marked as chosen; a click closes the menu and runs `pick` with that color.
pub fn swatches(colors: &[&str], current: &str, pick: impl Fn(String) + 'static) -> Item {
    let pick = Rc::new(pick);
    let row: Vec<El> = colors
        .iter()
        .map(|c| {
            let (pick, v, on) = (pick.clone(), c.to_string(), current.eq_ignore_ascii_case(c));
            el("button.sw").cls(if on { "on" } else { "" }).a("role", "menuitemradio").a("aria-checked", if on { "true" } else { "false" }).a("aria-label", *c).style(format!("background:{c}")).on("click", move |_| {
                close();
                pick(v.clone());
            })
        })
        .collect();
    Item::Raw(el("div.sws").a("role", "group").c(row))
}

/// Returns the head of a menu that stands for a person or a place: `avatar` large at the left, `title` in bold and `line` muted under it.
pub fn header(avatar: El, title: impl Into<String>, line: impl Into<String>) -> Item {
    Item::Raw(el("div.mwho").c(avatar).c(el("div").c(el("b").c(title.into())).c(el("small").c(line.into()))))
}

/// Returns a row that picks one of a few options in place: glyph `icon` and `label` at the left and, at the right end, one button per entry of `options` (value, text), the one whose value is `current` pressed. A click presses that button instead of the others and runs `pick` with its value; the menu stays open.
pub fn segment(icon: &'static str, label: impl Into<String>, options: Vec<(String, String)>, current: String, pick: impl Fn(String) + 'static) -> Item {
    let pick = Rc::new(pick);
    let label = label.into();
    let buttons: Vec<El> = options
        .into_iter()
        .map(|(v, text)| {
            let pick = pick.clone();
            el("button").a("type", "button").a("aria-pressed", (v == current).to_string()).on("click", move |e| {
                if let Some(b) = e.current_target().and_then(|t| t.dyn_into::<Element>().ok()) {
                    if let Some(row) = b.parent_element() {
                        let all = row.children();
                        for i in 0..all.length() {
                            if let Some(o) = all.item(i) {
                                let _ = o.set_attribute("aria-pressed", "false");
                            }
                        }
                    }
                    let _ = b.set_attribute("aria-pressed", "true");
                }
                pick(v.clone());
            }).c(text)
        })
        .collect();
    Item::Raw(el("div.mtheme").c(el("span.mi-i").data("i", icon).c(crate::dom::icon(icon))).c(el("span.mi-l").c(&label)).c(el("div.mseg").a("role", "group").a("aria-label", &label).c(buttons)))
}

/// Opens a context menu of `items` at the pointer of right click `e`; see `open_at`.
pub fn open(e: &web_sys::Event, items: Vec<Item>) {
    e.prevent_default();
    e.stop_propagation();
    let (x, y) = e.dyn_ref::<web_sys::MouseEvent>().map(|m| (m.client_x(), m.client_y())).unwrap_or_default();
    open_at(x, y, items);
}

/// Opens a menu of `items` (element `#ctx-menu`, fixed on the page body) with its top-left at viewport point (`x`, `y`), nudged back inside the window. An `Act` runs its action and closes the menu; a `Sub` opens a flyout of its items on hover or click (see `track_flyouts`; to the left when the menu sits in the right half of the window), puts the focus in the flyout's first field when it has one, and stays lit while its flyout is open and never opens by itself; a `Head` is a muted section title; Esc, a click elsewhere or `close` closes it. Only one menu lives at a time: opening one closes the other. The first entry takes the focus.
pub fn open_at(x: i32, y: i32, items: Vec<Item>) {
    let m = show(items, None);
    settle(&m, x as f64, y as f64);
}

/// Opens a menu of `items` under `anchor`, its left edge on the anchor's; Esc also gives the focus back to `anchor`. See `open_at`.
pub fn open_under(anchor: &Element, items: Vec<Item>) {
    let r = anchor.get_bounding_client_rect();
    let m = show(items, Some(anchor.clone()));
    settle(&m, r.left(), r.bottom() + 4.0);
}

/// Opens a menu of `items` under `anchor`, its right edge on the anchor's (for a button at the end of a row), but never less than 8 px from the window's left edge; see `open_under`.
pub fn open_under_end(anchor: &Element, items: Vec<Item>) {
    let r = anchor.get_bounding_client_rect();
    let m = show(items, Some(anchor.clone()));
    settle(&m, (r.right() - m.get_bounding_client_rect().width()).max(8.0), r.bottom() + 4.0);
}

/// Returns the menu open now (`#ctx-menu`), to add a class that sizes it; None when no menu is open.
pub fn current() -> Option<Element> {
    by_id(MENU).map(Element::from)
}

/// Closes the open menu, if any, with its listeners; popovers stay.
pub fn close() {
    dismiss(MENU);
}

/// Closes the open menu and every popover (`#ctx-menu` and each panel mounted by `popover`), with their listeners. The router calls it on every route change so nothing outlives the screen it was opened on.
pub fn close_all() {
    let all: Vec<Close> = OPEN.with(|o| o.borrow().iter().map(|(_, _, c)| c.clone()).collect());
    for c in all {
        c();
    }
}

/// Closes the menu or popover `#<id>` when one is open.
pub fn close_id(id: &str) {
    dismiss(id);
}

/// Closes the open menu unless the person has clicked or typed inside it since it opened (a flyout being worked in, like Import); popovers stay. The page calls it before it redraws, so an untouched menu never outlives the view it was opened on; only the redraws of the person's own write go without it (see `refresh_own`).
pub fn close_idle() {
    if current().is_some_and(|m| !m.has_attribute("data-busy")) {
        close();
    }
}

/// Opens a panel that is not a menu (a list with its own buttons) under `anchor`: `div#<id>[role=dialog]` labelled `label`, fixed on the page body, its left edge on the anchor's and kept inside the window, and returns it empty, focused, with its close; `anchor` says `aria-expanded` true while it is open. When `#<id>` is open already it closes it and returns None (the anchor toggles it). Esc inside it closes it and gives the focus back to `anchor`; a click outside closes it, a click inside does not. The panel's own class (its width) can be added after it opens.
pub fn popover(anchor: &Element, id: &str, label: &str) -> Option<(Element, Close)> {
    if by_id(id).is_some() {
        dismiss(id);
        return None;
    }
    let r = anchor.get_bounding_client_rect();
    let p = el("div").a("role", "dialog").a("aria-label", label).a("tabindex", "-1").style(format!("position:fixed;left:{}px;top:{}px", r.left(), r.bottom() + 6.0)).e();
    let close = mount(&p, id, Some(anchor.clone()));
    let _ = anchor.set_attribute("aria-expanded", "true");
    focus(&p);
    let p2 = p.clone();
    set_timeout(0, move || {
        let w = p2.get_bounding_client_rect().width();
        let left = r.left().min(vw() - w - 8.0).max(8.0);
        let _ = p2.set_attribute("style", &format!("position:fixed;left:{left}px;top:{}px", r.bottom() + 6.0));
    });
    Some((p, close))
}

/// Closes the menu or popover `#<id>` when one is open, or removes a bare node with that id.
fn dismiss(id: &str) {
    let found = OPEN.with(|o| o.borrow().iter().find(|(k, _, _)| k == id).map(|(_, _, c)| c.clone()));
    match found {
        Some(c) => c(),
        None => {
            if let Some(n) = by_id(id) {
                n.remove();
            }
        }
    }
}

/// Puts `node` on the page body as `#<id>`, closing whatever held that id, and returns its close, which removes the node and its outside-click listener. Closing it with the focus inside gives the focus back to `back`, or, without one, to where it was before (see `dom::Spot`); closing sets `aria-expanded` false on `back` (or, once a redraw replaced it, on the element with its id) when it carries that attribute; a click inside it stays there and marks it `data-busy` (see `close_idle`), as typing in it does; a click anywhere else closes it.
fn mount(node: &Element, id: &str, back: Option<Element>) -> Close {
    dismiss(id);
    let prior = back.clone().map(Spot::of).or_else(Spot::now);
    let _ = node.set_attribute("id", id);
    let held: Rc<RefCell<JsValue>> = Rc::default();
    let close: Close = {
        let (n, held, b) = (node.clone(), held.clone(), back.clone());
        Rc::new(move || {
            let inside = window().document().and_then(|d| d.active_element()).is_some_and(|a| n.contains(Some(&a)));
            n.remove();
            if let Some(p) = prior.as_ref().filter(|_| inside) {
                p.back();
            }
            let live = b.as_ref().and_then(|b| if b.is_connected() || b.id().is_empty() { Some(b.clone()) } else { by_id(&b.id()).map(Element::from) });
            if let Some(b) = live.filter(|b| b.has_attribute("aria-expanded")) {
                let _ = b.set_attribute("aria-expanded", "false");
            }
            let f = held.replace(JsValue::UNDEFINED);
            if !f.is_undefined() {
                let _ = window().remove_event_listener_with_callback("click", f.unchecked_ref());
            }
            OPEN.with(|o| o.borrow_mut().retain(|(_, e, _)| *e != n));
        })
    };
    OPEN.with(|o| o.borrow_mut().push((id.to_string(), node.clone(), close.clone())));
    let c2 = close.clone();
    listen(node, "keydown", false, move |e| {
        if key(&e) == "Escape" {
            e.stop_propagation();
            c2();
        }
    });
    listen(node, "click", false, |e| e.stop_propagation());
    for ev in ["click", "input"] {
        let n = node.clone();
        listen(node, ev, true, move |_| {
            let _ = n.set_attribute("data-busy", "");
        });
    }
    if let Some(body) = window().document().and_then(|d| d.body()) {
        let _ = body.append_child(node);
    }
    let (c3, n) = (close.clone(), node.clone());
    set_timeout(0, move || {
        if n.is_connected() {
            *held.borrow_mut() = listen(&window(), "click", false, move |_| c3());
        }
    });
    close
}

/// Builds the menu of `items` and mounts it as `#ctx-menu` (see `mount`); its flyouts follow `track_flyouts`.
fn show(items: Vec<Item>, back: Option<Element>) -> Element {
    let mut m = el("div.menu").a("role", "menu").a("tabindex", "-1");
    for it in items {
        m = m.c(row(it));
    }
    let m = m.e();
    mount(&m, MENU, back);
    track_flyouts(&m);
    m
}

/// Milliseconds an open flyout stays after the pointer goes to another item of its menu.
const FLYOUT_GRACE: i32 = 150;

/// Pointer state of one menu's flyouts: where the pointer was last over the open entry, and the pending close timer.
#[derive(Default)]
struct Track {
    origin: (f64, f64),
    timer: Option<i32>,
}

/// Returns whether point `p` lies inside triangle `a`, `b`, `c`.
fn in_triangle(p: (f64, f64), a: (f64, f64), b: (f64, f64), c: (f64, f64)) -> bool {
    let side = |p: (f64, f64), q: (f64, f64), r: (f64, f64)| (p.0 - r.0) * (q.1 - r.1) - (q.0 - r.0) * (p.1 - r.1);
    let (d1, d2, d3) = (side(p, a, b), side(p, b, c), side(p, c, a));
    !((d1 < 0.0 || d2 < 0.0 || d3 < 0.0) && (d1 > 0.0 || d2 > 0.0 || d3 > 0.0))
}

/// Returns the `.sub` entry of menu `m` that holds `target`, if any.
fn sub_of(m: &Element, target: &Element) -> Option<Element> {
    target.closest(".sub").ok().flatten().filter(|s| m.contains(Some(s)))
}

/// Closes every open flyout of menu `m` but `keep`; a flyout that held the focus hands it to the menu itself, so its field stops holding the flyout open.
fn close_subs(m: &Element, keep: Option<&Element>) {
    let Ok(list): Result<NodeList, _> = m.query_selector_all(".sub.open") else { return };
    for i in 0..list.length() {
        let Some(s) = list.item(i).and_then(|n| n.dyn_into::<Element>().ok()).filter(|s| Some(s) != keep) else { continue };
        let _ = s.class_list().remove_1("open");
        if window().document().and_then(|d| d.active_element()).is_some_and(|a| s.contains(Some(&a))) {
            focus(m);
        }
    }
}

/// Opens the flyout of `sub` in menu `m` (closing any other) and puts the focus in its first field when it has one.
fn open_sub(m: &Element, sub: &Element) {
    if sub.class_list().contains("open") {
        return;
    }
    close_subs(m, Some(sub));
    let _ = sub.class_list().add_1("open");
    if let Some(f) = q(sub, ".fly input") {
        focus(&f);
    }
}

/// Makes the flyouts of menu `m` follow the pointer. Moving onto an entry with a flyout opens it at once; moving onto another entry closes the open one `FLYOUT_GRACE` ms later, and not while the pointer travels inside the triangle between where it left the open entry and the flyout's near edge (so a diagonal crossing, even over the entries in between, reaches it); leaving the menu altogether keeps it, and a click on an entry's head opens it (touch).
fn track_flyouts(m: &Element) {
    let st: Rc<RefCell<Track>> = Rc::default();
    let (m1, st1) = (m.clone(), st.clone());
    listen(m, "mousemove", false, move |e| {
        let Some(ev) = e.dyn_ref::<MouseEvent>() else { return };
        let p = (ev.client_x() as f64, ev.client_y() as f64);
        let Some(over) = e.target().and_then(|t| t.dyn_into::<Element>().ok()).map(|t| sub_of(&m1, &t)) else { return };
        let open = q(&m1, ".sub.open");
        let mut s = st1.borrow_mut();
        if let Some(id) = s.timer.take() {
            clear_timeout(id);
        }
        let Some(o) = open else {
            if let Some(v) = over {
                open_sub(&m1, &v);
                s.origin = p;
            }
            return;
        };
        if over.as_ref() == Some(&o) {
            s.origin = p;
            return;
        }
        let toward = q(&o, ".fly").is_some_and(|f| {
            let r = f.get_bounding_client_rect();
            let nx = if r.left() >= s.origin.0 { r.left() } else { r.right() };
            in_triangle(p, s.origin, (nx, r.top()), (nx, r.bottom()))
        });
        if let (Some(v), false) = (over, toward) {
            open_sub(&m1, &v);
            s.origin = p;
            return;
        }
        let (m2, st2) = (m1.clone(), st1.clone());
        s.timer = Some(set_timeout(FLYOUT_GRACE, move || {
            st2.borrow_mut().timer = None;
            close_subs(&m2, None);
        }));
    });
    let m3 = m.clone();
    listen(m, "click", true, move |e| {
        if let Some(h) = e.target().and_then(|t| t.dyn_into::<Element>().ok()).and_then(|t| t.closest(".has-sub").ok().flatten()) {
            if let Some(sub) = sub_of(&m3, &h) {
                open_sub(&m3, &sub);
            }
        }
    });
}

/// Places menu `m` at viewport point (`x`, `y`) inside the window, sends its flyouts left when it sits in the right half, and focuses its first button that neither opens a flyout nor sits in one (the menu itself when every entry does), so opening a menu never expands a flyout.
fn settle(m: &Element, x: f64, y: f64) {
    place(m, x, y);
    clamp(m, x, y);
    if m.get_bounding_client_rect().left() > vw() / 2.0 {
        let _ = m.class_list().add_1("lf");
    }
    let first = m.query_selector_all("button:not(.has-sub)").ok().and_then(|l| (0..l.length()).filter_map(|i| l.item(i)).filter_map(|n| n.dyn_into::<Element>().ok()).find(|b| b.closest(".fly").ok().flatten().is_none()));
    focus(&first.unwrap_or_else(|| m.clone()));
}

/// Returns the DOM of one menu entry; see `Item`.
fn row(it: Item) -> El {
    match it {
        Item::Sep => el("hr"),
        Item::Head(h) => el("div.mh").c(h),
        Item::Raw(e) => e,
        Item::Act { icon: ic, tint, label, kbd, hint, run } => {
            let mut b = el("button.mi").a("role", "menuitem").on("click", move |_| {
                close();
                run();
            });
            match (ic, tint) {
                (Some(ic), tint) => b = b.c(el("span.mi-i").data("i", ic).style(tint.map(|t| format!("color:{t}")).unwrap_or_default()).c(icon(ic))),
                (None, Some(t)) => b = b.c(el("span.mi-d").style(format!("background:{t}"))),
                (None, None) => {}
            }
            b = b.c(el("span.mi-l").c(&label).c(hint.map(|h| el("small").c(h))));
            if let Some(k) = kbd {
                b = b.c(el("span.mi-k").c(&k));
            }
            b
        }
        Item::Sub { icon: ic, label, hint, items } => {
            let kids: Vec<El> = items.into_iter().map(row).collect();
            let fly = el("div.menu.fly").a("role", "menu").c(kids);
            let mut head = el("button.mi.has-sub").a("role", "menuitem").a("aria-haspopup", "menu").on("click", |e| e.stop_propagation());
            if let Some(ic) = ic {
                head = head.c(el("span.mi-i").data("i", ic).c(icon(ic)));
            }
            head = head.c(el("span.mi-l").c(&label).c(hint.map(|h| el("small").c(h)))).c(el("span.mi-c").c(icon("chev")));
            el("div.sub").c(head).c(fly)
        }
    }
}

/// Returns the window's inner width.
fn vw() -> f64 {
    window().inner_width().ok().and_then(|v| v.as_f64()).unwrap_or(1440.0)
}

/// Sets a fixed position on `menu` with its top-left at viewport point (`x`, `y`).
fn place(menu: &Element, x: f64, y: f64) {
    let _ = menu.set_attribute("style", &format!("position:fixed;left:{x}px;top:{y}px;right:auto"));
}

/// Nudges `menu` back inside the viewport when it opened past the right or bottom edge.
fn clamp(menu: &Element, x: f64, y: f64) {
    let h = window().inner_height().ok().and_then(|v| v.as_f64()).unwrap_or(0.0);
    let r = menu.get_bounding_client_rect();
    let nx = if r.right() > vw() { (vw() - r.width() - 8.0).max(0.0) } else { x };
    let ny = if r.bottom() > h { (h - r.height() - 8.0).max(0.0) } else { y };
    if nx != x || ny != y {
        place(menu, nx, ny);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_safe_triangle_holds_the_diagonal_and_not_the_rest() {
        let (a, b, c) = ((0.0, 50.0), (100.0, 0.0), (100.0, 200.0));
        assert!(in_triangle((50.0, 60.0), a, b, c));
        assert!(in_triangle((90.0, 150.0), a, b, c));
        assert!(!in_triangle((50.0, 0.0), a, b, c));
        assert!(!in_triangle((20.0, 150.0), a, b, c));
    }
}
