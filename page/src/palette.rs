use crate::api::{deep_search, search};
use crate::board::{col_name, current_lanes, lane_color, Lane};
use crate::dom::{clear_timeout, el, focus, icon, key, listen, modal, prop, qsa, scroll_near, set_timeout, spawn, Close, Kid};
use crate::i18n::{t, tf};
use crate::val::{arr, get, s};
use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use wasm_bindgen::JsCast;
use web_sys::{Element, HtmlInputElement};

pub struct PalBoard {
    pub id: String,
    pub title: String,
    pub cards: Option<i64>,
}

#[derive(Clone)]
pub struct PalAction {
    pub icon: &'static str,
    pub color: String,
    pub label: String,
    pub sub: String,
    pub dot: String,
    pub hint: String,
    pub run: Rc<dyn Fn()>,
}

pub struct PalOpts {
    pub boards: Vec<PalBoard>,
    pub actions: Vec<PalAction>,
    pub typed: Rc<dyn Fn(&str) -> Vec<PalAction>>,
    pub open_card: Rc<dyn Fn(String, String)>,
    pub open_board: Rc<dyn Fn(String)>,
}

struct Pal {
    items: RefCell<Vec<PalAction>>,
    at: Cell<Option<usize>>,
    timer: Cell<i32>,
    seq: Cell<u32>,
    input: HtmlInputElement,
    list: Element,
    deep: Element,
}

/// Marks the selected item (class, `aria-selected`, scrolled into view) and points the field's `aria-activedescendant` at it; no item is marked when nothing is selected.
fn mark(p: &Pal) {
    let at = p.at.get().map(|i| format!("pal-{i}")).unwrap_or_default();
    for e in qsa(&p.list, ".it") {
        let on = e.id() == at;
        let _ = e.class_list().toggle_with_force("on", on);
        let _ = e.set_attribute("aria-selected", if on { "true" } else { "false" });
        if on {
            scroll_near(&e);
        }
    }
    let _ = p.input.set_attribute("aria-activedescendant", &at);
}

/// Returns the first free word of a query (not `key:value`, not negated), lowercased: the text the palette highlights.
fn needle(q: &str) -> String {
    q.split_whitespace().find(|w| !w.contains(':') && !w.starts_with('-')).unwrap_or("").trim_matches('"').to_lowercase()
}

/// Returns `text` with its first case-insensitive occurrence of `n` (lowercased) in a `<mark>`; the text as is when `n` is empty or not found.
fn marked(text: &str, n: &str) -> Kid {
    let low = text.to_lowercase();
    let at = low.find(n).filter(|a| !n.is_empty() && low.len() == text.len() && text.is_char_boundary(*a) && text.is_char_boundary(a + n.len()));
    match at {
        Some(a) => vec![Kid::from(&text[..a]), el("mark").c(&text[a..a + n.len()]).into(), Kid::from(&text[a + n.len()..])].into(),
        None => text.into(),
    }
}

/// Returns the color of column `key`: as drawn on the board shown last, else the color of the status of that name.
fn col_color(key: &str) -> String {
    let lane = current_lanes().into_iter().find(|l| l.key == key);
    lane_color(&lane.unwrap_or(Lane { key: key.into(), status: Some(key.into()), title: None, color: None, later: false }))
}

/// Returns the line under a card found by the plain search: a dot in the color of its column, the column's name, and where `n` matched: "title" when the title holds it, else a quoted excerpt of the content around it; just the column when `n` is empty or matches neither.
fn card_sub(card: &Value, col: &str, n: &str) -> String {
    let (title, content) = (s(card, "title"), s(card, "content").replace('\n', " "));
    if !n.is_empty() && title.to_lowercase().contains(n) {
        return format!("{} · {}", col_name(col), t("pal.in_title"));
    }
    let low = content.to_lowercase();
    let at = low.find(n).filter(|a| !n.is_empty() && low.len() == content.len() && content.is_char_boundary(*a) && content.is_char_boundary(a + n.len()));
    let Some(a) = at else { return col_name(col) };
    let start = content[..a].char_indices().rev().nth(20).map_or(0, |(i, _)| i);
    let end = content[a + n.len()..].char_indices().nth(30).map_or(content.len(), |(i, _)| a + n.len() + i);
    format!("{} · “{}{}{}”", col_name(col), if start > 0 { "…" } else { "" }, &content[start..end], if end < content.len() { "…" } else { "" })
}

/// Returns the glyph, color and type label of a place where the deep search found a card (`title`, `content`, `message`, `event`, `file`).
fn place(p: &str) -> (&'static str, &'static str, String) {
    match p {
        "title" => ("text", "#7b61ff", t("pal.in_title")),
        "content" => ("list", "#2f9e8f", t("pal.in_content")),
        "message" => ("msg", "#c8612b", t("pal.in_message")),
        "event" => ("lock", "#64748b", t("pal.in_event")),
        _ => ("file", "#0891b2", t("pal.in_file")),
    }
}

/// Returns who left a deep search hit and what they did, as the item says it ("Ana commented", "claude-igor changed the Next field", "Bia noted"): only for a message or an event that carries `by`.
fn who(f: &Value) -> Option<String> {
    let by = s(f, "by");
    if by.is_empty() {
        return None;
    }
    Some(match (s(f, "in").as_str(), s(f, "field")) {
        ("message", _) => tf("pal.by_commented", &[("by", &by)]),
        ("event", field) if !field.is_empty() => tf("pal.by_changed", &[("by", &by), ("field", &t(&format!("f.{field}")).to_lowercase())]),
        ("event", _) => tf("pal.by_noted", &[("by", &by)]),
        _ => return None,
    })
}

/// Draws the result groups (label, items, whether to highlight `n` in them), skipping empty groups; each item shows its glyph in its color (no box), its label over its muted second line, and its hint on the right (a key, or in the deep search a type pill in the item's color). When nothing is listed it says so: the first group's label in the deep search, else "Nothing found". Drops a selection past the end.
fn draw(p: &Rc<Pal>, groups: Vec<(String, Vec<PalAction>, bool)>, n: &str, deep: bool) {
    let items: Vec<PalAction> = groups.iter().flat_map(|g| g.1.clone()).collect();
    p.at.set(p.at.get().filter(|i| *i < items.len()));
    let empty = groups.first().filter(|_| deep).map(|g| g.0.clone()).unwrap_or_else(|| t("pal.empty"));
    p.list.replace_children_with_node_0();
    let mut i = 0;
    for (label, its, hl) in groups.into_iter().filter(|g| !g.1.is_empty()) {
        crate::dom::add(&p.list, el("div.g").c(label).into());
        let n = if hl { n } else { "" };
        for it in its {
            let idx = i;
            let on = Some(idx) == p.at.get();
            let (run, p2) = (it.run.clone(), p.clone());
            let hint = (!it.hint.is_empty()).then(|| if deep { el("span.ty").style(format!("background:{c}22;color:{c}", c = it.color)).c(&it.hint) } else { el("span.k").c(&it.hint) });
            let b = el("button.it").a("role", "option").a("id", format!("pal-{idx}")).a("aria-selected", if on { "true" } else { "false" }).cls(if on { "on" } else { "" })
                .on("click", move |_| run())
                .on("mousemove", move |_| {
                    if p2.at.get() != Some(idx) {
                        p2.at.set(Some(idx));
                        mark(&p2);
                    }
                })
                .c(el("span.ic").style(format!("color:{}", it.color)).c(icon(it.icon)))
                .c(el("span.tx").c(marked(&it.label, n)).c((!it.sub.is_empty()).then(|| el("small").c((!it.dot.is_empty()).then(|| el("i.pdot").style(format!("background:{}", it.dot)))).c(marked(&it.sub, n)))))
                .c(hint);
            crate::dom::add(&p.list, b.into());
            i += 1;
        }
    }
    if items.is_empty() {
        crate::dom::add(&p.list, el("div.g").c(empty).into());
    }
    let active = p.at.get().map(|i| format!("pal-{i}")).unwrap_or_default();
    let _ = p.input.set_attribute("aria-activedescendant", &active);
    *p.items.borrow_mut() = items;
}

/// Shows or removes the deep search's loading signs: a "Searching…" status at the right of the field and, last in the list, a dashed line saying what is searched for `q`; removing leaves nothing of either behind.
fn busy(p: &Pal, on: bool, q: &str) {
    for host in [p.input.parent_element(), Some(p.list.clone())].into_iter().flatten() {
        if let Ok(Some(old)) = host.query_selector(":scope > .stat, :scope > .wait") {
            old.remove();
        }
    }
    if on {
        if let Some(host) = p.input.parent_element() {
            crate::dom::add(&host, el("span.stat").c(el("span.spin")).c(t("pal.searching")).into());
        }
        crate::dom::add(&p.list, el("div.wait").c(el("span.spin")).c(tf("pal.searching_in", &[("q", &q)])).into());
    }
}

/// Wraps an action so the palette closes before it runs.
fn wrap(close: &Close, f: Rc<dyn Fn()>) -> Rc<dyn Fn()> {
    let close = close.clone();
    Rc::new(move || {
        close(Value::Null);
        f();
    })
}

/// Searches for the field's text and redraws: the actions (those `typed` makes from the text first, then the fixed ones whose label holds it; at most 3 when cards matched), the cards across boards (the query language; plain words are free text, at most 12) and the boards by title or id (at most 6); the line that offers the deep search shows while there is text. The first item comes selected, with or without text. A newer search makes an older one's answer be dropped.
async fn refresh(p: Rc<Pal>, o: Rc<PalOpts>, close: Close, actions: Rc<Vec<PalAction>>) {
    let q = p.input.value().trim().to_string();
    let ql = q.to_lowercase();
    p.seq.set(p.seq.get() + 1);
    let mine = p.seq.get();
    busy(&p, false, &q);
    let boards: Vec<PalAction> = o.boards.iter()
        .filter(|b| q.is_empty() || b.title.to_lowercase().contains(&ql) || b.id.contains(&ql))
        .take(6)
        .map(|b| {
            let (ob, id) = (o.open_board.clone(), b.id.clone());
            PalAction { icon: "board", color: "#2f9e8f".into(), label: b.title.clone(), sub: b.cards.map(|n| tf("home.n_cards", &[("n", &n)])).unwrap_or_default(), dot: String::new(), hint: String::new(), run: wrap(&close, Rc::new(move || ob(id.clone()))) }
        })
        .collect();
    let mut cards = Vec::new();
    let mut err = None;
    if !q.is_empty() {
        match search(&q).await {
            Ok(found) => {
                cards = found.iter().take(12).map(|r| {
                    let (board, card) = (s(r, "board"), get(r, "card"));
                    let (oc, b, id) = (o.open_card.clone(), board.clone(), s(card, "id"));
                    let col = s(card, "column");
                    PalAction { icon: "card", color: col_color(&col), label: format!("#{} {}", s(card, "id"), s(card, "title")), sub: card_sub(card, &col, &needle(&q)), dot: col_color(&col), hint: String::new(), run: wrap(&close, Rc::new(move || oc(b.clone(), id.clone()))) }
                }).collect();
            }
            Err(e) => err = Some(e.msg()),
        }
    }
    if mine != p.seq.get() {
        return;
    }
    let typed = if q.is_empty() { Vec::new() } else { (o.typed)(&q) };
    let mut acts: Vec<PalAction> = typed.into_iter().map(|a| PalAction { run: wrap(&close, a.run.clone()), ..a }).collect();
    acts.extend(actions.iter().filter(|a| q.is_empty() || a.label.to_lowercase().contains(&ql)).cloned());
    if !q.is_empty() && !cards.is_empty() {
        acts.truncate(3);
    }
    let cards_label = match err { Some(e) => format!("{} — {e}", t("pal.cards")), None => t("pal.cards") };
    let _ = p.deep.toggle_attribute_with_force("hidden", q.is_empty());
    if p.at.get().is_none() {
        p.at.set(Some(0));
    }
    draw(&p, vec![(t("pal.actions"), acts, false), (cards_label, cards, true), (t("pal.boards"), boards, true)], &needle(&q), false);
}

/// Runs the deep search of the field's text (see `deep_search`) and lists one item per place each card was found, named by who left it when known (see `who`) (leaving out places whose excerpt holds the whole title, which only repeat it), the first one selected: the card's `#id` and title over the column (found in the title) or the excerpt (quoted for a message or an event), with the type of the place as a pill; the heading counts results and cards, in the singular for one. A newer search drops its answer. While the answer takes longer than 150 ms the palette shows it is searching (see `busy`); a faster one never shows it.
async fn deep(p: Rc<Pal>, o: Rc<PalOpts>, close: Close) {
    let q = p.input.value().trim().to_string();
    p.seq.set(p.seq.get() + 1);
    let mine = p.seq.get();
    let answered = Rc::new(Cell::new(false));
    let (p2, a2, q2) = (p.clone(), answered.clone(), q.clone());
    let timer = set_timeout(150, move || {
        if !a2.get() && mine == p2.seq.get() {
            busy(&p2, true, &q2);
        }
    });
    let res = deep_search(&q).await;
    answered.set(true);
    clear_timeout(timer);
    if mine != p.seq.get() {
        return;
    }
    busy(&p, false, &q);
    let (head, rows) = match res {
        Ok(found) => {
            let rows: Vec<PalAction> = found.iter().flat_map(|r| {
                let (board, card) = (s(r, "board"), get(r, "card"));
                let (id, title, col) = (s(card, "id"), s(card, "title"), col_name(&s(card, "column")));
                let (o, close) = (o.clone(), close.clone());
                let places: Vec<&Value> = arr(r, "found").iter().filter(|f| s(f, "in") == "title" || !s(f, "text").contains(&title)).collect();
                places.into_iter().map(move |f| {
                    let (ic, color, ty) = place(&s(f, "in"));
                    let sub = match s(f, "in").as_str() {
                        "title" => col.clone(),
                        "message" | "event" => format!("“{}”", s(f, "text").trim_start_matches("→ ")),
                        _ => s(f, "text"),
                    };
                    let (oc, b, cid) = (o.open_card.clone(), board.clone(), id.clone());
                    PalAction { icon: ic, color: color.into(), label: who(f).map_or_else(|| format!("#{id} {title}"), |w| format!("#{id} · {w}")), sub, dot: String::new(), hint: ty, run: wrap(&close, Rc::new(move || oc(b.clone(), cid.clone()))) }
                }).collect::<Vec<_>>()
            }).collect();
            let count = |n: usize, one: &str, many: &str| if n == 1 { t(one) } else { tf(many, &[("n", &n)]) };
            (tf("pal.deep_head", &[("results", &count(rows.len(), "pal.result_one", "pal.results")), ("cards", &count(found.len(), "pal.card_one", "pal.cards_n"))]), rows)
        }
        Err(e) => (format!("{} — {}", t("pal.deep"), e.msg()), Vec::new()),
    };
    let _ = p.deep.set_attribute("hidden", "");
    p.at.set(Some(0));
    draw(&p, vec![(head, rows, true)], &needle(&q), true);
}

/// Opens the command palette centered near the top of the window over a darkened page: typing lists actions, cards and boards (see `refresh`); the first item is always selected; ↑/↓ select, Enter runs the selected item, Ctrl Enter (⌘ Enter) runs the deep search of the text (see `deep`); Alt N runs the item whose hint is Alt N (the new card); Esc or a click outside closes.
pub async fn open_palette(o: PalOpts) {
    let o = Rc::new(o);
    modal(move |close| {
        let input: HtmlInputElement = el("input").a("aria-label", t("pal.label")).a("placeholder", t("pal.placeholder")).a("role", "combobox").a("aria-expanded", "true").a("aria-controls", "pal-list").a("autocomplete", "off").a("spellcheck", "false").e().unchecked_into();
        let list = el("div.list#pal-list").a("role", "listbox").e();
        let hint = el("div.deep").a("hidden", "").c(icon("msg")).c(icon("lock")).c(icon("file")).c(el("span").c(el("b").c("Ctrl Enter")).c(t("pal.deep_hint"))).e();
        let p = Rc::new(Pal { items: RefCell::default(), at: Cell::new(None), timer: Cell::new(0), seq: Cell::new(0), input: input.clone(), list: list.clone(), deep: hint.clone() });
        let actions: Rc<Vec<PalAction>> = Rc::new(o.actions.iter().map(|a| PalAction { run: wrap(&close, a.run.clone()), ..a.clone() }).collect());
        let (p1, o1, c1, a1) = (p.clone(), o.clone(), close.clone(), actions.clone());
        listen(&input, "input", false, move |_| {
            clear_timeout(p1.timer.get());
            p1.at.set(None);
            let (p, o, c, a) = (p1.clone(), o1.clone(), c1.clone(), a1.clone());
            p1.timer.set(set_timeout(120, move || spawn(refresh(p, o, c, a))));
        });
        let (p2, o2, c2) = (p.clone(), o.clone(), close.clone());
        listen(&input, "keydown", false, move |e| {
            let k = key(&e);
            if k == "ArrowDown" || k == "ArrowUp" {
                e.prevent_default();
                let n = p2.items.borrow().len();
                if n > 0 {
                    let down = k == "ArrowDown";
                    p2.at.set(Some(match p2.at.get() {
                        None if down => 0,
                        None => n - 1,
                        Some(i) if down => (i + 1) % n,
                        Some(i) => (i + n - 1) % n,
                    }));
                }
                mark(&p2);
            } else if k == "Enter" && (prop(&e, "ctrlKey").as_bool() == Some(true) || prop(&e, "metaKey").as_bool() == Some(true)) {
                e.prevent_default();
                if !p2.input.value().trim().is_empty() {
                    clear_timeout(p2.timer.get());
                    spawn(deep(p2.clone(), o2.clone(), c2.clone()));
                }
            } else if k == "Enter" || (prop(&e, "altKey").as_bool() == Some(true) && prop(&e, "code").as_string().as_deref() == Some("KeyN")) {
                e.prevent_default();
                let alt = k != "Enter";
                let run = if alt { p2.items.borrow().iter().find(|i| i.hint == "Alt N").map(|i| i.run.clone()) } else { p2.at.get().and_then(|i| p2.items.borrow().get(i).map(|i| i.run.clone())) };
                if let Some(run) = run {
                    run();
                }
            }
        });
        spawn(refresh(p.clone(), o.clone(), close.clone(), actions));
        let i2 = input.clone();
        set_timeout(0, move || focus(&i2));
        el("div.pal").a("role", "dialog").a("aria-modal", "true").a("aria-label", t("pal.label"))
            .c(el("div.inw").c(Element::from(input)))
            .c(list).c(hint)
            .c(el("div.ft").c(el("span").c(t("pal.move"))).c(el("span").c(t("pal.open"))).c(el("span").c(t("pal.try"))))
            .e()
    })
    .await;
}
