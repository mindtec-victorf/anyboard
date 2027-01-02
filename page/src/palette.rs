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
    pub key: String,
    pub icon: &'static str,
    pub color: String,
    pub label: String,
    pub sub: String,
    pub dot: String,
    pub hint: String,
    pub writes: bool,
    pub run: Rc<dyn Fn()>,
}

pub struct PalOpts {
    pub boards: Vec<PalBoard>,
    pub actions: Vec<PalAction>,
    pub typed: Rc<dyn Fn(&str) -> Vec<PalAction>>,
    pub open_card: Rc<dyn Fn(String, String)>,
    pub open_board: Rc<dyn Fn(String)>,
}

type Group = (String, Vec<PalAction>, bool);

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

/// Returns how well `text` matches the lowercased query `q`: 0 for the same text, 1 when it starts with it, 2 when it holds it, 3 when it does not.
fn rank(text: &str, q: &str) -> u8 {
    let low = text.to_lowercase();
    if low == q { 0 } else if low.starts_with(q) { 1 } else if low.contains(q) { 2 } else { 3 }
}

/// Returns the index of the item to select in `groups`: the one the person picked (its key) while the answer was on its way, none when it is gone; with nothing picked the first item, none when the first group is empty, which says nothing was found, or when there is text (`typed`) and that item changes data, which takes an arrow or a click.
fn landing(picked: Option<&str>, groups: &[Group], typed: bool) -> Option<usize> {
    match picked {
        Some(k) => groups.iter().flat_map(|g| &g.1).position(|i| i.key == k),
        None => groups.first().and_then(|g| g.1.first()).filter(|i| !(typed && i.writes)).map(|_| 0),
    }
}

/// Returns the key of the selected item, none when nothing is selected.
fn selected(p: &Pal) -> Option<String> {
    p.at.get().and_then(|i| p.items.borrow().get(i).map(|i| i.key.clone()))
}

/// Returns whether the field has text besides spaces.
fn has_text(p: &Pal) -> bool {
    !p.input.value().trim().is_empty()
}

/// Draws the groups (label, items, whether to highlight `n` in them); a group with no items is a line of its own, such as "Nothing found"; each item shows its glyph in its color (no box), its label over its muted second line, and its hint on the right (a key, or in the deep search a type pill in the item's color). Selects the item `landing` names for `picked`; the mouse passing over an item selects it too, except, with text, one that changes data.
fn draw(p: &Rc<Pal>, groups: Vec<Group>, picked: Option<String>, n: &str, deep: bool) {
    let items: Vec<PalAction> = groups.iter().flat_map(|g| g.1.clone()).collect();
    p.at.set(landing(picked.as_deref(), &groups, has_text(p)));
    p.list.replace_children_with_node_0();
    let mut i = 0;
    for (label, its, hl) in groups {
        crate::dom::add(&p.list, el("div.g").c(label).into());
        let n = if hl { n } else { "" };
        for it in its {
            let idx = i;
            let on = Some(idx) == p.at.get();
            let (run, p2, writes) = (it.run.clone(), p.clone(), it.writes);
            let hint = (!it.hint.is_empty()).then(|| if deep { el("span.ty").style(format!("background:{c}22;color:{c}", c = it.color)).c(&it.hint) } else { el("span.k").c(&it.hint) });
            let b = el("button.it").a("role", "option").a("id", format!("pal-{idx}")).a("aria-selected", if on { "true" } else { "false" }).cls(if on { "on" } else { "" })
                .on("click", move |_| run())
                .on("mousemove", move |_| {
                    if p2.at.get() != Some(idx) && !(writes && has_text(&p2)) {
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

/// Searches for the field's text and redraws: the cards across boards (the query language; plain words are free text, at most 12), the boards by title or id (at most 6) and the fixed actions whose label holds the text, the group with the best match first (see `rank`; an action whose label only holds the text comes after cards and boards, and one that changes data after everything that opens or navigates), then the actions `typed` makes from the text; at most 3 fixed actions when cards matched. Without text it lists the fixed actions and the boards. With no result it says so and selects nothing, so Enter creates nothing; with only actions that change data nothing is selected either; else the first item comes selected, or the one the person picked while waiting (see `landing`). A newer search makes an older one's answer be dropped.
async fn refresh(p: Rc<Pal>, o: Rc<PalOpts>, close: Close, actions: Rc<Vec<PalAction>>) {
    let q = p.input.value().trim().to_string();
    let ql = q.to_lowercase();
    p.seq.set(p.seq.get() + 1);
    let mine = p.seq.get();
    busy(&p, false, &q);
    let board_rank = |b: &PalBoard| rank(&b.title, &ql).min(rank(&b.id, &ql));
    let mut hits: Vec<&PalBoard> = o.boards.iter().filter(|b| q.is_empty() || board_rank(b) < 3).collect();
    if !q.is_empty() {
        hits.sort_by_key(|b| board_rank(b));
    }
    let best_board = hits.first().map_or(3, |b| board_rank(b));
    let boards: Vec<PalAction> = hits.into_iter()
        .take(6)
        .map(|b| {
            let (ob, id) = (o.open_board.clone(), b.id.clone());
            PalAction { key: format!("board {}", b.id), icon: "board", color: "#2f9e8f".into(), label: b.title.clone(), sub: b.cards.map(|n| tf("home.n_cards", &[("n", &n)])).unwrap_or_default(), dot: String::new(), hint: String::new(), writes: false, run: wrap(&close, Rc::new(move || ob(id.clone()))) }
        })
        .collect();
    let (mut cards, mut best_card) = (Vec::new(), 3);
    let mut err = None;
    if !q.is_empty() {
        match search(&q).await {
            Ok(mut found) => {
                let card_rank = |r: &Value| rank(&s(get(r, "card"), "title"), &ql).min(rank(&s(get(r, "card"), "id"), ql.trim_start_matches('#')));
                found.sort_by_key(card_rank);
                best_card = found.first().map_or(3, card_rank);
                cards = found.iter().take(12).map(|r| {
                    let (board, card) = (s(r, "board"), get(r, "card"));
                    let (oc, b, id) = (o.open_card.clone(), board.clone(), s(card, "id"));
                    let col = s(card, "column");
                    PalAction { key: format!("card {board}/{id}"), icon: "card", color: col_color(&col), label: format!("#{} {}", s(card, "id"), s(card, "title")), sub: card_sub(card, &col, &needle(&q)), dot: col_color(&col), hint: String::new(), writes: false, run: wrap(&close, Rc::new(move || oc(b.clone(), id.clone()))) }
                }).collect();
            }
            Err(e) => err = Some(e.msg()),
        }
    }
    if mine != p.seq.get() {
        return;
    }
    let typed: Vec<PalAction> = if q.is_empty() { Vec::new() } else { (o.typed)(&q).into_iter().map(|a| PalAction { run: wrap(&close, a.run.clone()), ..a }).collect() };
    let mut acts: Vec<PalAction> = actions.iter().filter(|a| q.is_empty() || rank(&a.label, &ql) < 3).cloned().collect();
    let mut groups: Vec<(u8, Group)> = Vec::new();
    if q.is_empty() {
        groups.push((0, (t("pal.actions"), acts, false)));
        groups.push((0, (t("pal.boards"), boards, false)));
    } else {
        let act_rank = |a: &PalAction| if a.writes { 4 } else if rank(&a.label, &ql) < 2 { 1 } else { 3 };
        acts.sort_by_key(act_rank);
        if !cards.is_empty() {
            acts.truncate(3);
        }
        let best_act = acts.first().map_or(3, act_rank);
        groups.extend([(best_card, (t("pal.cards"), cards, true)), (best_board, (t("pal.boards"), boards, true)), (best_act, (t("pal.actions"), acts, false))]);
        groups.sort_by_key(|g| g.0);
    }
    let mut groups: Vec<Group> = groups.into_iter().map(|g| g.1).filter(|g| !g.1.is_empty()).collect();
    if groups.is_empty() {
        groups.push((err.map_or_else(|| t("pal.empty"), |e| format!("{} — {e}", t("pal.cards"))), Vec::new(), false));
    }
    if !typed.is_empty() {
        groups.push((t("pal.with_text"), typed, false));
    }
    let _ = p.deep.toggle_attribute_with_force("hidden", q.is_empty());
    draw(&p, groups, selected(&p), &needle(&q), false);
}

/// Runs the deep search of the field's text (see `deep_search`) and lists one item per place each card was found, named by who left it when known (see `who`) (leaving out places whose excerpt holds the whole title, which only repeat it), the first one selected, or the one of the card the person moved to while waiting: the card's `#id` and title over the column (found in the title) or the excerpt (quoted for a message or an event), with the type of the place as a pill; the heading counts results and cards, in the singular for one. A newer search drops its answer. While the answer takes longer than 150 ms the palette shows it is searching (see `busy`); a faster one never shows it.
async fn deep(p: Rc<Pal>, o: Rc<PalOpts>, close: Close) {
    let q = p.input.value().trim().to_string();
    p.seq.set(p.seq.get() + 1);
    let mine = p.seq.get();
    let before = selected(&p);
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
                    PalAction { key: format!("card {board}/{id}"), icon: ic, color: color.into(), label: who(f).map_or_else(|| format!("#{id} {title}"), |w| format!("#{id} · {w}")), sub, dot: String::new(), hint: ty, writes: false, run: wrap(&close, Rc::new(move || oc(b.clone(), cid.clone()))) }
                }).collect::<Vec<_>>()
            }).collect();
            let count = |n: usize, one: &str, many: &str| if n == 1 { t(one) } else { tf(many, &[("n", &n)]) };
            (tf("pal.deep_head", &[("results", &count(rows.len(), "pal.result_one", "pal.results")), ("cards", &count(found.len(), "pal.card_one", "pal.cards_n"))]), rows)
        }
        Err(e) => (format!("{} — {}", t("pal.deep"), e.msg()), Vec::new()),
    };
    let _ = p.deep.set_attribute("hidden", "");
    draw(&p, vec![(head, rows, true)], selected(&p).filter(|k| Some(k) != before.as_ref()), &needle(&q), true);
}

/// Opens the command palette centered near the top of the window over a darkened page: typing lists actions, cards and boards (see `refresh`); the first result is selected, nothing when there is none or, with text, when it changes data; ↑/↓ select, Enter runs the selected item, Ctrl Enter (⌘ Enter) runs the deep search of the text (see `deep`); Alt N runs the item whose hint is Alt N (the new card); Esc or a click outside closes.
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
            p1.seq.set(p1.seq.get() + 1);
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

#[cfg(test)]
mod tests {
    use super::*;

    fn group(keys: &[&str]) -> Group {
        let item = |k: &&str| PalAction { key: k.to_string(), icon: "", color: String::new(), label: String::new(), sub: String::new(), dot: String::new(), hint: String::new(), writes: k.starts_with("archive"), run: Rc::new(|| {}) };
        (String::new(), keys.iter().map(item).collect(), false)
    }

    #[test]
    fn a_closer_match_ranks_first() {
        assert_eq!(["Login", "Login com senha", "Tela de LOGIN", "Senha"].map(|x| rank(x, "login")), [0, 1, 2, 3]);
    }

    #[test]
    fn enter_opens_the_first_result_and_never_creates_when_nothing_was_found() {
        assert_eq!(landing(None, &[group(&["card b/1"]), group(&["new"])], true), Some(0));
        assert_eq!(landing(None, &[group(&[]), group(&["new"])], true), None);
    }

    #[test]
    fn with_text_an_action_that_changes_data_is_never_selected_on_its_own() {
        let only = [group(&["archive"]), group(&["new"])];
        assert_eq!(landing(None, &only, true), None);
        assert_eq!(landing(Some("archive"), &only, true), Some(0));
        assert_eq!(landing(None, &only, false), Some(0));
    }

    #[test]
    fn a_late_answer_keeps_the_item_the_person_picked() {
        let late = [group(&["card b/1", "card b/2"]), group(&["board b"]), group(&["new"])];
        assert_eq!(landing(Some("board b"), &late, true), Some(2));
        assert_eq!(landing(Some("new"), &late, true), Some(3));
        assert_eq!(landing(Some("card b/9"), &late, true), None);
    }
}
