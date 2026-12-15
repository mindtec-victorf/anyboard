use crate::actions::move_card;
use crate::api::{get, ops, send_to_agent, upload, ApiErr};
use crate::board::{col_name, current_lanes};
use crate::card::avatar;
use crate::dom::{by_id, el, enc, focus, key, listen, next_frame, parse_date, prop, q, session_get, session_set, set_timeout, spawn, target_value, El, Kid};
use crate::i18n::{t, tf};
use crate::md::{checklist, render_md};
use crate::ui::{ago, confirm_dialog, for_label, prio_label, toast};
use crate::val::{arr, get as field, has, n, num_text, s, text};
use serde_json::{json, Map, Value};
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use wasm_bindgen::JsCast;
use web_sys::{Blob, DragEvent, Element, File, HtmlInputElement, HtmlTextAreaElement};

const SHOWN: usize = 40;
const CHIPS: [&str; 6] = ["priority", "due", "estimate", "spent", "blocked", "waiting"];
const MORE: [&str; 7] = ["title", "next", "situation", "estimate", "spent", "blocked", "waiting"];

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
    quote: Option<(String, String)>,
    threads: HashSet<String>,
    replying: Option<String>,
    seen: Option<usize>,
    adding: bool,
    writing: bool,
    linking: bool,
}

thread_local! {
    static STATE: RefCell<Option<St>> = const { RefCell::new(None) };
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

/// Opens (or refreshes) the drawer for a card of a board (`user` for For you) on tab `o.tab` (`conversation`, the default, or `files`); refreshing the same card keeps the tab, the scroll position, the field being edited, the open subcard box, the description editor, the card search of Links, the quote, the open threads, the reply box and the count of items already seen.
pub async fn open_drawer(board: &str, card: &str, o: DrawerOpts) -> Result<(), ApiErr> {
    let prev = STATE.with(|s| s.borrow().clone()).filter(|p| p.board == board && p.card == card);
    let d = get(&format!("/api/b/{}/cards/{}?events=0", enc(board), enc(card))).await?;
    let compose = o.compose;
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
        quote: prev.as_ref().and_then(|p| p.quote.clone()),
        threads: prev.as_ref().map(|p| p.threads.clone()).unwrap_or_default(),
        replying: prev.as_ref().and_then(|p| p.replying.clone()),
        seen: prev.as_ref().and_then(|p| p.seen),
        adding: prev.as_ref().is_some_and(|p| p.adding),
        writing: prev.as_ref().is_some_and(|p| p.writing),
        linking: prev.as_ref().is_some_and(|p| p.linking),
    };
    STATE.with(|s| *s.borrow_mut() = Some(next));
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

/// Closes the drawer without changing the route.
pub fn close_drawer() {
    STATE.with(|s| *s.borrow_mut() = None);
    if let Some(d) = by_id("drawer") {
        let _ = d.class_list().remove_2("on", "wide");
    }
}

/// Returns whether the drawer shows a card.
pub fn drawer_open() -> bool {
    STATE.with(|s| s.borrow().is_some())
}

/// Sends ops about the open card to its write target (each op without a `card` gets the open card's); a conflict reloads the card with a notice, other failures show the server's message. Returns whether the write went through.
async fn write(list: Vec<Value>) -> bool {
    let x = st();
    let (b, c) = target(&x.board, &x.d);
    let list = list.into_iter().map(|mut op| {
        if op.get("card").is_none() {
            op["card"] = json!(c);
        }
        op
    });
    match ops(&b, list.collect()).await {
        Ok(_) => {
            (x.o.on_changed)();
            true
        }
        Err(e) if e.status == 409 => {
            toast(&t("drawer.stale"));
            (x.o.on_changed)();
            false
        }
        Err(e) => {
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
    if let Err(e) = move_card(&b, &c, &status, None).await {
        toast(&if e.status == 409 { t("drawer.stale") } else { tf("toast.fail", &[("err", &e.msg())]) });
    }
    (x.o.on_changed)();
}

/// Opens a terminal with the agent on the open card (its source board and id) and says where, or why it could not.
async fn to_agent() {
    let x = st();
    let (b, c) = target(&x.board, &x.d);
    match send_to_agent(&b, &c).await {
        Ok(r) => toast(&tf("agent.opened", &[("dir", &s(&r, "dir"))])),
        Err(e) => toast(&if e.status == 409 { t("agent.no_folder") } else { tf("toast.fail", &[("err", &e.msg())]) }),
    }
}

/// Renders the drawer for the current state: a one-line bar (title cut with an ellipsis, its full text on hover; send to an agent, full width, close), the field chips, the next step, the Conversation and Files tabs, and the open tab, keeping what was being written in the message box of the same card.
fn render() {
    let x = st();
    let d = x.d.clone();
    let Some(drawer) = by_id("drawer") else { return };
    let count = |k: &str| arr(&d, k).len();
    let kept = count("unsaid") + count("detached");
    let mut tabs = vec![("conversation", t("tab.conversation"), count("messages")), ("files", t("tab.files"), count("files"))];
    if kept > 0 || x.tab == "archived" {
        tabs.push(("archived", t("arch.title"), kept));
    }
    let on_close = x.o.on_close.clone();
    let d2 = drawer.clone();
    let bar = el("div.dbar")
        .c(el("h1.ttl").a("title", s(&d, "title")).c(s(&d, "title")))
        .c((!x.o.readonly).then(|| el("button.ib#to-agent").a("aria-label", t("agent.send")).a("title", t("agent.send")).on("click", |_| spawn(to_agent())).c(crate::dom::icon("bot"))))
        .c(el("button.ib").a("aria-label", t("drawer.expand")).a("title", t("drawer.expand")).on("click", move |_| {
            let _ = d2.class_list().toggle("wide");
        }).c(crate::dom::icon("exp")))
        .c(el("button.ib#drawer-close").a("aria-label", t("drawer.close")).a("title", t("drawer.close")).on("click", move |_| on_close()).c(crate::dom::icon("x")));
    let next = (has(&d, "next") || has(&d, "situation")).then(|| {
        el("div.next").c(crate::dom::icon("play")).c(el("div")
            .c(el("b").c(t("f.next")).c(": "))
            .c(if has(&d, "next") { s(&d, "next") } else { "—".into() })
            .c(has(&d, "situation").then(|| el("div.now").c(tf("drawer.now", &[("text", &s(&d, "situation"))])))))
    });
    let tab_buttons: Vec<El> = tabs
        .into_iter()
        .map(|(k, label, n)| {
            let on = k == x.tab;
            el("button").a("role", "tab").a("aria-selected", if on { "true" } else { "false" }).cls(if on { "on" } else { "" }).data("tab", k)
                .on("click", move |_| {
                    upd(|s| s.tab = k.into());
                    render();
                })
                .c(label)
                .c((n > 0).then(|| el("span.k").c(n)))
        })
        .collect();
    let head = el("div.dh").c(bar).c(chips()).c(next).c(el("div.tabs").a("role", "tablist").c(tab_buttons));
    let body: Kid = match x.tab.as_str() {
        "files" => el("div.db").a("role", "tabpanel").c(files()).into(),
        "archived" => el("div.db.arl").a("role", "tabpanel").c(archived()).into(),
        _ => conversation().into(),
    };
    let here = format!("{}/{}", x.board, x.card);
    let draft = by_id("compose").filter(|c| c.get_attribute("data-card").as_deref() == Some(here.as_str())).map(|c| c.unchecked_into::<HtmlTextAreaElement>().value());
    drawer.replace_children_with_node_0();
    crate::dom::add(&drawer, Kid::List(vec![head.into(), body]));
    if let (Some(d), Some(c)) = (draft, by_id("compose")) {
        c.unchecked_into::<HtmlTextAreaElement>().set_value(&d);
    }
}

/// Returns `secs` seconds as hours and minutes ("2h 05min", "1h", "40min").
fn span_text(secs: f64) -> String {
    let m = (secs / 60.0).round() as i64;
    match (m / 60, m % 60) {
        (0, m) => format!("{m}min"),
        (h, 0) => format!("{h}h"),
        (h, m) => format!("{h}h {m:02}min"),
    }
}

/// Returns the chip row under the title, each chip on one line with text too long for it cut with an ellipsis and shown whole on hover: the source board (For you and linked cards; opens the card there), the column and who the card is for (each a one-click select), the parent card of a subtask, open requests, the agent holding the card followed, when its claim leads back to the agent session, by a "Back to the session" button that opens that menu (see `session::open_menu`), one chip per filled field (click to edit), Spent as the typed time plus the time agents spent on the card in their sessions once that is a minute or more (the tooltip splits the two; a click edits the typed part), `+ Priority` and `+ Due` when empty, one chip per tag in its color with × to take it off, `+ Tags` that opens the tag field (see `tags_editor`), and a More menu for the other fields; the field being edited shows as an input that saves on Enter or change and cancels on Escape or leaving it.
fn chips() -> El {
    let x = st();
    let d = x.d.clone();
    let ro = x.o.readonly;
    let mut out = el("div.chips");
    if has(&d, "source_board") && x.board != s(&d, "source_board") {
        let label = if has(&d, "source_title") { s(&d, "source_title") } else { s(&d, "source_board") };
        out = out.c(el("a.chip.src").a("href", format!("#/b/{}/c/{}", enc(&s(&d, "source_board")), enc(&s(&d, "source_id")))).a("title", &label).a("aria-label", format!("{} · {label}", t("drawer.open_board"))).c(crate::dom::icon("board")).c(el("span.cv").c(label)));
    }
    let dot = if d.get("state").is_some() { s(&d, "state") } else { s(&d, "column") };
    let col = s(&d, "column");
    let opts: Vec<El> = current_lanes().into_iter().map(|c| el("option").a("value", &c.key).flag("selected", c.key == col).c(col_name(&c.key))).collect();
    out = out.c(el("label.chip.colm").c(el("span.dot").cls(dot)).c(el("select").a("aria-label", t("drawer.column")).flag("disabled", ro).on("change", |e| spawn(move_to(target_value(&e)))).c(opts)));
    if has(&d, "parent") {
        let (b, _) = target(&x.board, &d);
        out = out.c(el("a.chip.par").a("href", format!("#/b/{}/c/{}", enc(&b), enc(&s(&d, "parent")))).c("↳ ").c(tf("drawer.subtask_of", &[("id", &s(&d, "parent"))])));
    }
    let to = s(&d, "assignee");
    let mut choices: Vec<El> = [("", t("assign.none")), ("user", t("assign.user")), ("agent", t("assign.agent"))].into_iter().map(|(v, l)| el("option").a("value", v).flag("selected", to == v).c(l)).collect();
    if !to.is_empty() && to != "user" && to != "agent" {
        choices.push(el("option").a("value", &to).flag("selected", true).c(for_label(&to)));
    }
    let you = to == "user" || to.starts_with("user:");
    out = out.c(el("label.chip.for").cls(if you { "you" } else { "" }).c(crate::dom::icon("user")).c(el("select").a("aria-label", t("f.for")).flag("disabled", ro).on("change", |e| {
        let v = target_value(&e);
        save("assignee", if v.is_empty() { Value::Null } else { Value::String(v) });
    }).c(choices)));
    let reqs = n(&d, "requests_open").unwrap_or(0.0);
    if reqs > 0.0 {
        out = out.c(el("span.chip.ask").c(if reqs == 1.0 { t("drawer.request_one") } else { tf("drawer.requests", &[("n", &num_text(reqs))]) }));
    }
    if has(&d, "claimed_by") {
        let cb = field(&d, "claimed_by");
        let agent = s(cb, "agent");
        let until = s(cb, "until");
        let tail = if until.is_empty() { String::new() } else { format!(" · {}", tf("drawer.until", &[("time", &until.chars().skip(11).take(5).collect::<String>())])) };
        out = out.c(el("span.chip").c(avatar(Some(&agent), None)).c(&agent).c(tail));
        if crate::session::ways(cb).is_some() {
            let claim = cb.clone();
            out = out.c(el("button.chip.back").a("type", "button").a("aria-haspopup", "menu").on("click", move |e| {
                e.stop_propagation();
                if let Some(b) = e.current_target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()) {
                    crate::session::open_menu(&b, &claim);
                }
            }).c(crate::dom::icon("back")).c(t("back.title")).c(crate::dom::icon("chev")));
        }
    }
    let worked = n(&d, "worked").unwrap_or(0.0);
    let agents = worked >= 60.0;
    for k in CHIPS {
        if x.edit.as_deref() == Some(k) {
            out = out.c(editor(k));
        } else if k == "spent" && agents {
            let typed = s(&d, k);
            let v = match crate::card::hours(&typed) {
                Some(h) => span_text(h * 3600.0 + worked),
                None if typed.is_empty() => span_text(worked),
                None => format!("{typed} + {}", span_text(worked)),
            };
            let tip = tf("drawer.worked_tip", &[("typed", &if typed.is_empty() { "0".to_string() } else { typed }), ("agents", &span_text(worked))]);
            out = out.c(el("button.chip").flag("disabled", ro).a("title", tip).on("click", move |_| edit_field(k)).c(el("span.cv").c(format!("{}: {v}", t("f.spent")))));
        } else if has(&d, k) {
            let v = if k == "priority" { prio_label(n(&d, k).unwrap_or(0.0)) } else { s(&d, k) };
            let full = format!("{}: {v}", t(&format!("f.{k}")));
            out = out.c(el("button.chip").flag("disabled", ro).a("title", &full).on("click", move |_| edit_field(k)).c(el("span.cv").c(full)));
        } else if !ro && (k == "priority" || k == "due") {
            out = out.c(el("button.chip.ghost").on("click", move |_| edit_field(k)).c(format!("+ {}", t(&format!("f.{k}")))));
        }
    }
    if x.edit.as_deref() == Some("color") {
        out = out.c(color_editor(&s(&d, "color")));
    } else if !ro {
        let cur = s(&d, "color");
        out = out.c(if cur.is_empty() {
            el("button.chip.ghost").on("click", |_| edit_field("color")).c(format!("+ {}", t("card.color")))
        } else {
            el("button.chip").a("title", t("card.color")).on("click", |_| edit_field("color")).c(el("span.dot").style(format!("background:{cur}"))).c(el("span.cv").c(t("card.color")))
        });
    }
    for tag in arr(&d, "tags").iter().map(text) {
        let rest: Vec<Value> = arr(&d, "tags").iter().filter(|t2| text(t2) != tag).cloned().collect();
        out = out.c(el("span.chip.tg").a("title", &tag).style(crate::tags::style(&tag)).c(el("span.cv").c(&tag)).c((!ro).then(|| {
            el("button.x").a("aria-label", tf("tags.remove", &[("tag", &tag)])).on("click", move |_| save("tags", Value::Array(rest.clone()))).c("×")
        })));
    }
    if x.edit.as_deref() == Some("tags") {
        out = out.c(tags_editor(&d));
    } else if !ro {
        out = out.c(el("button.chip.ghost#add-tag").on("click", |_| edit_field("tags")).c(format!("+ {}", t("f.tags"))));
    }
    if let Some(k) = x.edit.as_deref().filter(|k| !CHIPS.contains(k) && !["color", "tags"].contains(k)) {
        out = out.c(editor(k));
    }
    if !ro {
        let opts: Vec<El> = MORE.iter().map(|k| el("option").a("value", *k).c(t(&format!("f.{k}")))).collect();
        out = out.c(el("label.chip.ghost").c(format!("+ {}", t("drawer.more"))).c(el("select").a("aria-label", t("drawer.more")).on("change", |e| {
            let v = target_value(&e);
            if let Some(k) = MORE.iter().find(|k| **k == v) {
                edit_field(k);
            }
        }).c(el("option").a("value", "").flag("selected", true).flag("hidden", true)).c(opts)));
    }
    out
}

/// Starts editing field `k` of the open card in the chip row and focuses its input.
fn edit_field(k: &'static str) {
    upd(|s| s.edit = Some(k.into()));
    render();
    if let Some(i) = crate::dom::qs(&format!("#drawer .chips [name=\"{k}\"]")) {
        focus(&i);
    }
}

/// Returns the input chip for field `k`: a select of the three priorities (high, medium, low; a priority of 3 or more shows as low) or none, a date for due, text filled with the current value otherwise; Enter (or a picked date or priority) saves a changed value, Escape or leaving it cancels.
fn editor(k: &str) -> El {
    let x = st();
    let cur = field(&x.d, k).clone();
    let key_s = k.to_string();
    let done: Rc<dyn Fn(String)> = {
        let (cur, k) = (cur.clone(), key_s.clone());
        Rc::new(move |v: String| {
            upd(|s| s.edit = None);
            let val = if v.is_empty() {
                Value::Null
            } else if k == "priority" {
                v.parse::<f64>().map(crate::val::num).unwrap_or(Value::Null)
            } else {
                Value::String(v)
            };
            let same = match (&cur, &val) {
                (Value::Number(a), Value::Number(b)) => a.as_f64() == b.as_f64(),
                (a, b) => a == b,
            };
            if same { render() } else { save(&k, val) }
        })
    };
    if k == "priority" {
        let now = n(&x.d, "priority").map(|p| if p >= 3.0 { 3.0 } else { p }).unwrap_or(0.0);
        let opts: Vec<El> = [(0.0, t("prio.none")), (1.0, t("prio.high")), (2.0, t("prio.medium")), (3.0, t("prio.low"))]
            .into_iter()
            .map(|(v, l)| el("option").a("value", if v == 0.0 { String::new() } else { num_text(v) }).flag("selected", v == now).c(l))
            .collect();
        let d0 = done.clone();
        return el("label.chip.edit").c(el("span").c(t("f.priority"))).c(el("select").a("name", "priority").a("aria-label", t("f.priority")).on("change", move |e| d0(target_value(&e))).c(opts));
    }
    let ty = match k { "due" => "date", _ => "text" };
    let d1 = done.clone();
    let mut input = el("input").a("name", k).a("value", text(&cur)).a("aria-label", t(&format!("f.{k}"))).a("type", ty)
        .on("keydown", move |e| match key(&e).as_str() {
            "Enter" => d1(target_value(&e).trim().to_string()),
            "Escape" => {
                e.stop_propagation();
                upd(|s| s.edit = None);
                render();
            }
            _ => {}
        });
    if k == "due" {
        let d2 = done.clone();
        input = input.on("change", move |e| d2(target_value(&e)));
    }
    let k2 = key_s.clone();
    input = input.on("blur", move |_| {
        let k3 = k2.clone();
        set_timeout(150, move || {
            let editing = STATE.with(|s| s.borrow().as_ref().is_some_and(|x| x.edit.as_deref() == Some(k3.as_str())));
            if editing {
                upd(|s| s.edit = None);
                render();
            }
        });
    });
    el("span.chip.edit").c(el("span").c(t(&format!("f.{k}")))).c(input)
}

/// Returns the tag field of the open card (see `tags::editor`): a picked tag is put on the card, or taken off when the card carries it, with the card's etag, and the field stays open for the next one; a new color goes to the board through the `tag_color` op of the card's write target; closing leaves edit mode while the card is open and still editing its tags.
fn tags_editor(d: &Value) -> El {
    let on: Vec<String> = arr(d, "tags").iter().map(text).collect();
    let list = on.clone();
    crate::tags::editor(
        &on,
        Rc::new(move |tag| {
            let next: Vec<Value> = if list.contains(&tag) { list.iter().filter(|x| **x != tag).cloned().map(Value::String).collect() } else { list.iter().cloned().chain([tag]).map(Value::String).collect() };
            save("tags", Value::Array(next));
        }),
        Rc::new(|tag, color| write_later(vec![json!({"op": "tag_color", "tag": tag, "color": color})])),
        Rc::new(|| {
            if STATE.with(|s| s.borrow().as_ref().is_some_and(|x| x.edit.as_deref() == Some("tags"))) {
                upd(|s| s.edit = None);
                render();
            }
        }),
    )
}

/// Writes field `k` of the open card with the card's etag.
fn save(k: &str, v: Value) {
    let mut changes = Map::new();
    changes.insert(k.into(), v);
    write_later(vec![json!({"op": "set", "changes": changes, "etag": s(&st().d, "etag")})]);
}

/// Returns the card color picker shown in place of the color chip: the six board swatches (the card's current colour ringed) and a "no colour" choice; a pick saves the colour (or clears it) and leaves edit mode, while Escape or moving focus out of the picker leaves it unchanged. `edit_field` focuses the picker on open through its `color` name.
fn color_editor(cur: &str) -> El {
    let swatches: Vec<El> = crate::board::SWATCHES
        .iter()
        .map(|c| {
            let on = cur.eq_ignore_ascii_case(c);
            let v = c.to_string();
            el("button.sw").cls(if on { "on" } else { "" }).a("aria-label", *c).a("aria-pressed", if on { "true" } else { "false" }).style(format!("background:{c}"))
                .on("click", move |_| {
                    upd(|s| s.edit = None);
                    save("color", Value::String(v.clone()));
                    render();
                })
        })
        .collect();
    let none = el("button.sw.none").a("aria-label", t("card.no_color")).a("title", t("card.no_color"))
        .on("click", |_| {
            upd(|s| s.edit = None);
            save("color", Value::Null);
            render();
        })
        .c("×");
    el("span.chip.edit.colors").a("tabindex", "-1").a("name", "color")
        .on("keydown", |e| {
            if key(&e) == "Escape" {
                e.stop_propagation();
                upd(|s| s.edit = None);
                render();
            }
        })
        .on("focusout", |_| {
            set_timeout(150, || {
                if STATE.with(|s| s.borrow().as_ref().is_some_and(|x| x.edit.as_deref() == Some("color"))) {
                    upd(|s| s.edit = None);
                    render();
                }
            });
        })
        .c(el("span").c(t("card.color"))).c(el("span.sws").c(swatches).c(none))
}

/// Returns whether `by` is the person (`human`, `user` or `user:…`) rather than an agent.
fn is_person(by: &str) -> bool {
    by == "human" || by == "user" || by.starts_with("user:")
}

/// Returns whether `by` is the person using this page (`human` or `user`) rather than someone named.
fn is_me(by: &str) -> bool {
    by == "human" || by == "user"
}

/// Returns the avatar of whoever wrote something: the person's own for the person, a person's with their name for `user:<name>`, else the agent's.
fn face(by: &str) -> El {
    if is_me(by) { avatar(None, None) } else if is_person(by) { avatar(None, Some(&who(by))) } else { avatar(Some(by), None) }
}

/// Returns the display name of a writer: "You" for the person, the name of `user:<name>`, else the agent's name without `agent:`.
fn who(by: &str) -> String {
    match by.strip_prefix("user:") {
        Some(name) => name.to_string(),
        None if is_me(by) => t("drawer.you"),
        None => by.strip_prefix("agent:").unwrap_or(by).to_string(),
    }
}

/// Returns the conversation items of the open card in time order, each with its time in milliseconds: one per message (with its answers) and one per history event other than the card's creation, the messages, answers and reactions themselves; the flag says whether it is a message.
fn timeline(d: &Value) -> Vec<(f64, bool, Value)> {
    let at = |v: &Value| {
        let t = parse_date(&s(v, "ts"));
        if t.is_nan() { 0.0 } else { t }
    };
    let mut out: Vec<(f64, bool, Value)> = arr(d, "messages").iter().map(|m| (at(m), true, m.clone())).collect();
    for e in arr(d, "events") {
        if !["create", "message", "reply", "react"].contains(&s(e, "kind").as_str()) {
            out.push((at(e), false, e.clone()));
        }
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out
}

/// Returns the day of a time in the page language, as "5 December".
fn day_of(ms: f64) -> String {
    let lang = crate::dom::doc().document_element().and_then(|e| e.get_attribute("lang")).unwrap_or_default();
    let locales = js_sys::Array::of1(&lang.into());
    let opts = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&opts, &"day".into(), &"numeric".into());
    let _ = js_sys::Reflect::set(&opts, &"month".into(), &"long".into());
    let f = js_sys::Intl::DateTimeFormat::new(&locales, &opts).format();
    f.call1(&wasm_bindgen::JsValue::NULL, &js_sys::Date::new(&ms.into())).ok().and_then(|v| v.as_string()).unwrap_or_default()
}

/// Renders the Conversation tab, which opens at the top: the description as the first post, then messages and history in time order with a line per day (the newest 40 items, "Show N earlier" for the rest), a "Jump to the end" pill with the count of items new since the card was opened while the end is out of view, and the message box with the quoted text, if any.
fn conversation() -> Element {
    let x = st();
    let items = timeline(&x.d);
    let total = items.len();
    if x.seen.is_none() {
        upd(|s| s.seen = Some(total));
    }
    let seen = x.seen.unwrap_or(total);
    let shown: &[(f64, bool, Value)] = if x.all { &items } else { &items[total.saturating_sub(SHOWN)..] };
    let req = if x.o.readonly { None } else { open_request(&x) };
    let mut list: Vec<El> = Vec::new();
    let mut day = String::new();
    let versions: Vec<&Value> = arr(&x.d, "events").iter().filter(|e| s(e, "kind") == "text").collect();
    for (at, is_msg, v) in shown {
        let dd = day_of(*at);
        if dd != day {
            day = dd.clone();
            list.push(el("div.day").c(dd));
        }
        list.push(if *is_msg {
            bubble(v, req.as_ref(), &x)
        } else if s(v, "kind") == "text" {
            let n = versions.iter().position(|e| s(e, "ts") == s(v, "ts") && s(e, "md") == s(v, "md")).unwrap_or(0);
            let from = if n == 0 { arr(&x.d, "events").iter().find(|e| s(e, "kind") == "create") } else { versions.get(n - 1).copied() };
            version(v, n + 1, from, x.o.readonly)
        } else {
            line(v)
        });
    }
    let fresh = total as i64 - seen as i64;
    let db = el("div.db.conv").a("role", "tabpanel").e();
    let db2 = db.clone();
    let jump = el("button.jump").on("click", move |_| db2.set_scroll_top(db2.scroll_height())).c("↓ ").c(t("drawer.jump")).c((fresh > 0).then(|| el("span").c(format!(" · {}", tf("drawer.new", &[("n", &fresh)]))))).e();
    let (db3, j2) = (db.clone(), jump.clone());
    listen(&db, "scroll", false, move |_| {
        let end = db3.scroll_height() - db3.scroll_top() - db3.client_height() < 60;
        let _ = j2.class_list().toggle_with_force("on", !end);
        if end {
            upd(|s| s.seen = Some(total));
        }
    });
    let more = (total > shown.len()).then(|| el("button.more").on("click", |_| {
        upd(|s| s.all = true);
        render();
    }).c(tf("drawer.older", &[("n", &(total - shown.len()))])));
    let parts: Vec<Kid> = vec![opening(&x).into(), more.into(), list.into(), jump.into(), (!x.o.readonly).then(composer).into()];
    crate::dom::add(&db, Kid::List(parts));
    let db4 = db.clone();
    next_frame(move || {
        if let Ok(e) = web_sys::Event::new("scroll") {
            let _ = db4.dispatch_event(&e);
        }
    });
    db
}

/// Returns the first post of the conversation: who created the card and when, the Description mark, the card text (cut to a few lines with "See all" when longer), its checklist with progress and its subtask tree (each row indented by depth, ▾ on a row with subtasks under it, a progress bar and percentage; the head counts done subtasks and shows the card's progress) ending in "+ Add subcard" on a writable card of its own board; a card with none of the first two says it has no description.
fn opening(x: &St) -> El {
    let d = x.d.clone();
    let created = arr(&d, "events").iter().find(|e| s(e, "kind") == "create").cloned();
    let md = s(&d, "md");
    let items = checklist(&md);
    let txt = render_md(&md, true);
    let has_text = txt.child_element_count() > 0;
    let body = el("div.optext").cls(if x.full { "full" } else { "" }).c(txt).e();
    let more = el("button.see").on("click", |_| {
        upd(|s| s.full = !s.full);
        render();
    }).c(if x.full { t("drawer.see_less") } else { t("drawer.see_all") }).e();
    if !x.full {
        let (b, m) = (body.clone(), more.clone());
        next_frame(move || {
            if b.scroll_height() <= b.client_height() + 2 {
                m.remove();
            }
        });
    }
    let done = items.iter().filter(|i| i.0).count();
    let etag = s(&d, "etag");
    let ro = x.o.readonly;
    let checks: Vec<El> = items
        .iter()
        .enumerate()
        .map(|(i, (ok, label))| {
            let (ok, et) = (*ok, etag.clone());
            el("li").cls(if ok { "d" } else { "" }).c(el("button").a("role", "checkbox").a("aria-checked", if ok { "true" } else { "false" }).flag("disabled", ro)
                .on("click", move |_| write_later(vec![json!({"op": "check", "item": i + 1, "done": !ok, "etag": et})]))
                .c(el("span.bx").cls(if ok { "on" } else { "" })).c(el("span").c(label)))
        })
        .collect();
    let subs = arr(&d, "subtasks");
    let base = format!("#/b/{}/c/", enc(&target(&x.board, &d).0));
    let mut sub_items: Vec<El> = subs
        .iter()
        .enumerate()
        .map(|(i, st)| {
            let depth = n(st, "depth").unwrap_or(0.0);
            let opens = subs.get(i + 1).is_some_and(|nx| n(nx, "depth").unwrap_or(0.0) > depth);
            let pct = if s(st, "column") == "done" { 100.0 } else { n(st, "progress").unwrap_or(0.0) };
            el("li").cls(if s(st, "column") == "done" { "d" } else { "" })
                .c(el("span.ind").a("style", format!("width:{}px", depth * 18.0)))
                .c(el("span.tw").c(if opens { "▾" } else { "" }))
                .c(el("a").a("href", format!("{base}{}", enc(&s(st, "id")))).a("title", col_name(&s(st, "column")))
                    .c(el("span.num").c(format!("#{}", s(st, "id")))).c(" ").c(s(st, "title")))
                .c(el("span.bar").c(el("i").a("style", format!("width:{}%", num_text(pct)))))
                .c(el("span.pc").c(format!("{}%", num_text(pct))))
        })
        .collect();
    let can_add = !ro && !has(&d, "source_board");
    if can_add && x.adding {
        sub_items.push(el("li.add").c(el("span.tw").c("+")).c(el("input").a("name", "subcard").a("aria-label", t("drawer.add_subcard")).a("placeholder", t("drawer.add_subcard"))
            .on("keydown", |e| match key(&e).as_str() {
                "Enter" => add_subcard(target_value(&e).trim().to_string()),
                "Escape" => {
                    e.stop_propagation();
                    upd(|s| s.adding = false);
                    render();
                }
                _ => {}
            })));
    } else if can_add {
        sub_items.push(el("li.add").c(el("button").on("click", |_| {
            upd(|s| s.adding = true);
            render();
            if let Some(i) = crate::dom::qs("#drawer [name=\"subcard\"]") {
                focus(&i);
            }
        }).c(el("span.tw").c("+")).c(t("drawer.add_subcard"))));
    }
    let children_done = subs.iter().filter(|k| s(k, "column") == "done").count();
    let sub_head = format!("{} · {}%", tf("drawer.of", &[("done", &children_done), ("total", &subs.len())]), n(&d, "progress").map(num_text).unwrap_or_else(|| "0".into()));
    let edited = arr(&d, "events").iter().rev().find(|e| s(e, "kind") == "text").map(|e| el("span.edited").c(tf("drawer.edited", &[("who", &who(&s(e, "by"))), ("when", &ago(&s(e, "ts")))])));
    let pen = (!ro && !x.writing).then(|| el("button.pen#edit-text").on("click", |_| {
        upd(|s| s.writing = true);
        render();
        if let Some(a) = by_id("text-box") {
            let _ = a.focus();
        }
    }).c(crate::dom::icon("pen")).c(t("drawer.edit_text")));
    let meta = match &created {
        Some(c) => el("div.m").c(face(&s(c, "by"))).c(el("b").c(who(&s(c, "by")))).c(tf("drawer.created", &[("when", &ago(&s(c, "ts")))])),
        None => el("div.m"),
    }
    .c(el("span.pin").c(t("drawer.description")))
    .c(edited)
    .c(pen);
    let text_part: Kid = if x.writing && !ro {
        text_box(&md, &etag).into()
    } else if has_text {
        Kid::List(vec![body.into(), more.into()])
    } else if items.is_empty() {
        el("p.muted").c(t("drawer.no_description")).into()
    } else {
        Kid::Skip
    };
    el("div.op").c(meta).c(text_part)
        .c((!items.is_empty()).then(|| el("div.opcl").c(el("div.sh").c(t("f.checklist")).c(el("span").c(tf("drawer.of", &[("done", &done), ("total", &items.len())])))).c(el("ul.cl").c(checks))))
        .c(relations(x))
        .c((!subs.is_empty() || can_add).then(|| el("div.opcl.subs").c(el("div.sh").c(t("f.subtasks")).c((!subs.is_empty()).then(|| el("span").c(sub_head)))).c(el("ul.tree").c(sub_items))))
}

/// Returns the description editor: a text area with the card text, Cancel and Save; Save replaces the text (op `text`, with the card's etag) and closes the editor.
fn text_box(md: &str, etag: &str) -> El {
    let area: HtmlTextAreaElement = el("textarea#text-box").a("aria-label", t("drawer.edit_text")).e().unchecked_into();
    area.set_value(md);
    let (a2, et) = (area.clone(), etag.to_string());
    el("div.qa").c(Element::from(area)).c(el("div.acts")
        .c(el("button.btn.g").on("click", |_| {
            upd(|s| s.writing = false);
            render();
        }).c(t("drawer.cancel")))
        .c(el("button.btn#save-text").on("click", move |_| {
            let (md, et) = (a2.value(), et.clone());
            spawn(async move {
                if write(vec![json!({"op": "text", "md": md, "etag": et})]).await {
                    upd(|s| s.writing = false);
                    render();
                }
            });
        }).c(t("drawer.save"))))
}

/// Returns the Links section of the first post, in the look of the checklist: its count and "+ Link" (which opens a card search under it, see `link_search`), then the cards this one links to (→, with × to remove the link) and the cards that link to it (←), each as `#id title` opening that card, with its board and column; a card the person may not see shows only "Card you cannot open", a removed one says it is gone. Nothing on a read-only card without links.
fn relations(x: &St) -> Option<El> {
    let ro = x.o.readonly;
    let list = arr(&x.d, "related_cards");
    if list.is_empty() && ro {
        return None;
    }
    let rows: Vec<El> = list
        .iter()
        .map(|r| {
            let out = s(r, "dir") == "out";
            let rf = s(r, "ref");
            let body: Kid = if has(r, "hidden") {
                el("span.muted").c(t("drawer.link_hidden")).into()
            } else if has(r, "missing") {
                el("span.muted").c(tf("drawer.link_missing", &[("ref", &rf)])).into()
            } else {
                let col = s(r, "column");
                let col = if crate::board::COLUMNS.contains(&col.as_str()) { t(&format!("col.{col}")) } else { col };
                Kid::List(vec![
                    el("a").a("href", format!("#/b/{}/c/{}", enc(&s(r, "board")), enc(&s(r, "id")))).c(format!("#{} {}", s(r, "id"), s(r, "title"))).into(),
                    el("span.q").c(format!("{} · {col}", s(r, "board_title"))).into(),
                ])
            };
            let rm = (out && !ro).then(|| el("button.x").a("aria-label", t("drawer.unlink")).a("title", t("drawer.unlink")).on("click", move |_| write_later(vec![json!({"op": "unrelate", "to": rf})]))
                .c(crate::dom::icon("x")));
            el("li").c(el("span.d").c(if out { "→" } else { "←" })).c(el("span.ri").cls(if out { "out" } else { "in" }).c(crate::dom::icon("ref"))).c(body).c(rm)
        })
        .collect();
    let add = (!ro).then(|| el("button.lk#link-add").on("click", |_| {
        upd(|s| s.linking = !s.linking);
        render();
        if let Some(i) = by_id("link-q") {
            let _ = i.focus();
        }
    }).c(format!("+ {}", t("drawer.link_add"))));
    let count = (!list.is_empty()).then(|| format!("{} · ", list.len()));
    Some(el("div.opcl.vin").c(el("div.sh").c(t("drawer.links")).c(el("span").c(count).c(add))).c((x.linking && !ro).then(|| link_search(x))).c(el("ul").c(rows)))
}

/// Returns the card search of Links: a field whose text searches cards across boards (the query language of search) and a dropdown under it with up to 8 of them, leaving out the open card and the cards it already links to; a pick links the open card to it and closes the search, Enter picks the first, Escape or leaving the field closes it.
fn link_search(x: &St) -> El {
    let (b, c) = target(&x.board, &x.d);
    let skip: Vec<String> = arr(&x.d, "related_cards").iter().filter(|r| s(r, "dir") == "out").map(|r| s(r, "ref")).chain([format!("{b}:{c}")]).collect();
    let res = el("div.menu.vres").a("role", "listbox").e();
    let close = || {
        upd(|s| s.linking = false);
        render();
    };
    let pick = |to: String| {
        upd(|s| s.linking = false);
        write_later(vec![json!({"op": "relate", "to": to})]);
    };
    let r2 = res.clone();
    let input = el("input#link-q").a("aria-label", t("drawer.link_search")).a("placeholder", t("drawer.link_search")).a("autocomplete", "off")
        .on("input", move |e| {
            let (q, res, skip) = (target_value(&e).trim().to_string(), r2.clone(), skip.clone());
            let inp = e.target().and_then(|t| t.dyn_into::<HtmlInputElement>().ok());
            spawn(async move {
                let found = if q.is_empty() { Vec::new() } else { crate::api::search(&q).await.unwrap_or_default() };
                if inp.is_some_and(|f| f.value().trim() != q) {
                    return;
                }
                let rows: Vec<El> = found
                    .iter()
                    .map(|f| (s(f, "board"), field(&f, "card").clone()))
                    .filter(|(b, cd)| !skip.contains(&format!("{b}:{}", s(cd, "id"))))
                    .take(8)
                    .map(|(b, cd)| {
                        let to = format!("{b}:{}", s(&cd, "id"));
                        el("button.mi").a("role", "option").data("ref", &to).on("mousedown", |e| e.prevent_default()).on("click", move |_| pick(to.clone()))
                            .c(el("span.mi-l").c(format!("#{} {}", s(&cd, "id"), s(&cd, "title")))).c(el("span.mi-k").c(b))
                    })
                    .collect();
                res.replace_children_with_node_0();
                let empty = rows.is_empty() && !q.is_empty();
                crate::dom::add(&res, Kid::List(vec![rows.into(), empty.then(|| el("div.mh").c(t("drawer.link_none"))).into()]));
            });
        })
        .on("keydown", move |e| match key(&e).as_str() {
            "Escape" => {
                e.stop_propagation();
                close();
            }
            "Enter" => {
                if let Some(first) = crate::dom::qs("#drawer .vres button") {
                    pick(first.get_attribute("data-ref").unwrap_or_default());
                }
            }
            _ => {}
        })
        .on("blur", |_| {
            set_timeout(150, || {
                if STATE.with(|s| s.borrow().as_ref().is_some_and(|x| x.linking)) {
                    upd(|s| s.linking = false);
                    render();
                }
            });
        });
    el("div.vpick").c(input).c(El(res))
}

/// Returns a description edit as two items: the version it replaced (number `n`, with who wrote it and when, from `from`: the edit before it or the card's creation), whose right click offers Set as description (writes that text back as a new edit) and Copy text, both also on hover; then who edited and when, with the lines it took out and the lines it added.
fn version(e: &Value, n: usize, from: Option<&Value>, ro: bool) -> El {
    let was = s(e, "was");
    let set: Rc<dyn Fn()> = {
        let was = was.clone();
        Rc::new(move || write_later(vec![json!({"op": "text", "md": was, "etag": s(&st().d, "etag")})]))
    };
    let copy: Rc<dyn Fn()> = {
        let was = was.clone();
        Rc::new(move || {
            let clip = prop(&crate::dom::window().navigator(), "clipboard");
            if !clip.is_undefined() {
                crate::dom::call(&clip, "writeText", &[was.as_str().into()]);
            }
            toast(&t("welcome.copied"));
        })
    };
    let mut actions = vec![("copy", t("drawer.copy_text"), copy)];
    if !ro {
        actions.insert(0, ("type", t("drawer.set_text"), set));
    }
    let tools = el("span.tools").c(actions.iter().map(|(_, label, f)| {
        let f = f.clone();
        el("button.q").a("title", label.clone()).on("click", move |_| f()).c(label.clone())
    }).collect::<Vec<_>>());
    let menu: Vec<(&'static str, String, Rc<dyn Fn()>)> = actions.clone();
    let old = el("div.vold").c(render_md(&was, true)).on("contextmenu", move |ev| {
        let items = menu.iter().map(|(ic, label, f)| {
            let f = f.clone();
            crate::menu::icon_act(ic, label.clone(), move || f())
        }).collect();
        crate::menu::open(&ev, items);
    });
    let by0 = from.map(|f| s(f, "by")).unwrap_or_default();
    let when0 = from.map(|f| ago(&s(f, "ts"))).unwrap_or_default();
    let head = el("div.m").c(el("b").c(who(&by0))).c(format!(" · {when0} · {}", tf("drawer.version", &[("n", &n)]))).c(tools);
    let by = s(e, "by");
    let edit = el("div.m").c(el("b").c(who(&by))).c(format!(" {} · {}", t("ev.text"), ago(&s(e, "ts")))).c(crate::session::back_button(e, &by));
    el("div.ver")
        .c(el("div.vr").c(face(&by0)).c(el("div").c(head).c(old)))
        .c(el("div.vr").c(face(&by)).c(el("div").c(edit).c(text_diff(&was, &s(e, "md")))))
}

/// Returns the lines of `was` that `now` no longer has (struck out) followed by the lines `now` added, blank lines left out and each shown without its heading, list or quote mark.
fn text_diff(was: &str, now: &str) -> El {
    let lines = |t: &str| t.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect::<Vec<_>>();
    let (a, b) = (lines(was), lines(now));
    let shown = |l: &str| l.trim_start_matches(['#', '-', '*', '>']).trim().to_string();
    let gone = a.iter().filter(|l| !b.contains(l)).map(|l| el("div.del").c(el("b").c("−")).c(el("s").c(shown(l))));
    let new = b.iter().filter(|l| !a.contains(l)).map(|l| el("div.add").c(el("b").c("+")).c(shown(l)));
    el("div.vdiff").c(gone.chain(new).collect::<Vec<_>>())
}

/// Creates a subcard of the open card titled `title`, for the person who creates it, with the next free numeric id of the board shown (an empty title only closes the box) and closes the box.
fn add_subcard(title: String) {
    upd(|s| s.adding = false);
    if title.is_empty() {
        return render();
    }
    let x = st();
    let next = crate::data().map(|b| arr(&b, "cards").iter().filter_map(|c| s(c, "id").parse::<i64>().ok()).max().unwrap_or(0).max(0) + 1).unwrap_or(1);
    let parent = target(&x.board, &x.d).1;
    write_later(vec![json!({"op": "add", "card": next.to_string(), "title": title, "fields": {"parent": parent, "assignee": "user"}})]);
}

/// Returns the open request to the person, if any and not set aside with "Not now" in this browser session.
fn open_request(x: &St) -> Option<Value> {
    let (b, c) = target(&x.board, &x.d);
    arr(&x.d, "messages").iter().find(|m| s(m, "to") == "user" && !has(m, "reply") && session_get(&format!("notnow:{b}:{c}:{}", s(m, "n"))).is_none()).cloned()
}

/// Returns a message: its writer's avatar and a bubble with the time, the "back to the session" button when an agent session wrote it (see `session::back_button`), a mark when it asks the person something, its text as markdown and its reactions (see `reactions`), then its thread under the bubble (see `thread`). Reply, Quote and Delete show on hover and in the menu a right click opens on the message; Reply opens the thread with a box at its end (on the open request `req`, the answer box that answers it), Delete asks first, then removes the message with its thread.
fn bubble(m: &Value, req: Option<&Value>, x: &St) -> El {
    let asks = s(m, "to") == "user" && !has(m, "reply");
    let mn = s(m, "n");
    let is_req = req.is_some_and(|r| s(r, "n") == mn);
    let ro = x.o.readonly;
    let by = s(m, "by");
    let reply: Rc<dyn Fn()> = {
        let n = mn.clone();
        Rc::new(move || start_reply(&n, is_req))
    };
    let quote_it: Rc<dyn Fn()> = {
        let m = m.clone();
        Rc::new(move || quote(&m))
    };
    let delete: Rc<dyn Fn()> = {
        let n = mn.clone();
        Rc::new(move || unsay(n.clone()))
    };
    let actions = vec![(t("drawer.reply_thread"), reply.clone()), (t("drawer.quote"), quote_it), (t("drawer.delete"), delete)];
    let tools = (!ro).then(|| {
        el("span.tools").c(actions.iter().zip(["button.rq", "button.q", "button.q.del"]).map(|((label, f), tag)| {
            let f = f.clone();
            el(tag).a("title", label.clone()).on("click", move |_| f()).c(label.clone())
        }).collect::<Vec<_>>())
    });
    let classes = format!("{} {}", if is_me(&by) { "me" } else { "" }, if asks { "ask" } else { "" });
    let open_box = if is_req {
        Some(answer_box(req.cloned().unwrap_or_default()))
    } else if !ro && x.replying.as_deref() == Some(mn.as_str()) {
        Some(reply_box(m))
    } else {
        None
    };
    let mut msg = el("div.msg").cls(classes).data("n", &mn).c(face(&by))
        .c(el("div.bub")
            .c(el("div.m").c(el("b").c(who(&by))).c(format!(" · {}", ago(&s(m, "ts")))).c(crate::session::back_button(m, &by)).c(asks.then(|| el("span.tag").c(t("drawer.asks_you")))).c(tools))
            .c(render_md(&s(m, "text"), false))
            .c(reactions(m, &mn, false, ro, reply.clone())));
    if !ro {
        msg = msg.on("contextmenu", move |e| {
            let items = actions.iter().map(|(label, f)| {
                let f = f.clone();
                crate::menu::act(label.clone(), move || f())
            }).collect();
            crate::menu::open(&e, items);
        });
    }
    el("div.mw").c(msg).c(thread(m, x, open_box, reply))
}

/// Starts a reply to message `n`: on the open request it focuses the answer box under it; otherwise it opens the message's thread with a reply box at its end and focuses the box.
fn start_reply(n: &str, is_req: bool) {
    if !is_req {
        let n = n.to_string();
        upd(|s| {
            s.replying = Some(n.clone());
            s.threads.insert(n.clone());
        });
        render();
    }
    if let Some(b) = by_id(if is_req { "answer" } else { "reply-box" }) {
        b.scroll_into_view_with_bool(false);
        let _ = b.focus();
    }
}

/// Asks whether to delete message `n` and, on yes, removes it with its thread.
fn unsay(n: String) {
    spawn(async move {
        if confirm_dialog(&t("drawer.delete"), &t("drawer.delete_confirm"), &t("drawer.delete")).await {
            let num: Value = serde_json::from_str(&n).unwrap_or(Value::String(n.clone()));
            write(vec![json!({"op": "unsay", "n": num})]).await;
        }
    });
}

/// Returns the thread under message `m`, with `open_box` (a reply or answer box) at its end: every answer in order with its writer's avatar, time, "back to the session" button when an agent session wrote it, and markdown text. A thread of more than two answers with no box open starts folded as one line with the avatars of who answered, "N replies" and the time of the last one, and opens on click (it stays open while the card is open). Returns nothing when there are no answers and no box.
fn thread(m: &Value, x: &St, open_box: Option<El>, reply: Rc<dyn Fn()>) -> Option<El> {
    let list: Vec<Value> = if has(m, "replies") { arr(m, "replies").to_vec() } else if has(m, "reply") { vec![field(m, "reply").clone()] } else { Vec::new() };
    if list.is_empty() && open_box.is_none() {
        return None;
    }
    let mn = s(m, "n");
    if list.len() > 2 && open_box.is_none() && !x.threads.contains(&mn) {
        let mut people: Vec<String> = Vec::new();
        for r in &list {
            let b = s(r, "by");
            if !people.contains(&b) {
                people.push(b);
            }
        }
        people.truncate(3);
        let last = list.last().map(|r| s(r, "ts")).unwrap_or_default();
        return Some(el("button.tlink").on("click", move |_| {
            upd(|s| {
                s.threads.insert(mn.clone());
            });
            render();
        })
        .c(el("span.avs").c(people.iter().map(|p| face(p)).collect::<Vec<_>>()))
        .c(tf("drawer.replies", &[("n", &list.len())]))
        .c(el("span").c(format!(" · {}", tf("drawer.last", &[("when", &ago(&last))])))));
    }
    let ro = x.o.readonly;
    Some(el("div.thr").c(list.iter().map(|r| {
        let by = s(r, "by");
        el("div.rep").c(face(&by)).c(el("div").c(el("div.m").c(el("b").c(who(&by))).c(format!(" · {}", ago(&s(r, "ts")))).c(crate::session::back_button(r, &by))).c(render_md(&s(r, "text"), false)).c(reactions(r, &mn, true, ro, reply.clone())))
    }).collect::<Vec<_>>()).c(open_box))
}

/// Returns the reactions row of message `n` held in `v`, or of its answer `v` when `answer` (named by its writer and time, see `Board::react`): one chip per emoji with its count (marked when the person is among who reacted, whose names show on hover) that turns the person's reaction on or off, a button that opens the emoji row (see `compose::emoji_menu`) to add one, and Reply, which runs `reply`. Read-only shows the chips only, and nothing when there are none.
fn reactions(v: &Value, n: &str, answer: bool, ro: bool, reply: Rc<dyn Fn()>) -> Option<El> {
    let list = arr(v, "reactions");
    if ro && list.is_empty() {
        return None;
    }
    let react: Rc<dyn Fn(String)> = {
        let n = n.to_string();
        let (rb, rt) = if answer { (Some(s(v, "by")), Some(s(v, "ts"))) } else { (None, None) };
        Rc::new(move |emoji| {
            let num: Value = serde_json::from_str(&n).unwrap_or(Value::String(n.clone()));
            write_later(vec![json!({"op": "react", "n": num, "reply_by": rb, "reply_ts": rt, "emoji": emoji})]);
        })
    };
    let chips: Vec<El> = list.iter().map(|x| {
        let emoji = s(x, "emoji");
        let by = arr(x, "by");
        let mine = by.iter().any(|b| is_me(&text(b)));
        let names: Vec<String> = by.iter().map(|b| who(&text(b))).collect();
        let (react, e2) = (react.clone(), emoji.clone());
        el("button.rxe").cls(if mine { "me" } else { "" }).a("aria-pressed", if mine { "true" } else { "false" }).a("title", names.join(", ")).flag("disabled", ro)
            .on("click", move |_| react(e2.clone()))
            .c(format!("{emoji} {}", by.len()))
    }).collect();
    let add = (!ro).then(|| {
        el("button.rxa").a("aria-label", t("react.add")).a("title", t("react.add"))
            .on("click", move |e| {
                e.stop_propagation();
                let react = react.clone();
                if let Some(b) = e.current_target().and_then(|t| t.dyn_into::<Element>().ok()) {
                    crate::compose::emoji_menu(&b, Rc::new(move |em| react(em.to_string())));
                }
            })
            .c(crate::dom::icon("smile"))
    });
    let respond = (!ro).then(|| el("button.rxr").on("click", move |_| reply()).c(crate::dom::icon("reply")).c(t("drawer.reply")));
    Some(el("div.rx").c(chips).c(add).c(respond))
}

/// Returns the reply box of message `m`: a text area that offers mentions (see `compose::wire_mentions`), Cancel and Reply; Reply adds the text to the message's thread (an empty text only shows a notice).
fn reply_box(m: &Value) -> El {
    let area: HtmlTextAreaElement = el("textarea#reply-box").a("aria-label", t("drawer.reply")).a("placeholder", tf("drawer.reply_hint", &[("who", &who(&s(m, "by")))])).e().unchecked_into();
    crate::compose::wire_mentions(&area, Rc::new(mentionable));
    let (a2, n) = (area.clone(), s(m, "n"));
    let send = move |_| {
        let txt = a2.value().trim().to_string();
        if txt.is_empty() {
            return toast(&t("req.empty"));
        }
        let n = n.clone();
        upd(|s| {
            s.replying = None;
            s.threads.insert(n.clone());
        });
        spawn(async move {
            let num: Value = serde_json::from_str(&n).unwrap_or(Value::String(n.clone()));
            if !write(vec![json!({"op": "reply", "n": num, "text": txt})]).await {
                upd(|s| s.replying = Some(n));
            }
        });
    };
    el("div.qa").c(Element::from(area)).c(el("div.acts")
        .c(el("button.btn.g").on("click", |_| {
            upd(|s| s.replying = None);
            render();
        }).c(t("drawer.cancel")))
        .c(el("button.btn#send-reply").on("click", send).c(t("drawer.reply"))))
}

/// Returns a history event as one short line: the writer's avatar, what changed, the "back to the session" button when an agent session wrote it (see `session::back_button`), and the time.
fn line(e: &Value) -> El {
    let by = s(e, "by");
    el("div.ev").c(face(&by)).c(el("span").c(el("b").c(who(&by))).c(" ").c(describe(e))).c(crate::session::back_button(e, &by)).c(el("time").a("datetime", s(e, "ts")).a("title", s(e, "ts")).c(ago(&s(e, "ts"))))
}

/// Sets the quote of the message box to the first 200 characters of message `m` (whitespace runs as one space) and focuses the box.
fn quote(m: &Value) {
    let mut flat = String::new();
    for ch in s(m, "text").chars() {
        if ch.is_whitespace() {
            if !flat.ends_with(' ') {
                flat.push(' ');
            }
        } else {
            flat.push(ch);
        }
    }
    let cut: String = flat.chars().take(200).collect();
    upd(|x| x.quote = Some((who(&s(m, "by")), cut)));
    render();
    if let Some(c) = by_id("compose") {
        let _ = c.focus();
    }
}

/// Returns the message box to the agents: the quote being answered (removable), the formatting bar (see `compose::toolbar`; its image button uploads a picture to the card and puts it in the text), a text area that offers mentions (see `compose::wire_mentions`) and Send; the message starts with the quote as a markdown quote (an empty text only shows a notice), and the box empties once the message is sent.
fn composer() -> El {
    let x = st();
    let area: HtmlTextAreaElement = el("textarea#compose").a("aria-label", t("ask.title")).a("placeholder", t("ask.placeholder")).data("card", format!("{}/{}", x.board, x.card)).e().unchecked_into();
    crate::compose::wire_mentions(&area, Rc::new(mentionable));
    let a2 = area.clone();
    let send = move |_| {
        let txt = a2.value().trim().to_string();
        if txt.is_empty() {
            return toast(&t("ask.empty"));
        }
        let q = st().quote;
        let a3 = a2.clone();
        a3.set_value("");
        spawn(async move {
            let body = match &q {
                Some((by, qt)) => format!("> **{by}**: {qt}\n\n{txt}"),
                None => txt.clone(),
            };
            if write(vec![json!({"op": "message", "text": body})]).await {
                upd(|s| s.quote = None);
                toast(&t("toast.sent"));
            } else {
                a3.set_value(&txt);
            }
        });
    };
    let a4 = area.clone();
    let pick: HtmlInputElement = el("input").a("type", "file").a("accept", "image/*").flag("hidden", true)
        .on("change", move |e| {
            let Some(f) = files_of(&prop(&e.target().map(wasm_bindgen::JsValue::from).unwrap_or_default(), "files")).into_iter().next() else { return };
            let a = a4.clone();
            spawn(async move {
                let x = st();
                let (b, c) = target(&x.board, &x.d);
                match upload(&b, &c, f.unchecked_ref::<Blob>()).await {
                    Ok(r) => {
                        let name = s(&r, "name");
                        crate::compose::insert(&a, &format!("![{name}](/api/b/{}/cards/{}/files/{})", enc(&b), enc(&c), enc(&name)));
                    }
                    Err(e) => toast(&tf("toast.fail", &[("err", &e.msg())])),
                }
            });
        })
        .e()
        .unchecked_into();
    let p2 = pick.clone();
    let bar = crate::compose::toolbar(&area, Rc::new(move || p2.click()));
    let quote_el = x.quote.as_ref().map(|(by, qt)| {
        el("div.quote").c(el("blockquote").c(el("b").c(by)).c(format!(": {qt}")))
            .c(el("button.ib").a("aria-label", t("drawer.unquote")).a("title", t("drawer.unquote")).on("click", |_| {
                upd(|s| s.quote = None);
                render();
            }).c(crate::dom::icon("x")))
    });
    el("div.compose").c(quote_el).c(bar).c(Element::from(area)).c(Element::from(pick)).c(el("div.acts").c(el("button.btn").on("click", send).c(t("ask.send"))))
}

/// Returns who and what a message can mention: the people (`user:<name>`) and agents that wrote on the open card or hold, or are named on, a card of the board shown, and the boards of the home that are not archived.
fn mentionable() -> Vec<crate::compose::Who> {
    use crate::compose::Who;
    let x = st();
    let mut names: Vec<String> = Vec::new();
    for m in arr(&x.d, "messages") {
        names.push(s(m, "by"));
        names.extend(arr(m, "replies").iter().map(|r| s(r, "by")));
    }
    names.extend(arr(&x.d, "events").iter().map(|e| s(e, "by")));
    if let Some(b) = crate::data() {
        for c in arr(&b, "cards") {
            names.push(s(c, "assignee"));
            names.push(s(field(c, "claimed_by"), "agent"));
        }
    }
    let mut out: Vec<Who> = Vec::new();
    for n in names {
        let (kind, id) = match n.strip_prefix("user:") {
            Some(p) => ("user", p.to_string()),
            None if is_me(&n) || ["", "agent", "sync"].contains(&n.as_str()) => continue,
            None => ("agent", n.strip_prefix("agent:").unwrap_or(&n).to_string()),
        };
        if !id.is_empty() && !out.iter().any(|w| w.kind == kind && w.id == id) {
            out.push(Who { kind, label: id.clone(), id });
        }
    }
    for r in crate::rows() {
        if s(&r, "kind") != "user" && !has(&r, "archived") && !has(&r, "error") {
            let label = if has(&r, "title") { s(&r, "title") } else { s(&r, "id") };
            out.push(Who { kind: "board", id: s(&r, "id"), label });
        }
    }
    out
}

/// Returns the files of a `FileList`-like value (an input's `files` or a transfer's `files`).
fn files_of(list: &wasm_bindgen::JsValue) -> Vec<File> {
    js_sys::Array::from(list).iter().filter_map(|f| f.dyn_into::<File>().ok()).collect()
}

/// Returns the answer box of a request: a text area that also takes pasted or dropped files, a file picker, "Not now" and "Send answer"; files upload first and the answer lists their names (an answer with neither text nor files only shows a notice).
fn answer_box(req: Value) -> El {
    let files: Rc<RefCell<Vec<File>>> = Rc::default();
    let names = el("span.files-in").e();
    let add_files: Rc<dyn Fn(Vec<File>)> = {
        let (files, names) = (files.clone(), names.clone());
        Rc::new(move |fl: Vec<File>| {
            files.borrow_mut().extend(fl);
            let list: Vec<String> = files.borrow().iter().map(|f| if f.name().is_empty() { t("reply.pasted") } else { f.name() }).collect();
            names.set_text_content(Some(&if list.is_empty() { String::new() } else { tf("reply.attached", &[("names", &list.join(", "))]) }));
        })
    };
    let af = add_files.clone();
    let area: HtmlTextAreaElement = el("textarea#answer").a("aria-label", t("req.placeholder")).a("placeholder", tf("drawer.answer_hint", &[("agent", &who(&s(&req, "by")))]))
        .on("paste", move |e| {
            let fl = files_of(&prop(&prop(&e, "clipboardData"), "files"));
            if !fl.is_empty() {
                e.prevent_default();
                af(fl);
            }
        })
        .e()
        .unchecked_into();
    let af2 = add_files.clone();
    let pick: HtmlInputElement = el("input").a("type", "file").flag("multiple", true).flag("hidden", true)
        .on("change", move |e| af2(files_of(&prop(&e.target().map(wasm_bindgen::JsValue::from).unwrap_or_default(), "files"))))
        .e()
        .unchecked_into();
    let (a2, f2, rq) = (area.clone(), files.clone(), req.clone());
    let send = move |_| {
        let (txt, fl, rq) = (a2.value().trim().to_string(), f2.borrow().clone(), rq.clone());
        if txt.is_empty() && fl.is_empty() {
            return toast(&t("req.empty"));
        }
        spawn(async move {
            let x = st();
            let (b, c) = target(&x.board, &x.d);
            let mut up = Vec::new();
            for f in &fl {
                match upload(&b, &c, f.unchecked_ref::<Blob>()).await {
                    Ok(r) => up.push(s(&r, "name")),
                    Err(e) => return toast(&tf("toast.fail", &[("err", &e.msg())])),
                }
            }
            let mut body = txt;
            if !up.is_empty() {
                let sep = if body.is_empty() { "" } else { "\n\n" };
                body = format!("{body}{sep}{}", tf("reply.files", &[("names", &up.join(", "))]));
            }
            if write(vec![json!({"op": "reply", "n": field(&rq, "n"), "text": body})]).await {
                toast(&t("toast.answered"));
            }
        });
    };
    let p2 = pick.clone();
    let rn = s(&req, "n");
    let boxed = el("div.qa").e();
    let (b1, b2, b3, af3) = (boxed.clone(), boxed.clone(), boxed.clone(), add_files);
    listen(&boxed, "dragover", false, move |e| {
        e.prevent_default();
        let _ = b1.class_list().add_1("drop");
    });
    listen(&boxed, "dragleave", false, move |_| {
        let _ = b2.class_list().remove_1("drop");
    });
    listen(&boxed, "drop", false, move |e| {
        e.prevent_default();
        let _ = b3.class_list().remove_1("drop");
        if let Some(dt) = e.dyn_ref::<DragEvent>().and_then(|d| d.data_transfer()) {
            af3(files_of(&dt.files().map(wasm_bindgen::JsValue::from).unwrap_or_default()));
        }
    });
    let acts = el("div.acts").c(names).c(Element::from(pick))
        .c(el("button.btn.g").on("click", move |_| p2.click()).c(crate::dom::icon("clip")).c(t("files.pick_short")))
        .c(el("button.btn.g").on("click", move |_| {
            let x = st();
            let (b, c) = target(&x.board, &x.d);
            session_set(&format!("notnow:{b}:{c}:{rn}"), "1");
            render();
        }).c(t("req.not_now")))
        .c(el("button.btn#send-answer").on("click", send).c(t("req.send")));
    crate::dom::add(&boxed, Kid::List(vec![Element::from(area).into(), acts.into()]));
    El(boxed)
}

/// Renders the Files tab: previews of every attachment (images as pictures, others by extension) with a remove button that asks first, plus a drop zone and picker that upload to the card.
fn files() -> Vec<El> {
    let x = st();
    let d = x.d.clone();
    let (b, c) = target(&x.board, &d);
    let url = {
        let (b, c) = (b.clone(), c.clone());
        move |name: &str| format!("/api/b/{}/cards/{}/files/{}", enc(&b), enc(&c), enc(name))
    };
    let up: Rc<dyn Fn(Vec<File>)> = {
        let (b, c, changed) = (b.clone(), c.clone(), x.o.on_changed.clone());
        Rc::new(move |fl: Vec<File>| {
            let (b, c, changed) = (b.clone(), c.clone(), changed.clone());
            spawn(async move {
                for f in &fl {
                    if let Err(e) = upload(&b, &c, f.unchecked_ref::<Blob>()).await {
                        return toast(&tf("toast.fail", &[("err", &e.msg())]));
                    }
                }
                changed();
            });
        })
    };
    let ro = x.o.readonly;
    let grid: Vec<El> = arr(&d, "files")
        .iter()
        .map(|f| {
            let name = s(f, "name");
            let ext = name.rsplit('.').next().filter(|_| name.contains('.')).unwrap_or("").to_lowercase();
            let image = ["png", "jpg", "jpeg", "gif", "webp", "svg", "avif"].contains(&ext.as_str());
            let pv = if image {
                el("div.pv").style(format!("background-image:url(\"{}\")", url(&name)))
            } else {
                el("div.pv").c(name.rsplit('.').next().unwrap_or("").to_uppercase().chars().take(4).collect::<String>())
            };
            let size_txt = size(n(f, "size").unwrap_or(0.0));
            let src = if s(f, "mode") == "link" { t("file.link") } else { s(f, "by") };
            let rm = (!ro).then(|| {
                let nm = name.clone();
                el("button.rm").a("aria-label", tf("file.remove_aria", &[("name", &name)])).on("click", move |_| {
                    let nm = nm.clone();
                    spawn(async move {
                        if confirm_dialog(&t("file.remove"), &tf("confirm.remove", &[("name", &nm)]), &t("file.remove")).await {
                            write(vec![json!({"op": "detach", "name": nm})]).await;
                        }
                    });
                }).c(crate::dom::icon("x"))
            });
            el("div.file").c(el("a").a("href", url(&name)).a("target", "_blank").a("rel", "noopener").style("color:inherit;text-decoration:none")
                .c(pv).c(el("div.nm").c(&name).c(el("small").c(format!("{size_txt} · {src}"))))).c(rm)
        })
        .collect();
    let section = el("div.sec").c(if grid.is_empty() { Kid::from(el("p.muted").c(t("drawer.no_files"))) } else { el("div.files").c(grid).into() });
    if ro {
        return vec![section];
    }
    let u1 = up.clone();
    let pick: HtmlInputElement = el("input").a("type", "file").flag("multiple", true).flag("hidden", true)
        .on("change", move |e| u1(files_of(&prop(&e.target().map(wasm_bindgen::JsValue::from).unwrap_or_default(), "files"))))
        .e()
        .unchecked_into();
    let zone = el("div.qa").style("text-align:center;background:none").e();
    let (z1, z2, z3, u2) = (zone.clone(), zone.clone(), zone.clone(), up);
    listen(&zone, "dragover", false, move |e| {
        e.prevent_default();
        let _ = z1.class_list().add_1("drop");
    });
    listen(&zone, "dragleave", false, move |_| {
        let _ = z2.class_list().remove_1("drop");
    });
    listen(&zone, "drop", false, move |e| {
        e.prevent_default();
        let _ = z3.class_list().remove_1("drop");
        if let Some(dt) = e.dyn_ref::<DragEvent>().and_then(|d| d.data_transfer()) {
            u2(files_of(&dt.files().map(wasm_bindgen::JsValue::from).unwrap_or_default()));
        }
    });
    let p2 = pick.clone();
    crate::dom::add(&zone, Kid::List(vec![
        t("files.drop").into(),
        " ".into(),
        el("button.a").style("color:var(--focus);font-weight:500").on("click", move |_| p2.click()).c(t("files.pick")).into(),
        Element::from(pick).into(),
    ]));
    vec![section, El(zone)]
}

/// Returns the Archived tab of the card: its deleted messages (number, author, text, who deleted it and when) and its detached files that can come back (name, size, who removed it and when), each with Restore on a writable card; a restore sends `resay` or `reattach` and says so. Says so when nothing is archived.
fn archived() -> Vec<El> {
    let x = st();
    let ro = x.o.readonly;
    let restore = |op: Value, what: String| {
        (!ro).then(|| {
            el("button").on("click", move |_| {
                let (op, what) = (op.clone(), what.clone());
                spawn(async move {
                    if write(vec![op]).await {
                        toast(&tf("arch.restored_card", &[("what", &what)]));
                    }
                });
            }).c(t("arch.restore"))
        })
    };
    let gone = |v: &Value, k: &str| tf("arch.gone", &[("who", &who(&s(&v[k], "by"))), ("ago", &ago(&s(&v[k], "ts")))]);
    let mut out = Vec::new();
    let msgs = arr(&x.d, "unsaid");
    if !msgs.is_empty() {
        out.push(el("div.sh").c(t("arch.messages")));
        for m in msgs {
            let n = s(m, "n");
            let what = tf("arch.message", &[("n", &n)]);
            out.push(el("div.r").c(el("span.ri").c(crate::dom::icon("msg")))
                .c(el("div").c(el("span").c(format!("#{n} {} · {}", who(&s(m, "by")), s(m, "text")))).c(el("small").c(gone(m, "unsaid"))))
                .c(restore(json!({"op": "resay", "n": m.get("n").cloned().unwrap_or(Value::Null)}), what)));
        }
    }
    let gone_files = arr(&x.d, "detached");
    if !gone_files.is_empty() {
        out.push(el("div.sh").c(t("arch.files")));
        for f in gone_files {
            let name = s(f, "name");
            out.push(el("div.r").c(el("span.ri").c(crate::dom::icon("clip")))
                .c(el("div").c(el("span").c(&name)).c(el("small").c(format!("{} · {}", size(n(f, "size").unwrap_or(0.0)), gone(f, "detached")))))
                .c(restore(json!({"op": "reattach", "name": name}), name.clone())));
        }
    }
    if out.is_empty() {
        out.push(el("p.muted").c(t("arch.card_empty")));
    }
    out
}

/// Describes one history event in words: claims and releases (forced or not), attachments, notes, deleted messages, work started without a checklist and why, moves to a column, and the names of the fields an update changed, with its note.
fn describe(e: &Value) -> String {
    let ch = field(e, "changes");
    let hhmm = |k: &str| s(e, k).chars().skip(11).take(5).collect::<String>();
    match s(e, "kind").as_str() {
        "claim" if has(e, "forced_from") => tf("ev.claim_forced", &[("agent", &s(e, "agent")), ("from", &s(e, "forced_from")), ("until", &hhmm("until"))]),
        "claim" => tf("ev.claim", &[("agent", &s(e, "agent")), ("until", &hhmm("until"))]),
        "release" if has(e, "forced_from") => tf("ev.release_forced", &[("agent", &s(e, "agent"))]),
        "release" => tf("ev.release", &[("agent", &s(e, "agent"))]),
        "attach" => tf("ev.attach", &[("name", &s(e, "name"))]),
        "detach" => tf("ev.detach", &[("name", &s(e, "name"))]),
        "note" => s(e, "note"),
        "unsay" => tf("ev.unsay", &[("n", &s(e, "n"))]),
        "resay" => tf("ev.resay", &[("n", &s(e, "n"))]),
        "no_checklist" => tf("ev.no_checklist", &[("why", &s(e, "note"))]),
        "text" => t("ev.text"),
        _ => {
            if let Some(st) = ch.get("status") {
                return tf("ev.moved", &[("col", &col_name(&st.get(1).map(text).unwrap_or_default()))]);
            }
            let keys: Vec<String> = ch.as_object().map(|o| o.keys().map(|k| t(&format!("f.{k}"))).collect()).unwrap_or_default();
            let mut parts = Vec::new();
            if !keys.is_empty() {
                parts.push(tf("ev.updated", &[("fields", &keys.join(", "))]));
            }
            let note = s(e, "note");
            if !note.is_empty() {
                parts.push(note);
            }
            parts.join(" · ")
        }
    }
}

/// Returns a byte count in B, KB or MB.
fn size(n: f64) -> String {
    if n < 1024.0 {
        format!("{} B", num_text(n))
    } else if n < 1_048_576.0 {
        format!("{} KB", (n / 1024.0).round())
    } else {
        format!("{:.1} MB", n / 1_048_576.0)
    }
}
