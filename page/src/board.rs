use crate::card::{render_card, CardOpts};
use crate::dom::{css_escape, el, enc, focus, icon, key, listen, prop, q, qsa, set_timeout, window, El};
use crate::i18n::{t, tf};
use crate::val::{arr, get, has, hex, n, s};
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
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
    pub later: bool,
}

pub const SWATCHES: [&str; 6] = ["#e0a526", "#d9534f", "#7b61ff", "#2f9e8f", "#3aa55d", "#8a8f98"];
pub const CARD_SWATCHES: [&str; 6] = ["#e0a526", "#d9534f", "#7b61ff", "#2f9e8f", "#3aa55d", "#c8612b"];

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
    COLUMNS.iter().map(|k| Lane { key: k.to_string(), status: Some(k.to_string()), title: None, color: None, later: false }).collect()
}

/// Returns the icon of a column from the status it stands for.
pub fn icon_of(status: Option<&str>) -> &'static str {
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
                Lane { key: k, status, title: Some(s(l, "title")).filter(|x| !x.is_empty()), color: hex(l, "color"), later: has(l, "later") }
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
    pub add: Rc<dyn Fn(String, String, Value, Rc<dyn Fn()>)>,
    pub move_all: Rc<dyn Fn(String, String)>,
    pub color: Rc<dyn Fn(String, String)>,
    pub fold: Rc<dyn Fn(String)>,
    pub set: Rc<dyn Fn(String, Value)>,
    pub archive: Rc<dyn Fn(String)>,
    pub rename: Rc<dyn Fn(String, String)>,
    pub later: Rc<dyn Fn(String, bool)>,
    pub gate: Rc<dyn Fn(String, bool)>,
}

pub struct BoardOpts {
    pub requests: HashMap<String, (String, String)>,
    pub selected: Option<String>,
    pub only: Option<HashSet<String>>,
    pub folded: HashSet<String>,
    pub board: String,
    pub act: Rc<BoardAct>,
}

/// Renders the board view: one 365 px glass column per column of the board (`lanes_of`; For you shows the five base columns and adds Done as an empty drop target). Cards can be dragged within and between columns, and a click opens a card in the drawer or a link card's address (a `#/` address in this page, any other in a new tab); the count beside a column's name leaves divider and link cards out; "+ Add a card" (the card form, see `card_form`) with its ▾ (Divider, Link and Import, see `add_menu`) and the column menu (color, "Move all to…", "Collapse column", "Archive column") write through `act`; each column carries its color (`lane_color`) as a straight line on top and a dot before its name. A column whose key is in `o.folded` shows only a 52 px spine (its icon, card count and name turned sideways) and a button that expands it again; folding is private to the person (see `act.fold`) and stays a drop target. Read-only boards show no drag, add or menu. An editable board ends with the "Add column" tile (see `templates::add_tile`). A board with more than `BIG` cards gets the `big` class, so the browser skips layout and paint of the cards off screen.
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
                let (k, act, n) = (key.clone(), o.act.clone(), Some(cs.len()));
                el("button.dots").a("aria-label", tf("col.menu", &[("col", &name)])).a("aria-haspopup", "menu").on("click", move |e| menu(&e, &k, &act, n)).c("···")
            });
            let head = el("div.ch").c(el("span.cdot")).c(icon(icon_of(lane.status.as_deref()))).c(el("span.cn").c(&name)).c(el("span.n").c(count)).c(menu_btn);
            let add = (!ro && !user).then(|| {
                let (k1, a1, k2, a2) = (key.clone(), o.act.clone(), key.clone(), o.act.clone());
                let row = |e: &web_sys::Event| e.current_target().and_then(|t| t.dyn_into::<Element>().ok()).and_then(|b| b.parent_element());
                el("div.addr")
                    .c(el("button.add").on("click", move |e| {
                        if let Some(r) = row(&e) {
                            card_form(&r, &k1, &a1);
                        }
                    }).c(t("col.add")))
                    .c(el("button.addv").a("aria-haspopup", "menu").a("aria-label", t("add.more")).on("click", move |e| {
                        if let Some(b) = e.current_target().and_then(|t| t.dyn_into::<Element>().ok()) {
                            add_menu(&b, &k2, &a2);
                        }
                    }).c(icon("chev")))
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
    let board = el("section.board#board").cls(classes.trim()).c(cols).c((!ro && !user).then(|| crate::templates::add_tile(o.board.clone()))).e();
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
                    Some(u) if u.starts_with("#/") => crate::router::go(u),
                    Some(u) => crate::links::open_web(u),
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
    board
}

/// Opens the right-click menu of card `id`: Open, Move to (a flyout of every column; the card's own column does nothing), Send to the agent (a flyout: any agent, then each agent named on the board's cards), Make a subcard of (no arrow: it reopens the menu at the pointer as a titled list of the board's other own cards), Copy link and Archive. Moving goes through `act.move_to`; the field changes (agent, subcard, archive) through `act.set`; Copy link puts the card's `#/b/<board>/c/<card>` address on the clipboard. Each entry carries a glyph without a coloured box; Open shows "Enter" and Copy link "Ctrl L" (pressing Ctrl+L while the menu is open copies the link and closes it); the Move to flyout opens with a "Move to" title, leads each column with a dot of its color and ends with "Other board…" (left out for a linked card, on For you, behind AnyBoard Cloud, where a guest cannot move a card to another board, and when there is no other open board), which reopens the menu at the pointer as a titled list of the other boards; choosing one sends `move_board` and the card leaves this board.
fn card_menu(e: &web_sys::Event, id: &str, act: &Rc<BoardAct>, data: &Rc<Value>, board_id: &str) {
    use crate::menu::{dot_act, icon_act, kbd_act, Item};
    let cards = arr(data, "cards");
    let col = cards.iter().find(|c| s(c, "id") == id).map(|c| s(c, "column")).unwrap_or_default();
    let move_items: Vec<Item> = current_lanes()
        .into_iter()
        .map(|l| {
            let (act, id, to, cur) = (act.clone(), id.to_string(), l.key.clone(), l.key == col);
            dot_act(lane_color(&l), col_name(&l.key), move || {
                if !cur {
                    (act.move_to)(id.clone(), to.clone(), None)
                }
            })
        })
        .collect();
    let mut move_items: Vec<Item> = std::iter::once(Item::Head(t("card.move_to"))).chain(move_items).collect();
    let linked = cards.iter().any(|c| s(c, "id") == id && has(c, "source_board"));
    let boards: Vec<Item> = crate::rows()
        .into_iter()
        .filter(|r| s(r, "kind") == "board" && s(r, "id") != board_id && !has(r, "archived") && !has(r, "error"))
        .map(|r| {
            let (to, title, from, id) = (s(&r, "id"), if has(&r, "title") { s(&r, "title") } else { s(&r, "id") }, board_id.to_string(), id.to_string());
            let msg = tf("card.moved_board", &[("id", &id), ("board", &title)]);
            Item::Act { icon: Some("board"), tint: Some("#0891b2".into()), label: title, kbd: None, hint: None, run: Rc::new(move || crate::write(from.clone(), vec![json!({"op": "move_board", "card": id.clone(), "to": to.clone()})], msg.clone())) }
        })
        .collect();
    if !linked && board_id != "user" && !crate::behind() && !boards.is_empty() {
        let boards = RefCell::new(Some(boards));
        let (px, py) = e.dyn_ref::<MouseEvent>().map(|m| (m.client_x(), m.client_y())).unwrap_or_default();
        move_items.extend([Item::Sep, Item::Act { icon: Some("board"), tint: Some("#0891b2".into()), label: t("card.other_board"), kbd: None, hint: None, run: Rc::new(move || {
            if let Some(items) = boards.borrow_mut().take() {
                crate::menu::open_at(px, py, std::iter::once(Item::Head(t("card.other_board_head"))).chain(items).collect());
            }
        }) }]);
    }
    let mut agents: Vec<String> = cards.iter().filter_map(|c| s(c, "assignee").strip_prefix("agent:").map(String::from)).collect();
    agents.sort();
    agents.dedup();
    let agent_items: Vec<Item> = std::iter::once((t("card.any_agent"), "agent".to_string()))
        .chain(agents.into_iter().map(|a| (a.clone(), format!("agent:{a}"))))
        .map(|(label, who)| {
            let (act, id) = (act.clone(), id.to_string());
            icon_act("bot", label, move || (act.set)(id.clone(), json!({ "assignee": who.clone() })))
        })
        .collect();
    let (px, py) = e.dyn_ref::<MouseEvent>().map(|m| (m.client_x(), m.client_y())).unwrap_or_default();
    let parent_items: Vec<Item> = cards
        .iter()
        .filter(|c| s(c, "id") != id && !has(c, "source_board"))
        .map(|c| {
            let (act, id, p) = (act.clone(), id.to_string(), s(c, "id"));
            crate::menu::act(format!("#{p} {}", s(c, "title")), move || (act.set)(id.clone(), json!({ "parent": p })))
        })
        .collect();
    let items = vec![
        kbd_act("exp", t("card.open"), "Enter", {
            let (act, id) = (act.clone(), id.to_string());
            move || (act.open)(id.clone())
        }),
        Item::Sub { icon: Some("move"), label: t("card.move_to"), hint: None, items: move_items },
        Item::Sub { icon: Some("bot"), label: t("card.to_agent"), hint: None, items: agent_items },
        icon_act("branch", t("card.make_subcard"), {
            let parent_items = RefCell::new(Some(parent_items));
            move || {
                if let Some(items) = parent_items.borrow_mut().take() {
                    crate::menu::open_at(px, py, std::iter::once(Item::Head(t("card.make_subcard"))).chain(items).collect());
                }
            }
        }),
        kbd_act("copy", t("card.copy_link"), "Ctrl L", {
            let (bid, id) = (board_id.to_string(), id.to_string());
            move || copy_card_link(&bid, &id)
        }),
        Item::Sep,
        icon_act("archive", t("card.archive"), {
            let (act, id) = (act.clone(), id.to_string());
            move || (act.set)(id.clone(), json!({ "archived": true }))
        }),
    ];
    crate::menu::open(e, items);
    if let Some(m) = crate::menu::current() {
        let _ = m.class_list().add_1("cardm");
        let (bid, id) = (board_id.to_string(), id.to_string());
        listen(&m, "keydown", false, move |e| {
            let ctrl = prop(&e, "ctrlKey").as_bool().unwrap_or(false);
            if ctrl && key(&e).eq_ignore_ascii_case("l") {
                e.prevent_default();
                crate::menu::close();
                copy_card_link(&bid, &id);
            }
        });
    }
}

/// Puts the card's address (`<origin><path>#/b/<board>/c/<card>`) on the clipboard and says so.
fn copy_card_link(board: &str, id: &str) {
    let loc = window().location();
    let base = format!("{}{}", loc.origin().unwrap_or_default(), loc.pathname().unwrap_or_default());
    let link = format!("{base}#/b/{}/c/{}", enc(board), enc(id));
    crate::dom::copy(&link);
    crate::ui::toast(&t("card.link_copied"));
}

/// Opens the column menu under its ··· button (see `menu::open_under_end`): "Collapse column" with "only for you" under it (private to the person), "Rename column" (see `rename`), "Ideas and future" (its cards stay out of Today; a check when it is on, and a click turns it on or off), "Wait for my yes" (agents start its cards only after an approval; it works the same way) and, when `archive` holds the column's card count, "Archive column" with a line saying it leaves the board with its cards; then the section "Column color" with the six swatches (the current one marked; a click sets it); then the section "Move all to…" with one entry per other column, led by its color.
fn menu(e: &web_sys::Event, key: &str, act: &Rc<BoardAct>, archive: Option<usize>) {
    use crate::menu::{dot_act, hint_act, icon_act, swatches, Item};
    e.stop_propagation();
    let Some(btn) = e.current_target().and_then(|t| t.dyn_into::<Element>().ok()) else { return };
    let on = |f: Rc<dyn Fn(String)>| {
        let k = key.to_string();
        move || f(k.clone())
    };
    let (a1, k1) = (act.clone(), key.to_string());
    let mut items = vec![hint_act("fold", t("col.collapse"), t("col.collapse_hint"), on(act.fold.clone())), icon_act("type", t("col.rename"), move || rename(&k1, &a1))];
    let is_later = current_lanes().iter().any(|l| l.key == key && l.later);
    let (a3, k3) = (act.clone(), key.to_string());
    items.push(Item::Act {
        icon: Some("bolt"),
        tint: None,
        label: t("col.later"),
        kbd: is_later.then(|| "✓".to_string()),
        hint: Some(t("col.later_hint")),
        run: Rc::new(move || (a3.later)(k3.clone(), !is_later)),
    });
    let gated = crate::data().is_some_and(|d| arr(get(&d, "board"), "approval_columns").iter().any(|k| k == key));
    let (a4, k4) = (act.clone(), key.to_string());
    items.push(Item::Act {
        icon: Some("check"),
        tint: None,
        label: t("col.gate"),
        kbd: gated.then(|| "✓".to_string()),
        hint: Some(t("col.gate_hint")),
        run: Rc::new(move || (a4.gate)(k4.clone(), !gated)),
    });
    if let Some(n) = archive {
        items.push(hint_act("archive", t("col.archive"), tf("col.archive_hint", &[("n", &n)]), on(act.archive.clone())));
    }
    let now = current_lanes().iter().find(|l| l.key == key).map(lane_color).unwrap_or_default();
    let (a2, k2) = (act.clone(), key.to_string());
    items.extend([Item::Sep, Item::Head(t("col.color")), swatches(&SWATCHES, &now, move |c| (a2.color)(k2.clone(), c)), Item::Sep, Item::Head(t("col.move_all"))]);
    items.extend(current_lanes().into_iter().filter(|l| l.key != key).map(|l| {
        let (act, from, to) = (act.clone(), key.to_string(), l.key.clone());
        dot_act(lane_color(&l), col_name(&l.key), move || (act.move_all)(from.clone(), to.clone()))
    }));
    crate::menu::open_under_end(&btn, items);
    if let Some(m) = crate::menu::current() {
        let _ = m.class_list().add_1("colm");
    }
}

/// Turns the name in the head of column `key` into a field holding it: Enter or leaving the field saves a changed, non-empty name through `act.rename` (shown at once), Esc puts the name back unchanged; both keys give the focus to the column's menu button.
fn rename(key: &str, act: &Rc<BoardAct>) {
    let Some(name) = crate::dom::doc().query_selector(&format!(".col[data-col=\"{key}\"] .ch .cn")).ok().flatten() else { return };
    let old = name.text_content().unwrap_or_default();
    let input: HtmlInputElement = el("input.cn-in").a("aria-label", t("col.rename")).e().unchecked_into();
    input.set_value(&old);
    let done = Rc::new(std::cell::Cell::new(false));
    let finish: Rc<dyn Fn(bool)> = {
        let (input, name, act, key) = (input.clone(), name.clone(), act.clone(), key.to_string());
        Rc::new(move |save| {
            if done.replace(true) {
                return;
            }
            let v = input.value().trim().to_string();
            let _ = input.replace_with_with_node_1(&name);
            if save && !v.is_empty() && v != old {
                name.set_text_content(Some(&v));
                (act.rename)(key.clone(), v);
            }
        })
    };
    let f1 = finish.clone();
    let dots = format!(".col[data-col=\"{key}\"] .ch .dots");
    listen(&input, "keydown", false, move |e| {
        let k = key_of(&e);
        if k != "Enter" && k != "Escape" {
            return;
        }
        if k == "Escape" {
            e.stop_propagation();
        }
        f1(k == "Enter");
        if let Some(b) = crate::dom::qs(&dots) {
            focus(&b);
        }
    });
    listen(&input, "blur", false, move |_| finish(true));
    let _ = name.replace_with_with_node_1(&input);
    focus(&input);
    input.select();
}

/// Returns the glyph of who a card is for: the robot for an agent (any, or a named one), the person otherwise.
pub(crate) fn who_icon(who: &str) -> &'static str {
    if who.starts_with("agent") { "bot" } else { "user" }
}

/// Returns the key of a keyboard event.
fn key_of(e: &web_sys::Event) -> String {
    key(e)
}

/// Opens the dropdown of the ▾ beside "+ Add a card" under button `btn` of column `col`: Divider and Link, each a glyph without a box and a short line saying what it is (the choice opens `add_form` for that kind in place of the add row the column shows by then, since a redraw may have replaced it), then "Import from another board" (see `import::item`).
fn add_menu(btn: &Element, col: &str, act: &Rc<BoardAct>) {
    use crate::menu::hint_act;
    let mut items: Vec<_> = [("split", "divider", "add.divider", "add.divider_hint"), ("chain", "link", "add.link", "add.link_hint")]
        .into_iter()
        .map(|(ic, kind, label, hint)| {
            let (k, act) = (col.to_string(), act.clone());
            hint_act(ic, t(label), t(hint), move || {
                if let Some(row) = crate::dom::qs(&format!(".col[data-col=\"{}\"] .addr", css_escape(&k))) {
                    add_form(&row, &k, &act, kind);
                }
            })
        })
        .collect();
    items.extend([crate::menu::Item::Sep, crate::import::item()]);
    crate::menu::open_under(btn, items);
    if let Some(m) = crate::menu::current() {
        let _ = m.class_list().add_1("addm");
    }
}

/// Returns what brings form `form` of column `col`, with what was typed in it, back in place of the add row the column shows now, for a card the server refused; nothing when the column has another form open or is gone.
fn reopen(form: &Element, col: &str) -> Rc<dyn Fn()> {
    let (form, at) = (form.clone(), format!(".col[data-col=\"{}\"] .addr", css_escape(col)));
    Rc::new(move || {
        let Some(row) = crate::dom::qs(&at) else { return };
        let _ = row.replace_with_with_node_1(&form);
        if let Some(i) = q(&form, "input") {
            focus(&i);
        }
    })
}

/// Puts the add row `row` back in place of its open form `form`; a focus that was in the form goes to its button.
fn close_form(form: &Element, row: &Element) {
    let held = crate::dom::doc().active_element().is_some_and(|a| form.contains(Some(&a)));
    let _ = form.replace_with_with_node_1(row);
    if let Some(b) = q(row, "button").filter(|_| held) {
        focus(&b);
    }
}

/// Replaces the add row `row` of column `col` with the card form: title, description, who the card is for (a dropdown, see `ui::dropdown`: you by default; the glyph turns into the robot for an agent), a due date (see `datefield::date_field`) with an optional time and a priority (see `ui::priority_dropdown`; none by default); a date typed but not complete or not real keeps the form open on it. Enter in any field (Shift+Enter breaks a line in the description) or the Create button adds the card through `act.add` with the description as its text, when the title is not empty, and brings the row back, until the server refuses the card (see `reopen`), as Esc does, or leaving the form with title and description empty. The title and the description typed are kept as a draft (see `mine::keep_draft`), so the form opens with them after a reload, until the card is created or Esc.
fn card_form(row: &Element, col: &str, act: &Rc<BoardAct>) {
    let who_icon_el = icon(who_icon("user"));
    let who = {
        let ic = who_icon_el.clone();
        let options = [("user", "assign.user"), ("agent", "assign.agent"), ("", "assign.none")].into_iter().map(|(v, l)| (v.to_string(), t(l))).collect();
        crate::ui::dropdown(&t("f.for"), "user", options, move |v| {
            if let Some(u) = ic.query_selector("use").ok().flatten() {
                let _ = u.set_attribute("href", &format!("#i-{}", who_icon(&v)));
            }
        })
        .cls("for")
        .cls("aw")
    };
    let _ = who.0.prepend_with_node_1(&who_icon_el);
    let form = el("div.addf.full")
        .c(el("input.at").a("aria-label", t("col.add_title")).a("placeholder", t("col.add_title")))
        .c(el("textarea.ad").a("rows", "2").a("aria-label", t("drawer.description")).a("placeholder", t("add.desc")))
        .c(el("div.ar")
            .c(who)
            .c(el("label.chip.due").c(icon("cal")).c(crate::datefield::date_field("", &t("f.due")).cls("ay")).c(el("input.ah").a("type", "time").a("aria-label", t("f.due_time"))))
            .c(crate::ui::priority_dropdown(&t("f.priority"), "", |_| {}).cls("ap")))
        .c(el("div.ar").c(el("span.hint").c(t("add.hint"))).c(el("button.ok").a("type", "button").c(t("add.create"))))
        .e();
    let get: Rc<dyn Fn(&str) -> String> = {
        let f = form.clone();
        Rc::new(move |c| f.query_selector(c).ok().flatten().and_then(|e| prop(e.as_ref(), "value").as_string()).unwrap_or_default().trim().to_string())
    };
    let slot = format!("{}/add/{col}", crate::board());
    if let Some([title, text]) = crate::mine::draft(&slot).and_then(|j| serde_json::from_str::<[String; 2]>(&j).ok()) {
        for (c, v) in [(".at", title), (".ad", text)] {
            if let Some(i) = q(&form, c) {
                let _ = js_sys::Reflect::set(&i, &"value".into(), &v.into());
            }
        }
    }
    {
        let (get, slot) = (get.clone(), slot.clone());
        listen(&form, "input", false, move |_| {
            let v = [get(".at"), get(".ad")];
            crate::mine::keep_draft(&slot, v.iter().any(|x| !x.is_empty()).then(|| json!(v).to_string()));
        });
    }
    let back: Rc<dyn Fn()> = {
        let (form, row) = (form.clone(), row.clone());
        Rc::new(move || {
            crate::mine::keep_draft(&slot, None);
            close_form(&form, &row);
        })
    };
    let submit: Rc<dyn Fn()> = {
        let (get, act, k, f, back) = (get.clone(), act.clone(), col.to_string(), form.clone(), back.clone());
        Rc::new(move || {
            let title = get(".at");
            if title.is_empty() {
                return;
            }
            let typed = get(".ay");
            let day = crate::datefield::page_iso(&typed).unwrap_or_default();
            if day.is_empty() && !typed.is_empty() {
                if let Some(i) = f.query_selector(".ay").ok().flatten() {
                    focus(&i);
                }
                return;
            }
            let (who, hm, md) = (get(".aw"), get(".ah"), get(".ad"));
            let mut fields = json!({"assignee": if who.is_empty() { Value::Null } else { json!(who) }});
            if !day.is_empty() {
                fields["due"] = json!(if hm.is_empty() { day } else { format!("{day}T{hm}") });
            }
            if !md.is_empty() {
                fields["md"] = json!(md);
            }
            if let Ok(p) = get(".ap").parse::<f64>() {
                fields["priority"] = json!(p);
            }
            back();
            (act.add)(k.clone(), title, fields, reopen(&f, &k));
        })
    };
    let (b1, s1) = (back.clone(), submit.clone());
    listen(&form, "keydown", false, move |e| match key(&e).as_str() {
        "Escape" => {
            e.stop_propagation();
            b1();
        }
        "Enter" if !e.dyn_ref::<web_sys::KeyboardEvent>().is_some_and(|k| k.shift_key()) => {
            e.prevent_default();
            s1();
        }
        _ => {}
    });
    if let Some(ok) = form.query_selector(".ok").ok().flatten() {
        listen(&ok, "click", false, move |_| submit());
    }
    let f2 = form.clone();
    listen(&form, "focusout", false, move |_| {
        let (b, g, f) = (back.clone(), get.clone(), f2.clone());
        set_timeout(0, move || {
            let inside = crate::dom::doc().active_element().is_some_and(|a| f.contains(Some(&a)));
            if !inside && crate::menu::current().is_none() && g(".at").is_empty() && g(".ad").is_empty() {
                b();
            }
        });
    });
    let _ = row.replace_with_with_node_1(&form);
    if let Some(i) = form.query_selector(".at").ok().flatten() {
        focus(&i);
    }
}

/// Replaces the add row with an inline form for a card of `kind` in column `col`: one title field for a card ("") or a divider, or an address field and an optional name for a link (an address without a scheme gets `https://`; with no name the title is its host). Enter adds it through `act.add` and brings the button back, as Esc does, or leaving the form with every field empty.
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
            close_form(&form, &btn);
        })
    };
    for input in &inputs {
        let (b1, all, act, k, f) = (back.clone(), inputs.clone(), act.clone(), col.to_string(), form.clone());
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
            b1();
            (act.add)(k.clone(), title, fields, reopen(&f, &k));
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

/// The gap a drag holds open: the `.cards` list it sits in, the drop index it stands for (see `drop_index`), and its `div.slot`.
type Gap = Rc<RefCell<Option<(Element, usize, Element)>>>;

/// Returns a `div.slot` `h` pixels tall, the empty place a dragged card will take; with `open` it grows in from nothing (the gap moving to a new place), without it it stands at once (the place the card has just left).
fn slot(h: f64, open: bool) -> Element {
    el("div.slot").cls(if open { "open" } else { "" }).a("aria-hidden", "true").style(format!("height:{h}px")).e()
}

/// Closes gap `s`: it shrinks to nothing and leaves the page when that ends, or leaves at once when the person asked for reduced motion (no animation runs then).
fn shut(s: &Element) {
    if window().match_media("(prefers-reduced-motion: reduce)").ok().flatten().is_some_and(|m| m.matches()) {
        return s.remove();
    }
    let _ = s.class_list().add_1("shut");
    let gone = s.clone();
    listen(s, "animationend", false, move |_| gone.remove());
}

/// Wires drag and drop. From the task after `dragstart` on, the dragged card leaves its column and a gap as tall as the card's layout height (not the pressed, scaled-down box) stands where it will land: in its own place at first, then, over a column, before the card at the drop index (see `drop_index`), the old gap closing as the new one opens. The place it came from stays marked (`div.hole`) while the gap is elsewhere, and is the gap again when the pointer comes back to it. A whole copy of the card follows the pointer (see `fly::lift`). Every column takes a dragged card wherever the pointer enters it, the gap included. A drop on any column puts the card in the gap at once and saves the move to the gap's column and index (to the column under the pointer and its drop index when no gap is open): in another column the card goes there with a rank between its new neighbours; in the same column only the rank changes. On For you a same-column drop stores the person's order and a drop on Done delivers the card. Linked cards only change column. The end of the drag, dropped or not, takes every gap, the marked place and every column highlight away and shows the card again.
fn wire_drag(board: &Element, data: Rc<Value>, act: Rc<BoardAct>) {
    let drag: Rc<RefCell<Option<String>>> = Rc::default();
    let gap: Gap = Rc::default();
    let home: Gap = Rc::default();
    let tall: Rc<Cell<f64>> = Rc::default();
    for card in qsa(board, ".c[draggable=true]") {
        let (d1, c1, g1, h1, t1) = (drag.clone(), card.clone(), gap.clone(), home.clone(), tall.clone());
        listen(&card, "dragstart", false, move |e| {
            if let Some(d) = e.dyn_ref::<DragEvent>() {
                crate::fly::lift(&c1, d);
            }
            let id = c1.get_attribute("data-id").unwrap_or_default();
            *d1.borrow_mut() = Some(id.clone());
            let _ = c1.class_list().add_1("dragging");
            t1.set(window().get_computed_style(&c1).ok().flatten().and_then(|st| st.get_property_value("height").ok()).and_then(|h| h.trim_end_matches("px").parse().ok()).unwrap_or_else(|| c1.get_bounding_client_rect().height()));
            let (c, d, g, h, t) = (c1.clone(), d1.clone(), g1.clone(), h1.clone(), t1.clone());
            set_timeout(0, move || {
                let Some(list) = c.parent_element() else { return };
                if d.borrow().is_none() {
                    return;
                }
                let _ = c.class_list().add_1("lift");
                let at = qsa(&list, ".c").iter().position(|x| x == &c).unwrap_or(0);
                let s = slot(t.get(), false);
                let _ = c.before_with_node_1(&s);
                *h.borrow_mut() = Some((list.clone(), at, s.clone()));
                if g.borrow().is_some() {
                    return s.set_class_name("hole");
                }
                *g.borrow_mut() = Some((list, at, s));
            });
            if let Some(dt) = e.dyn_ref::<DragEvent>().and_then(|d| d.data_transfer()) {
                let _ = dt.set_data("text/plain", &id);
                dt.set_effect_allowed("move");
            }
        });
        let (d2, c2, g2, h2, b2) = (drag.clone(), card.clone(), gap.clone(), home.clone(), board.clone());
        listen(&card, "dragend", false, move |_| {
            let _ = c2.class_list().remove_1("dragging");
            let _ = c2.class_list().remove_1("lift");
            *d2.borrow_mut() = None;
            *g2.borrow_mut() = None;
            *h2.borrow_mut() = None;
            for s in qsa(&b2, ".slot, .hole") {
                s.remove();
            }
            for c in qsa(&b2, ".col.drop") {
                let _ = c.class_list().remove_1("drop");
            }
        });
    }
    for col in qsa(board, ".col") {
        let (d1, c1, g1, h1, t1) = (drag.clone(), col.clone(), gap.clone(), home.clone(), tall.clone());
        listen(&col, "dragover", false, move |e| {
            let Some(id) = d1.borrow().clone() else { return };
            e.prevent_default();
            let _ = c1.class_list().add_1("drop");
            let Some(list) = q(&c1, ".cards") else { return };
            let y = e.dyn_ref::<MouseEvent>().map(|m| m.client_y() as f64).unwrap_or(0.0);
            let i = drop_index(&c1, y, &id);
            let mut g = g1.borrow_mut();
            if g.as_ref().is_some_and(|(l, k, _)| *l == list && *k == i) {
                return;
            }
            let from = h1.borrow().clone();
            if let Some((_, _, old)) = g.take() {
                if from.as_ref().is_some_and(|(_, _, s)| *s == old) {
                    old.set_class_name("hole");
                } else {
                    shut(&old);
                }
            }
            if let Some((l, k, s)) = from.filter(|(l, k, _)| *l == list && *k == i) {
                s.set_class_name("slot");
                *g = Some((l, k, s));
                return;
            }
            let s = slot(t1.get(), true);
            let next: Option<web_sys::Node> = qsa(&list, ".c").into_iter().filter(|x| x.get_attribute("data-id").as_deref() != Some(id.as_str())).nth(i).map(Into::into);
            let _ = list.insert_before(&s, next.as_ref());
            *g = Some((list, i, s));
        });
        let d4 = drag.clone();
        listen(&col, "dragenter", false, move |e| {
            if d4.borrow().is_some() {
                e.prevent_default();
            }
        });
        let c2 = col.clone();
        listen(&col, "dragleave", false, move |e| {
            let related = prop(&e, "relatedTarget").dyn_into::<web_sys::Node>().ok();
            if !c2.contains(related.as_ref()) {
                let _ = c2.class_list().remove_1("drop");
            }
        });
        let (d3, c3, g3, b3, data, act) = (drag.clone(), col.clone(), gap.clone(), board.clone(), data.clone(), act.clone());
        listen(&col, "drop", false, move |e| {
            e.prevent_default();
            let _ = c3.class_list().remove_1("drop");
            let Some(id) = d3.borrow_mut().take() else { return };
            let cards = arr(&data, "cards");
            let Some(c) = cards.iter().find(|x| s(x, "id") == id) else { return };
            let y = e.dyn_ref::<MouseEvent>().map(|m| m.client_y() as f64).unwrap_or(0.0);
            let held = g3.borrow_mut().take();
            let (key, i) = match &held {
                Some((list, at, gs)) => {
                    if let Some(card) = q(&b3, &format!(".c[data-id=\"{}\"]", css_escape(&id))) {
                        let _ = gs.replace_with_with_node_1(&card);
                    }
                    (list.closest(".col").ok().flatten().and_then(|x| x.get_attribute("data-col")).unwrap_or_default(), *at)
                }
                None => (c3.get_attribute("data-col").unwrap_or_default(), drop_index(&c3, y, &id)),
            };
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
