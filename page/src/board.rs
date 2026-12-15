use crate::card::{render_card, CardOpts};
use crate::dom::{call, el, enc, focus, icon, key, listen, prop, q, qsa, set_timeout, target_value, window, El};
use crate::i18n::{t, tf};
use crate::val::{arr, get, has, n, s};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use wasm_bindgen::JsCast;
use web_sys::{DragEvent, Element, HtmlInputElement, MouseEvent};

pub const COLUMNS: [&str; 5] = ["todo", "blocked", "doing", "final", "done"];
pub const BIG: usize = 150;

#[derive(Clone)]
pub struct Lane {
    pub key: String,
    pub status: Option<String>,
    pub title: Option<String>,
    pub color: Option<String>,
}

pub const SWATCHES: [&str; 6] = ["#e0a526", "#d9534f", "#7b61ff", "#2f9e8f", "#3aa55d", "#8a8f98"];

/// Returns the color of a column: its own color when set, else the color of the status it stands for (to do amber, blocked red, doing violet, final teal, done green, no status gray).
pub fn lane_color(l: &Lane) -> String {
    l.color.clone().unwrap_or_else(|| {
        let i = match l.status.as_deref() {
            Some("todo") => 0,
            Some("blocked") => 1,
            Some("doing") => 2,
            Some("final") => 3,
            Some("done") => 4,
            _ => 5,
        };
        SWATCHES[i].to_string()
    })
}

thread_local! {
    static SHOWN: RefCell<Vec<Lane>> = RefCell::new(base());
}

/// Returns the five base columns, each standing for its own status.
fn base() -> Vec<Lane> {
    COLUMNS.iter().map(|k| Lane { key: k.to_string(), status: Some(k.to_string()), title: None, color: None }).collect()
}

/// Returns the icon of a column from the status it stands for.
fn icon_of(status: Option<&str>) -> &'static str {
    match status {
        Some("todo") => "lock",
        Some("blocked") => "flag",
        Some("doing") => "play",
        Some("final") | Some("done") => "check",
        _ => "flag",
    }
}

/// Returns the columns of a board payload in order: the board's `lanes` when it has them (status None for a column that stands for no status), else the five base columns; also remembers them for `current_lanes` and `col_name`.
pub fn lanes_of(data: &Value) -> Vec<Lane> {
    let ls = get(get(data, "board"), "lanes").as_array().filter(|_| s(data, "kind") == "board");
    let shown = match ls {
        Some(ls) => ls
            .iter()
            .map(|l| {
                let k = s(l, "key");
                let status = if COLUMNS.contains(&k.as_str()) { Some(k.clone()) } else { Some(s(l, "status")).filter(|x| !x.is_empty()) };
                Lane { key: k, status, title: Some(s(l, "title")).filter(|x| !x.is_empty()), color: Some(s(l, "color")).filter(|x| !x.is_empty()) }
            })
            .collect(),
        None => base(),
    };
    SHOWN.with(|x| *x.borrow_mut() = shown.clone());
    shown
}

/// Returns the columns of the board shown last (see `lanes_of`).
pub fn current_lanes() -> Vec<Lane> {
    SHOWN.with(|x| x.borrow().clone())
}

/// Returns the name of a column: its title on the board shown last, else the standard name of a base column, else its key.
pub fn col_name(key: &str) -> String {
    if let Some(title) = SHOWN.with(|x| x.borrow().iter().find(|l| l.key == key).and_then(|l| l.title.clone())) {
        return title;
    }
    if COLUMNS.contains(&key) { t(&format!("col.{key}")) } else { key.to_string() }
}

/// Returns where a card sorts in its column: its rank when someone placed it, else after the placed ones in the board's order.
pub fn eff_rank(c: &Value, all: &[Value]) -> f64 {
    if let Some(r) = n(c, "rank").filter(|r| r.is_finite()) {
        return r;
    }
    let id = s(c, "id");
    1e6 + all.iter().position(|x| s(x, "id") == id).map(|i| i as f64).unwrap_or(-1.0)
}

/// Returns the cards of one column: For you keeps the server order (the person's own order); other boards sort by `eff_rank`. `only` holds the card ids the filter keeps, or None for all.
pub fn column_cards(data: &Value, col: &str, only: Option<&HashSet<String>>) -> Vec<Value> {
    let all = arr(data, "cards");
    let mut cs: Vec<Value> = all.iter().filter(|c| s(c, "column") == col && only.is_none_or(|o| o.contains(&s(c, "id")))).cloned().collect();
    if s(data, "kind") != "user" {
        cs.sort_by(|a, b| eff_rank(a, all).total_cmp(&eff_rank(b, all)));
    }
    cs
}

pub struct BoardAct {
    pub open: Rc<dyn Fn(String)>,
    pub move_to: Rc<dyn Fn(String, String, Option<f64>)>,
    pub order: Rc<dyn Fn(Vec<String>)>,
    pub add: Rc<dyn Fn(String, String, Value)>,
    pub move_all: Rc<dyn Fn(String, String)>,
    pub color: Rc<dyn Fn(String, String)>,
    pub filter: Rc<dyn Fn(String)>,
    pub fold: Rc<dyn Fn(String)>,
    pub set: Rc<dyn Fn(String, Value)>,
    pub archive: Rc<dyn Fn(String)>,
}

pub struct BoardOpts {
    pub requests: HashMap<String, (String, String)>,
    pub selected: Option<String>,
    pub only: Option<HashSet<String>>,
    pub filter: String,
    pub filter_error: String,
    pub folded: HashSet<String>,
    pub board: String,
    pub act: Rc<BoardAct>,
}

/// Renders the board view: the filter field, then one 365 px glass column per column of the board (`lanes_of`; For you shows the five base columns and adds Done as an empty drop target). Cards can be dragged within and between columns, and a click opens a card in the drawer or a link card's address (a `#/` address in this page, any other in a new tab); the count beside a column's name leaves divider and link cards out; "+ Add a card" (a dropdown of Card, Divider and Link, see `add_menu`) and the column menu (color, "Move all to…", "Collapse column", "Archive column") write through `act`; each column carries its color (`lane_color`) as a straight line on top and a dot before its name. A column whose key is in `o.folded` shows only a 52 px spine (its icon, card count and name turned sideways) and a button that expands it again; folding is private to the person (see `act.fold`) and stays a drop target. Read-only boards show no drag, add or menu. A board with more than `BIG` cards gets the `big` class, so the browser skips layout and paint of the cards off screen.
pub fn render_board(data: Rc<Value>, o: BoardOpts) -> Element {
    let user = s(&data, "kind") == "user";
    let ro = has(&data, "readonly") && !user;
    let cols: Vec<El> = lanes_of(&data)
        .into_iter()
        .map(|lane| {
            let key = lane.key.clone();
            let cs = if user && key == "done" { Vec::new() } else { column_cards(&data, &key, o.only.as_ref()) };
            let name = col_name(&key);
            let count = cs.iter().filter(|c| !has(c, "kind")).count();
            if o.folded.contains(&key) {
                let (k, act) = (key.clone(), o.act.clone());
                let spine = el("button.fold").a("aria-label", tf("col.expand", &[("col", &name)])).a("aria-expanded", "false")
                    .on("click", move |_| (act.fold)(k.clone()))
                    .c(el("span.ex").c(icon("chev"))).c(icon(icon_of(lane.status.as_deref()))).c(el("span.n2").c(count)).c(el("span.vt").c(&name));
                return el("section.col.fold").data("col", &key).a("aria-label", &name).style(format!("--cc:{}", lane_color(&lane))).c(spine);
            }
            let menu_btn = (!ro && !user).then(|| {
                let (k, act, n) = (key.clone(), o.act.clone(), archivable(&data, &key).then_some(cs.len()));
                el("button.dots").a("aria-label", tf("col.menu", &[("col", &name)])).a("aria-haspopup", "menu").on("click", move |e| menu(&e, &k, &act, n)).c("···")
            });
            let head = el("div.ch").c(el("span.cdot")).c(icon(icon_of(lane.status.as_deref()))).c(&name).c(el("span.n").c(count)).c(menu_btn);
            let add = (!ro && !user).then(|| {
                let (k, act) = (key.clone(), o.act.clone());
                el("button.add").a("aria-haspopup", "menu").on("click", move |e| {
                    if let Some(b) = e.current_target().and_then(|t| t.dyn_into::<Element>().ok()) {
                        add_menu(&b, &k, &act);
                    }
                }).c(t("col.add"))
            });
            let cards: Vec<Element> = cs
                .iter()
                .map(|c| {
                    let id = s(c, "id");
                    render_card(c, &CardOpts { request: o.requests.get(&id).cloned(), draggable: !ro, selected: o.selected.as_deref() == Some(id.as_str()) })
                })
                .collect();
            let empty = cs.is_empty().then(|| el("div.empty").c(if user && key == "done" { t("col.deliver") } else { t("col.empty") }));
            el("section.col").data("col", &key).a("aria-label", &name).style(format!("--cc:{}", lane_color(&lane))).c(head).c(add).c(el("div.cards").c(cards).c(empty))
        })
        .collect();
    let big = arr(&data, "cards").len() > BIG;
    let classes = [if user { "foryou" } else { "" }, if big { "big" } else { "" }].join(" ");
    let board = el("section.board#board").cls(classes.trim()).c(cols).e();
    for c in qsa(&board, ".c") {
        let (act, id, url) = (o.act.clone(), c.get_attribute("data-id").unwrap_or_default(), c.get_attribute("data-url").filter(|u| !u.is_empty()));
        listen(&c, "click", false, move |e| {
            let back = e.target().and_then(|t| t.dyn_into::<Element>().ok()).and_then(|t| t.closest(".held.back").ok().flatten());
            match back.as_ref().and_then(|b| b.get_attribute("data-claim")).and_then(|j| serde_json::from_str::<Value>(&j).ok()) {
                Some(claim) => {
                    e.stop_propagation();
                    crate::session::open_menu(back.as_ref().unwrap(), &claim);
                }
                None => match &url {
                    Some(u) if u.starts_with('#') => crate::router::go(u),
                    Some(u) => {
                        let _ = window().open_with_url_and_target_and_features(u, "_blank", "noopener");
                    }
                    None => (act.open)(id.clone()),
                },
            }
        });
        if !ro && !user {
            let (act, id, data, bid) = (o.act.clone(), c.get_attribute("data-id").unwrap_or_default(), data.clone(), o.board.clone());
            listen(&c, "contextmenu", false, move |e| card_menu(&e, &id, &act, &data, &bid));
        }
    }
    if !ro {
        wire_drag(&board, data.clone(), o.act.clone());
    }
    let act = o.act.clone();
    let input = el("input#filter").a("type", "search").a("value", &o.filter).a("placeholder", t("filter.placeholder")).a("aria-label", t("filter.label")).a("spellcheck", "false")
        .on("input", move |e| (act.filter)(target_value(&e)));
    let err = (!o.filter_error.is_empty()).then(|| el("span.err").a("role", "alert").c(&o.filter_error));
    el("div").style("height:100%").c(el("div.filter").c(icon("filter")).c(input).c(err)).c(board).e()
}

/// Opens the right-click menu of card `id`: Open, Move to (a flyout of the other columns), Send to the agent, Make a subcard of (a flyout of the board's other own cards), Copy link and Archive. Moving goes through `act.move_to`; the field changes (agent, subcard, archive) through `act.set`; Copy link puts the card's `#/b/<board>/c/<card>` address on the clipboard. Each entry carries a glyph without a coloured box.
fn card_menu(e: &web_sys::Event, id: &str, act: &Rc<BoardAct>, data: &Rc<Value>, board_id: &str) {
    use crate::menu::{act as item, icon_act, Item};
    let cards = arr(data, "cards");
    let col = cards.iter().find(|c| s(c, "id") == id).map(|c| s(c, "column")).unwrap_or_default();
    let move_items: Vec<Item> = current_lanes()
        .into_iter()
        .filter(|l| l.key != col)
        .map(|l| {
            let (act, id, to) = (act.clone(), id.to_string(), l.key.clone());
            item(col_name(&l.key), move || (act.move_to)(id.clone(), to.clone(), None))
        })
        .collect();
    let parent_items: Vec<Item> = cards
        .iter()
        .filter(|c| s(c, "id") != id && !has(c, "source_board"))
        .map(|c| {
            let (act, id, p) = (act.clone(), id.to_string(), s(c, "id"));
            item(format!("#{p} {}", s(c, "title")), move || (act.set)(id.clone(), json!({ "parent": p })))
        })
        .collect();
    let items = vec![
        icon_act("exp", t("card.open"), {
            let (act, id) = (act.clone(), id.to_string());
            move || (act.open)(id.clone())
        }),
        Item::Sub { icon: Some("board"), label: t("card.move_to"), items: move_items },
        icon_act("bot", t("card.to_agent"), {
            let (act, id) = (act.clone(), id.to_string());
            move || (act.set)(id.clone(), json!({ "assignee": "agent" }))
        }),
        Item::Sub { icon: Some("mark"), label: t("card.make_subcard"), items: parent_items },
        icon_act("copy", t("card.copy_link"), {
            let (bid, id) = (board_id.to_string(), id.to_string());
            move || copy_card_link(&bid, &id)
        }),
        Item::Sep,
        icon_act("inbox", t("card.archive"), {
            let (act, id) = (act.clone(), id.to_string());
            move || (act.set)(id.clone(), json!({ "archived": true }))
        }),
    ];
    crate::menu::open(e, items);
}

/// Puts the card's address (`<origin><path>#/b/<board>/c/<card>`) on the clipboard and says so.
fn copy_card_link(board: &str, id: &str) {
    let loc = window().location();
    let base = format!("{}{}", loc.origin().unwrap_or_default(), loc.pathname().unwrap_or_default());
    let link = format!("{base}#/b/{}/c/{}", enc(board), enc(id));
    let clip = prop(&window().navigator(), "clipboard");
    if !clip.is_undefined() {
        call(&clip, "writeText", &[link.as_str().into()]);
    }
    crate::ui::toast(&t("card.link_copied"));
}

/// Returns whether column `key` of the board payload can be archived: any column but a base one, which can only when another column is default for its status.
fn archivable(data: &Value, key: &str) -> bool {
    !COLUMNS.contains(&key) || arr(get(data, "board"), "lanes").iter().any(|l| has(l, "default") && s(l, "status") == key)
}

/// Opens the column menu: "Collapse column" (private to the person) and, when `archive` holds the column's card count, "Archive column" (it leaves the board with its cards) on top, then the column color as six swatches (the current one marked; a click sets it), then "Move all to…" one entry per other column; it closes on a choice, Esc or a click elsewhere.
fn menu(e: &web_sys::Event, key: &str, act: &Rc<BoardAct>, archive: Option<usize>) {
    e.stop_propagation();
    let Some(btn) = e.current_target().and_then(|t| t.dyn_into::<Element>().ok()) else { return };
    let Some(head) = btn.parent_element() else { return };
    if let Some(old) = q(&head, ".menu") {
        old.remove();
    }
    let m: Rc<RefCell<Option<Element>>> = Rc::default();
    let close_fn: Rc<RefCell<wasm_bindgen::JsValue>> = Rc::default();
    let close: Rc<dyn Fn()> = {
        let (m, close_fn) = (m.clone(), close_fn.clone());
        Rc::new(move || {
            if let Some(x) = m.borrow().as_ref() {
                x.remove();
            }
            let f = close_fn.borrow().clone();
            let _ = window().remove_event_listener_with_callback("click", f.unchecked_ref());
        })
    };
    let items: Vec<El> = current_lanes()
        .into_iter()
        .filter(|c| c.key != key)
        .map(|c| {
            let (close, act, from, to) = (close.clone(), act.clone(), key.to_string(), c.key.clone());
            el("button").a("role", "menuitem").on("click", move |_| {
                close();
                (act.move_all)(from.clone(), to.clone());
            }).c(col_name(&c.key))
        })
        .collect();
    let now = current_lanes().iter().find(|l| l.key == key).map(lane_color).unwrap_or_default();
    let swatches: Vec<El> = SWATCHES
        .iter()
        .map(|c| {
            let (close, act, k, v) = (close.clone(), act.clone(), key.to_string(), c.to_string());
            el("button.sw").cls(if now == *c { "on" } else { "" }).a("role", "menuitemradio").a("aria-checked", if now == *c { "true" } else { "false" }).a("aria-label", *c).style(format!("background:{c}"))
                .on("click", move |_| {
                    close();
                    (act.color)(k.clone(), v.clone());
                })
        })
        .collect();
    let (c2, b2) = (close.clone(), btn.clone());
    let fold = {
        let (close, act, k) = (close.clone(), act.clone(), key.to_string());
        el("button.fi").a("role", "menuitem").on("click", move |_| {
            close();
            (act.fold)(k.clone());
        }).c(el("span.fi-i").c(icon("fold"))).c(el("span").c(el("span").c(t("col.collapse"))).c(el("small").c(t("col.collapse_hint"))))
    };
    let arch = archive.map(|n| {
        let (close, act, k) = (close.clone(), act.clone(), key.to_string());
        el("button.fi").a("role", "menuitem").on("click", move |_| {
            close();
            (act.archive)(k.clone());
        }).c(el("span.fi-i").c(icon("archive"))).c(el("span").c(el("span").c(t("col.archive"))).c(el("small").c(tf("col.archive_hint", &[("n", &n)]))))
    });
    let menu = el("div.menu").a("role", "menu").on("keydown", move |ev| {
        if key_of(&ev) == "Escape" {
            c2();
            focus(&b2);
        }
    }).c(fold).c(arch).c(el("hr")).c(el("div.mh").c(t("col.color"))).c(el("div.sws").c(swatches)).c(el("hr")).c(el("div.mh").c(t("col.move_all"))).c(items).e();
    *m.borrow_mut() = Some(menu.clone());
    let _ = head.append_child(&menu);
    if let Some(first) = q(&menu, "button") {
        focus(&first);
    }
    set_timeout(0, move || {
        let c3 = close.clone();
        *close_fn.borrow_mut() = listen(&window(), "click", false, move |_| c3());
    });
}

/// Returns the key of a keyboard event.
fn key_of(e: &web_sys::Event) -> String {
    key(e)
}

/// Opens the "Add" dropdown under button `btn` of column `col`: Card, Divider and Link, each a glyph without a box and a short line saying what it is; the choice opens `add_form` for that kind in place of the button.
fn add_menu(btn: &Element, col: &str, act: &Rc<BoardAct>) {
    use crate::menu::hint_act;
    let items = [("card", "", "add.card", "add.card_hint"), ("split", "divider", "add.divider", "add.divider_hint"), ("chain", "link", "add.link", "add.link_hint")]
        .into_iter()
        .map(|(ic, kind, label, hint)| {
            let (b, k, act) = (btn.clone(), col.to_string(), act.clone());
            hint_act(ic, t(label), t(hint), move || add_form(&b, &k, &act, kind))
        })
        .collect();
    let r = btn.get_bounding_client_rect();
    crate::menu::open_at(r.left() as i32, r.bottom() as i32 + 4, items);
    if let Some(m) = crate::dom::by_id("ctx-menu") {
        let _ = m.class_list().add_1("addm");
    }
}

/// Replaces "+ Add a card" with an inline form for a card of `kind` in column `col`: one title field for a card ("") or a divider, or an address field and an optional name for a link (an address without a scheme gets `https://`; with no name the title is its host). Enter adds it through `act.add`; Esc, or leaving the form with every field empty, brings the button back.
fn add_form(btn: &Element, col: &str, act: &Rc<BoardAct>, kind: &'static str) {
    let keys: &[&str] = match kind {
        "divider" => &["add.divider_title"],
        "link" => &["add.link_url", "add.link_name"],
        _ => &["col.add_title"],
    };
    let inputs: Vec<HtmlInputElement> = keys.iter().map(|k| el("input").a("aria-label", t(k)).a("placeholder", t(k)).e().unchecked_into()).collect();
    let form = el("div.addf").c(inputs.iter().map(|i| Element::from(i.clone())).collect::<Vec<_>>()).e();
    let back: Rc<dyn Fn()> = {
        let (form, btn) = (form.clone(), btn.clone());
        Rc::new(move || {
            let _ = form.replace_with_with_node_1(&btn);
        })
    };
    for input in &inputs {
        let (b1, all, act, k) = (back.clone(), inputs.clone(), act.clone(), col.to_string());
        listen(input, "keydown", false, move |e| {
            let kk = key(&e);
            if kk == "Escape" {
                e.stop_propagation();
                b1();
            }
            let v: Vec<String> = all.iter().map(|i| i.value().trim().to_string()).collect();
            if kk != "Enter" || v[0].is_empty() {
                return;
            }
            let (title, fields) = match kind {
                "link" => {
                    let url = if v[0].contains("://") || v[0].starts_with("#/") { v[0].clone() } else { format!("https://{}", v[0]) };
                    (if v[1].is_empty() { crate::card::host(&url) } else { v[1].clone() }, json!({"kind": "link", "url": url}))
                }
                "divider" => (v[0].clone(), json!({"kind": "divider"})),
                _ => (v[0].clone(), json!({})),
            };
            (act.add)(k.clone(), title, fields);
        });
        let (b2, all, form) = (back.clone(), inputs.clone(), form.clone());
        listen(input, "blur", false, move |_| {
            let (b3, all, form) = (b2.clone(), all.clone(), form.clone());
            set_timeout(0, move || {
                let inside = crate::dom::doc().active_element().is_some_and(|a| form.contains(Some(&a)));
                if !inside && all.iter().all(|i| i.value().trim().is_empty()) {
                    b3();
                }
            });
        });
    }
    let _ = btn.replace_with_with_node_1(&form);
    let _ = inputs[0].focus();
}

/// Returns where a drop lands in a column: the index before the first card (other than the dragged one) whose middle is below the pointer.
fn drop_index(col: &Element, y: f64, drag_id: &str) -> usize {
    let els: Vec<Element> = qsa(col, ".c").into_iter().filter(|e| e.get_attribute("data-id").as_deref() != Some(drag_id)).collect();
    els.iter()
        .position(|e| {
            let r = e.get_bounding_client_rect();
            y < r.top() + r.height() / 2.0
        })
        .unwrap_or(els.len())
}

/// Wires drag and drop: a drop in another column moves the card there with a rank between its new neighbours; a drop in the same column only changes the rank. On For you a same-column drop stores the person's order and a drop on Done delivers the card. Linked cards only change column.
fn wire_drag(board: &Element, data: Rc<Value>, act: Rc<BoardAct>) {
    let drag: Rc<RefCell<Option<String>>> = Rc::default();
    for card in qsa(board, ".c[draggable=true]") {
        let (d1, c1) = (drag.clone(), card.clone());
        listen(&card, "dragstart", false, move |e| {
            let id = c1.get_attribute("data-id").unwrap_or_default();
            *d1.borrow_mut() = Some(id.clone());
            let _ = c1.class_list().add_1("dragging");
            if let Some(dt) = e.dyn_ref::<DragEvent>().and_then(|d| d.data_transfer()) {
                let _ = dt.set_data("text/plain", &id);
                dt.set_effect_allowed("move");
            }
        });
        let (d2, c2) = (drag.clone(), card.clone());
        listen(&card, "dragend", false, move |_| {
            let _ = c2.class_list().remove_1("dragging");
            *d2.borrow_mut() = None;
        });
    }
    for col in qsa(board, ".col") {
        let (d1, c1) = (drag.clone(), col.clone());
        listen(&col, "dragover", false, move |e| {
            if d1.borrow().is_none() {
                return;
            }
            e.prevent_default();
            let _ = c1.class_list().add_1("drop");
        });
        let c2 = col.clone();
        listen(&col, "dragleave", false, move |e| {
            let related = prop(&e, "relatedTarget").dyn_into::<web_sys::Node>().ok();
            if !c2.contains(related.as_ref()) {
                let _ = c2.class_list().remove_1("drop");
            }
        });
        let (d3, c3, data, act) = (drag.clone(), col.clone(), data.clone(), act.clone());
        listen(&col, "drop", false, move |e| {
            e.prevent_default();
            let _ = c3.class_list().remove_1("drop");
            let Some(id) = d3.borrow_mut().take() else { return };
            let cards = arr(&data, "cards");
            let Some(c) = cards.iter().find(|x| s(x, "id") == id) else { return };
            let key = c3.get_attribute("data-col").unwrap_or_default();
            let y = e.dyn_ref::<MouseEvent>().map(|m| m.client_y() as f64).unwrap_or(0.0);
            let i = drop_index(&c3, y, &id);
            let others: Vec<Value> = column_cards(&data, &key, None).into_iter().filter(|x| s(x, "id") != id).collect();
            if s(&data, "kind") == "user" {
                if key != s(c, "column") {
                    return (act.move_to)(id, key, None);
                }
                let mut ids: Vec<String> = cards.iter().map(|x| s(x, "id")).filter(|x| *x != id).collect();
                let pos = |x: &str| ids.iter().position(|y| y == x);
                let at = match others.get(i) {
                    Some(o) => pos(&s(o, "id")).unwrap_or(0),
                    None => others.last().and_then(|o| pos(&s(o, "id"))).map(|p| p + 1).unwrap_or(0),
                };
                ids.insert(at.min(ids.len()), id);
                return (act.order)(ids);
            }
            let same = s(c, "column") == key;
            if same && column_cards(&data, &key, None).iter().position(|x| s(x, "id") == id) == Some(i) {
                return;
            }
            let prev = i.checked_sub(1).and_then(|p| others.get(p));
            let next = others.get(i);
            let rank = if has(c, "source_board") {
                None
            } else {
                Some(match (prev, next) {
                    (Some(p), Some(nx)) => (eff_rank(p, cards) + eff_rank(nx, cards)) / 2.0,
                    (Some(p), None) => eff_rank(p, cards) + 1.0,
                    (None, Some(nx)) => eff_rank(nx, cards) - 1.0,
                    (None, None) => 0.0,
                })
            };
            if same && rank.is_none() {
                return;
            }
            (act.move_to)(id, key, rank);
        });
    }
}
