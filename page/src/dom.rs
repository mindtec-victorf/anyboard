use js_sys::{Function, Promise, Reflect};
use serde_json::Value;
use std::cell::RefCell;
use std::rc::Rc;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{Document, Element, Event, EventTarget, HtmlElement, Node, Window};

/// Returns the browser window.
pub fn window() -> Window {
    web_sys::window().expect("window")
}

/// Returns the page document.
pub fn doc() -> Document {
    window().document().expect("document")
}

/// Returns the element with id `id` as an `HtmlElement`, or None.
pub fn by_id(id: &str) -> Option<HtmlElement> {
    doc().get_element_by_id(id).and_then(|e| e.dyn_into().ok())
}

/// Returns the first element of the document matching CSS selector `sel`, or None (also for an invalid selector).
pub fn qs(sel: &str) -> Option<Element> {
    doc().query_selector(sel).ok().flatten()
}

/// Returns every element under `root` (a document or an element) matching CSS selector `sel`, in document order; none for an invalid selector.
pub fn qsa(root: &JsValue, sel: &str) -> Vec<Element> {
    let list = call(root, "querySelectorAll", &[sel.into()]);
    if list.is_undefined() {
        return Vec::new();
    }
    js_sys::Array::from(&list).iter().filter_map(|n| n.dyn_into::<Element>().ok()).collect()
}

/// Returns the first element under `root` matching `sel`, or None.
pub fn q(root: &Element, sel: &str) -> Option<Element> {
    root.query_selector(sel).ok().flatten()
}

/// Returns property `key` of a JS object, or `undefined` when it cannot be read.
pub fn prop(obj: &JsValue, key: &str) -> JsValue {
    Reflect::get(obj, &key.into()).unwrap_or(JsValue::UNDEFINED)
}

/// Calls method `name` of a JS object with `args` and returns its result, or `undefined` when the object has no such method or it throws.
pub fn call(obj: &JsValue, name: &str, args: &[JsValue]) -> JsValue {
    let Ok(f) = prop(obj, name).dyn_into::<Function>() else { return JsValue::UNDEFINED };
    f.apply(obj, &args.iter().collect::<js_sys::Array>()).unwrap_or(JsValue::UNDEFINED)
}

/// Puts `text` on the clipboard when the page has one; a write the browser refuses (no permission, page not focused) is dropped quietly instead of failing as an unhandled rejection.
pub fn copy(text: &str) {
    let clip = prop(&window().navigator(), "clipboard");
    if let Ok(p) = call(&clip, "writeText", &[text.into()]).dyn_into::<js_sys::Promise>() {
        wasm_bindgen_futures::spawn_local(async move {
            let _ = wasm_bindgen_futures::JsFuture::from(p).await;
        });
    }
}

/// Returns the `value` of the element an event came from (input, select or textarea), or "".
pub fn target_value(e: &Event) -> String {
    e.target().map(|t| prop(&t, "value").as_string().unwrap_or_default()).unwrap_or_default()
}

/// Returns the `key` of a keyboard event, or "" for any other event.
pub fn key(e: &Event) -> String {
    prop(e, "key").as_string().unwrap_or_default()
}

/// Adds listener `f` for event `ev` on `target`; with `capture` it runs in the capture phase. Returns the JS function so it can be removed; the closure is freed when the browser drops the listener.
pub fn listen(target: &EventTarget, ev: &str, capture: bool, f: impl FnMut(Event) + 'static) -> JsValue {
    let cb = Closure::<dyn FnMut(Event)>::new(f).into_js_value();
    let _ = target.add_event_listener_with_callback_and_bool(ev, cb.unchecked_ref(), capture);
    cb
}

/// Runs `f` once after `ms` milliseconds; returns the timer id for `clear_timeout`.
pub fn set_timeout(ms: i32, f: impl FnOnce() + 'static) -> i32 {
    let cb = Closure::once_into_js(f);
    window().set_timeout_with_callback_and_timeout_and_arguments_0(cb.unchecked_ref(), ms).unwrap_or(0)
}

/// Cancels a timer from `set_timeout`.
pub fn clear_timeout(id: i32) {
    window().clear_timeout_with_handle(id);
}

/// Runs `f` before the next repaint.
pub fn next_frame(f: impl FnOnce() + 'static) {
    let cb = Closure::once_into_js(f);
    let _ = window().request_animation_frame(cb.unchecked_ref());
}

/// Runs a future on the page's event loop.
pub fn spawn(f: impl std::future::Future<Output = ()> + 'static) {
    wasm_bindgen_futures::spawn_local(f);
}

/// Returns the current time in milliseconds since the epoch.
pub fn now() -> f64 {
    js_sys::Date::now()
}

/// Returns the time in milliseconds of an ISO date or date-time, or NaN when it cannot be read (as `Date.parse`).
pub fn parse_date(s: &str) -> f64 {
    js_sys::Date::parse(s)
}

/// Returns the moment a due date ends, in milliseconds: a local date and time `YYYY-MM-DDTHH:MM` at that minute, a bare date `YYYY-MM-DD` at the local midnight that closes the day; NaN when it is neither.
pub fn due_end(due: &str) -> f64 {
    if due.len() > 10 {
        return parse_date(due);
    }
    let d = js_sys::Date::new(&format!("{due}T00:00:00").into());
    d.set_date(d.get_date() + 1);
    d.get_time()
}

/// Returns the `HH:MM` of a due date with a time (`YYYY-MM-DDTHH:MM`), or None for a bare date.
pub fn due_time(due: &str) -> Option<&str> {
    due.get(11..16)
}

/// Returns the sort key of a due date: a date with a time as it is, a bare date as that day at `T24:00`, so it comes after every time of its day.
pub fn due_key(due: &str) -> String {
    if due.len() == 10 { format!("{due}T24:00") } else { due.to_string() }
}

/// Returns `s` encoded for a URL component as `encodeURIComponent` does: letters, digits and `-_.!~*'()` stay, every other UTF-8 byte becomes `%XX`.
pub fn enc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Decodes a URL component (`%XX` bytes as UTF-8), or returns None when it is not valid encoding.
pub fn dec(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = s.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Returns a value of `localStorage`, or None.
pub fn local_get(k: &str) -> Option<String> {
    window().local_storage().ok().flatten().and_then(|s| s.get_item(k).ok().flatten())
}

/// Saves a value in `localStorage`.
pub fn local_set(k: &str, v: &str) {
    if let Some(s) = window().local_storage().ok().flatten() {
        let _ = s.set_item(k, v);
    }
}

/// Returns a value of `sessionStorage`, or None.
pub fn session_get(k: &str) -> Option<String> {
    window().session_storage().ok().flatten().and_then(|s| s.get_item(k).ok().flatten())
}

/// Saves a value in `sessionStorage`.
pub fn session_set(k: &str, v: &str) {
    if let Some(s) = window().session_storage().ok().flatten() {
        let _ = s.set_item(k, v);
    }
}

/// Returns `s` escaped for use inside a CSS selector (as `CSS.escape`).
pub fn css_escape(s: &str) -> String {
    call(&prop(&js_sys::global(), "CSS"), "escape", &[s.into()]).as_string().unwrap_or_else(|| s.to_string())
}

/// Focuses an element when it can take focus.
pub fn focus(e: &Element) {
    if let Some(h) = e.dyn_ref::<HtmlElement>() {
        let _ = h.focus();
    }
}

/// Focuses an element when it can take focus, without scrolling to it.
pub fn focus_still(e: &Element) {
    let still = js_sys::Object::new();
    let _ = Reflect::set(&still, &"preventScroll".into(), &JsValue::TRUE);
    call(e, "focus", &[still.into()]);
}

/// Returns whether nothing on the page has the focus, as after a redraw takes away the element that had it.
pub fn focus_lost() -> bool {
    doc().active_element().is_none_or(|e| e.tag_name() == "BODY")
}

/// Returns how `e` is told from others by what it stands for, as an attribute selector: its id, else its card, message, column or tab.
fn identity(e: &Element) -> Option<String> {
    ["id", "data-id", "data-n", "data-col", "data-tab"].iter().find_map(|k| {
        let v = e.get_attribute(k).filter(|v| !v.is_empty())?;
        Some(format!("[{k}=\"{}\"]", css_escape(&v)))
    })
}

/// Returns what a control is called: its `aria-label`, else its text.
fn label_of(e: &Element) -> String {
    e.get_attribute("aria-label").or_else(|| e.text_content()).unwrap_or_default().trim().to_string()
}

/// The place of the focus on the page, which outlives a redraw: the element that had it and how to find the one drawn in its place.
#[derive(Clone)]
pub struct Spot {
    node: Element,
    name: String,
    own: bool,
    area: String,
    label: String,
    alike: usize,
    order: usize,
    near: Vec<String>,
}

impl Spot {
    /// Returns the place of the focus now, None when nothing has it.
    pub fn now() -> Option<Self> {
        doc().active_element().filter(|e| e.tag_name() != "BODY").map(Self::of)
    }

    /// Returns the place of element `node`.
    pub fn of(node: Element) -> Self {
        let tag = node.tag_name().to_lowercase();
        let class = |e: &Element| e.class_list().item(0).map(|c| format!(".{}", css_escape(&c)));
        let own = identity(&node);
        let name = own.clone().map(|i| format!("{tag}{i}")).unwrap_or_else(|| match (class(&node), node.get_attribute("role"), node.parent_element()) {
            (Some(c), _, _) => format!("{tag}{c}"),
            (None, Some(r), _) => format!("{tag}[role=\"{r}\"]"),
            (None, None, Some(p)) => format!("{}{} > {tag}", p.tag_name().to_lowercase(), class(&p).unwrap_or_default()),
            _ => tag.clone(),
        });
        let up = |e: &Element| std::iter::successors(e.parent_element(), |p| p.parent_element()).find_map(|p| identity(&p));
        let area = up(&node).unwrap_or_else(|| "body".into());
        let label = label_of(&node);
        let list = qs(&area).map(|a| qsa(&a, &name)).unwrap_or_default();
        let order = list.iter().position(|e| *e == node).unwrap_or(0);
        let alike = list.iter().take(order).filter(|e| label_of(e) == label).count();
        let row = node.closest("[data-id]").ok().flatten();
        let near = row.map(|r| [r.next_element_sibling(), r.previous_element_sibling()].into_iter().flatten().filter(|e| e.has_attribute("data-id")).filter_map(|e| identity(&e)).collect()).unwrap_or_default();
        Spot { node, name, own: own.is_some(), area, label, alike, order, near }
    }

    /// Returns whether the place is inside `root`.
    pub fn inside(&self, root: &Element) -> bool {
        root.contains(Some(&self.node))
    }

    /// Returns the element that stands at this place now: the same one while it is on the page; the one with its id, card, message, column or tab; in the same area, the control with the same name, else, for anything but a text button, the one in the same order; and, when its row is gone, the first control of the row next to it.
    fn find(&self) -> Option<Element> {
        if self.node.is_connected() {
            return Some(self.node.clone());
        }
        if self.own {
            if let Some(e) = qs(&self.name) {
                return Some(e);
            }
        } else if let Some(area) = qs(&self.area) {
            let list = qsa(&area, &self.name);
            let same: Vec<&Element> = list.iter().filter(|e| label_of(e) == self.label).collect();
            if let Some(e) = same.get(self.alike).or(same.last()) {
                return Some((*e).clone());
            }
            if !self.node.class_list().contains("btn") {
                if let Some(e) = list.get(self.order).or(list.last()) {
                    return Some(e.clone());
                }
            }
        }
        let row = self.near.iter().find_map(|r| qs(&format!("#view {r}")))?;
        if row.has_attribute("tabindex") || row.tag_name() == "BUTTON" { Some(row) } else { q(&row, "button,a,[tabindex]") }
    }

    /// Gives the focus back to this place without scrolling, or to "···" for a control of the top bar that a phone keeps in it; returns whether something took it.
    pub fn back(&self) -> bool {
        let Some(e) = self.find() else { return false };
        focus_still(&e);
        if doc().active_element().as_ref() != Some(&e) && e.closest("#top").ok().flatten().is_some() {
            qs("#tb-more").iter().for_each(focus_still);
        }
        !focus_lost()
    }
}

/// Scrolls an element into view at the nearest edge, in both directions.
pub fn scroll_near(e: &Element) {
    let o = web_sys::ScrollIntoViewOptions::new();
    o.set_block(web_sys::ScrollLogicalPosition::Nearest);
    o.set_inline(web_sys::ScrollLogicalPosition::Nearest);
    e.scroll_into_view_with_scroll_into_view_options(&o);
}

pub enum Kid {
    Node(Node),
    Text(String),
    List(Vec<Kid>),
    Skip,
}

impl From<El> for Kid {
    fn from(e: El) -> Self {
        Kid::Node(e.0.into())
    }
}
impl From<Element> for Kid {
    fn from(e: Element) -> Self {
        Kid::Node(e.into())
    }
}
impl From<&str> for Kid {
    fn from(s: &str) -> Self {
        Kid::Text(s.to_string())
    }
}
impl From<String> for Kid {
    fn from(s: String) -> Self {
        Kid::Text(s)
    }
}
impl From<&String> for Kid {
    fn from(s: &String) -> Self {
        Kid::Text(s.clone())
    }
}
impl From<i64> for Kid {
    fn from(n: i64) -> Self {
        Kid::Text(n.to_string())
    }
}
impl From<usize> for Kid {
    fn from(n: usize) -> Self {
        Kid::Text(n.to_string())
    }
}
impl<K: Into<Kid>> From<Option<K>> for Kid {
    fn from(o: Option<K>) -> Self {
        o.map(Into::into).unwrap_or(Kid::Skip)
    }
}
impl<K: Into<Kid>> From<Vec<K>> for Kid {
    fn from(v: Vec<K>) -> Self {
        Kid::List(v.into_iter().map(Into::into).collect())
    }
}

/// Appends a child to `el`: nodes as they are, texts as text nodes, lists flattened, `Skip` left out.
pub fn add(el: &Node, k: Kid) {
    match k {
        Kid::Node(n) => {
            let _ = el.append_child(&n);
        }
        Kid::Text(s) => {
            let _ = el.append_child(&doc().create_text_node(&s));
        }
        Kid::List(v) => v.into_iter().for_each(|k| add(el, k)),
        Kid::Skip => {}
    }
}

#[derive(Clone)]
pub struct El(pub Element);

/// Starts an element from `name.class.class#id` (as `h("button.btn.g#save")`).
pub fn el(tag: &str) -> El {
    let mut parts = Vec::new();
    let mut cur = String::new();
    for ch in tag.chars() {
        if (ch == '.' || ch == '#') && !cur.is_empty() {
            parts.push(std::mem::take(&mut cur));
        }
        cur.push(ch);
    }
    parts.push(cur);
    let e = doc().create_element(&parts[0]).expect("element");
    for p in &parts[1..] {
        if let Some(c) = p.strip_prefix('.') {
            let _ = e.class_list().add_1(c);
        } else if let Some(i) = p.strip_prefix('#') {
            e.set_id(i);
        }
    }
    El(e)
}

impl El {
    /// Sets attribute `k` to `v`.
    pub fn a(self, k: &str, v: impl AsRef<str>) -> Self {
        let _ = self.0.set_attribute(k, v.as_ref());
        self
    }
    /// Sets attribute `k` to `v` when there is one.
    pub fn ao(self, k: &str, v: Option<impl AsRef<str>>) -> Self {
        match v {
            Some(v) => self.a(k, v),
            None => self,
        }
    }
    /// Sets attribute `k` to "" when `on` (a boolean attribute such as `disabled`).
    pub fn flag(self, k: &str, on: bool) -> Self {
        if on {
            let _ = self.0.set_attribute(k, "");
        }
        self
    }
    /// Adds the space-separated classes `c` to the class attribute.
    pub fn cls(self, c: impl AsRef<str>) -> Self {
        let name = format!("{} {}", self.0.class_name(), c.as_ref());
        self.0.set_class_name(&name);
        self
    }
    /// Sets the inline style text.
    pub fn style(self, css: impl AsRef<str>) -> Self {
        let _ = self.0.set_attribute("style", css.as_ref());
        self
    }
    /// Sets `data-<k>`.
    pub fn data(self, k: &str, v: impl AsRef<str>) -> Self {
        let _ = self.0.set_attribute(&format!("data-{k}"), v.as_ref());
        self
    }
    /// Adds a listener for event `ev`.
    pub fn on(self, ev: &str, f: impl FnMut(Event) + 'static) -> Self {
        listen(&self.0, ev, false, f);
        self
    }
    /// Appends a child (see `Kid`).
    pub fn c(self, k: impl Into<Kid>) -> Self {
        add(&self.0, k.into());
        self
    }
    /// Returns the built element.
    pub fn e(self) -> Element {
        self.0
    }
}

/// Returns today's date in this browser's time zone as `YYYY-MM-DD`.
pub fn today_iso() -> String {
    let d = js_sys::Date::new_0();
    format!("{:04}-{:02}-{:02}", d.get_full_year(), d.get_month() + 1, d.get_date())
}

/// Returns an `<svg><use href="#i-<name>"></svg>` icon.
pub fn icon(name: &str) -> Element {
    let s = svg("svg");
    let u = svg("use");
    let _ = u.set_attribute("href", &format!("#i-{name}"));
    let _ = s.append_child(&u);
    let _ = s.set_attribute("aria-hidden", "true");
    s
}

/// Returns the 24x24 logo of an agent's brand as an `<svg>` with one `<path d=path>` and `aria-hidden`; `fill` is a CSS colour for the path, and `None` leaves it in the text colour.
pub fn brand_icon(path: &str, fill: Option<&str>) -> Element {
    let s = svg("svg");
    let _ = s.set_attribute("viewBox", "0 0 24 24");
    let _ = s.set_attribute("aria-hidden", "true");
    let p = svg("path");
    let _ = p.set_attribute("d", path);
    if let Some(f) = fill {
        let _ = p.set_attribute("fill", f);
    }
    let _ = s.append_child(&p);
    s
}

/// Creates an SVG element.
pub fn svg(tag: &str) -> Element {
    doc().create_element_ns(Some("http://www.w3.org/2000/svg"), tag).expect("svg")
}

type Slot = Rc<RefCell<(Option<Value>, Option<Function>)>>;

/// Puts answer `v` in a slot and wakes whoever waits on it, unless the slot already holds an answer.
fn settle(slot: &Slot, v: Value) {
    let f = {
        let mut s = slot.borrow_mut();
        if s.0.is_some() {
            return;
        }
        s.0 = Some(v);
        s.1.take()
    };
    if let Some(f) = f {
        let _ = f.call0(&JsValue::NULL);
    }
}

/// Waits until a slot holds an answer and returns it.
async fn wait(slot: Slot) -> Value {
    let s2 = slot.clone();
    let p = Promise::new(&mut |res, _| {
        let ready = s2.borrow().0.is_some();
        if ready {
            let _ = res.call0(&JsValue::NULL);
        } else {
            s2.borrow_mut().1 = Some(res);
        }
    });
    let _ = wasm_bindgen_futures::JsFuture::from(p).await;
    let v = slot.borrow_mut().0.take();
    v.unwrap_or(Value::Null)
}

pub type Close = Rc<dyn Fn(Value)>;

/// Keeps Tab inside `root` for keydown `e`: from the last control it goes to the first, with Shift from the first to the last, and from outside to the first.
fn trap(root: &Element, e: &Event) {
    let all: Vec<Element> = qsa(root, "a[href],button:not([disabled]),input:not([disabled]):not([type=hidden]):not([type=radio]:not(:checked)),select,textarea,[tabindex=\"0\"]").into_iter().filter(|x| x.get_bounding_client_rect().width() > 0.0).collect();
    let (Some(first), Some(last)) = (all.first(), all.last()) else { return e.prevent_default() };
    let back = prop(e, "shiftKey").as_bool().unwrap_or(false);
    let at = doc().active_element();
    let out = !at.as_ref().is_some_and(|a| root.contains(Some(a)) && a != root);
    let edge = if back { first } else { last };
    if out || at.as_ref() == Some(edge) {
        e.prevent_default();
        focus(if back { last } else { first });
    }
}

/// Shows a modal over the page and returns the value its content passes to `close`; Esc or a click outside gives `null`. The focus starts on the option already picked, else on the first field or button, stays inside with Tab (see `trap`), and returns to where it was (see `Spot`).
pub async fn modal(build: impl FnOnce(Close) -> Element) -> Value {
    let veil = by_id("veil").expect("veil");
    let slot: Slot = Rc::new(RefCell::new((None, None)));
    let prev = Spot::now();
    let on_key: Rc<RefCell<JsValue>> = Rc::new(RefCell::new(JsValue::UNDEFINED));
    let close: Close = {
        let (veil, slot, on_key) = (veil.clone(), slot.clone(), on_key.clone());
        Rc::new(move |v: Value| {
            if slot.borrow().0.is_some() {
                return;
            }
            let _ = veil.class_list().remove_1("on");
            veil.replace_children_with_node_0();
            let f = on_key.borrow().clone();
            let _ = window().remove_event_listener_with_callback_and_bool("keydown", f.unchecked_ref(), true);
            if let Some(p) = &prev {
                p.back();
            }
            settle(&slot, v);
        })
    };
    let (c2, v3) = (close.clone(), veil.clone());
    *on_key.borrow_mut() = listen(&window(), "keydown", true, move |e| {
        if key(&e) == "Tab" {
            return trap(&v3, &e);
        }
        if key(&e) == "Escape" {
            e.prevent_default();
            e.stop_propagation();
            c2(Value::Null);
        }
    });
    let content = build(close.clone());
    veil.replace_children_with_node_1(&content);
    let (c3, v2) = (close.clone(), veil.clone());
    let click = Closure::<dyn FnMut(Event)>::new(move |e: Event| {
        if e.target().map(|t| JsValue::from(t) == JsValue::from(v2.clone())).unwrap_or(false) {
            c3(Value::Null);
        }
    })
    .into_js_value();
    veil.set_onclick(Some(click.unchecked_ref()));
    let _ = veil.class_list().add_1("on");
    if let Some(f) = q(&veil, "input:checked").or_else(|| q(&veil, "input,button.btn,button")) {
        focus(&f);
    }
    wait(slot).await
}
