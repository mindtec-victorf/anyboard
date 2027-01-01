use crate::api::{self, ApiErr};
use crate::dom::{listen, now, session_get, session_set, set_timeout, spawn, window};
use crate::i18n::{t, tf};
use crate::ui::toast;
use crate::val::{get, s};
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};

const KEPT_AT: &str = "devboard.waiting";
const RETRY: i32 = 5000;

thread_local! {
    static LIST: RefCell<Vec<Value>> = RefCell::new(session_get(KEPT_AT).and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default());
    static BUSY: Cell<bool> = const { Cell::new(false) };
    static TIMED: Cell<bool> = const { Cell::new(false) };
}

/// Changes the comments not sent yet with `f` and saves them in `sessionStorage`, so they outlive a reload of the page but not its tab.
fn change<R>(f: impl FnOnce(&mut Vec<Value>) -> R) -> R {
    LIST.with(|l| {
        let r = f(&mut l.borrow_mut());
        session_set(KEPT_AT, &json!(*l.borrow()).to_string());
        r
    })
}

/// Returns whether who uses the page now wrote comment `x`; on this computer, one written before it had a name is of its person too.
fn mine(x: &Value) -> bool {
    let person = s(x, "person");
    (person.is_empty() && !crate::behind()) || api::me().unwrap_or_default() == person
}

/// Returns the comments of who uses the page not sent yet to card `card` of `board`, in the order they were written, each {eid, person, board, card, op, text, quote, slot, at, late}: `op` is what the server gets, `text` and `quote` what was in the box, `slot` the draft it came from, `at` its time in milliseconds and `late` whether it waits for the connection.
pub fn of(board: &str, card: &str) -> Vec<Value> {
    LIST.with(|l| l.borrow().iter().filter(|x| mine(x) && s(x, "board") == board && s(x, "card") == card).cloned().collect())
}

/// Sends comment `op` (`message`, or `reply` to a message that asks the person nothing) of card `card` of `board`, after the ones that wait. While the server is not reached it stays on the card, marked, and goes out by itself once the server answers, always with the same id, which the server writes only once (see `flush`). `text`, `quote` and `slot` give it back to its box.
pub fn add(board: &str, card: &str, mut op: Value, text: &str, quote: Value, slot: &str) {
    let eid = format!("page-{:x}-{:x}{:x}", now() as u64, (js_sys::Math::random() * 1e15) as u64, (js_sys::Math::random() * 1e15) as u64);
    let person = api::me().unwrap_or_default();
    op["card"] = json!(card);
    op["eid"] = json!(eid);
    op["person"] = json!(person);
    change(|l| {
        let late = l.iter().any(|x| mine(x) && x["late"] == true);
        l.push(json!({"eid": eid, "person": person, "board": board, "card": card, "op": op, "text": text, "quote": quote, "slot": slot, "at": now(), "late": late}));
    });
    spawn(flush());
}

/// Takes comment `eid` off the ones not sent yet and returns it, None when it is no longer there.
pub fn take(eid: &str) -> Option<Value> {
    change(|l| l.iter().position(|x| s(x, "eid") == eid).map(|i| l.remove(i)))
}

/// Drops every comment not sent yet, as when the person signs out.
pub fn forget() {
    change(Vec::clear);
}

/// Returns whether failure `e` says the server was not reached: no answer, or the one of a server on the way to it (502, 503 or 504), so nobody knows whether the write got there.
fn unreached(e: &ApiErr) -> bool {
    matches!(e.status, 0 | 502..=504)
}

/// Sends the comments of who uses the page, one at a time in the order they were written. One that waited goes only after the server says who uses the page now. When the server is not reached, or another person is signed in, they stay and are tried again in `RETRY` ms; any other refusal gives the text back to its box with the reason (see `drawer::give_back`).
async fn flush() {
    if BUSY.with(|b| b.replace(true)) {
        return;
    }
    while let Some(x) = LIST.with(|l| l.borrow().iter().find(|x| mine(x)).cloned()) {
        let (eid, board, late) = (s(&x, "eid"), s(&x, "board"), x["late"] == true);
        if late {
            if api::get("/api/config").await.is_err_and(|e| unreached(&e)) {
                break;
            }
            if !mine(&x) || !LIST.with(|l| l.borrow().iter().any(|y| s(y, "eid") == eid)) {
                continue;
            }
        }
        match api::ops(&board, vec![get(&x, "op").clone()]).await {
            Ok(_) => {
                take(&eid);
                crate::drawer::went_out(&x);
                toast(&t("toast.sent"));
            }
            Err(e) if unreached(&e) || s(&e.body, "code") == "person" => {
                change(|l| l.iter_mut().filter(|y| mine(y)).for_each(|y| y["late"] = json!(true)));
                if !late {
                    toast(&if unreached(&e) { t("wait.kept") } else { tf("toast.fail", &[("err", &e.msg())]) });
                }
                crate::drawer::comments_changed();
                break;
            }
            Err(e) => {
                if let Some(x) = take(&eid) {
                    crate::drawer::give_back(&x);
                }
                toast(&tf("toast.fail", &[("err", &e.msg())]));
            }
        }
    }
    BUSY.with(|b| b.set(false));
    if LIST.with(|l| l.borrow().iter().any(mine)) && !TIMED.with(|x| x.replace(true)) {
        set_timeout(RETRY, || {
            TIMED.with(|x| x.set(false));
            spawn(flush());
        });
    }
}

/// Sends what an earlier load of the page left, now and each time the browser is back online.
pub fn install() {
    listen(&window(), "online", false, |_| spawn(flush()));
    spawn(flush());
}

#[cfg(test)]
mod tests {
    use super::{unreached, ApiErr};
    use serde_json::Value;

    #[test]
    fn only_a_server_that_was_not_reached_keeps_a_comment_waiting() {
        let waits = |status| unreached(&ApiErr { status, body: Value::Null });
        assert!([0, 502, 503, 504].into_iter().all(waits));
        assert!(![400, 401, 403, 404, 405, 409, 413, 429, 500, 507].into_iter().any(waits));
    }
}
