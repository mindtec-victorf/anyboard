use crate::api::{get, ops};
use crate::board::{col_name, current_lanes};
use crate::dom::{by_id, el, focus, icon, key, listen, q, set_timeout, spawn, window, El};
use crate::i18n::{t, tf};
use crate::ui::toast;
use crate::val::{arr, s};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::rc::Rc;
use wasm_bindgen::JsCast;
use web_sys::{Element, HtmlInputElement, HtmlSelectElement};

/// Returns the "Add column" tile that ends the board; a click opens the column templates panel under it.
pub fn add_tile(board: String) -> El {
    el("button.addc#add-col").a("aria-haspopup", "dialog").on("click", move |e| {
        e.stop_propagation();
        if let Some(b) = e.current_target().and_then(|t| t.dyn_into::<Element>().ok()) {
            toggle(&b, board.clone());
        }
    }).c(icon("plus")).c(t("tpl.add_column"))
}

/// Opens, or closes when it is open, the panel anchored under `anchor` that adds a column to board `board`: the column templates of every board (a click adds a column with its cards at the end), "Save a column of this board as a template" and "Empty column". Esc or a click outside closes it.
fn toggle(anchor: &Element, board: String) {
    if let Some(old) = by_id("tpl") {
        old.remove();
        return;
    }
    let r = anchor.get_bounding_client_rect();
    let width = window().inner_width().ok().and_then(|w| w.as_f64()).unwrap_or(1440.0);
    let left = r.left().min(width - 432.0).max(8.0);
    let close_fn: Rc<RefCell<(wasm_bindgen::JsValue, wasm_bindgen::JsValue)>> = Rc::default();
    let close: Rc<dyn Fn()> = {
        let close_fn = close_fn.clone();
        Rc::new(move || {
            if let Some(p) = by_id("tpl") {
                p.remove();
            }
            let (click, keys) = close_fn.borrow().clone();
            let _ = window().remove_event_listener_with_callback("click", click.unchecked_ref());
            let _ = window().remove_event_listener_with_callback("keydown", keys.unchecked_ref());
        })
    };
    let panel = el("div.tpl#tpl").a("role", "dialog").a("aria-label", t("tpl.title")).a("tabindex", "-1")
        .style(format!("left:{left}px;top:{}px", r.bottom() + 8.0))
        .on("click", |e| e.stop_propagation())
        .e();
    if let Some(body) = window().document().and_then(|d| d.body()) {
        let _ = body.append_child(&panel);
    }
    load(panel, board, close.clone());
    let (a2, c4) = (anchor.clone(), close.clone());
    close_fn.borrow_mut().1 = listen(&window(), "keydown", false, move |e| {
        if key(&e) == "Escape" {
            c4();
            focus(&a2);
        }
    });
    set_timeout(0, move || {
        let c3 = close.clone();
        close_fn.borrow_mut().0 = listen(&window(), "click", false, move |_| c3());
    });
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

/// Returns the list view: one entry per template (its glyph in the template's color, name, card count and card titles), then the two other ways to add a column.
fn list_view(panel: &Element, board: &str, list: &[Value], close: &Rc<dyn Fn()>) -> Vec<El> {
    let mut out = vec![el("div.h").c(t("tpl.title"))];
    if list.is_empty() {
        out.push(el("p.empty").c(t("tpl.empty")));
    }
    for tp in list {
        let (name, color) = (s(tp, "name"), s(tp, "color"));
        let color = if color.is_empty() { "var(--muted)".to_string() } else { color };
        let cards = arr(tp, "cards");
        let chips: Vec<El> = cards.iter().map(|c| el("span").c(s(c, "title"))).collect();
        let op = json!({"op": "new_column", "from": {"board": s(tp, "board"), "template": name}});
        let (b, close) = (board.to_string(), close.clone());
        let n = cards.len();
        out.push(el("button.it").a("title", tf("tpl.from_board", &[("board", &s(tp, "board"))])).on("click", move |_| {
            send(&b, op.clone(), move |op| tf("tpl.added", &[("col", &s(&op["from"], "template")), ("n", &n)]), close.clone());
        }).c(el("span.tt2").c(el("span.ti").style(format!("color:{color}")).c(icon("tpl"))).c(el("span.tn").c(&name)).c(el("small").c(tf("tpl.cards", &[("n", &n)]))))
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
