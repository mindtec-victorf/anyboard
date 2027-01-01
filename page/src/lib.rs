mod actions;
mod api;
mod archive;
mod board;
mod card;
mod cloud;
mod compose;
mod crew;
mod datefield;
mod deadlines;
mod dom;
mod drawer;
mod filters;
mod fly;
mod guess;
mod home;
mod i18n;
mod import;
mod keys;
mod links;
mod live;
mod md;
mod menu;
mod mine;
mod outbox;
mod palette;
mod panel;
mod picker;
mod router;
mod session;
mod share;
mod sites;
mod spent;
mod table;
mod tags;
mod templates;
mod timeline;
mod today;
mod ui;
mod val;

use board::{col_name, column_cards, current_lanes, render_board, BoardAct, BoardOpts};
use dom::{by_id, clear_timeout, css_escape, doc, el, focus, icon, key, listen, local_get, local_set, modal, qs, qsa, scroll_near, set_timeout, spawn, window};
use drawer::{close_drawer, drawer_open, open_drawer, DrawerOpts};
use home::{load_home, render_home, HomeData, HomeOpts};
use i18n::{t, tf};
use palette::{open_palette, PalAction, PalBoard, PalOpts};
use picker::{apply_background, close_picker, load_builtins, toggle_picker};
use router::{go, go_to, on_route, Route};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use table::{render_table, TableOpts};
use timeline::{render_timeline, TimelineOpts};
use ui::{toast, toast_action};
use val::{arr, get, has, s};
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{Element, HtmlInputElement, HtmlTextAreaElement};

type Seen = (Rc<Value>, HashMap<String, (String, String)>);

#[derive(Default)]
struct S {
    route: Route,
    data: Option<Rc<Value>>,
    requests: HashMap<String, (String, String)>,
    seen: HashMap<String, Seen>,
    home: Option<Rc<HomeData>>,
    show_archived: bool,
    filter: String,
    only: Option<HashSet<String>>,
    filter_error: String,
    sort: Option<(String, i32)>,
    sel: Option<String>,
    view: String,
    rows: Vec<Value>,
    rendered: String,
    filter_timer: i32,
    refresh_timer: i32,
    entering: f64,
    holding: bool,
    pending: bool,
    undrawn: bool,
    own: f64,
    behind: bool,
    people: Vec<String>,
}

thread_local! {
    static STATE: RefCell<S> = RefCell::new(S::default());
}

/// Reads the page state.
fn with<R>(f: impl FnOnce(&S) -> R) -> R {
    STATE.with(|s| f(&s.borrow()))
}

/// Changes the page state.
fn upd<R>(f: impl FnOnce(&mut S) -> R) -> R {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

/// Returns whether route `name` is a place of Today: everything (`today`), what is for the person (`foryou`), the deadlines (`deadlines`), the cleanup (`cleanup`) or a decision (`decision`).
fn in_today(name: &str) -> bool {
    matches!(name, "today" | "foryou" | "deadlines" | "cleanup" | "decision")
}

/// Returns the board id of the current route (`user` for For you), or "" at home.
fn board() -> String {
    with(|s| s.route.board.clone().unwrap_or_default())
}

/// Returns the current board payload, when a board is shown.
pub(crate) fn data() -> Option<Rc<Value>> {
    with(|s| s.data.clone())
}

/// Returns the boards of the home as the last `/api/boards` answer listed them.
pub(crate) fn rows() -> Vec<Value> {
    with(|s| s.rows.clone())
}

/// Returns whether the server runs behind AnyBoard Cloud (`/api/config` carries `behind`), where a guest cannot move a card to another board.
pub(crate) fn behind() -> bool {
    with(|s| s.behind)
}

/// Draws the home again, when it is the view shown.
pub(crate) fn home_again() {
    if with(|s| s.route.name == "home" && s.home.is_some()) {
        draw(false);
    }
}

/// Returns whether the current board takes no writes (a read-only board other than For you).
fn readonly() -> bool {
    data().is_some_and(|d| has(&d, "readonly") && s(&d, "kind") != "user")
}

/// Returns whether the shown board is For you, whose menu offers neither saving as a template nor archiving.
fn for_you() -> bool {
    data().is_some_and(|d| s(&d, "kind") == "user")
}

/// Applies the saved theme (light or dark) or, with none saved, follows the system.
fn apply_theme() {
    let dark = window().match_media("(prefers-color-scheme: dark)").ok().flatten().is_some_and(|m| m.matches());
    let theme = local_get("devboard.theme").unwrap_or_else(|| if dark { "dark".into() } else { "light".into() });
    if let Some(root) = doc().document_element() {
        let _ = root.set_attribute("data-theme", &theme);
    }
}

/// Returns the route without its open card.
fn without_card() -> Route {
    with(|s| Route { card: None, ..s.route.clone() })
}

/// Renders the top bar. On the left, what changes what is on screen: home button (the white squares of the logo), the board name, whose menu switches board, starts a new one, saves the board as a template (also behind AnyBoard Cloud, for who can edit it) or archives it (see `templates::name_menu`), the board/table/timeline toggle and the filters (see `filter_bar`; not on For you's list). In the middle, the search, which opens the palette. On the right, information and settings: the sync indicator (when a board syncs with the Cloud), links with their favorites, Archived and background (on a regular board; the home has only the background), sharing (behind AnyBoard Cloud), Today with how many cards wait for the person and the profile menu. Narrow windows show the settings as icons, named by their tooltip, and a phone keeps them and the views in a menu (see `more`). A redraw keeps the focused control of the bar with its caret and the scroll of the filter panel.
fn render_top() {
    let (route, d, view) = with(|s| (s.route.clone(), s.data.clone(), cur_view(s)));
    let day = in_today(&route.name);
    let on_board = !matches!(route.name.as_str(), "home" | "deadlines" | "today") && d.is_some();
    let title = if day {
        t("today.title")
    } else {
        d.as_ref().map(|d| s(get(d, "board"), "title")).filter(|x| !x.is_empty()).or_else(|| rows().iter().find(|r| s(r, "id") == board()).map(|r| s(r, "title"))).unwrap_or_else(board)
    };
    let mac = window().navigator().platform().unwrap_or_default().starts_with("Mac");
    let mut parts: Vec<dom::El> = vec![el("button.logo").a("aria-label", t("top.home")).a("title", t("top.home")).on("click", |_| go("#/")).c(icon("mark"))];
    let dl = route.name == "deadlines";
    parts.push(if on_board || day || route.board.is_some() {
        let t2 = title.clone();
        el("button.pill#tb-name").a("aria-haspopup", "menu").a("aria-expanded", "false").on("click", move |e| {
            e.stop_propagation();
            if let Some(b) = e.current_target().and_then(|x| x.dyn_into::<Element>().ok()) {
                let _ = b.set_attribute("aria-expanded", "true");
                menu::open_under(&b, templates::name_menu(board(), t2.clone(), on_board && !readonly() && !for_you()));
                if let Some(m) = menu::current() {
                    let _ = m.class_list().add_1("bn");
                }
            }
        }).c(icon("board")).c(&title).c(el("span.chev").c(icon("chev")))
    } else {
        el("span.pill").c(icon("board")).c(t("home.title"))
    });
    let btn = |id: &str, key: &'static str, v: &'static str, label: String, ic: &str, on: bool| {
        el("button").a("id", id).cls(if on { "on" } else { "" }).a("aria-pressed", if on { "true" } else { "false" }).a("aria-label", label).on("click", move |_| set_view(key, v)).c(icon(ic))
    };
    if dl {
        let table = view_of(PRAZOS_VIEW) == "table";
        parts.push(el("div.icons").a("role", "group").a("aria-label", t("top.view")).c(btn("tb-list", PRAZOS_VIEW, "board", t("deadlines.list"), "list", !table)).c(btn("tb-table", PRAZOS_VIEW, "table", t("tab.table"), "table", table)));
    }
    if on_board {
        let mine = route.name == "foryou";
        let key = if mine { MINE_VIEW } else { BOARD_VIEW };
        parts.push(el("div.icons").a("role", "group").a("aria-label", t("top.view")).c(mine.then(|| btn("tb-list", key, "list", t("deadlines.list"), "list", view == "list"))).c(btn("tb-board", key, "board", t("tab.board"), "board", view == "board")).c(btn("tb-table", key, "table", t("tab.table"), "table", view == "table")).c(btn("tb-timeline", key, "timeline", t("tab.timeline"), "timeline", view == "timeline")));
    }
    if let Some(d) = d.as_ref().filter(|_| on_board && view != "list") {
        parts.push(filter_bar(d));
    }
    parts.push(el("button.search").on("click", |_| palette()).a("aria-label", t("pal.label")).c(icon("search")).c(t("top.search")).c(el("kbd").c(if mac { "⌘K" } else { "Ctrl K" })));
    parts.extend(cloud::indicator());
    if route.name == "home" {
        parts.push(el("button.pill#tb-bg").a("aria-haspopup", "dialog").on("click", |e| {
            e.stop_propagation();
            let Some(anchor) = e.current_target().and_then(|t| t.dyn_into::<Element>().ok()) else { return };
            let done: Rc<dyn Fn()> = Rc::new(|| {
                close_picker();
                refresh();
            });
            spawn(toggle_picker(anchor, picker::HOME.into(), picker::home_background(), done));
        }).cls("cfg").a("title", t("bg.title")).c(icon("img")).c(el("span.l").c(t("bg.title"))));
    }
    if let Some(d) = d.as_ref().filter(|d| on_board && s(d, "kind") == "board") {
        parts.extend(links::top(board(), get(d, "board"), Rc::new(refresh)));
        parts.push(el("button.pill#tb-arch").a("aria-haspopup", "dialog").on("click", |e| {
            e.stop_propagation();
            if let Some(b) = e.current_target().and_then(|t| t.dyn_into::<Element>().ok()) {
                archive::toggle(&b, board(), Rc::new(refresh));
            }
        }).cls("cfg").a("title", t("arch.title")).c(icon("archive")).c(el("span.l").c(t("arch.title"))));
        let bg = get(get(d, "board"), "background").clone();
        parts.push(el("button.pill").a("aria-haspopup", "dialog").on("click", move |e| {
            e.stop_propagation();
            let Some(anchor) = e.current_target().and_then(|t| t.dyn_into::<Element>().ok()) else { return };
            let done: Rc<dyn Fn()> = Rc::new(|| {
                close_picker();
                refresh();
            });
            spawn(toggle_picker(anchor, board(), bg.clone(), done));
        }).cls("cfg").a("title", t("bg.title")).c(icon("img")).c(el("span.l").c(t("bg.title"))));
    }
    if d.as_ref().is_some_and(|d| on_board && s(d, "kind") == "board") {
        parts.extend(share::top(&board()));
    }
    if on_board || dl || route.name == "home" {
        parts.push(more());
    }
    parts.push(el("button.pill.foryou-pill").on("click", |_| go("#/hoje")).c(icon("inbox")).c(t("today.title")).c(el("b#tb-waiting").c(today::badge())));
    parts.push(el("button.me#profile").a("aria-label", t("top.profile")).a("aria-haspopup", "menu").on("click", |e| {
        if let Some(b) = e.current_target().and_then(|t| t.dyn_into::<Element>().ok()) {
            let item = match deadlines::late_text() {
                Some(late) => menu::kbd_act("cal", t("deadlines.title"), late, || go("#/prazos")),
                None => menu::icon_act("cal", t("deadlines.title"), || go("#/prazos")),
            };
            menu::open_under_end(&b, cloud::profile_items(item));
        }
    }).c(cloud::avatar()));
    let Some(top) = by_id("top") else { return };
    let held = doc().active_element().filter(|e| top.contains(Some(e))).map(|e| (selection(&e), dom::Spot::of(e)));
    let scrolled = by_id("fpanel").map_or(0, |p| p.scroll_top());
    top.replace_children_with_node_0();
    dom::add(&top, parts.into());
    if let Some(p) = by_id("fpanel") {
        p.set_scroll_top(scrolled);
    }
    if let Some((range, _)) = held.filter(|(_, spot)| spot.back()) {
        if let (Some((from, to)), Some(e)) = (range, doc().active_element()) {
            select_text(&e, from, to);
        }
    }
}

/// Returns the "···" button a phone shows in place of the views, the filters, the search, the links, Archived and the background (see `render_top`), which do not fit its bar: a menu with one entry per hidden button, which presses it. The search and the filters are listed only while the bar hides them, and the button carries a dot, and says so, while a filter is on.
fn more() -> dom::El {
    let filtered = with(|s| !s.filter.trim().is_empty()) && data().is_some();
    let label = if filtered { format!("{} · {}", t("capa.more"), t("filter.on")) } else { t("capa.more") };
    el("button.pill#tb-more").cls(if filtered { "dot" } else { "" }).a("aria-haspopup", "menu").a("aria-label", &label).a("title", &label).on("click", |e| {
        e.stop_propagation();
        let (Some(b), Some(top)) = (e.current_target().and_then(|x| x.dyn_into::<Element>().ok()), by_id("top")) else { return };
        let shown = |x: &Element| x.matches(".search,#fbtn").unwrap_or(false) && x.get_bounding_client_rect().width() > 0.0;
        let items = dom::qsa(&top, ".search, .icons button, #fbtn, .cfg:not(.sy)").into_iter().filter(|x| !shown(x)).map(|x| {
            let ic = match x.id().as_str() {
                "tb-list" => "list",
                "tb-board" => "board",
                "tb-table" => "table",
                "tb-timeline" => "timeline",
                "links-btn" => "link",
                "tb-arch" => "archive",
                "fbtn" => "filter",
                _ if x.class_list().contains("search") => "search",
                _ => "img",
            };
            let label = x.get_attribute("title").or_else(|| x.get_attribute("aria-label")).unwrap_or_default();
            menu::icon_act(ic, label, move || {
                let x = x.clone();
                set_timeout(0, move || {
                    if let Some(x) = x.dyn_ref::<web_sys::HtmlElement>() {
                        x.click();
                    }
                });
            })
        }).collect();
        menu::open_under_end(&b, items);
    }).c("···")
}

const BOARD_VIEW: &str = "devboard.view";
const PRAZOS_VIEW: &str = "devboard.view.prazos";

const MINE_VIEW: &str = "devboard.view.foryou";

/// Returns the view saved under `key`: the boards' view (`BOARD_VIEW`, kept in the page state), the deadlines' own (`PRAZOS_VIEW`, `board` for the list until the person picks the table) or For you's own (`MINE_VIEW`, `list` until the person picks another).
fn view_of(key: &str) -> String {
    if key == BOARD_VIEW { with(|s| s.view.clone()) } else { local_get(key).unwrap_or_else(|| String::from(if key == MINE_VIEW { "list" } else { "board" })) }
}

/// Returns the view the route of `st` shows its cards in: For you's own (`MINE_VIEW`) or the boards' one.
fn cur_view(st: &S) -> String {
    if st.route.name == "foryou" { view_of(MINE_VIEW) } else { st.view.clone() }
}

/// Switches the view saved under `key` (board, table or timeline for the boards; list or table for the deadlines; any of the four for For you; each with its own key so one never changes the other), remembering the choice, and redraws. For you's list shows no selection, so opening it drops the selected card.
fn set_view(key: &'static str, v: &str) {
    if view_of(key) == v {
        return;
    }
    if key == BOARD_VIEW {
        upd(|s| s.view = v.to_string());
    }
    if v == "list" {
        upd(|s| s.sel = None);
    }
    local_set(key, v);
    draw(true);
}

/// Reads the board list again and, when it changed, redraws the home or, on any other view, the top bar alone (so an entrance under way is not cut), unless the person holds a card or nothing is drawn yet.
async fn load_rows() {
    let Some(rows) = api::get("/api/boards").await.ok().and_then(|v| v.as_array().cloned()) else { return };
    let redraw = upd(|s| {
        let new = s.rows != rows;
        s.rows = rows;
        new && !s.holding && !s.rendered.is_empty()
    });
    if redraw {
        if with(|s| s.route.name == "home") { draw(false) } else { render_top() }
    }
}

/// Loads what the current route needs, asking at once for everything that does not depend on another answer: at home the board list and Today (see `today::load`), whose numbers its first tile shows; in the places of Today, Today and the cards with a due date (see `deadlines::keep`); on a board (For you included) its payload and the open requests by card, kept for the next visit (see `at_hand`). Outside home the board list is read in the background (see `load_rows`), so no view waits for it. Runs an active filter again. Returns whether anything changed; an answer that arrives after the person moved to another place, or that was read while a write of theirs was going on (see `guess::fresh`), is dropped.
async fn fetch_route() -> Result<bool, api::ApiErr> {
    let route = with(|s| s.route.clone());
    let left = || with(|s| s.route.name != route.name || s.route.board != route.board);
    let name = route.name.as_str();
    if name == "home" {
        let mark = guess::mark();
        let (boards, _) = home::both(api::get("/api/boards"), today::load()).await;
        let rows = boards?.as_array().cloned().unwrap_or_default();
        upd(|s| s.rows = rows.clone());
        let h = load_home(rows).await;
        if left() || (!guess::fresh(mark) && with(|s| s.home.is_some())) {
            return Ok(false);
        }
        upd(|s| {
            s.home = Some(Rc::new(h));
            s.data = None;
        });
        return Ok(true);
    }
    spawn(load_rows());
    let mut changed = false;
    if in_today(name) {
        let (due, day) = home::both(deadlines::fetch(), today::load()).await;
        changed = due.is_some_and(deadlines::keep) | day;
    } else {
        today::soon();
    }
    if left() {
        return Ok(false);
    }
    match name {
        "cleanup" => changed |= mine::load_cleanup().await,
        "decision" => changed |= mine::load_decision(route.board.as_deref().unwrap_or_default()).await?,
        _ => {}
    }
    if left() {
        return Ok(false);
    }
    if in_today(name) && name != "foryou" {
        upd(|s| s.data = None);
        return Ok(true);
    }
    let id = route.board.clone().unwrap_or_default();
    let b = dom::enc(&id);
    let (data, asks) = (format!("/api/b/{b}"), format!("/api/b/{b}/requests"));
    let mark = guess::mark();
    let (d, reqs) = home::both(api::get(&data), api::get(&asks)).await;
    let d = Rc::new(d?);
    if !guess::fresh(mark) {
        return Ok(false);
    }
    if !drawer_open() {
        guess::settled();
    }
    let mut requests = HashMap::new();
    for m in reqs.ok().and_then(|v| v.as_array().cloned()).unwrap_or_default() {
        requests.entry(s(&m, "card")).or_insert((s(&m, "by"), s(&m, "text")));
    }
    upd(|s| s.seen.insert(id, (d.clone(), requests.clone())));
    if left() {
        return Ok(false);
    }
    upd(|s| {
        changed |= s.data.as_deref() != Some(&*d) || s.requests != requests;
        s.data = Some(d);
        s.requests = requests;
    });
    if with(|s| !s.filter.is_empty()) {
        run_filter().await;
        changed = true;
    }
    Ok(changed)
}

const ENTRANCE: f64 = 1160.0;
const ECHO: f64 = 2000.0;

/// Numbers what enters with view `t` in reading order, in the CSS variable `--i` that delays each entrance: the lines and tiles from top to bottom across their groups, and on a board each card after the one above it and after the column to its left; from a number on they enter together, so the end never waits long.
fn cascade(t: &Element) {
    let put = |e: &Element, i: usize| {
        if let Some(h) = e.dyn_ref::<web_sys::HtmlElement>() {
            let _ = h.style().set_property("--i", &i.to_string());
        }
    };
    for (i, e) in qsa(t, ".fh, .tile, tr, .pz-g, .pz-r").iter().enumerate() {
        put(e, i.min(24));
    }
    for (c, col) in qsa(t, ".col").iter().enumerate() {
        put(col, (c * 2).min(12));
        for (k, card) in qsa(col, ".cards > .c").iter().enumerate() {
            put(card, (c * 2 + k + 1).min(14));
        }
    }
}

/// Closes the open menu unless the person is working in it (see `menu::close_idle`) and renders the current view (see `paint`).
fn draw(enter: bool) {
    menu::close_idle();
    paint(enter);
}

/// Moves each "Add a card" form open in the view `old` to the same column of the view `new`, in place of its add row, so a redraw keeps what the person is typing. A column that is gone, folded or read-only in `new` drops its form.
fn carry_forms(old: &Element, new: &Element) {
    for form in qsa(old, ".col[data-col] .addf") {
        let key = form.closest(".col").ok().flatten().and_then(|c| c.get_attribute("data-col"));
        let col = qsa(new, ".col[data-col]").into_iter().find(|c| c.get_attribute("data-col") == key);
        if let Some(row) = col.and_then(|c| c.query_selector(".addr").ok().flatten()) {
            let _ = row.replace_with_with_node_1(&form);
        }
    }
}

/// Returns the start and end of the text selected in field `e` (the caret when both are equal), or None when `e` is not a text field.
fn selection(e: &Element) -> Option<(u32, u32)> {
    if let Some(i) = e.dyn_ref::<HtmlInputElement>() {
        return i.selection_start().ok().flatten().zip(i.selection_end().ok().flatten());
    }
    let a = e.dyn_ref::<HtmlTextAreaElement>()?;
    a.selection_start().ok().flatten().zip(a.selection_end().ok().flatten())
}

/// Selects the text of field `e` between `from` and `to` (see `selection`).
fn select_text(e: &Element, from: u32, to: u32) {
    if let Some(i) = e.dyn_ref::<HtmlInputElement>() {
        let _ = i.set_selection_range(from, to);
    } else if let Some(a) = e.dyn_ref::<HtmlTextAreaElement>() {
        let _ = a.set_selection_range(from, to);
    }
}

/// Names what the page shows, `title`, in the browser tab and in the heading that only a screen reader finds.
fn name_page(title: &str) {
    doc().set_title(&format!("{title} · devboard"));
    if let Some(h) = dom::by_id("title") {
        h.set_text_content(Some(title));
    }
}

/// Renders the current view into `#view` at once, leaving an open menu as it is, keeping the focus where it was (see `dom::Spot`), with the caret of a field, and, when redrawing the same view, the scroll of the board, its columns, the table and the home; `enter` makes the columns, rows or tiles rise in one after another (the top bar and the background stay still). While the data of the current route has not arrived (the route changed during a load), it draws nothing: the load of that route draws it.
fn paint(enter: bool) {
    render_top();
    let active = doc().active_element();
    let focus_id = active.as_ref().map(Element::id).filter(|i| !i.is_empty());
    let range = active.as_ref().and_then(selection);
    let (route, view) = with(|s| (s.route.clone(), cur_view(s)));
    let node = if route.name == "home" {
        let Some(h) = with(|s| s.home.clone()) else { return };
        name_page(&t("home.title"));
        spawn(async { apply_background(&picker::home_background(), "home").await });
        render_home(&h, HomeOpts {
            show_archived: with(|s| s.show_archived),
            toggle_archived: Rc::new(|| {
                upd(|s| s.show_archived = !s.show_archived);
                draw(false);
            }),
            open: Rc::new(open_tile),
            changed: Rc::new(refresh),
        })
    } else if route.name == "today" {
        name_page(&t("today.title"));
        spawn(async { apply_background(&picker::home_background(), "home").await });
        today::render()
    } else if route.name == "deadlines" {
        name_page(&t("today.title"));
        spawn(async { apply_background(&picker::home_background(), "home").await });
        let table = (view_of(PRAZOS_VIEW) == "table").then(|| {
            render_table(&deadlines::payload(), TableOpts {
                only: None,
                sort: with(|s| s.sort.clone()),
                selected: None,
                on_sort: Rc::new(|k, dir| {
                    upd(|s| s.sort = Some((k, dir)));
                    draw(false);
                }),
                open: Rc::new(|id| deadlines::open(&id)),
            })
        });
        deadlines::render(table)
    } else if route.name == "cleanup" || route.name == "decision" {
        let clean = route.name == "cleanup";
        name_page(&t(if clean { "clean.title" } else { "dec.title" }));
        spawn(async { apply_background(&picker::home_background(), "home").await });
        if clean { mine::cleanup() } else { mine::decision() }
    } else {
        let Some(d) = data() else { return };
        let title = if route.name == "foryou" { t("today.title") } else { Some(s(get(&d, "board"), "title")).filter(|x| !x.is_empty()).unwrap_or_else(board) };
        name_page(&title);
        if s(&d, "kind") == "board" {
            session::remember(&board());
        }
        let (bg, b) = if route.name == "foryou" { (picker::home_background(), "home".to_string()) } else { (get(get(&d, "board"), "background").clone(), board()) };
        spawn(async move { apply_background(&bg, &b).await });
        let shown = if view == "list" {
            mine::render()
        } else if view == "table" {
            let (only, sort, sel) = with(|s| (s.only.clone(), s.sort.clone(), s.sel.clone()));
            el("div").style("height:100%").c(render_table(&d, TableOpts {
                only,
                sort,
                selected: sel,
                on_sort: Rc::new(|k, dir| {
                    upd(|s| s.sort = Some((k, dir)));
                    draw(false);
                }),
                open: Rc::new(open_card),
            })).e()
        } else if view == "timeline" {
            let (only, sel) = with(|s| (s.only.clone(), s.sel.clone()));
            el("div").style("height:100%").c(render_timeline(&d, TimelineOpts { only, selected: sel, open: Rc::new(open_card) })).e()
        } else {
            let (requests, sel, only) = with(|s| (s.requests.clone(), s.sel.clone(), s.only.clone()));
            render_board(d, BoardOpts { requests, selected: sel, only, folded: folded_cols(), board: board(), act: board_actions() })
        };
        if route.name == "foryou" && view != "list" { today::over(shown) } else { shown }
    };
    let Some(view_el) = by_id("view") else { return };
    let spot = dom::Spot::now().filter(|p| p.inside(&view_el));
    let mut scrolls: Vec<(String, Option<String>, i32, i32)> = Vec::new();
    if !enter {
        for e in qsa(&view_el, "#board, #table, #timeline, .home, .col[data-col] .cards") {
            let k = if e.id().is_empty() { e.class_name() } else { e.id() };
            let col = e.closest(".col").ok().flatten().and_then(|c| c.get_attribute("data-col"));
            scrolls.push((k, col, e.scroll_left(), e.scroll_top()));
        }
    }
    if !enter && view_el.get_attribute("data-board").as_deref() == Some(board().as_str()) {
        carry_forms(&view_el, &node);
    }
    view_el.replace_children_with_node_1(&node);
    let _ = view_el.set_attribute("data-board", &board());
    for (k, col, left, top) in scrolls {
        let sel = match col {
            Some(c) => format!(".col[data-col=\"{c}\"] .cards"),
            None if k.starts_with("home") => ".home".into(),
            None => format!("#{k}"),
        };
        let found = if node.matches(&sel).unwrap_or(false) { Some(node.clone()) } else { node.query_selector(&sel).ok().flatten() };
        if let Some(e) = found {
            e.set_scroll_left(left);
            e.set_scroll_top(top);
        }
    }
    if enter {
        let target = if node.matches(".board,.tablewrap,.home").unwrap_or(false) { Some(node.clone()) } else { node.query_selector(".board,.tablewrap").ok().flatten() };
        if let Some(t) = target {
            let _ = t.class_list().add_1("enter");
            cascade(&t);
            upd(|s| s.entering = dom::now() + ENTRANCE);
        }
    }
    let _ = view_el.set_attribute("aria-label", &doc().title());
    let draws = view_el.get_attribute("data-draws").and_then(|d| d.parse::<u64>().ok()).unwrap_or(0) + 1;
    let _ = view_el.set_attribute("data-ready", "1");
    let _ = view_el.set_attribute("data-route", &hash_or_root());
    let _ = view_el.set_attribute("data-draws", &draws.to_string());
    if let Some(e) = active.filter(|e| e.closest(".addf").ok().flatten().is_some() && node.contains(Some(e))) {
        focus(&e);
        if let Some((from, to)) = range {
            select_text(&e, from, to);
        }
    }
    if let Some(id) = focus_id {
        if let Some(e) = doc().get_element_by_id(&id) {
            if Some(&e) != doc().active_element().as_ref() {
                focus(&e);
                if let Some((from, to)) = range {
                    select_text(&e, from, to);
                }
            }
        }
    }
    if let Some(p) = spot.filter(|_| dom::focus_lost()) {
        p.back();
    }
}

/// Returns the location hash, or `#/` when there is none.
fn hash_or_root() -> String {
    let h = router::current();
    if h.is_empty() { "#/".into() } else { h }
}

/// Returns the Filters button of the top bar with its panel, for the board, table and timeline of `d` (see `filters::bar`).
fn filter_bar(d: &Value) -> dom::El {
    let (filter, err, found) = with(|s| (s.filter.clone(), s.filter_error.clone(), s.only.as_ref().map(HashSet::len)));
    filters::bar(d, &filter, &err, found, Rc::new(on_filter))
}

/// Updates the filter text and, after 150 ms without typing, filters the cards and redraws.
fn on_filter(txt: String) {
    upd(|s| s.filter = txt);
    clear_timeout(with(|s| s.filter_timer));
    let id = set_timeout(150, || {
        spawn(async {
            run_filter().await;
            draw(false);
        })
    });
    upd(|s| s.filter_timer = id);
}

/// Asks the server which cards of the current board match the filter (the query language, restricted to this board; on For you, to the person's cards, as `board:card`) and keeps their ids; an invalid query keeps the last result and shows the error. An answer that comes after the person went to another board or typed something else is left out.
async fn run_filter() {
    let q = with(|s| s.filter.trim().to_string());
    if q.is_empty() {
        upd(|s| {
            s.only = None;
            s.filter_error.clear();
        });
        return;
    }
    let user = data().is_some_and(|d| s(&d, "kind") == "user");
    let asked = q.clone();
    let query = if user { q } else { format!("{q} board:{}", board()) };
    let at = board();
    let found = api::search(&query).await;
    if board() != at || with(|s| s.filter.trim() != asked) {
        return;
    }
    match found {
        Ok(found) => {
            let only: HashSet<String> = found.iter().map(|r| if user { format!("{}:{}", s(r, "board"), s(get(r, "card"), "id")) } else { s(get(r, "card"), "id") }).collect();
            upd(|s| {
                s.only = Some(only);
                s.filter_error.clear();
            });
        }
        Err(e) => upd(|s| s.filter_error = e.msg()),
    }
}

/// Moves a card of the current board to a column (and rank), says where it went or why it could not, and refreshes; a For you card is moved on its own board (see `source`), and nothing happens on a read-only board.
fn move_card(id: String, col: String, rank: Option<f64>) {
    if readonly() {
        return;
    }
    spawn(async move {
        let (b, id) = source(&id);
        match actions::move_card(&b, &id, &col, rank).await {
            Ok(Some(v)) => match arr(&v, "warnings").first() {
                Some(_) => toast(&tf("toast.moved_open", &[("col", &col_name(&col))])),
                None => toast(&tf("toast.moved", &[("col", &col_name(&col))])),
            },
            Ok(None) => {}
            Err(e) if e.status == 409 => toast(&t("toast.move_conflict")),
            Err(e) => toast(&tf("toast.move_fail", &[("err", &e.msg())])),
        }
    });
}

/// Returns the write actions of the board view.
/// Returns the `localStorage` key that holds which columns the person folded on the current board.
fn fold_key() -> String {
    format!("devboard.fold.{}", board())
}

/// Returns the keys of the columns the person folded on the current board.
fn folded_cols() -> HashSet<String> {
    local_get(&fold_key()).into_iter().flat_map(|v| v.split(',').filter(|c| !c.is_empty()).map(String::from).collect::<Vec<_>>()).collect()
}

/// Folds or unfolds a column for the person only and redraws, saving the set of folded columns in `localStorage` under `fold_key` and never writing to the board.
fn toggle_fold(key: &str) {
    let mut set = folded_cols();
    if !set.remove(key) {
        set.insert(key.to_string());
    }
    let mut cols: Vec<String> = set.into_iter().collect();
    cols.sort();
    local_set(&fold_key(), &cols.join(","));
    draw(false);
}

/// Returns the next free number for a card of board `d`: the one the server says, which counts the archived cards the page does not show, or the one after the highest card shown when that is more.
pub(crate) fn next_id(d: &Value) -> i64 {
    let shown = arr(d, "cards").iter().filter_map(|c| s(c, "id").parse::<i64>().ok()).max().unwrap_or(0).max(0) + 1;
    shown.max(d["next_id"].as_i64().unwrap_or(0))
}

fn board_actions() -> Rc<BoardAct> {
    Rc::new(BoardAct {
        open: Rc::new(open_card),
        fold: Rc::new(|key| toggle_fold(&key)),
        move_to: Rc::new(move_card),
        order: Rc::new(|ids| write("user".into(), vec![json!({"op": "user_order", "cards": ids})], t("toast.reordered"))),
        add: Rc::new(|col, title, mut fields, refused| {
            let d = data().expect("board data");
            let n = next_id(&d);
            if col != "todo" {
                fields["status"] = json!(col);
            }
            let regular = fields.get("kind").is_none();
            if regular && fields.get("assignee").is_none() {
                fields["assignee"] = json!("user");
            }
            let md = fields.as_object_mut().and_then(|o| o.remove("md")).unwrap_or(Value::Null);
            let msg = tf("toast.added", &[("id", &n)]);
            spawn(async move {
                if !write_now(board(), vec![json!({"op": "add", "card": n.to_string(), "title": title, "fields": fields, "md": md})], msg).await {
                    refused();
                } else if regular {
                    open_card(n.to_string());
                }
            });
        }),
        color: Rc::new(|key, color| write(board(), vec![json!({"op": "column", "key": key, "color": color})], t("toast.column_color"))),
        rename: Rc::new(|key, title| write(board(), vec![json!({"op": "column", "key": key, "title": title})], t("toast.column_renamed"))),
        later: Rc::new(|key, on| {
            let msg = tf(if on { "toast.column_later" } else { "toast.column_not_later" }, &[("col", &col_name(&key))]);
            write(board(), vec![json!({"op": "column", "key": key, "later": on})], msg);
        }),
        gate: Rc::new(|key, on| {
            let msg = tf(if on { "toast.column_gate" } else { "toast.column_no_gate" }, &[("col", &col_name(&key))]);
            write(board(), vec![json!({"op": "column", "key": key, "approval": on})], msg);
        }),
        archive: Rc::new(|key| {
            let msg = tf("toast.column_archived", &[("col", &col_name(&key))]);
            write_undo(vec![json!({"op": "column", "key": key, "archived": true})], msg, vec![json!({"op": "column", "key": key, "archived": false})], col_name(&key));
        }),
        set: Rc::new(|id, changes| {
            let d = data().expect("board data");
            let etag = arr(&d, "cards").iter().find(|c| s(c, "id") == id).map(|c| s(c, "etag")).unwrap_or_default();
            let archives = changes["archived"] == json!(true);
            let op = vec![json!({"op": "set", "card": id, "changes": changes, "etag": etag})];
            if !archives {
                return write(board(), op, t("toast.saved"));
            }
            write_undo(op, tf("toast.card_archived", &[("id", &id)]), vec![json!({"op": "set", "card": id, "changes": {"archived": false}})], format!("#{id}"));
        }),
        move_all: Rc::new(|from, to| {
            let d = data().expect("board data");
            let list: Vec<Value> = column_cards(&d, &from, None).iter().filter(|c| !has(c, "source_board")).map(|c| json!({"op": "move", "card": s(c, "id"), "status": to})).collect();
            if !list.is_empty() {
                let msg = tf("toast.moved_all", &[("n", &list.len()), ("col", &col_name(&to))]);
                write(board(), list, msg);
            }
        }),
    })
}

/// Sends ops to board `b`, which shows them at once (see `api::ops`); says `ok` on success and the server's message on failure. Returns once the ops were answered, with whether they were written.
pub(crate) async fn write_now(b: String, list: Vec<Value>, ok: String) -> bool {
    match api::ops(&b, list).await {
        Ok(_) => {
            toast(&ok);
            true
        }
        Err(e) => {
            toast(&tf("toast.fail", &[("err", &e.msg())]));
            false
        }
    }
}

/// Draws the view again after a write shown ahead of the server, once the person lets go of the card they hold.
fn redraw() {
    if with(|s| s.rendered.is_empty()) {
        return;
    }
    if !with(|s| s.holding) {
        return draw(false);
    }
    upd(|s| {
        s.undrawn = true;
        s.pending = true;
    });
    set_timeout(40, || {
        if !with(|s| s.holding) && upd(|s| std::mem::take(&mut s.undrawn)) {
            draw(false);
        }
    });
}

/// Shows `ops` on the board being viewed before the server answers them (see `guess::board`) and returns what was shown before, for `take_back`; None when they change nothing in view.
pub(crate) fn foresee(b: &str, ops: &[Value]) -> Option<Rc<Value>> {
    if ops.iter().any(|op| s(op, "op") == "archive") {
        foresee_row(b, "archived", json!(true));
    }
    let before = data()?;
    let after = Rc::new(guess::board(&before, b, ops)?);
    show_data(after);
    redraw();
    Some(before)
}

/// Makes `d` the payload of the board being viewed, now and on the next visit.
fn show_data(d: Rc<Value>) {
    upd(|s| {
        if let Some(x) = s.route.board.clone().and_then(|b| s.seen.get_mut(&b)) {
            x.0 = d.clone();
        }
        s.data = Some(d);
    });
}

/// Puts back the board shown before a refused write (see `foresee`), unless the person moved to another one.
pub(crate) fn take_back(before: Option<Rc<Value>>) {
    let Some(before) = before else { return };
    let id = |d: &Value| s(get(d, "board"), "id");
    if data().is_some_and(|d| id(&d) == id(&before)) {
        show_data(before);
        redraw();
    }
}

/// Shows field `k` of home row `id` as `v` before the server answers.
pub(crate) fn foresee_row(id: &str, k: &str, v: Value) {
    let Some(mut h) = with(|s| s.home.as_deref().cloned()) else { return };
    let Some(r) = h.rows.iter_mut().find(|r| s(r, "id") == id) else { return };
    r[k] = v;
    upd(|s| s.home = Some(Rc::new(h)));
    if with(|s| s.route.name == "home") {
        redraw();
    }
}

/// Runs `write_now` in the background.
pub(crate) fn write(b: String, list: Vec<Value>, ok: String) {
    spawn(async move {
        write_now(b, list, ok).await;
    });
}

/// Runs `write_now` with `list` on the current board in the background and, once written, says `ok` with Undo (see `ui::toast_undo`), which writes `back` and says that `what` is on the board again.
fn write_undo(list: Vec<Value>, ok: String, back: Vec<Value>, what: String) {
    let b = board();
    spawn(async move {
        if write_now(b.clone(), list, ok.clone()).await {
            ui::toast_undo(&ok, move || write(b.clone(), back.clone(), tf("arch.restored", &[("what", &what)])));
        }
    });
}

/// Opens a card of the current board in the drawer by changing the route.
fn open_card(id: String) {
    upd(|s| s.sel = Some(id.clone()));
    go_to(&with(|s| Route { card: Some(id), ..s.route.clone() }));
}

/// Opens the board of a home tile (For you for its own tile).
fn open_tile(row: Value) {
    if s(&row, "kind") == "user" { go("#/for-you") } else { go(&format!("#/b/{}", dom::enc(&s(&row, "id")))) }
}

/// Returns the drawer options for the current board: read-only as the board, closing goes back to the board's route, changes refresh the page.
fn drawer_opts(tab: Option<String>, compose: bool) -> DrawerOpts {
    DrawerOpts { on_close: Rc::new(|| go_to(&without_card())), on_changed: Rc::new(refresh), readonly: readonly(), tab, compose }
}

/// Returns whether what route `r` shows was loaded before, so it can be drawn before its data is asked for again: the home, Today, the deadlines, and For you as a list.
fn at_hand(r: &Route) -> bool {
    match r.name.as_str() {
        "home" => with(|s| s.home.is_some()),
        "today" => today::loaded(),
        "deadlines" => today::loaded() && deadlines::loaded(),
        "cleanup" => today::loaded() && mine::cleanup_loaded(),
        "decision" => today::loaded() && mine::decision_loaded(r.board.as_deref().unwrap_or_default()),
        "foryou" if with(cur_view) == "list" => today::loaded(),
        _ => with(|s| s.seen.contains_key(r.board.as_deref().unwrap_or_default())),
    }
}

/// Answers a click at once while a view loads for the first time: the top bar of route `r`, no card open, and gray blocks in the shape of the view (tiles, lines or columns) under a moving bar.
fn waiting(r: &Route) {
    upd(|s| {
        s.data = None;
        s.rendered.clear();
    });
    close_drawer();
    render_top();
    let Some(v) = by_id("view") else { return };
    let (kind, count) = match r.name.as_str() {
        "home" => ("tiles", 8),
        name if in_today(name) => ("lines", 7),
        _ => ("cols", 5),
    };
    let blocks: Vec<dom::El> = (0..count).map(|_| el("i")).collect();
    v.replace_children_with_node_1(&el("div.skel").cls(kind).a("role", "status").a("aria-label", t("load.wait")).c(blocks).e());
    let _ = v.remove_attribute("data-ready");
}

/// Shows in place of the view that it could not be loaded, and why (see `ApiErr::msg`).
fn failed(e: &api::ApiErr) {
    let Some(v) = by_id("view") else { return };
    v.replace_children_with_node_1(&el("div.home").c(el("div.hero").c(el("h2").c(t("load.fail"))).c(el("p").c(e.msg()))).e());
    let _ = v.set_attribute("data-ready", "1");
    let _ = v.set_attribute("data-route", &hash_or_root());
}

/// Renders a route: a view already loaded in this page (see `at_hand`) is drawn at once and brought up to date in the background; any other loads its data, draws the view (animated when the view kind changes) and opens or closes the drawer; a route that fails to load shows the error, and a card that cannot be opened goes back to its board with a notice. A route on the view already drawn (only the open card differs) opens or closes the drawer at once, marks the selected card, and reloads the view in the background (see `refresh`).
async fn show(r: Route) {
    let key = format!("{}:{}", r.name, r.board.clone().unwrap_or_default());
    let changed = with(|s| s.rendered != key);
    upd(|s| {
        if changed {
            s.filter.clear();
            s.only = None;
            s.filter_error.clear();
            s.sel = None;
        }
        s.route = r.clone();
    });
    if !changed {
        if let Some(card) = &r.card {
            mark(card);
        }
        open_route_card(r.card).await;
        if let Some(v) = by_id("view") {
            let _ = v.set_attribute("data-route", &hash_or_root());
        }
        return refresh();
    }
    if at_hand(&r) {
        upd(|s| {
            let seen = r.board.as_deref().and_then(|b| s.seen.get(b).cloned());
            s.data = seen.as_ref().map(|x| x.0.clone()).or_else(|| (r.name == "foryou").then(|| Rc::new(json!({"kind": "user"}))));
            s.requests = seen.map(|x| x.1).unwrap_or_default();
            s.rendered = key;
        });
        draw(true);
        open_route_card(r.card).await;
        return refresh();
    }
    waiting(&r);
    let loaded = fetch_route().await;
    if with(|s| s.route.name != r.name || s.route.board != r.board) {
        return;
    }
    if let Err(e) = loaded {
        return failed(&e);
    }
    upd(|s| s.rendered = key);
    draw(changed);
    open_route_card(r.card).await;
}

/// Opens `card` of the current board in the drawer and makes it the selection, or closes the drawer when `card` is None; a card that cannot be opened goes back to its board with a notice: that it is not there when the server says so, else that it could not be read, with a button that tries again.
async fn open_route_card(card: Option<String>) {
    if let Some(card) = card {
        upd(|s| s.sel = Some(card.clone()));
        if let Err(e) = open_drawer(&board(), &card, drawer_opts(None, false)).await {
            if e.status == 404 {
                toast(&tf("drawer.missing", &[("id", &card)]));
            } else {
                let again = card.clone();
                toast_action(&format!("{}: {}", t("load.fail"), e.msg()), &t("cloud.retry"), move || open_card(again.clone()));
            }
            go_to(&without_card());
        }
    } else {
        close_drawer();
    }
}

/// Tracks whether the person holds a card (from pressing it until the mouse is released or the drag ends); a refresh asked for meanwhile runs once they let go.
fn track_holding() {
    listen(&window(), "pointerdown", true, |e| {
        let on_card = e.target().and_then(|t| t.dyn_into::<Element>().ok()).and_then(|t| t.closest(".c").ok().flatten()).is_some();
        upd(|s| s.holding = on_card);
    });
    let release = |_| {
        let was = upd(|s| {
            s.holding = false;
            std::mem::take(&mut s.pending)
        });
        if was {
            refresh();
        }
    };
    listen(&window(), "pointerup", true, release);
    listen(&window(), "dragend", true, release);
}

/// Reloads the current route's data and redraws in place (no animation) when it changed (see `fetch_route`), at most every 250 ms, after the entrance of the view ends (so it is not cut) and never while the person holds a card (it runs once they let go); an open drawer reloads its card. The redraw closes an untouched menu, except while a write of the person goes on or was just answered (see `refresh_own`).
pub(crate) fn refresh() {
    clear_timeout(with(|s| s.refresh_timer));
    let wait = with(|s| s.entering - dom::now()).clamp(250.0, ENTRANCE);
    let id = set_timeout(wait as i32, || {
        spawn(async {
            if with(|s| s.holding) {
                return upd(|s| s.pending = true);
            }
            let changed = match fetch_route().await {
                Ok(changed) => changed,
                Err(e) if e.status == 404 => {
                    let gone = board();
                    upd(|s| s.seen.remove(&gone));
                    return failed(&e);
                }
                Err(_) => return,
            };
            if with(|s| s.holding) {
                return upd(|s| {
                    s.pending = true;
                    s.undrawn |= changed;
                });
            }
            let own = !guess::idle() || dom::now() < with(|s| s.own);
            if changed || upd(|s| std::mem::take(&mut s.undrawn)) {
                if own { paint(false) } else { draw(false) }
            }
            if let Some(card) = with(|s| s.route.card.clone()).filter(|_| drawer_open()) {
                let _ = open_drawer(&board(), &card, drawer_opts(None, false)).await;
            }
        })
    });
    upd(|s| s.refresh_timer = id);
}

/// Refreshes the view after a write of the person was answered (see `refresh`). For `ECHO` ms the redraws leave open the menu the person opened meanwhile, because the server also announces that write by itself, up to half a second later.
pub(crate) fn refresh_own() {
    upd(|s| s.own = dom::now() + ECHO);
    refresh();
}

/// Returns the focusable cards of the current view, as columns of ids (the table and the timeline are one column).
fn grid() -> Vec<Vec<String>> {
    let (view, home) = with(|s| (cur_view(s), s.route.name == "home"));
    let ids = |root: &JsValue, sel: &str| qsa(root, sel).iter().map(|e| e.get_attribute("data-id").unwrap_or_default()).collect::<Vec<_>>();
    if view != "board" || home {
        return vec![ids(&doc().into(), "#table tr.r, #timeline .r")];
    }
    qsa(&doc().into(), "#board .col").iter().map(|c| ids(c, ".c")).collect()
}

/// Moves the selection by columns (`dx`, skipping empty columns) or cards (`dy`) and focuses the selected card; at home it moves between tiles.
fn nav(dx: i32, dy: i32) {
    if with(|s| s.route.name == "home") {
        return nav_tiles(if dx != 0 { dx } else { dy });
    }
    let g = grid();
    let sel = with(|s| s.sel.clone()).unwrap_or_default();
    let found = g.iter().position(|col| col.contains(&sel));
    let (ci, ri) = match found {
        None => match g.iter().position(|col| !col.is_empty()) {
            Some(ci) => (ci, 0),
            None => return,
        },
        Some(ci) => {
            let ri = g[ci].iter().position(|x| *x == sel).unwrap_or(0);
            if dx != 0 {
                let mut n = ci as i32 + dx;
                while n >= 0 && (n as usize) < g.len() && g[n as usize].is_empty() {
                    n += dx;
                }
                if n < 0 || n as usize >= g.len() {
                    return;
                }
                let n = n as usize;
                (n, ri.min(g[n].len() - 1))
            } else {
                (ci, (ri as i32 + dy).clamp(0, g[ci].len() as i32 - 1) as usize)
            }
        }
    };
    select(&g[ci][ri]);
}

/// Selects card `id` of the view: marks it, focuses it and scrolls it into view.
fn select(id: &str) {
    if let Some(e) = mark(id) {
        focus(&e);
        scroll_near(&e);
    }
}

/// Makes card `id` the selection and moves the `sel` mark of the view to it; returns its element, None when the view does not show it.
fn mark(id: &str) -> Option<Element> {
    upd(|s| s.sel = Some(id.to_string()));
    for e in qsa(&doc().into(), ".c.sel,tr.r.sel") {
        let _ = e.class_list().remove_1("sel");
    }
    let esc = css_escape(id);
    let e = qs(&format!(".c[data-id=\"{esc}\"],tr.r[data-id=\"{esc}\"]"))?;
    let _ = e.class_list().add_1("sel");
    Some(e)
}

/// Moves the focus between home tiles.
fn nav_tiles(d: i32) {
    let tiles = qsa(&doc().into(), ".tile");
    if tiles.is_empty() {
        return;
    }
    let active = doc().active_element();
    let i = tiles.iter().position(|t| Some(t) == active.as_ref()).map(|i| i as i32).unwrap_or(-1);
    let n = (i + d).clamp(0, tiles.len() as i32 - 1) as usize;
    focus(&tiles[n]);
}

/// Opens the command palette with actions on the selected card (move to each column, assign to me, message), on the board (go to each column of the board view, archive) and on the typed text (a new card with it as title in To do, filter the board by it).
fn palette() {
    let d = data();
    let sel = with(|s| s.sel.clone());
    let c = d.as_ref().and_then(|d| arr(d, "cards").iter().find(|x| Some(s(x, "id")) == sel).cloned());
    let writable = !d.as_ref().is_some_and(|d| has(d, "readonly"));
    let mut actions: Vec<PalAction> = Vec::new();
    let act = |icon: &'static str, color: String, label: String, hint: &str, run: Rc<dyn Fn()>| PalAction { key: label.clone(), icon, color, label, sub: String::new(), dot: String::new(), hint: hint.into(), writes: false, run };
    if let Some(c) = c.filter(|_| writable) {
        let shown = if has(&c, "source_id") { s(&c, "source_id") } else { s(&c, "id") };
        for (i, lane) in current_lanes().into_iter().enumerate() {
            if lane.key == s(&c, "column") {
                continue;
            }
            let (id, key) = (s(&c, "id"), lane.key.clone());
            let hint = if i < 9 { (i + 1).to_string() } else { String::new() };
            actions.push(PalAction { writes: true, ..act("card", board::lane_color(&lane), tf("pal.move_to", &[("id", &shown), ("col", &col_name(&lane.key))]), &hint, Rc::new(move || move_card(id.clone(), key.clone(), None))) });
        }
        actions.push(PalAction { writes: true, ..act("user", "#2563eb".into(), tf("pal.assign_me", &[("id", &shown)]), "A", Rc::new(|| assign_to(Some("user")))) });
        actions.push(act("bot", "#c8612b".into(), tf("pal.message", &[("id", &shown)]), "M", Rc::new(message)));
    }
    let on_board = d.is_some() && with(|s| s.route.name != "home");
    if on_board && with(|s| cur_view(s) == "board") {
        for lane in current_lanes() {
            let key = lane.key.clone();
            actions.push(act("cols", board::lane_color(&lane), tf("pal.go_to", &[("col", &col_name(&lane.key))]), "", Rc::new(move || go_col(&key))));
        }
    }
    let regular = d.as_ref().is_some_and(|d| s(d, "kind") == "board");
    if let Some(d) = d.as_ref().filter(|_| regular && writable && share::admin(&board())) {
        let title = Some(s(get(d, "board"), "title")).filter(|x| !x.is_empty()).unwrap_or_else(board);
        actions.push(PalAction { writes: true, ..act("inbox", "#8a8f98".into(), tf("pal.archive", &[("title", &title)]), "", Rc::new(move || templates::archive(board(), title.clone()))) });
    }
    let can_add = on_board && regular && writable;
    let typed: Rc<dyn Fn(&str) -> Vec<PalAction>> = Rc::new(move |q: &str| {
        let mut out = Vec::new();
        if can_add {
            let q = q.to_string();
            out.push(PalAction { key: "new".into(), writes: true, sub: tf("pal.in_col", &[("col", &col_name("todo"))]), ..act("plus", "#2563eb".into(), tf("pal.new_card", &[("q", &q)]), "Alt N", Rc::new(move || (board_actions().add)("todo".into(), q.clone(), json!({}), Rc::new(|| {})))) });
        }
        if on_board {
            let q = q.to_string();
            out.push(PalAction { key: "filter".into(), ..act("filter", "#0891b2".into(), tf("pal.filter", &[("q", &q)]), "", Rc::new(move || on_filter(q.clone()))) });
        }
        out
    });
    let boards: Vec<PalBoard> = with(|s| s.rows.clone())
        .iter()
        .filter(|r| !has(r, "archived") && !has(r, "error"))
        .map(|r| PalBoard {
            id: s(r, "id"),
            title: if s(r, "kind") == "user" { t("home.for_you") } else if has(r, "title") { s(r, "title") } else { s(r, "id") },
            cards: val::n(r, "cards").map(|n| n as i64),
        })
        .collect();
    spawn(open_palette(PalOpts {
        boards,
        actions,
        typed,
        open_card: Rc::new(|b, id| go(&format!("#/b/{}/c/{}", dom::enc(&b), dom::enc(&id)))),
        open_board: Rc::new(|b| if b == "user" { go("#/for-you") } else { go(&format!("#/b/{}", dom::enc(&b))) }),
    }));
}

/// Goes to column `key` of the board view: selects its first card, or brings the column into view when it has none.
fn go_col(key: &str) {
    let col = format!("#board .col[data-col=\"{}\"]", css_escape(key));
    match qs(&format!("{col} .c")).and_then(|e| e.get_attribute("data-id")) {
        Some(id) => select(&id),
        None => {
            if let Some(e) = qs(&col) {
                scroll_near(&e);
            }
        }
    }
}

/// Returns where a write about card `id` of the current board goes as (board, card): the source card for For you, else the board itself.
fn source(id: &str) -> (String, String) {
    let d = data();
    let c = d.as_ref().and_then(|d| arr(d, "cards").iter().find(|x| s(x, "id") == id).cloned());
    match c {
        Some(c) if has(&c, "source_board") && d.as_ref().is_some_and(|d| s(d, "kind") == "user") => (actions::target_board(&board(), &c), s(&c, "source_id")),
        _ => (board(), id.to_string()),
    }
}

/// Sets who the selected card is for (`user`, `agent` or nobody).
fn assign_to(who: Option<&str>) {
    let Some(sel) = with(|s| s.sel.clone()) else { return };
    let (b, id) = source(&sel);
    write(b, vec![json!({"op": "set", "card": id, "changes": {"assignee": who}})], t("toast.assigned"));
}

/// Asks who the selected card is for (you, any agent, nobody) and sets it.
async fn assign() {
    if with(|s| s.sel.is_none()) || data().is_none() || readonly() {
        return;
    }
    let who = modal(|close| {
        let (a, b, c) = (close.clone(), close.clone(), close);
        el("div.dialog").a("role", "dialog").a("aria-modal", "true").a("aria-label", t("assign.title")).c(el("h3").c(t("assign.title")))
            .c(el("div.acts").style("justify-content:flex-start")
                .c(el("button.btn").on("click", move |_| a(json!("user"))).c(t("assign.user")))
                .c(el("button.btn.g").on("click", move |_| b(json!("agent"))).c(t("assign.agent")))
                .c(el("button.btn.g").on("click", move |_| c(json!(""))).c(t("assign.none"))))
            .e()
    })
    .await;
    if let Value::String(w) = who {
        assign_to(Some(w.as_str()).filter(|x| !x.is_empty()));
    }
}

/// Opens the selected card on its Conversation tab with the writing box focused; nothing on a read-only board, which has no such box.
fn message() {
    let Some(sel) = with(|s| s.sel.clone()).filter(|_| !readonly()) else { return };
    go_to(&with(|s| Route { card: Some(sel.clone()), ..s.route.clone() }));
    set_timeout(0, move || {
        spawn(async move {
            let _ = open_drawer(&board(), &sel, drawer_opts(Some("conversation".into()), true)).await;
        })
    });
}

/// Starts the page: theme, language, keyboard, live updates and the first route.
#[wasm_bindgen(start)]
pub fn start() {
    upd(|s| s.view = match local_get(BOARD_VIEW).as_deref() { Some(v @ ("table" | "timeline")) => v.into(), _ => "board".into() });
    apply_theme();
    if let Ok(Some(m)) = window().match_media("(prefers-color-scheme: dark)") {
        listen(&m, "change", false, |_| apply_theme());
    }
    track_holding();
    api::take_window();
    spawn(async {
        let cfg = api::get("/api/config").await.unwrap_or_default();
        upd(|s| {
            s.behind = has(&cfg, "behind");
            s.people = arr(&cfg, "people").iter().map(val::text).collect();
        });
        i18n::load(&s(&cfg, "lang")).await;
        load_builtins().await;
        listen(&window(), "keydown", true, |e| {
            let field = e.target().and_then(|x| x.dyn_into::<Element>().ok()).filter(|x| x.matches("input:not([type=checkbox],[type=radio],[type=file])").unwrap_or(false));
            if key(&e) == "Enter" && field.is_some_and(|x| x.closest("form").ok().flatten().is_none()) {
                e.prevent_default();
            }
        });
        listen(&doc(), "focusin", false, |e| {
            let card = e.target().and_then(|x| x.dyn_into::<Element>().ok()).filter(|x| x.matches("#view .c[data-id],#view tr.r[data-id]").unwrap_or(false));
            if let Some(id) = card.and_then(|x| x.get_attribute("data-id")) {
                mark(&id);
            }
        });
        keys::install_keys(keys::Keys {
            palette: Rc::new(palette),
            close: Rc::new(|| {
                filters::close();
                close_picker();
                cloud::close();
                drawer::leave();
            }),
            filter: Rc::new(filters::open_query),
            nav: Rc::new(nav),
            open: Rc::new(|| {
                let (sel, home) = with(|s| (s.sel.clone(), s.route.name == "home"));
                if let Some(id) = sel.filter(|_| !home) {
                    open_card(id);
                }
            }),
            move_to: Rc::new(|i| {
                let (sel, home) = with(|s| (s.sel.clone(), s.route.name == "home"));
                if let (Some(id), Some(lane)) = (sel.filter(|_| !home), current_lanes().get(i)) {
                    move_card(id, lane.key.clone(), None);
                }
            }),
            assign: Rc::new(|| spawn(assign())),
            message: Rc::new(message),
            home: Rc::new(|| go("#/")),
            foryou: Rc::new(|| go("#/for-you")),
            help: Rc::new(|| spawn(keys::show_help())),
        });
        cloud::install();
        card::install_tips();
        fly::install();
        drawer::install_pop();
        drawer::install_trap();
        outbox::install();
        live::subscribe(Rc::new(refresh), Rc::new(|| with(|s| s.route.board.clone().filter(|_| s.route.name != "decision"))));
        on_route(|r| spawn(show(r)));
    });
}
