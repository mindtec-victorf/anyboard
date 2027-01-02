use crate::api::{archive_board, create_board, get, ops};
use crate::board::{col_name, current_lanes, lane_color, Lane};
use crate::dom::{el, focus, icon, key, listen, q, spawn, El};
use crate::i18n::{t, tf};
use crate::menu::Item;
use crate::panel::{self, Head};
use crate::router::go;
use crate::ui::toast;
use crate::val::{arr, has, s};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::rc::Rc;
use wasm_bindgen::JsCast;
use web_sys::{Element, HtmlInputElement, HtmlSelectElement};

/// Returns the "Add column" tile that ends the board; a click opens the column templates panel under it, and the tile says `aria-expanded` (a blue dashed outline) while the panel is open.
pub fn add_tile(board: String) -> El {
    el("button.addc#add-col").a("aria-haspopup", "dialog").a("aria-expanded", crate::dom::by_id("tpl").is_some().to_string()).on("click", move |e| {
        e.stop_propagation();
        if let Some(b) = e.current_target().and_then(|t| t.dyn_into::<Element>().ok()) {
            toggle(&b, board.clone());
        }
    }).c(icon("plus")).c(t("tpl.add_column"))
}

/// Opens, or closes when it is open, the panel anchored under `anchor` that adds a column to board `board`: the column templates of every board (a click adds a column with its cards at the end), "Save a column of this board as a template" and "Empty column" (see `menu::popover`).
fn toggle(anchor: &Element, board: String) {
    let Some((panel, close)) = crate::menu::popover(anchor, "tpl", &t("tpl.title")) else { return };
    let _ = panel.class_list().add_1("tpl");
    load(panel, board, close);
}

/// Reads `GET /api/templates` and shows the list in `panel`.
fn load(panel: Element, board: String, close: Rc<dyn Fn()>) {
    spawn(async move {
        let list = get("/api/templates").await.ok().and_then(|v| v.as_array().cloned()).unwrap_or_default();
        show(&panel, list_view(&panel, &board, &list, &close));
    });
}

/// Replaces the content of `panel` with `kids` and focuses its first control.
fn show(panel: &Element, kids: Vec<El>) {
    panel.replace_children_with_node_0();
    crate::dom::add(panel, kids.into());
    match q(panel, "input, button") {
        Some(f) => focus(&f),
        None => focus(panel),
    }
}

/// Sends `op` to board `board`; on success says `ok`, closes the panel and refreshes the board, else says why and keeps it open.
fn send(board: &str, op: Value, ok: impl Fn(&Value) -> String + 'static, close: Rc<dyn Fn()>) {
    let board = board.to_string();
    spawn(async move {
        match ops(&board, vec![op.clone()]).await {
            Ok(_) => {
                toast(&ok(&op));
                close();
                crate::refresh();
            }
            Err(e) => toast(&tf("toast.fail", &[("err", &e.msg())])),
        }
    });
}

/// Returns the list view: one entry per template (the glyph of the status it keeps, the one its column shows on the board, else the template glyph; and the side stripe of its card titles in the template's color: its own, else the one of its status, see `lane_color`; name and card count), then the two other ways to add a column.
fn list_view(panel: &Element, board: &str, list: &[Value], close: &Rc<dyn Fn()>) -> Vec<El> {
    let mut out = vec![el("div.h").c(t("tpl.title"))];
    if list.is_empty() {
        out.push(el("p.empty").c(t("tpl.empty")));
    }
    for tp in list {
        let name = s(tp, "name");
        let opt = |k: &str| Some(s(tp, k)).filter(|x| !x.is_empty());
        let color = lane_color(&Lane { key: String::new(), status: opt("status"), title: None, color: crate::val::hex(tp, "color"), later: false });
        let cards = arr(tp, "cards");
        let chips: Vec<El> = cards.iter().map(|c| el("span").c(s(c, "title"))).collect();
        let op = json!({"op": "new_column", "from": {"board": s(tp, "board"), "template": name}});
        let (b, close) = (board.to_string(), close.clone());
        let n = cards.len();
        out.push(el("button.it").a("title", tf("tpl.from_board", &[("board", &s(tp, "board"))])).on("click", move |_| {
            send(&b, op.clone(), move |op| tf("tpl.added", &[("col", &s(&op["from"], "template")), ("n", &n)]), close.clone());
        }).c(el("span.tt2").c(el("span.ti").style(format!("color:{color}")).c(icon(opt("status").map_or("tpl", |st| crate::board::icon_of(Some(&st)))))).c(el("span.tn").c(&name)).c(el("small").c(tf("tpl.cards", &[("n", &n)]))))
            .c((!chips.is_empty()).then(|| el("span.cl2").style(format!("--mc:{color}")).c(chips))));
    }
    out.push(el("hr"));
    let (p2, b2, c2) = (panel.clone(), board.to_string(), close.clone());
    out.push(el("button.ft").on("click", move |_| show(&p2, save_view(&p2, &b2, &c2))).c(icon("tpl")).c(t("tpl.save")));
    let (p3, b3, c3) = (panel.clone(), board.to_string(), close.clone());
    out.push(el("button.ft.plain").on("click", move |_| show(&p3, empty_view(&p3, &b3, &c3))).c(icon("plus")).c(t("tpl.empty_column")));
    out
}

/// Returns the "Back" button that goes back to the list view.
fn back(panel: &Element, board: &str, close: &Rc<dyn Fn()>) -> El {
    let (p, b, c) = (panel.clone(), board.to_string(), close.clone());
    el("button.ghost").on("click", move |_| load(p.clone(), b.clone(), c.clone())).c(t("tpl.back"))
}

/// Returns the save view: which column, the template name (the column's name until the person types one) and what to keep (only the name and card titles, or also each card's text and attachments).
fn save_view(panel: &Element, board: &str, close: &Rc<dyn Fn()>) -> Vec<El> {
    let lanes = current_lanes();
    let first = lanes.first().map(|l| col_name(&l.key)).unwrap_or_default();
    let opts: Vec<El> = lanes.iter().map(|l| el("option").a("value", &l.key).c(col_name(&l.key))).collect();
    let name = el("input#tpl-name").a("type", "text").a("value", &first).a("aria-label", t("tpl.name")).a("maxlength", "80").e();
    let typed = Rc::new(RefCell::new(false));
    let typed2 = typed.clone();
    let name2 = name.clone();
    let select = el("select#tpl-col").a("aria-label", t("tpl.column")).on("change", move |e| {
        if *typed2.borrow() {
            return;
        }
        if let (Some(sel), Some(inp)) = (e.target().and_then(|t| t.dyn_into::<HtmlSelectElement>().ok()), name2.dyn_ref::<HtmlInputElement>()) {
            inp.set_value(&col_name(&sel.value()));
        }
    }).c(opts).e();
    listen(&name, "input", false, move |_| *typed.borrow_mut() = true);
    let scope = |v: &str, label: String, hint: String, on: bool| {
        el("label.sc").c(el("input").a("type", "radio").a("name", "tpl-scope").a("value", v).flag("checked", on)).c(el("span").c(el("span").c(label)).c(el("small").c(hint)))
    };
    let (p, b, c, sel2, name3) = (panel.clone(), board.to_string(), close.clone(), select.clone(), name.clone());
    let save = el("button.pri").on("click", move |_| {
        let key = sel2.dyn_ref::<HtmlSelectElement>().map(|x| x.value()).unwrap_or_default();
        let n = name3.dyn_ref::<HtmlInputElement>().map(|x| x.value().trim().to_string()).unwrap_or_default();
        let content = q(&p, "input[value=full]").and_then(|x| x.dyn_into::<HtmlInputElement>().ok()).is_some_and(|x| x.checked());
        if n.is_empty() {
            return toast(&t("tpl.need_name"));
        }
        let (p, b, c) = (p.clone(), b.clone(), c.clone());
        let op = json!({"op": "save_template", "key": key, "name": n, "content": content});
        spawn(async move {
            match ops(&b, vec![op]).await {
                Ok(_) => {
                    toast(&tf("tpl.saved", &[("name", &n)]));
                    load(p, b, c);
                }
                Err(e) => toast(&tf("toast.fail", &[("err", &e.msg())])),
            }
        });
    }).c(t("tpl.save_btn"));
    vec![
        el("div.h").c(t("tpl.save")),
        el("label.f").c(el("span").c(t("tpl.column"))).c(select),
        el("label.f").c(el("span").c(t("tpl.name"))).c(name),
        el("div.f").c(el("span").c(t("tpl.keep"))).c(scope("titles", t("tpl.keep_titles"), t("tpl.keep_titles_hint"), true)).c(scope("full", t("tpl.keep_full"), t("tpl.keep_full_hint"), false)),
        el("div.acts").c(back(panel, board, close)).c(save),
    ]
}

/// Returns the empty column view: the name of the new column, created at the end of the board on Enter or "Create column".
fn empty_view(panel: &Element, board: &str, close: &Rc<dyn Fn()>) -> Vec<El> {
    let name = el("input#tpl-new").a("type", "text").a("placeholder", t("tpl.new_name")).a("aria-label", t("tpl.new_name")).a("maxlength", "80").e();
    let create: Rc<dyn Fn()> = {
        let (name, b, c) = (name.clone(), board.to_string(), close.clone());
        Rc::new(move || {
            let title = name.dyn_ref::<HtmlInputElement>().map(|x| x.value().trim().to_string()).unwrap_or_default();
            if title.is_empty() {
                return toast(&t("tpl.need_name"));
            }
            send(&b, json!({"op": "new_column", "title": title}), |op| tf("tpl.created", &[("col", &s(op, "title"))]), c.clone());
        })
    };
    let c2 = create.clone();
    listen(&name, "keydown", false, move |e| {
        if key(&e) == "Enter" {
            c2();
        }
    });
    vec![
        el("div.h").c(t("tpl.empty_column")),
        el("label.f").c(name),
        el("div.acts").c(back(panel, board, close)).c(el("button.pri").on("click", move |_| create()).c(t("tpl.create"))),
    ]
}

const SAVE: &str = "btpl";
const NEW: &str = "nbd";

/// Returns the top of the name menu: a "Search board…" field and, under it, the recent boards of this browser other than `board` (see `session::recents`) under "Recent"; typing lists every active board whose title contains the text instead, and Enter opens the first. Choosing a board closes the menu and opens it.
fn switcher(board: &str) -> El {
    let list = el("div.rec").e();
    let rows: Vec<serde_json::Value> = crate::rows().into_iter().filter(|r| s(r, "kind") == "board" && !has(r, "archived")).collect();
    let title_of = |r: &serde_json::Value| Some(s(r, "title")).filter(|x| !x.is_empty()).unwrap_or_else(|| s(r, "id"));
    let current = board.to_string();
    let fill = {
        let (list, rows) = (list.clone(), rows.clone());
        Rc::new(move |text: &str| {
            let text = text.trim().to_lowercase();
            let recent = crate::session::recents();
            let shown: Vec<(&serde_json::Value, f64)> = if text.is_empty() {
                recent.iter().filter(|(id, _)| *id != current).filter_map(|(id, at)| rows.iter().find(|r| s(r, "id") == *id).map(|r| (r, *at))).take(5).collect()
            } else {
                rows.iter().filter(|r| title_of(r).to_lowercase().contains(&text)).map(|r| (r, 0.0)).collect()
            };
            let mut kids: Vec<El> = vec![];
            if text.is_empty() && !shown.is_empty() {
                kids.push(el("div.mh").c(t("btpl.recent")));
            }
            for (r, at) in shown {
                let id = s(r, "id");
                let when = if at > 0.0 { crate::ui::ago(&String::from(js_sys::Date::new(&at.into()).to_iso_string())) } else { String::new() };
                kids.push(el("button.mi").a("type", "button").on("click", move |_| {
                    crate::menu::close();
                    go(&format!("#/b/{}", crate::dom::enc(&id)));
                }).c(el("span.mi-i").data("i", "board").c(icon("board"))).c(el("span.mi-l").c(title_of(r))).c((!when.is_empty()).then(|| el("span.mi-k").c(when))));
            }
            list.replace_children_with_node_0();
            crate::dom::add(&list, kids.into());
        })
    };
    fill("");
    let (f1, l1) = (fill.clone(), list.clone());
    let input = el("input.bsr").a("type", "search").a("placeholder", t("btpl.search")).a("aria-label", t("btpl.search")).on("input", move |e| {
        if let Some(i) = e.current_target().and_then(|x| x.dyn_into::<HtmlInputElement>().ok()) {
            f1(&i.value());
        }
    }).on("keydown", move |e| {
        if key(&e) == "Enter" {
            if let Some(b) = q(&l1, "button") {
                b.unchecked_ref::<web_sys::HtmlElement>().click();
            }
        }
    });
    el("div.bsw").c(input).c(list)
}

/// Returns the items of the menu under the name of board `board` (titled `title`): the board search with the recent boards (see `switcher`), Switch board (the home), New board (the home with the new board panel open, see `new_board`; left out for who cannot create one, see `share::creates`), then, when `writable`, Save board as template (see `save_panel`) and, for who may, Archive board (see `share::admin` and `archive`).
pub fn name_menu(board: String, title: String, writable: bool) -> Vec<Item> {
    let mut items = vec![
        Item::Raw(switcher(&board)),
        Item::Sep,
        crate::menu::kbd_act("board", t("top.switch"), t("top.home"), || go("#/")),
    ];
    if crate::share::creates() {
        items.push(crate::menu::icon_act("plus", t("btpl.new_board"), || {
            go("#/");
            new_board(None);
        }));
    }
    if writable {
        let (b, tt) = (board.clone(), title.clone());
        items.push(Item::Sep);
        items.push(crate::menu::hint_act("tpl", t("btpl.save"), t("btpl.save_hint"), move || save_panel(b.clone(), tt.clone())));
        if crate::share::admin(&board) {
            items.push(crate::menu::icon_act("archive", t("btpl.archive"), move || archive(board.clone(), title.clone())));
        }
    }
    items
}

/// Archives board `board` (titled `title`), goes home and says so with Undo, which brings it back; a refused write says why and stays on the board.
pub fn archive(board: String, title: String) {
    spawn(async move {
        if let Err(e) = archive_board(&board, true).await {
            return toast(&tf("toast.fail", &[("err", &e.msg())]));
        }
        go("#/");
        crate::ui::toast_undo(&tf("btpl.archived", &[("board", &title)]), move || {
            let (b, tt) = (board.clone(), title.clone());
            spawn(async move {
                toast(&match archive_board(&b, false).await {
                    Ok(_) => tf("btpl.back", &[("board", &tt)]),
                    Err(e) => tf("toast.fail", &[("err", &e.msg())]),
                });
                crate::refresh();
            });
        });
    });
}

/// Returns a section head of a side panel: glyph `ic` in a white `.sec-i` box of color `bg`, then `label`.
fn sec(ic: &str, bg: &str, label: String) -> El {
    el("div.hd").c(el("span.sec-i").style(format!("background:{bg};color:#fff")).c(icon(ic))).c(label)
}

/// Returns "1 card" or "<n> cards".
fn cards_n(n: usize) -> String {
    if n == 1 { t("btpl.one_card") } else { tf("tpl.cards", &[("n", &n)]) }
}

/// Opens side panel `#btpl` that saves board `board` (titled `title`, the shown board) as a personal board template of this machine: the template name (the board title until the person types one); its columns, which always go, each with its glyph, color, name and card count; what to do with the cards (none, only titles, checked first, or with content and attachments); whether to keep the background, with a thumbnail, also when the board shows the automatic photo (then the template keeps that photo, sent as `auto_background`); where it is kept (this computer only, with the way to share with the team through AnyBoard Cloud; behind AnyBoard Cloud, the space keeps it and no such line shows). "Save template" sends `save_board_template`, says so and closes the panel; Cancel closes it.
fn save_panel(board: String, title: String) {
    let Some(d) = crate::data() else { return };
    let cards: Vec<Value> = arr(&d, "cards").iter().filter(|c| !has(c, "archived")).cloned().collect();
    let lanes = current_lanes();
    let n_in = |k: &str| cards.iter().filter(|c| s(c, "column") == k).count();
    let total: usize = lanes.iter().map(|l| n_in(&l.key)).sum();
    let bg = crate::val::get(crate::val::get(&d, "board"), "background").clone();
    let p = panel::open(SAVE, &t("btpl.save"));
    let close: Rc<dyn Fn()> = Rc::new(|| panel::close(SAVE));
    let head = panel::bar(Head { icon: None, title: t("btpl.save"), back: None, actions: vec![], on_close: close.clone() });
    let name = el("input#btpl-name").a("type", "text").a("value", &title).a("maxlength", "80").e();
    let cols: Vec<El> = lanes.iter().map(|l| el("div.cl3").style(format!("--mc:{}", lane_color(l))).c(icon(crate::board::icon_of(l.status.as_deref()))).c(el("span").c(col_name(&l.key))).c(el("small").c(cards_n(n_in(&l.key))))).collect();
    let scope = |v: &str, label: String, hint: String, on: bool| {
        el("label.sc").c(el("input").a("type", "radio").a("name", "btpl-cards").a("value", v).flag("checked", on)).c(el("span").c(el("span").c(label)).c(el("small").c(hint)))
    };
    let auto = bg.is_null().then(|| crate::picker::auto_pick(&board)).flatten();
    let look = (!bg.is_null() || auto.is_some()).then(|| {
        el("div").c(sec("img", "#0891b2", t("btpl.look"))).c(el("label.chk").c(el("input#btpl-bg").a("type", "checkbox").flag("checked", true)).c(t("btpl.bg")).c(el("span.thumb").style(format!("background-image:{}", crate::picker::background_css(&bg, &board, Some(600))))))
    });
    let body = el("div.btm")
        .c(el("label.lbl").a("for", "btpl-name").c(t("tpl.name")))
        .c(name.clone())
        .c(sec("cols", "#7b61ff", t("btpl.columns")))
        .c(el("div.cols").c(cols))
        .c(el("p.note").c(t("btpl.columns_note")))
        .c(sec("card", "#2563eb", t("btpl.cards")))
        .c(el("div.scope").c(scope("none", t("btpl.none"), t("btpl.none_hint"), false)).c(scope("titles", t("btpl.titles"), tf("btpl.titles_hint", &[("n", &total)]), true)).c(scope("full", t("btpl.full"), t("btpl.full_hint"), false)))
        .c(look)
        .c((!crate::behind()).then(|| el("div.loc").c(icon("monitor")).c(t("btpl.local"))))
        .c((!crate::behind()).then(|| el("div.loc").c(icon("cloud")).c(t("btpl.share")).c(el("b").a("role", "button").a("tabindex", "0").on("click", |_| crate::cloud::connect()).on("keydown", |e| {
            if matches!(key(&e).as_str(), "Enter" | " ") {
                e.prevent_default();
                crate::cloud::connect();
            }
        }).c("AnyBoard Cloud"))));
    let p2 = p.clone();
    let save = el("button.btn").a("type", "button").on("click", move |_| {
        let n = name.dyn_ref::<HtmlInputElement>().map(|x| x.value().trim().to_string()).unwrap_or_default();
        if n.is_empty() {
            return toast(&t("tpl.need_name"));
        }
        let keep = q(&p2, "input[name=btpl-cards]:checked").and_then(|x| x.dyn_into::<HtmlInputElement>().ok()).map(|x| x.value()).unwrap_or_else(|| "titles".into());
        let with_bg = q(&p2, "#btpl-bg").and_then(|x| x.dyn_into::<HtmlInputElement>().ok()).is_some_and(|x| x.checked());
        let mut op = json!({"op": "save_board_template", "name": n, "cards": keep, "background": with_bg});
        if let Some(id) = &auto {
            op["auto_background"] = json!(id);
        }
        let b = board.clone();
        spawn(async move {
            match ops(&b, vec![op]).await {
                Ok(_) => {
                    toast(&tf("btpl.saved", &[("name", &n)]));
                    panel::close(SAVE);
                }
                Err(e) => toast(&tf("toast.fail", &[("err", &e.msg())])),
            }
        });
    }).c(t("tpl.save_btn"));
    let foot = el("div.btm-acts").c(el("button.btn.g").a("type", "button").on("click", move |_| close()).c(t("ui.cancel"))).c(save);
    panel::fill(&p, head, body, Some(foot));
}

/// Opens side panel `#nbd` that creates a board: its name, then where it starts: "Blank" (the default columns) or one of the board templates of this machine, each with its glyph, name, column and card counts, its columns as chips in their colors and what it keeps (cards with titles or content, background); while the Cloud is not connected, the locked "Team templates" box that points to AnyBoard Cloud; then how to make a template. "Create board" creates it under an id made from the name (`-2`, `-3`… when taken) and opens it.
///
/// With `folder` (its stored name and the shown one), the title names that folder of the home and the board is created in it.
pub fn new_board(folder: Option<(String, String)>) {
    let p = panel::open(NEW, &t("btpl.new_board"));
    spawn(async move {
        let list = get("/api/board-templates").await.ok().and_then(|v| v.as_array().cloned()).unwrap_or_default();
        let cloud = get("/api/cloud").await.unwrap_or(Value::Null);
        if p.class_list().contains("on") {
            draw_new(&p, &list, &cloud, folder);
        }
    });
}

/// Fills the new board panel `p` with the templates `list` and the Cloud status `cloud` (see `new_board`).
fn draw_new(p: &Element, list: &[Value], cloud: &Value, folder: Option<(String, String)>) {
    let close: Rc<dyn Fn()> = Rc::new(|| panel::close(NEW));
    let head = panel::bar(Head { icon: None, title: folder.as_ref().map_or_else(|| t("btpl.new_board"), |(_, shown)| format!("{} · {shown}", t("btpl.new_board"))), back: None, actions: vec![], on_close: close.clone() });
    let name = el("input#nbd-name").a("type", "text").a("placeholder", t("btpl.board_name")).a("maxlength", "80").e();
    let pick: Rc<RefCell<String>> = Rc::default();
    let item = |key: String, color: &str, glyph: &str, title: String, count: String, chips: Vec<El>, kp: Option<El>, on: bool| {
        let pick = pick.clone();
        el("button.it").a("type", "button").a("role", "radio").a("aria-checked", on.to_string()).cls(if on { "on" } else { "" }).on("click", move |e| {
            *pick.borrow_mut() = key.clone();
            if let Some(me) = e.current_target().and_then(|x| x.dyn_into::<Element>().ok()) {
                for it in me.parent_element().map(|m| crate::dom::qsa(&m.into(), ".it")).unwrap_or_default() {
                    let _ = it.class_list().remove_1("on");
                    let _ = it.set_attribute("aria-checked", "false");
                }
                let _ = me.class_list().add_1("on");
                let _ = me.set_attribute("aria-checked", "true");
            }
        })
        .c(el("span.tt2").c(el("span.rd")).c(el("span.ti").style(format!("color:{color}")).c(icon(glyph))).c(el("span.tn").c(title)).c(el("small").c(count)))
        .c(el("span.cl2").c(chips))
        .c(kp)
    };
    let chip = |label: String, color: String| el("span").style(format!("--mc:{color}")).c(label);
    let base: Vec<El> = crate::board::COLUMNS.iter().map(|k| chip(t(&format!("col.{k}")), lane_color(&Lane { key: k.to_string(), status: Some(k.to_string()), title: None, color: None, later: false }))).collect();
    let mut models = vec![item(String::new(), "#64748b", "board", t("btpl.blank"), tf("btpl.n_cols", &[("n", &base.len())]), base, None, true)];
    for (i, tp) in list.iter().enumerate() {
        let cols = arr(tp, "columns");
        let n = arr(tp, "cards").len();
        let count = if s(tp, "keep") == "none" { tf("btpl.n_cols", &[("n", &cols.len())]) } else { format!("{} · {}", tf("btpl.n_cols", &[("n", &cols.len())]), cards_n(n)) };
        let chips: Vec<El> = cols.iter().map(|c| {
            let opt = |k: &str| Some(s(c, k)).filter(|x| !x.is_empty());
            chip(s(c, "title"), lane_color(&Lane { key: s(c, "key"), status: opt("status"), title: None, color: crate::val::hex(c, "color"), later: false }))
        }).collect();
        let (glyph, what) = match s(tp, "keep").as_str() {
            "full" => ("clip", t("btpl.kp_full")),
            "none" => ("cols", t("btpl.kp_none")),
            _ => ("list", t("btpl.kp_titles")),
        };
        let what = if has(crate::val::get(tp, "meta"), "background") { format!("{what} · {}", t("btpl.kp_bg")) } else { what };
        let color = crate::board::SWATCHES[(i + 2) % crate::board::SWATCHES.len()];
        models.push(item(s(tp, "name"), color, "tpl", s(tp, "name"), count, chips, Some(el("span.kp").c(icon(glyph)).c(what)), false));
    }
    let team = (!has(cloud, "signed") && !crate::behind()).then(|| {
        el("div")
            .c(el("div.sx").c(icon("globe")).c(t("btpl.team")))
            .c(el("div.lock")
                .c(el("div.lt").c(icon("cloud")).c(t("btpl.team_title")).c(el("span").c(t("btpl.team_badge"))))
                .c(el("p").c(t("btpl.team_body")))
                .c(el("div.ghostm").c(el("span").c(t("btpl.team_ex1"))).c(el("span").c(t("btpl.team_ex2"))).c(el("span").c(t("btpl.team_ex3"))))
                .c(el("a").a("href", "#").on("click", |e| {
                    e.prevent_default();
                    crate::cloud::connect();
                }).c(t("btpl.team_link"))))
    });
    let body = el("div.btm")
        .c(el("label.lbl").a("for", "nbd-name").c(t("btpl.board_name")))
        .c(name.clone())
        .c(el("div.lbl").c(t("btpl.start")))
        .c(el("div.sx").c(icon("monitor")).c(t("btpl.mine")))
        .c(el("div.models").a("role", "radiogroup").a("aria-label", t("btpl.start")).c(models))
        .c(team)
        .c(el("p.note").c(t("btpl.hint_a")).c(" ").c(el("b").c(t("btpl.save"))).c(" ").c(t("btpl.hint_b")));
    let create = el("button.btn").a("type", "button").on("click", move |_| {
        let title = name.dyn_ref::<HtmlInputElement>().map(|x| x.value().trim().to_string()).unwrap_or_default();
        if title.is_empty() {
            focus(&name);
            return toast(&t("tpl.need_name"));
        }
        let stem = crate::home::slug(&title);
        let taken: Vec<String> = crate::rows().iter().map(|r| s(r, "id")).collect();
        let id = (1..).map(|i| if i == 1 { stem.clone() } else { format!("{stem}-{i}") }).find(|k| !taken.contains(k)).unwrap_or(stem);
        let tpl = pick.borrow().clone();
        let folder = folder.clone();
        spawn(async move {
            match create_board(&id, &title, Some(tpl.as_str()).filter(|x| !x.is_empty())).await {
                Ok(_) => {
                    if let Some((key, _)) = &folder {
                        if let Err(e) = crate::api::set_group(&id, Some(key)).await {
                            toast(&tf("toast.fail", &[("err", &e.msg())]));
                        }
                    }
                    panel::close(NEW);
                    go(&format!("#/b/{}", crate::dom::enc(&id)));
                }
                Err(e) => toast(&tf("toast.fail", &[("err", &e.msg())])),
            }
        });
    }).c(t("btpl.create"));
    let foot = el("div.btm-acts").c(el("button.btn.g").a("type", "button").on("click", move |_| close()).c(t("ui.cancel"))).c(create);
    panel::fill(p, head, body, Some(foot));
    if let Some(f) = q(p, "#nbd-name") {
        focus(&f);
    }
}
