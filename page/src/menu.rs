use crate::dom::{by_id, el, focus, icon, key, listen, set_timeout, window, El};
use std::cell::RefCell;
use std::rc::Rc;
use wasm_bindgen::JsCast;
use web_sys::Element;

pub enum Item {
    Act { icon: Option<&'static str>, label: String, kbd: Option<String>, hint: Option<String>, run: Rc<dyn Fn()> },
    Sub { icon: Option<&'static str>, label: String, items: Vec<Item> },
    Sep,
    Raw(El),
}

/// Returns an action item without an icon or shortcut: a choice that runs `run` and closes the menu.
pub fn act(label: impl Into<String>, run: impl Fn() + 'static) -> Item {
    Item::Act { icon: None, label: label.into(), kbd: None, hint: None, run: Rc::new(run) }
}

/// Returns an action item with a glyph (drawn without a coloured box): a choice that runs `run` and closes the menu.
pub fn icon_act(icon: &'static str, label: impl Into<String>, run: impl Fn() + 'static) -> Item {
    Item::Act { icon: Some(icon), label: label.into(), kbd: None, hint: None, run: Rc::new(run) }
}

/// Returns an action item with a glyph and a short muted line under its label; see `icon_act`.
pub fn hint_act(icon: &'static str, label: impl Into<String>, hint: impl Into<String>, run: impl Fn() + 'static) -> Item {
    Item::Act { icon: Some(icon), label: label.into(), kbd: None, hint: Some(hint.into()), run: Rc::new(run) }
}

type Close = Rc<dyn Fn()>;

/// Opens a context menu of `items` at the pointer of right click `e`: an `Act` runs its action, a `Sub` opens a flyout of its items to the side on hover, and a choice, Esc or a click elsewhere closes the whole menu. Only one such menu lives at a time (it carries id `ctx-menu`).
pub fn open(e: &web_sys::Event, items: Vec<Item>) {
    e.prevent_default();
    e.stop_propagation();
    let (x, y) = e.dyn_ref::<web_sys::MouseEvent>().map(|m| (m.client_x(), m.client_y())).unwrap_or_default();
    open_at(x, y, items);
}

/// Opens a context menu of `items` with its top-left at viewport point (`x`, `y`); see `open`.
pub fn open_at(x: i32, y: i32, items: Vec<Item>) {
    if let Some(old) = by_id("ctx-menu") {
        old.remove();
    }
    let close_fn: Rc<RefCell<wasm_bindgen::JsValue>> = Rc::default();
    let close: Close = {
        let close_fn = close_fn.clone();
        Rc::new(move || {
            if let Some(m) = by_id("ctx-menu") {
                m.remove();
            }
            let f = close_fn.borrow().clone();
            let _ = window().remove_event_listener_with_callback("click", f.unchecked_ref());
        })
    };
    let c2 = close.clone();
    let menu = build(items, &close)
        .a("id", "ctx-menu")
        .a("role", "menu")
        .on("keydown", move |ev| {
            if key(&ev) == "Escape" {
                c2();
            }
        })
        .e();
    place(&menu, x as f64, y as f64);
    if let Some(body) = window().document().and_then(|d| d.body()) {
        let _ = body.append_child(&menu);
    }
    clamp(&menu, x as f64, y as f64);
    let w = window().inner_width().ok().and_then(|v| v.as_f64()).unwrap_or(0.0);
    if menu.get_bounding_client_rect().left() > w / 2.0 {
        let _ = menu.class_list().add_1("lf");
    }
    if let Some(first) = crate::dom::q(&menu, "button") {
        focus(&first);
    }
    set_timeout(0, move || {
        let c3 = close.clone();
        *close_fn.borrow_mut() = listen(&window(), "click", false, move |_| c3());
    });
}

/// Builds the menu element (not yet placed) from `items`, each choice closing the whole menu through `close`.
fn build(items: Vec<Item>, close: &Close) -> El {
    let mut m = el("div.menu");
    for it in items {
        m = m.c(row(it, close));
    }
    m
}

/// Returns the DOM of one menu entry; see `Item`.
fn row(it: Item, close: &Close) -> El {
    match it {
        Item::Sep => el("hr"),
        Item::Raw(e) => e,
        Item::Act { icon: ic, label, kbd, hint, run } => {
            let close = close.clone();
            let mut b = el("button.mi").a("role", "menuitem").on("click", move |_| {
                close();
                run();
            });
            if let Some(ic) = ic {
                b = b.c(el("span.mi-i").data("i", ic).c(icon(ic)));
            }
            b = b.c(el("span.mi-l").c(&label).c(hint.map(|h| el("small").c(h))));
            if let Some(k) = kbd {
                b = b.c(el("span.mi-k").c(&k));
            }
            b
        }
        Item::Sub { icon: ic, label, items } => {
            let kids: Vec<El> = items.into_iter().map(|c| row(c, close)).collect();
            let fly = el("div.menu.fly").a("role", "menu").c(kids);
            let mut head = el("button.mi.has-sub").a("role", "menuitem").a("aria-haspopup", "menu").on("click", |e| e.stop_propagation());
            if let Some(ic) = ic {
                head = head.c(el("span.mi-i").c(icon(ic)));
            }
            head = head.c(el("span.mi-l").c(&label)).c(el("span.mi-c").c(icon("chev")));
            el("div.sub").c(head).c(fly)
        }
    }
}

/// Sets a fixed position on `menu` with its top-left at viewport point (`x`, `y`).
fn place(menu: &Element, x: f64, y: f64) {
    let _ = menu.set_attribute("style", &format!("position:fixed;left:{x}px;top:{y}px;right:auto"));
}

/// Nudges `menu` back inside the viewport when it opened past the right or bottom edge.
fn clamp(menu: &Element, x: f64, y: f64) {
    let (w, h) = (
        window().inner_width().ok().and_then(|v| v.as_f64()).unwrap_or(0.0),
        window().inner_height().ok().and_then(|v| v.as_f64()).unwrap_or(0.0),
    );
    let r = menu.get_bounding_client_rect();
    let nx = if r.right() > w { (w - r.width() - 8.0).max(0.0) } else { x };
    let ny = if r.bottom() > h { (h - r.height() - 8.0).max(0.0) } else { y };
    if nx != x || ny != y {
        place(menu, nx, ny);
    }
}
