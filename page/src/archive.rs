use crate::api::{get, ops};
use crate::board::COLUMNS;
use crate::dom::{el, enc, focus, icon, spawn, El};
use crate::i18n::{t, tf};
use crate::ui::{ago, toast};
use crate::val::{arr, s};
use serde_json::{json, Value};
use std::rc::Rc;
use wasm_bindgen::JsCast;
use web_sys::Element;

/// Opens, or closes when it is open, the panel of what board `board` archived, anchored under `anchor` (see `menu::popover`): the archived columns (with how many cards each holds) and the archived cards outside them, each with a Restore button; a restore writes through the page ops, says so, calls `done` and reloads the panel.
pub fn toggle(anchor: &Element, board: String, done: Rc<dyn Fn()>) {
    let Some((panel, _)) = crate::menu::popover(anchor, "arch", &t("arch.title")) else { return };
    let _ = panel.class_list().add_1("arch");
    load(panel, board, done);
}

/// Reads `GET /api/b/<board>/archived` and fills `panel` with it.
fn load(panel: Element, board: String, done: Rc<dyn Fn()>) {
    spawn(async move {
        let v = get(&format!("/api/b/{}/archived", enc(&board))).await.unwrap_or(Value::Null);
        panel.replace_children_with_node_0();
        crate::dom::add(&panel, fill(&panel, &board, &v, &done).into());
        focus(&panel);
    });
}

/// Returns the name of a column as stored: its title, else the standard name of a base column, else its key.
fn name_of(l: &Value) -> String {
    let (k, title) = (s(l, "key"), s(l, "title"));
    if !title.is_empty() {
        title
    } else if COLUMNS.contains(&k.as_str()) {
        t(&format!("col.{k}"))
    } else {
        k
    }
}

/// Returns the panel content for the answer `v` of the archived route.
fn fill(panel: &Element, board: &str, v: &Value, done: &Rc<dyn Fn()>) -> Vec<El> {
    let cols = arr(v, "columns");
    let cards = arr(v, "cards");
    let in_col = |k: &str| cards.iter().filter(|c| s(c, "column") == k).count();
    let restore = |op: Value, what: String| {
        let (panel, board, done) = (panel.clone(), board.to_string(), done.clone());
        el("button").on("click", move |e| {
            if let Some(row) = e.current_target().and_then(|x| x.dyn_into::<Element>().ok()).and_then(|x| x.parent_element()) {
                row.remove();
            }
            let (panel, board, done, op, what) = (panel.clone(), board.clone(), done.clone(), op.clone(), what.clone());
            spawn(async move {
                match ops(&board, vec![op]).await {
                    Ok(_) => {
                        toast(&tf("arch.restored", &[("what", &what)]));
                        done();
                        load(panel, board, done);
                    }
                    Err(e) => {
                        toast(&tf("toast.fail", &[("err", &e.msg())]));
                        load(panel, board, done);
                    }
                }
            });
        }).c(t("arch.restore"))
    };
    let mut out = vec![el("div.ah").c(icon("archive")).c(t("arch.title"))];
    if cols.is_empty() && cards.is_empty() {
        out.push(el("p.empty").c(t("arch.empty")));
        return out;
    }
    let col_keys: Vec<String> = cols.iter().map(|l| s(l, "key")).collect();
    if !cols.is_empty() {
        out.push(el("div.sh").c(t("arch.columns")));
        for l in cols {
            let (k, name) = (s(l, "key"), name_of(l));
            out.push(el("div.r").c(el("span.ri").c(icon("board")))
                .c(el("div").c(el("span").c(&name)).c(el("small").c(tf("arch.col_meta", &[("n", &in_col(&k))]))))
                .c(restore(json!({"op": "column", "key": k, "archived": false}), name)));
        }
    }
    let loose: Vec<&Value> = cards.iter().filter(|c| !col_keys.contains(&s(c, "column"))).collect();
    if !loose.is_empty() {
        out.push(el("div.sh").c(t("arch.cards")));
        for c in loose {
            let (id, title) = (s(c, "id"), s(c, "title"));
            let col = crate::board::col_name(&s(c, "column"));
            out.push(el("div.r").c(el("span.ri").c(icon("card")))
                .c(el("div").c(el("span").c(format!("#{id} {title}"))).c(el("small").c(tf("arch.card_meta", &[("col", &col), ("ago", &ago(&s(c, "updated")))]))))
                .c(restore(json!({"op": "set", "card": id, "changes": {"archived": false}, "etag": s(c, "etag")}), format!("#{id}"))));
        }
    }
    out
}
