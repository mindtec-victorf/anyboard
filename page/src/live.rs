use crate::api::get;
use crate::dom::{enc, listen, spawn, window};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::EventSource;

/// Calls `changed` for every change the server reports (`ev`, `md_changed` and `reset` Server-Sent Events from `/api/events`); after the stream fails twice it polls `/api/rev` of `current_board()` every 3 s instead and calls `changed` when that board's token changes.
pub fn subscribe(changed: Rc<dyn Fn()>, current_board: Rc<dyn Fn() -> Option<String>>) {
    let Ok(es) = EventSource::new("/api/events") else { return poll(changed, current_board) };
    for kind in ["ev", "md_changed", "reset"] {
        let f = changed.clone();
        listen(&es, kind, false, move |_| f());
    }
    let fails = Rc::new(Cell::new(0));
    let f2 = fails.clone();
    listen(&es, "open", false, move |_| f2.set(0));
    let es2 = es.clone();
    listen(&es, "error", false, move |_| {
        fails.set(fails.get() + 1);
        if fails.get() == 2 {
            es2.close();
            poll(changed.clone(), current_board.clone());
        }
    });
}

/// Polls `/api/rev` of the current board every 3 s and calls `changed` when its token changes.
fn poll(changed: Rc<dyn Fn()>, current_board: Rc<dyn Fn() -> Option<String>>) {
    let seen: Rc<RefCell<HashMap<String, String>>> = Rc::default();
    let tick = Closure::<dyn FnMut()>::new(move || {
        let Some(b) = current_board() else { return };
        let (seen, changed) = (seen.clone(), changed.clone());
        spawn(async move {
            let Ok(r) = get(&format!("/api/rev?board={}", enc(&b))).await else { return };
            let rev = crate::val::s(&r, "rev");
            let old = seen.borrow_mut().insert(b, rev.clone());
            if old.is_some_and(|o| o != rev) {
                changed();
            }
        });
    })
    .into_js_value();
    let _ = window().set_interval_with_callback_and_timeout_and_arguments_0(tick.unchecked_ref(), 3000);
}
