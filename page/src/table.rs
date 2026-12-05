use crate::dom::{el, key, El, Kid};
use crate::i18n::t;
use crate::ui::{agent_icon, for_label, prio_label, status_of};
use crate::val::{arr, get, has, n, s, state_of};
use serde_json::Value;
use std::cmp::Ordering;
use std::collections::HashSet;
use std::rc::Rc;
use web_sys::Element;

enum Sv {
    N(f64),
    S(String),
    P(f64, String),
}

/// Compares two sort values of the same column: numbers by value, texts by code unit, pairs by number then text.
fn cmp(a: &Sv, b: &Sv) -> Ordering {
    match (a, b) {
        (Sv::N(x), Sv::N(y)) => x.partial_cmp(y).unwrap_or(Ordering::Equal),
        (Sv::S(x), Sv::S(y)) => x.encode_utf16().cmp(y.encode_utf16()),
        (Sv::P(x, xs), Sv::P(y, ys)) => x.partial_cmp(y).unwrap_or(Ordering::Equal).then_with(|| xs.encode_utf16().cmp(ys.encode_utf16())),
        _ => Ordering::Equal,
    }
}

/// Returns the position of a state in the table's status order (to do, blocked, doing, final, done), 9 for any other.
fn order(state: &str) -> f64 {
    ["todo", "blocked", "doing", "final", "done"].iter().position(|x| *x == state).map(|i| i as f64).unwrap_or(9.0)
}

/// Returns the leading integer of an id as `parseInt` reads it, or None.
fn lead_int(id: &str) -> Option<f64> {
    let t = id.trim_start();
    let (sign, rest) = match t.strip_prefix('-') { Some(r) => (-1.0, r), None => (1.0, t.strip_prefix('+').unwrap_or(t)) };
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse::<f64>().ok().map(|d| sign * d)
}

type Col = (&'static str, String, fn(&Value) -> Sv, fn(&Value) -> Kid);

/// Returns the sortable columns of the table: `# · Title · Status · For · Priority · Due · Estimate · Held by`, with Board first when the cards come from several boards; agents in For and Held by show with their icon. Each column is (key, label, sort value, cell content).
fn columns(with_board: bool) -> Vec<Col> {
    let mut cols: Vec<Col> = vec![
        ("id", "#".into(), |c| {
            let id = if has(c, "source_id") { s(c, "source_id") } else { s(c, "id") };
            Sv::P(lead_int(&id).unwrap_or(1e9), id)
        }, |c| (if has(c, "source_id") { s(c, "source_id") } else { s(c, "id") }).into()),
        ("title", t("f.title"), |c| Sv::S(s(c, "title").to_lowercase()), |c| s(c, "title").into()),
        ("status", t("f.status"), |c| Sv::N(order(&state_of(c))), |c| {
            let (cls, txt) = status_of(c);
            el("span.st").cls(cls).c(txt).into()
        }),
        ("for", t("f.for"), |c| Sv::S(for_label(&s(c, "assignee"))), |c| {
            let a = s(c, "assignee");
            match a.strip_prefix("agent:") {
                Some(name) => el("span.agent").c(agent_icon(name)).c(for_label(&a)).into(),
                None => {
                    let l = for_label(&a);
                    (if l.is_empty() { "—".to_string() } else { l }).into()
                }
            }
        }),
        ("priority", t("f.priority"), |c| Sv::N(n(c, "priority").filter(|p| *p != 0.0).unwrap_or(99.0)), |c| match n(c, "priority").filter(|p| *p != 0.0) {
            Some(p) => prio_label(p).into(),
            None => "—".into(),
        }),
        ("due", t("f.due"), |c| Sv::S(if has(c, "due") { s(c, "due") } else { "9999".into() }), |c| (if has(c, "due") { s(c, "due") } else { "—".into() }).into()),
        ("estimate", t("f.estimate"), |c| Sv::S(s(c, "estimate")), |c| (if has(c, "estimate") { s(c, "estimate") } else { "—".into() }).into()),
        ("held", t("f.held_by"), |c| Sv::S(s(get(c, "claimed_by"), "agent")), |c| {
            if has(c, "claimed_by") {
                let a = s(get(c, "claimed_by"), "agent");
                el("span.agent").c(agent_icon(&a)).c(a).into()
            } else {
                "".into()
            }
        }),
    ];
    if with_board {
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

/// Renders the table view of a board's cards (filtered by `only`); a header click sorts by that column ascending, a second click descending. A row click or Enter on a row opens the card.
pub fn render_table(data: &Value, o: TableOpts) -> Element {
    let cols = columns(s(data, "kind") == "user");
    let mut rows: Vec<&Value> = arr(data, "cards").iter().filter(|c| o.only.as_ref().is_none_or(|x| x.contains(&s(c, "id")))).collect();
    if let Some((k, dir)) = &o.sort {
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
