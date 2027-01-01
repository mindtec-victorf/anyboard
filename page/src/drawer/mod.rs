use crate::actions::move_card;
use crate::api::{get, ops, send_to_agent, upload, ApiErr};
use crate::board::{col_name, current_lanes};
use crate::card::avatar;
use crate::guess;
use crate::dom::{by_id, el, enc, focus, focus_lost, focus_still, key, listen, next_frame, parse_date, prop, q, session_get, session_set, set_timeout, spawn, target_value, El, Kid, Spot};
use crate::i18n::{t, tf};
use crate::md::{checklist, render_md};
use crate::ui::{ago, confirm_dialog, for_label, toast};
use crate::val::{arr, get as field, has, hex, n, num_text, s, text};
use serde_json::{json, Map, Value};
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Blob, DragEvent, Element, File, HtmlInputElement, HtmlTextAreaElement};

const SHOWN: usize = 40;

mod files;
mod head;
mod opening;
mod pop;
mod talk;

use files::*;
use head::*;
use opening::*;
use pop::{crew_chip, open_form, time_chip, Form, Of};
pub use pop::install_pop;
use talk::*;

pub struct DrawerOpts {
    pub on_close: Rc<dyn Fn()>,
    pub on_changed: Rc<dyn Fn()>,
    pub readonly: bool,
    pub tab: Option<String>,
    pub compose: bool,
}

#[derive(Clone)]
struct St {
    board: String,
    card: String,
    d: Rc<Value>,
    o: Rc<DrawerOpts>,
    tab: String,
    all: bool,
    full: bool,
    edit: Option<String>,
    was: Value,
    quote: Option<(String, String)>,
    threads: HashSet<String>,
    replying: Option<String>,
    rewording: Option<String>,
    before: HashSet<String>,
    seen: Option<usize>,
    adding: bool,
    listing: bool,
    writing: bool,
    warned: bool,
    linking: bool,
    pop: Option<&'static str>,
    form: Option<Form>,
    low: bool,
    fields: bool,
    talk: bool,
}

type Wanted = (String, Rc<dyn Fn()>);

thread_local! {
    static STATE: RefCell<Option<St>> = const { RefCell::new(None) };
    static WANTED: RefCell<Option<Wanted>> = const { RefCell::new(None) };
    static OPENER: RefCell<Option<Spot>> = const { RefCell::new(None) };
}

/// Returns a copy of the open card's drawer state; panics when no card is open.
fn st() -> St {
    STATE.with(|s| s.borrow().clone()).expect("drawer state")
}

/// Changes the open card's drawer state, when a card is open.
fn upd(f: impl FnOnce(&mut St)) {
    STATE.with(|s| {
        if let Some(x) = s.borrow_mut().as_mut() {
            f(x)
        }
    });
}

/// Returns where writes about the open card go as (board, card): its source board and id for For you and linked cards, else the board and card shown.
fn target(board: &str, d: &Value) -> (String, String) {
    if has(d, "source_board") { (s(d, "source_board"), s(d, "source_id")) } else { (board.to_string(), s(d, "id")) }
}

/// Returns the key of the draft (see `mine::draft`) of `what`, `msg` for the message box or `text` for the description, of card `d` shown on `board`.
fn draft_key(board: &str, d: &Value, what: &str) -> String {
    let (b, c) = target(board, d);
    format!("{b}:{c}/{what}")
}

/// Returns whether the drawer shows the card whose draft of `what` has the key `slot` (see `draft_key`).
fn shows(slot: &str, what: &str) -> bool {
    STATE.with(|s| s.borrow().as_ref().is_some_and(|x| draft_key(&x.board, &x.d, what) == slot))
}

/// Opens (or refreshes) the drawer for a card of a board (`user` for For you); it slides in at once with gray blocks while the card loads (or the card shown before, dimmed), and the answer is dropped when another card was asked for or the drawer was closed meanwhile, closing any open side panel (see `panel::close_all`), on tab `o.tab` (`conversation`, the default, or `files`); refreshing the same card keeps the tab, the scroll position, the field being edited, the open subcard box, the description editor, the card search of Links, the quote, the open threads, the reply box, the open agents or time panel with what was typed in it and the count of items already seen. A card with an unsaved description opens in the editor with it. Opening another card gives the panel the focus (the message box with `o.compose`), which `close_drawer` gives back.
pub async fn open_drawer(board: &str, card: &str, o: DrawerOpts) -> Result<(), ApiErr> {
    let prev = STATE.with(|s| s.borrow().clone()).filter(|p| p.board == board && p.card == card);
    let want = format!("{board}/{card}");
    WANTED.with(|w| *w.borrow_mut() = Some((want.clone(), o.on_close.clone())));
    if let Some(drawer) = by_id("drawer").filter(|_| prev.is_none()) {
        if !drawer_open() {
            drawer.replace_children_with_node_1(&el("div.skel.dw").a("role", "status").a("aria-label", t("load.wait")).c((0..5).map(|_| el("i")).collect::<Vec<_>>()).e());
        }
        let _ = drawer.class_list().add_2("on", "wait");
        if !inside(&drawer) {
            OPENER.with(|o| *o.borrow_mut() = Spot::now());
        }
        focus_still(&drawer);
    }
    let mark = guess::mark();
    let got = get(&format!("/api/b/{}/cards/{}?events=0", enc(board), enc(card))).await;
    if WANTED.with(|w| w.borrow().as_ref().is_none_or(|(asked, _)| *asked != want)) {
        return Ok(());
    }
    if guess::fresh(mark) {
        guess::settled();
    } else if prev.is_some() {
        return Ok(());
    }
    if let Some(drawer) = by_id("drawer") {
        let _ = drawer.class_list().remove_1("wait");
    }
    if got.is_err() && prev.is_none() {
        close_drawer();
    }
    let d = got?;
    let compose = o.compose;
    let drafted = !o.readonly && crate::mine::draft(&draft_key(board, &d, "text")).is_some();
    let low = prev.as_ref().map_or_else(short_phone, |p| p.low);
    let written = prev.is_none() && crate::mine::draft(&draft_key(board, &d, "msg")).is_some();
    let tab = o.tab.clone().or_else(|| prev.as_ref().map(|p| p.tab.clone())).unwrap_or_else(|| "conversation".into());
    let next = St {
        board: board.into(),
        card: card.into(),
        d: Rc::new(d),
        o: Rc::new(o),
        tab,
        all: prev.as_ref().is_some_and(|p| p.all),
        full: prev.as_ref().is_some_and(|p| p.full),
        edit: prev.as_ref().and_then(|p| p.edit.clone()),
        was: prev.as_ref().map(|p| p.was.clone()).unwrap_or_default(),
        quote: prev.as_ref().and_then(|p| p.quote.clone()),
        threads: prev.as_ref().map(|p| p.threads.clone()).unwrap_or_default(),
        replying: prev.as_ref().and_then(|p| p.replying.clone()),
        rewording: prev.as_ref().and_then(|p| p.rewording.clone()),
        before: prev.as_ref().map(|p| p.before.clone()).unwrap_or_default(),
        seen: prev.as_ref().and_then(|p| p.seen),
        adding: prev.as_ref().is_some_and(|p| p.adding),
        listing: prev.as_ref().is_some_and(|p| p.listing),
        writing: prev.as_ref().map_or(drafted, |p| p.writing),
        warned: prev.as_ref().is_some_and(|p| p.warned),
        linking: prev.as_ref().is_some_and(|p| p.linking),
        pop: prev.as_ref().and_then(|p| p.pop),
        form: prev.as_ref().and_then(|p| p.form.clone()),
        low,
        fields: prev.as_ref().map_or(!low, |p| p.fields),
        talk: compose || written || prev.as_ref().map_or(!low, |p| p.talk),
    };
    STATE.with(|s| *s.borrow_mut() = Some(next));
    crate::panel::close_all();
    let Some(drawer) = by_id("drawer") else { return Ok(()) };
    let top = if prev.is_some() { q(&drawer, ".db").map(|db| db.scroll_top()).unwrap_or(0) } else { 0 };
    render();
    let _ = drawer.class_list().add_1("on");
    if let Some(db) = q(&drawer, ".db") {
        db.set_scroll_top(top);
    }
    if compose {
        if let Some(c) = q(&drawer, "#compose") {
            focus(&c);
        }
    }
    Ok(())
}

/// Returns whether the drawer covers the page, as on a phone; wider, it sits beside the board.
fn covers() -> bool {
    crate::dom::window().match_media("(max-width:600px)").ok().flatten().is_some_and(|m| m.matches())
}

/// Returns whether the page is on a phone with a short screen, up to 700 px. It asks for the height of the screen and not of the page, which the keyboard of some phones shrinks.
fn short_phone() -> bool {
    covers() && prop(&prop(&crate::dom::window(), "screen"), "height").as_f64().is_some_and(|h| h <= 700.0)
}

/// Returns the button `id` that opens and closes the part `part` of the card on a short phone (see `short_phone`), named `label` and with `open` as its state for screen readers.
fn fold(id: &str, part: &'static str, label: String, open: bool, flip: fn(&mut St)) -> El {
    el("button.lowf").a("type", "button").a("id", id).a("aria-expanded", if open { "true" } else { "false" }).a("aria-controls", part).on("click", move |_| {
        upd(flip);
        render();
    }).c(label).c(crate::dom::icon("chev"))
}

/// Keeps Tab inside the drawer while it covers the page (see `dom::trap`), unless a field of it already took the key.
pub fn install_trap() {
    let Some(drawer) = by_id("drawer") else { return };
    let root = drawer.clone();
    listen(&drawer, "keydown", false, move |e| {
        if key(&e) == "Tab" && !e.default_prevented() && covers() {
            crate::dom::trap(&root, &e);
        }
    });
}

/// Returns whether the drawer or something in it has the focus.
fn inside(drawer: &Element) -> bool {
    crate::dom::doc().active_element().is_some_and(|a| drawer.contains(Some(&a)))
}

/// Closes the drawer without changing the route, when it shows a card or waits for one; the answer of a card still loading is dropped. A focus that was in it goes to the card in the view, else to what had it when the drawer opened.
pub fn close_drawer() {
    let card = WANTED.with(|w| w.borrow_mut().take()).and_then(|(asked, _)| asked.split_once('/').map(|x| x.1.to_string()));
    STATE.with(|s| *s.borrow_mut() = None);
    let Some(d) = by_id("drawer") else { return };
    let held = inside(&d);
    let _ = d.class_list().remove_3("on", "wide", "wait");
    let opener = OPENER.with(|o| o.borrow_mut().take());
    if held {
        let shown = card.and_then(|c| crate::dom::qs(&format!("#view .c[data-id=\"{0}\"],#view .r[data-id=\"{0}\"]", crate::dom::css_escape(&c))));
        match shown {
            Some(e) => focus_still(&e),
            None => {
                opener.map(|o| o.back());
            }
        }
    }
}

/// Closes the drawer at once and leaves the card through its `on_close`, when a card is open or still loading.
pub fn leave() {
    let Some((_, on_close)) = WANTED.with(|w| w.borrow().clone()) else { return };
    close_drawer();
    on_close();
}

/// Returns whether the drawer shows the card comment `x` is for (see `outbox::of`).
fn holds(x: &Value) -> bool {
    STATE.with(|st| st.borrow().as_ref().is_some_and(|o| target(&o.board, &o.d) == (s(x, "board"), s(x, "card"))))
}

/// Draws the open card again after the comments that wait changed (see `outbox`).
pub fn comments_changed() {
    if drawer_open() {
        show(st().d);
    }
}

/// Shows comment `x`, which the server has just taken (see `outbox::of`), as a comment of its card, until the card is read again.
pub fn went_out(x: &Value) {
    if !holds(x) {
        return;
    }
    if talk::written(&st().d, &s(x, "eid")) { comments_changed() } else { foresee(&[field(x, "op").clone()]) }
}

/// Puts the text of comment `x` (see `outbox::of`), which did not go out, back in the box it came from, before what was typed there since, with its quote when its card is open.
pub fn give_back(x: &Value) {
    let (op, slot, open) = (field(x, "op"), s(x, "slot"), holds(x));
    let txt = if open { s(x, "text") } else { s(op, "text") };
    let back = crate::mine::draft(&slot).map_or(txt.clone(), |now| format!("{txt}\n\n{now}"));
    crate::mine::keep_draft(&slot, Some(back.clone()));
    if !open {
        return;
    }
    let reply = s(op, "op") == "reply";
    upd(|st| {
        if reply {
            st.replying = Some(s(op, "n"));
            return;
        }
        st.talk = true;
        if let [by, qt] = arr(x, "quote") {
            st.quote = Some((text(by), text(qt)));
        }
    });
    comments_changed();
    if let Some(a) = by_id(if reply { "reply-box" } else { "compose" }).and_then(|a| a.dyn_into::<HtmlTextAreaElement>().ok()) {
        a.set_value(&back);
    }
}

/// Returns whether the drawer shows a loaded card; false while the first one loads.
pub fn drawer_open() -> bool {
    STATE.with(|s| s.borrow().is_some())
}

/// Shows `list` on the open card before the server answers (see `guess::card`), keeping the scroll position.
fn foresee(list: &[Value]) {
    let now = String::from(js_sys::Date::new_0().to_iso_string());
    show(Rc::new(guess::card(&st().d, list, &now)));
}

/// Shows `d` as the open card's detail, keeping the scroll position.
fn show(d: Rc<Value>) {
    upd(|s| s.d = d);
    let top = by_id("drawer").and_then(|x| q(&x, ".db")).map_or(0, |x| x.scroll_top());
    render();
    if let Some(x) = by_id("drawer").and_then(|x| q(&x, ".db")) {
        x.set_scroll_top(top);
    }
}

/// Shows the card as it was in state `was`, before a refused write, unless another card is open or another write is going on (the refresh after it brings the truth).
fn take_back(was: &St) {
    let same = STATE.with(|s| s.borrow().as_ref().is_some_and(|x| x.board == was.board && x.card == was.card));
    if same && guess::idle() {
        show(was.d.clone());
    }
}

/// Sends ops about the open card, shown at once (see `foresee`; a time op carries the card's new totals as `shows`, for the board), to its write target (each op without a `card` gets the open card's); a conflict reloads the card with a notice, other failures show the server's message. Returns whether the write went through.
async fn write(list: Vec<Value>) -> bool {
    let x = st();
    let (b, c) = target(&x.board, &x.d);
    let list = list.into_iter().map(|mut op| {
        if op.get("card").is_none() {
            op["card"] = json!(c);
        }
        op
    });
    let list: Vec<Value> = list.collect();
    foresee(&list);
    let stale = if list.iter().any(|op| s(op, "op") == "approve") { "ap.stale" } else { "drawer.stale" };
    let mut list = list;
    if let Some(op) = list.iter_mut().rfind(|op| s(op, "op").ends_with("_time")) {
        op["shows"] = field(&st().d, "time").clone();
    }
    match ops(&b, list).await {
        Ok(_) => {
            (x.o.on_changed)();
            true
        }
        Err(e) if e.status == 409 || s(&e.body, "code") == "stale" => {
            take_back(&x);
            toast(&t(stale));
            (x.o.on_changed)();
            false
        }
        Err(e) => {
            take_back(&x);
            toast(&tf("toast.fail", &[("err", &e.msg())]));
            false
        }
    }
}

/// Runs `write` in the background.
fn write_later(list: Vec<Value>) {
    spawn(async move {
        write(list).await;
    });
}

/// Moves the open card to a column of its source board, asking before delivering a card an agent holds.
async fn move_to(status: String) {
    let x = st();
    let (b, c) = target(&x.board, &x.d);
    foresee(&[json!({"op": "move", "status": status})]);
    if let Err(e) = move_card(&b, &c, &status, None).await {
        toast(&if e.status == 409 { t("drawer.stale") } else { tf("toast.fail", &[("err", &e.msg())]) });
    }
    (x.o.on_changed)();
}

/// Returns the text key that says why sending a card to an agent failed with HTTP `status`: 409 is `agent.no_folder`, 403 is `toast.unavailable`, anything else is `toast.fail`.
fn fail_key(status: u16) -> &'static str {
    match status {
        409 => "agent.no_folder",
        403 => "toast.unavailable",
        _ => "toast.fail",
    }
}

/// Opens a terminal with the agent on the open card (its source board and id) and says where, or why it could not.
async fn to_agent() {
    let x = st();
    let (b, c) = target(&x.board, &x.d);
    match send_to_agent(&b, &c).await {
        Ok(r) => toast(&tf("agent.opened", &[("dir", &s(&r, "dir"))])),
        Err(e) => toast(&match fail_key(e.status) {
            "toast.fail" => tf("toast.fail", &[("err", &e.msg())]),
            k => t(k),
        }),
    }
}

struct Typed {
    at: String,
    value: String,
    focus: Option<(JsValue, JsValue)>,
}

/// Returns the fields of the drawer, outside its floating panels, that hold something other than what they were drawn with or have the focus.
fn typed(drawer: &Element) -> Vec<Typed> {
    let focused = crate::dom::doc().active_element();
    let fields = crate::dom::qsa(drawer, "textarea, input:not([type=file])");
    fields.into_iter().filter(|e| e.closest(".pop").ok().flatten().is_none()).filter_map(|e| {
        let at = e.get_attribute("name").map(|n| format!("[name=\"{n}\"]")).or_else(|| (!e.id().is_empty()).then(|| format!("#{}", e.id())))?;
        let value = prop(&e, "value").as_string()?;
        let focus = (focused.as_ref() == Some(&e)).then(|| (prop(&e, "selectionStart"), prop(&e, "selectionEnd")));
        (focus.is_some() || prop(&e, "defaultValue").as_string().as_deref() != Some(value.as_str())).then_some(Typed { at, value, focus })
    }).collect()
}

/// Puts what `typed` found back in the same field of the drawer, when it is still there; the description editor keeps its own text (see `text_box`).
fn put_back(drawer: &Element, f: Typed) {
    let Some(e) = q(drawer, &f.at) else { return };
    let set = |k: &str, v: &JsValue| js_sys::Reflect::set(&e, &k.into(), v);
    if f.at != "#text-box" {
        let _ = set("value", &f.value.as_str().into());
    }
    if let Some((from, to)) = f.focus {
        focus(&e);
        let _ = set("selectionStart", &from);
        let _ = set("selectionEnd", &to);
    }
}

/// Renders the drawer for the current state: a one-line bar (title cut with an ellipsis, its full text on hover; send to an agent (not drawn behind AnyBoard Cloud: it opens a terminal on the person's own machine, which the server does not have), full width, cover and ··· (see `bar_actions`), close), over the card's cover when it has one (see `dress_bar`), the field chips (on a short phone, closed under a button until the person opens them, see `fold`), the next step, the Conversation and Files tabs (no counts), and the open tab, keeping, for the same card, what was being typed in any field of it, with the focus and the selection, and the answer to a question with its files. A control that had the focus gives it to the one drawn in its place (see `dom::Spot`), a closed editor to its button, and anything else that is gone to the drawer itself.
fn render() {
    let x = st();
    let d = x.d.clone();
    let Some(drawer) = by_id("drawer") else { return };
    let _ = if covers() { drawer.set_attribute("aria-modal", "true") } else { drawer.remove_attribute("aria-modal") };
    let _ = drawer.set_attribute("aria-label", &s(&d, "title"));
    let bar = crate::panel::bar(crate::panel::Head {
        icon: None,
        title: s(&d, "title"),
        back: None,
        actions: (!x.o.readonly && !crate::behind()).then(|| el("button.ib#to-agent").a("aria-label", t("agent.send")).a("title", t("agent.send")).on("click", |_| spawn(to_agent())).c(crate::dom::icon("bot"))).into_iter().chain(bar_actions()).collect(),
        on_close: x.o.on_close.clone(),
    });
    let bar = dress_bar(bar, &x.board, &d);
    let next = (has(&d, "next") || has(&d, "situation")).then(|| {
        el("div.next").c(crate::dom::icon("play")).c(el("div")
            .c(el("b").c(t("f.next")).c(": "))
            .c(if has(&d, "next") { s(&d, "next") } else { "—".into() })
            .c(has(&d, "situation").then(|| el("div.now").c(tf("drawer.now", &[("text", &s(&d, "situation"))])))))
    });
    let tabs = [("conversation", "tab.conversation"), ("files", "tab.files")].into_iter().map(|(key, label)| crate::panel::Tab { key, label: t(label), count: 0 }).collect();
    let tab_row = crate::panel::tabs(tabs, &x.tab, Rc::new(|k| {
        upd(|s| s.tab = k.into());
        render();
    }));
    let col = tf("drawer.fields", &[("col", &col_name(&s(&d, "column")))]);
    let fields = x.low.then(|| fold("fold-fields", "card-fields", col, x.fields, |s| s.fields = !s.fields));
    let head = el("div.dh").c(bar).c(fields).c(chips().a("id", "card-fields").flag("hidden", !x.fields)).c(next).c(tab_row);
    let body: Kid = match x.tab.as_str() {
        "files" => el("div.db").a("role", "tabpanel").c(files()).into(),
        _ => conversation().into(),
    };
    let here = format!("{}/{}", x.board, x.card);
    let held = pop::held_focus();
    let spot = Spot::now().filter(|p| p.inside(&drawer));
    let same = drawer.get_attribute("data-card").as_deref() == Some(here.as_str());
    let typed = if same { typed(&drawer) } else { Vec::new() };
    let answer = q(&drawer, ".qa[data-n]").filter(|_| same);
    let home = if q(&drawer, "#text-box").is_some() && !x.writing {
        Some("edit-text".to_string())
    } else {
        spot.as_ref().and_then(|_| crate::dom::doc().active_element()).and_then(|e| e.get_attribute("name")).map(|n| match n.as_str() {
            "tags" => "add-tag".into(),
            "due_time" => "chip-due".into(),
            "subcard" => "add-sub".into(),
            "item" => "add-item".into(),
            n => format!("chip-{n}"),
        })
    };
    drawer.replace_children_with_node_0();
    crate::dom::add(&drawer, Kid::List(vec![head.into(), body]));
    let _ = drawer.set_attribute("data-card", &here);
    let _ = drawer.set_attribute("aria-label", &s(&d, "title"));
    if let (Some(old), Some(new)) = (answer, q(&drawer, ".qa[data-n]")) {
        if old.get_attribute("data-n") == new.get_attribute("data-n") {
            let _ = new.replace_with_with_node_1(&old);
        }
    }
    for f in typed {
        put_back(&drawer, f);
    }
    pop::settle(held);
    if let Some(p) = spot.filter(|_| focus_lost()) {
        if !p.back() {
            focus_still(&home.and_then(|h| by_id(&h)).map(Element::from).unwrap_or_else(|| drawer.clone().into()));
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_refusal_is_shown_as_unavailable() {
        assert_eq!(super::fail_key(403), "toast.unavailable");
        assert_eq!(super::fail_key(500), "toast.fail");
        assert_eq!(super::fail_key(409), "agent.no_folder");
    }
}
