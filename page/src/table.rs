use crate::board::{col_name, current_lanes, lane_color, lanes_of, Lane};
use crate::dom::{due_key, due_time, el, key, El, Kid};
use crate::i18n::t;
use crate::ui::{agent_icon, priority_tag};
use crate::val::{arr, get, has, n, s};
use serde_json::Value;
use std::cmp::Ordering;
use std::collections::HashSet;
use std::rc::Rc;
use web_sys::Element;

enum Sv {
    N(f64),
    S(String),
}

/// Compares two sort values of the same column: numbers by value, texts by code unit.
fn cmp(a: &Sv, b: &Sv) -> Ordering {
    match (a, b) {
        (Sv::N(x), Sv::N(y)) => x.partial_cmp(y).unwrap_or(Ordering::Equal),
        (Sv::S(x), Sv::S(y)) => x.encode_utf16().cmp(y.encode_utf16()),
        _ => Ordering::Equal,
    }
}

type Col = (&'static str, String, fn(&Value) -> Sv, fn(&Value) -> Kid);

/// Returns the hex color of the column a card sits in: the color of its lane on the board shown last, else that of the status of the same name.
pub fn col_hex(key: &str) -> String {
    let lane = current_lanes().into_iter().find(|l| l.key == key);
    lane_color(&lane.unwrap_or(Lane { key: key.into(), status: Some(key.into()), title: None, color: None, later: false }))
}

/// Returns a `YYYY-MM-DD` date, or a time that starts with one, as `DD/MM` (the text as is when it is not one).
pub fn day_month(due: &str) -> String {
    match (due.get(5..7), due.get(8..10)) {
        (Some(m), Some(d)) if due.as_bytes().get(4) == Some(&b'-') => format!("{d}/{m}"),
        _ => due.to_string(),
    }
}

/// Returns the columns of the table for a payload of kind `kind`: the muted `#id` under an empty header, then the sortable `Card · Column · Priority · Due · Held by`, with Board first when the cards come from several boards (For you and My deadlines) and Left last on My deadlines (how long until the due date, see `deadlines::left`), where Held by shows who the card is with as the list does (see `deadlines::with`); Column is a badge in the column's color; Due shows day/month, and the time when the due date has one, with the full date as its tooltip, sorting a date alone after the times of its day; agents in Held by show with their icon. Each column is (key, label, sort value, cell content).
fn columns(kind: &str) -> Vec<Col> {
    let mut cols: Vec<Col> = vec![
        ("id", String::new(), |c| Sv::N(s(c, "id").parse().unwrap_or(f64::MAX)), |c| {
            let id = if has(c, "source_id") { s(c, "source_id") } else { s(c, "id") };
            el("span.num").c(format!("#{id}")).into()
        }),
        ("title", t("tbl.card"), |c| Sv::S(s(c, "title").to_lowercase()), |c| s(c, "title").into()),
        ("column", t("tbl.column"), |c| Sv::S(col_name(&s(c, "column")).to_lowercase()), |c| {
            let k = s(c, "column");
            el("span.colbadge").style(format!("background:{}", col_hex(&k))).c(col_name(&k)).into()
        }),
        ("priority", t("f.priority"), |c| Sv::N(n(c, "priority").filter(|p| *p != 0.0).unwrap_or(99.0)), |c| match n(c, "priority").filter(|p| *p != 0.0) {
            Some(p) => priority_tag(&crate::val::num_text(p)).into(),
            None => "—".into(),
        }),
        ("due", t("f.due"), |c| Sv::S(if has(c, "due") { due_key(&s(c, "due")) } else { "9999".into() }), |c| {
            let due = s(c, "due");
            let hm = due_time(&due).map(|x| format!(" {x}")).unwrap_or_default();
            if has(c, "due") { el("span").a("title", &due).c(format!("{}{hm}", day_month(&due))).into() } else { "—".into() }
        }),
        ("held", t("f.held_by"), |c| Sv::S(crate::crew::names(c)), |c| {
            if has(c, "claimed_by") {
                let a = s(get(c, "claimed_by"), "agent");
                el("span.agent").c(agent_icon(&a)).c(crate::crew::names(c)).into()
            } else {
                "—".into()
            }
        }),
    ];
    if kind == "deadlines" {
        if let Some(h) = cols.iter_mut().find(|c| c.0 == "held") {
            h.2 = |c| Sv::S(crate::deadlines::who(c));
            h.3 = crate::deadlines::with;
        }
        cols.push(("left", t("deadlines.left"), |c| Sv::S(due_key(&s(c, "due"))), |c| el("span.left").c(crate::deadlines::left(&s(c, "due"))).into()));
    }
    if kind == "user" || kind == "deadlines" {
        cols.insert(0, ("board", t("f.board"), |c| Sv::S(s(c, "source_title")), |c| s(c, "source_title").into()));
    }
    cols
}

pub struct TableOpts {
    pub only: Option<HashSet<String>>,
    pub sort: Option<(String, i32)>,
    pub selected: Option<String>,
    pub on_sort: Rc<dyn Fn(String, i32)>,
    pub open: Rc<dyn Fn(String)>,
}

/// Renders the table view of a board's regular cards (filtered by `only`; divider and link cards are left out), by due date until a header is clicked; a header click sorts by that column ascending, a second click descending. A row click or Enter on a row opens the card.
pub fn render_table(data: &Value, o: TableOpts) -> Element {
    lanes_of(data);
    let cols = columns(&s(data, "kind"));
    let by = o.sort.clone().unwrap_or(("due".into(), 1));
    let mut rows: Vec<&Value> = arr(data, "cards").iter().filter(|c| !has(c, "kind") && o.only.as_ref().is_none_or(|x| x.contains(&s(c, "id")))).collect();
    {
        let (k, dir) = &by;
        if let Some(col) = cols.iter().find(|c| c.0 == k) {
            let f = col.2;
            rows.sort_by(|a, b| {
                let ord = cmp(&f(a), &f(b));
                if *dir < 0 { ord.reverse() } else { ord }
            });
        }
    }
    let head: Vec<El> = cols
        .iter()
        .map(|c| {
            let on = o.sort.as_ref().is_some_and(|(k, _)| k == c.0);
            let dir = o.sort.as_ref().map(|s| s.1).unwrap_or(1);
            let (cb, k) = (o.on_sort.clone(), c.0.to_string());
            let next = if on && dir == 1 { -1 } else { 1 };
            if c.1.is_empty() {
                return el("th");
            }
            el("th").ao("aria-sort", on.then_some(if dir == 1 { "ascending" } else { "descending" }))
                .c(el("button").on("click", move |_| cb(k.clone(), next)).c(c.1.clone()).c(if on { if dir == 1 { " ↑" } else { " ↓" } } else { "" }))
        })
        .collect();
    let body: Vec<El> = rows
        .iter()
        .map(|r| {
            let id = s(r, "id");
            let (o1, o2, i1, i2) = (o.open.clone(), o.open.clone(), id.clone(), id.clone());
            el("tr.r").data("id", &id).cls(if o.selected.as_deref() == Some(id.as_str()) { "sel" } else { "" }).a("tabindex", "0")
                .on("click", move |_| o1(i1.clone()))
                .on("keydown", move |e| {
                    if key(&e) == "Enter" {
                        o2(i2.clone());
                    }
                })
                .c(cols.iter().map(|c| el("td").c((c.3)(r))).collect::<Vec<_>>())
        })
        .collect();
    el("div.tablewrap#table").c(el("table").c(el("tbody").c(el("tr").c(head)).c(body))).e()
}
