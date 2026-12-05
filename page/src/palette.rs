use crate::api::search;
use crate::board::col_name;
use crate::dom::{clear_timeout, el, focus, key, listen, modal, qsa, scroll_near, set_timeout, spawn, Close};
use crate::i18n::{t, tf};
use crate::val::{get, s};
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
    pub label: String,
    pub hint: String,
    pub run: Rc<dyn Fn()>,
}

pub struct PalOpts {
    pub boards: Vec<PalBoard>,
    pub actions: Vec<PalAction>,
    pub open_card: Rc<dyn Fn(String, String)>,
    pub open_board: Rc<dyn Fn(String)>,
}

struct Pal {
    items: RefCell<Vec<PalAction>>,
    at: Cell<usize>,
    timer: Cell<i32>,
    seq: Cell<u32>,
    input: HtmlInputElement,
    list: Element,
}

/// Marks item `at` as selected (class, `aria-selected`, scrolled into view) and points the field's `aria-activedescendant` at it.
fn mark(p: &Pal) {
    let at = format!("pal-{}", p.at.get());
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

/// Draws the result groups (label, items), skipping empty groups and saying so when nothing matches; keeps the selection inside the list.
fn draw(p: &Rc<Pal>, groups: Vec<(String, Vec<PalAction>)>) {
    let items: Vec<PalAction> = groups.iter().flat_map(|g| g.1.clone()).collect();
    let max = items.len().saturating_sub(1);
    p.at.set(p.at.get().min(max));
    p.list.replace_children_with_node_0();
    let mut i = 0;
    for (label, its) in groups.into_iter().filter(|g| !g.1.is_empty()) {
        crate::dom::add(&p.list, el("div.g").c(label).into());
        for it in its {
            let idx = i;
            let on = idx == p.at.get();
            let (run, p2) = (it.run.clone(), p.clone());
            let b = el("button.it").a("role", "option").a("id", format!("pal-{idx}")).a("aria-selected", if on { "true" } else { "false" }).cls(if on { "on" } else { "" })
                .on("click", move |_| run())
                .on("mousemove", move |_| {
                    if p2.at.get() != idx {
                        p2.at.set(idx);
                        mark(&p2);
                    }
                })
                .c(&it.label)
                .c((!it.hint.is_empty()).then(|| el("small").c(&it.hint)));
            crate::dom::add(&p.list, b.into());
            i += 1;
        }
    }
    if items.is_empty() {
        crate::dom::add(&p.list, el("div.g").c(t("pal.empty")).into());
    }
    let active = if items.is_empty() { String::new() } else { format!("pal-{}", p.at.get()) };
    let _ = p.input.set_attribute("aria-activedescendant", &active);
    *p.items.borrow_mut() = items;
}

/// Wraps an action so the palette closes before it runs.
fn wrap(close: &Close, f: Rc<dyn Fn()>) -> Rc<dyn Fn()> {
    let close = close.clone();
    Rc::new(move || {
        close(Value::Null);
        f();
    })
}

/// Searches for the field's text and redraws: cards across boards (the query language; plain words are free text, at most 12), boards by title or id (at most 6), and the actions whose label holds the text (only the first 3 when cards matched); a query error shows in the Cards heading. A newer search makes an older one's answer be dropped.
async fn refresh(p: Rc<Pal>, o: Rc<PalOpts>, close: Close, actions: Rc<Vec<PalAction>>) {
    let q = p.input.value().trim().to_string();
    let ql = q.to_lowercase();
    p.seq.set(p.seq.get() + 1);
    let mine = p.seq.get();
    let boards: Vec<PalAction> = o.boards.iter()
        .filter(|b| q.is_empty() || b.title.to_lowercase().contains(&ql) || b.id.contains(&ql))
        .take(6)
        .map(|b| {
            let (ob, id) = (o.open_board.clone(), b.id.clone());
            PalAction { label: b.title.clone(), hint: b.cards.map(|n| tf("home.n_cards", &[("n", &n)])).unwrap_or_default(), run: wrap(&close, Rc::new(move || ob(id.clone()))) }
        })
        .collect();
    let mut cards = Vec::new();
    let mut err = None;
    if !q.is_empty() {
        match search(&q).await {
            Ok(found) => {
                cards = found.iter().take(12).map(|r| {
                    let (board, card) = (s(r, "board"), get(r, "card"));
                    let title = o.boards.iter().find(|b| b.id == board).map(|b| b.title.clone()).unwrap_or_else(|| board.clone());
                    let (oc, b, id) = (o.open_card.clone(), board.clone(), s(card, "id"));
                    PalAction { label: format!("#{} {}", s(card, "id"), s(card, "title")), hint: format!("{title} · {}", col_name(&s(card, "column"))), run: wrap(&close, Rc::new(move || oc(b.clone(), id.clone()))) }
                }).collect();
            }
            Err(e) => err = Some(e.msg()),
        }
    }
    if mine != p.seq.get() {
        return;
    }
    let mut acts: Vec<PalAction> = actions.iter().filter(|a| q.is_empty() || a.label.to_lowercase().contains(&ql)).cloned().collect();
    if !q.is_empty() && !cards.is_empty() {
        acts.truncate(3);
    }
    let cards_label = match err { Some(e) => format!("{} — {e}", t("pal.cards")), None => t("pal.cards") };
    draw(&p, vec![(cards_label, cards), (t("pal.boards"), boards), (t("pal.actions"), acts)]);
}

/// Opens the command palette: typing searches cards across boards and board titles and lists the actions on the selected card (see `refresh`); ↑/↓ move, Enter runs, Esc closes.
pub async fn open_palette(o: PalOpts) {
    let o = Rc::new(o);
    modal(move |close| {
        let input: HtmlInputElement = el("input").a("aria-label", t("pal.label")).a("placeholder", t("pal.placeholder")).a("role", "combobox").a("aria-expanded", "true").a("aria-controls", "pal-list").a("autocomplete", "off").a("spellcheck", "false").e().unchecked_into();
        let list = el("div.list#pal-list").a("role", "listbox").e();
        let p = Rc::new(Pal { items: RefCell::default(), at: Cell::new(0), timer: Cell::new(0), seq: Cell::new(0), input: input.clone(), list: list.clone() });
        let actions: Rc<Vec<PalAction>> = Rc::new(o.actions.iter().map(|a| PalAction { label: a.label.clone(), hint: a.hint.clone(), run: wrap(&close, a.run.clone()) }).collect());
        let (p1, o1, c1, a1) = (p.clone(), o.clone(), close.clone(), actions.clone());
        listen(&input, "input", false, move |_| {
            clear_timeout(p1.timer.get());
            p1.at.set(0);
            let (p, o, c, a) = (p1.clone(), o1.clone(), c1.clone(), a1.clone());
            p1.timer.set(set_timeout(120, move || spawn(refresh(p, o, c, a))));
        });
        let p2 = p.clone();
        listen(&input, "keydown", false, move |e| {
            let k = key(&e);
            if k == "ArrowDown" || k == "ArrowUp" {
                e.prevent_default();
                let n = p2.items.borrow().len();
                if n > 0 {
                    let step = if k == "ArrowDown" { 1 } else { n - 1 };
                    p2.at.set((p2.at.get() + step) % n);
                }
                mark(&p2);
            } else if k == "Enter" {
                e.prevent_default();
                let run = p2.items.borrow().get(p2.at.get()).map(|i| i.run.clone());
                if let Some(run) = run {
                    run();
                }
            }
        });
        spawn(refresh(p.clone(), o.clone(), close.clone(), actions));
        let i2 = input.clone();
        set_timeout(0, move || focus(&i2));
        el("div.pal").a("role", "dialog").a("aria-modal", "true").a("aria-label", t("pal.label"))
            .c(Element::from(input)).c(list)
            .c(el("div.ft").c(el("span").c(t("pal.move"))).c(el("span").c(t("pal.open"))).c(el("span").c(t("pal.try"))))
            .e()
    })
    .await;
}
