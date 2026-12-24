//! The card in the person's hand during a drag: a whole, opaque copy of it that follows the pointer in place of the browser's own drag image, which some systems draw almost transparent.

use crate::dom::{doc, el, listen, prop};
use std::cell::RefCell;
use wasm_bindgen::JsCast;
use web_sys::{DragEvent, Element, HtmlElement, HtmlImageElement, MouseEvent};

const EMPTY: &str = "data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7";

thread_local! {
    static BLANK: Option<HtmlImageElement> = HtmlImageElement::new().ok();
    static HELD: RefCell<Option<(HtmlElement, f64, f64)>> = const { RefCell::new(None) };
}

/// Moves the copy so that the point the person grabbed is at (`x`, `y`) of the window, and shows it. Does nothing when no card is held.
fn place(x: f64, y: f64) {
    HELD.with_borrow(|h| {
        if let Some((copy, gx, gy)) = h {
            let _ = copy.style().set_property("transform", &format!("translate3d({}px,{}px,0)", x - gx, y - gy));
            let _ = copy.style().remove_property("visibility");
        }
    });
}

/// Takes the copy off the page, when there is one.
fn put_down() {
    if let Some((copy, _, _)) = HELD.take() {
        copy.remove();
    }
}

/// Puts a copy of `card` in the person's hand for the drag that `e` (its `dragstart`) begins, at the size the card has at rest, and gives the browser an empty drag image. The copy takes no pointer events and is hidden from assistive technology; `install` moves it and takes it away.
pub fn lift(card: &Element, e: &DragEvent) {
    put_down();
    let Some(size) = card.dyn_ref::<HtmlElement>().map(|c| (c.offset_width() as f64, c.offset_height() as f64)) else { return };
    let r = card.get_bounding_client_rect();
    let Ok(copy) = card.clone_node_with_deep(true).map(|n| n.unchecked_into::<Element>()) else { return };
    let (x, y) = (e.client_x() as f64, e.client_y() as f64);
    let grab = |at: f64, from: f64, shown: f64, full: f64| if shown > 0.0 { (at - from) * full / shown } else { 0.0 };
    let (gx, gy) = (grab(x, r.left(), r.width(), size.0), grab(y, r.top(), r.height(), size.1));
    for k in ["id", "data-id", "draggable", "tabindex", "href"] {
        let _ = copy.remove_attribute(k);
    }
    let held = el("div.fly").a("aria-hidden", "true").style(format!("width:{}px;--gx:{gx}px;--gy:{gy}px", size.0)).c(copy).e();
    if let Some(b) = doc().body() {
        let _ = b.append_child(&held);
    }
    HELD.set(Some((held.unchecked_into(), gx, gy)));
    place(x, y);
    if let Some(dt) = e.data_transfer() {
        BLANK.with(|i| {
            if let Some(i) = i {
                dt.set_drag_image(i, 0, 0);
            }
        });
    }
}

/// Loads the empty drag image and follows every drag of the page: the copy (see `lift`) goes where the pointer goes, hides while the pointer is outside the window, and leaves on the drop or at the end of the drag, Esc included.
pub fn install() {
    BLANK.with(|i| {
        if let Some(i) = i {
            i.set_src(EMPTY);
        }
    });
    listen(&doc(), "dragover", true, |e| {
        if let Some(m) = e.dyn_ref::<MouseEvent>() {
            place(m.client_x() as f64, m.client_y() as f64);
        }
    });
    listen(&doc(), "dragleave", true, |e| {
        if prop(&e, "relatedTarget").is_null() {
            HELD.with_borrow(|h| {
                if let Some((copy, _, _)) = h {
                    let _ = copy.style().set_property("visibility", "hidden");
                }
            });
        }
    });
    for ev in ["drop", "dragend"] {
        listen(&doc(), ev, true, |_| put_down());
    }
}
