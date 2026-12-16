use crate::board::{col_name, current_lanes, lane_color, lanes_of, Lane, COLUMNS};
use crate::dom::{el, enc, focus, icon, qs, qsa, spawn, El};
use crate::i18n::{t, tf};
use crate::menu::Item;
use crate::ui::{ago, toast};
use crate::val::{arr, get, has, n, s};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use wasm_bindgen::JsCast;
use web_sys::{Element, HtmlInputElement, HtmlSelectElement};

const GLYPHS: [&str; 6] = ["#d9534f", "#db2777", "#7b61ff", "#16a34a", "#64748b", "#2563eb"];
const PANEL: &str = "import";

struct Pick {
    to: String,
    here: String,
    from_id: String,
    from: String,
    color: String,
    cards: Vec<Value>,
    src: Vec<Lane>,
    dest_lanes: Vec<Lane>,
    dest: String,
    q: String,
    col: String,
    on: HashSet<String>,
    subs: bool,
}

/// Returns the "Import from another board" entry of the Add menu: a `menu::Item::Sub` (glyph, label, a short line and a chevron) whose flyout lists the person's other boards, last changed first (title, when it changed, card count), under a search field, then "From another tool?" with a short prompt in a box and a Copy prompt button. The prompt asks the person's agent to bring a board from Trello, Asana or Jira into the current board and says the key is in Settings › Cloud. Choosing a board closes the menu and opens the card picker of that board in a side panel (see `open`); Copy prompt puts the box's text on the clipboard and says so, and clicks inside the flyout keep the menu open.
pub fn item() -> Item {
    let d = crate::data().map(|d| get(&d, "board").clone()).unwrap_or_default();
    let id = s(&d, "id");
    let target = if has(&d, "title") { s(&d, "title") } else { id.clone() };
    let prompt = el("div.ip-box").c(tf("import.prompt_tool", &[("title", &target), ("id", &id)])).e();
    let mut others: Vec<_> = crate::rows().into_iter().filter(|r| s(r, "kind") == "board" && s(r, "id") != id && !has(r, "archived") && !has(r, "error")).collect();
    others.sort_by_key(|r| std::cmp::Reverse(s(r, "updated")));
    let rows: Vec<Element> = others
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let from = if has(r, "title") { s(r, "title") } else { s(r, "id") };
            let when = has(r, "updated").then(|| tf("home.updated", &[("when", &ago(&s(r, "updated")))]));
            let (from_id, color, label) = (s(r, "id"), GLYPHS[i % GLYPHS.len()], from.clone());
            el("button.mi.ip-b")
                .data("board", &from_id)
                .on("click", move |_| {
                    crate::menu::close();
                    open(from_id.clone(), from.clone(), color.to_string());
                })
                .c(el("span.mi-i").style(format!("color:{color}")).c(icon("board")))
                .c(el("span.mi-l").c(&label).c(when.map(|w| el("small").c(w))))
                .c(el("span.mi-k").c(tf("home.n_cards", &[("n", &(n(r, "cards").unwrap_or(0.0) as i64))])))
                .e()
        })
        .collect();
    let search: HtmlInputElement = el("input.ip-q").a("type", "search").a("placeholder", t("import.search")).a("aria-label", t("import.search")).e().unchecked_into();
    let (list, q) = (rows.clone(), search.clone());
    let _ = crate::dom::listen(&search, "input", false, move |_| {
        let w = q.value().to_lowercase();
        for r in &list {
            let _ = r.toggle_attribute_with_force("hidden", !r.text_content().unwrap_or_default().to_lowercase().contains(&w));
        }
    });
    let p2 = prompt.clone();
    let copy = el("button.ip-copy").a("type", "button").on("click", move |_| {
        crate::dom::copy(&p2.text_content().unwrap_or_default());
        toast(&t("import.copied"));
    });
    let body = el("div.imp")
        .c(el("div.mh").c(t("import.from")))
        .c(el("label.ip-s").c(icon("search")).c(Element::from(search)))
        .c(if rows.is_empty() { el("div.ip-none").c(t("import.none")) } else { el("div.ip-l").c(rows) })
        .c(el("hr"))
        .c(el("div.ip-foot").c(el("div.ip-h").c(icon("msg")).c(t("import.tool"))).c(el("p.ip-sub").c(t("import.tool_sub"))).c(prompt).c(copy.c(icon("copy")).c(t("import.copy"))));
    Item::Sub { icon: Some("import"), label: t("import.item"), hint: Some(t("import.item_hint")), items: vec![Item::Raw(body)] }
}

/// Returns the text of key `one` when `n` is 1, else the text of key `many` with `{n}` filled in.
fn count(n: usize, one: &str, many: &str) -> String {
    if n == 1 { t(one) } else { tf(many, &[("n", &n)]) }
}

/// Opens side panel `#import` on board `from_id` (titled `from`, glyph in `color`) and fills it with that board's cards as read from the server, so only a board the person may open answers (see `draw`); it says why when the cards do not load, and draws nothing when the panel was closed meanwhile. The cards go into the current board, in its first column until the person picks another.
fn open(from_id: String, from: String, color: String) {
    let Some(d) = crate::data() else { return };
    let (to, here) = (s(get(&d, "board"), "id"), s(get(&d, "board"), "title"));
    let dest_lanes = current_lanes();
    let p = crate::panel::open(PANEL, &from);
    let head = bar(&from, &color);
    crate::panel::fill(&p, head, el("div.ip-none").c(t("import.loading")), None);
    spawn(async move {
        let got = crate::api::get(&format!("/api/b/{}", enc(&from_id))).await;
        if !p.class_list().contains("on") {
            return;
        }
        let v = match got {
            Ok(v) => v,
            Err(e) => return crate::panel::fill(&p, bar(&from, &color), el("div.ip-none").c(tf("toast.fail", &[("err", &e.msg())])), None),
        };
        let src = lanes_of(&v);
        lanes_of(&d);
        let dest = dest_lanes.first().map(|l| l.key.clone()).unwrap_or_else(|| "todo".into());
        let here = if here.is_empty() { to.clone() } else { here };
        let st = Pick { to, here, from_id, from, color, cards: arr(&v, "cards").to_vec(), src, dest_lanes, dest, q: String::new(), col: String::new(), on: HashSet::new(), subs: true };
        draw(&p, &Rc::new(RefCell::new(st)));
    });
}

/// Returns the bar of the import panel: back (closes it, back to the board), the source board's glyph in `color` without a box, its title `from`, full width and close.
fn bar(from: &str, color: &str) -> El {
    let close: Rc<dyn Fn()> = Rc::new(|| crate::panel::close(PANEL));
    crate::panel::bar(crate::panel::Head {
        icon: Some(el("span.im-g").style(format!("color:{color}")).c(icon("board")).e()),
        title: from.to_string(),
        back: Some(close.clone()),
        actions: vec![],
        on_close: close,
    })
}

/// Returns the name of column `l` of the source board: its title, else the standard name of a base column, else its key.
fn src_name(l: &Lane) -> String {
    l.title.clone().unwrap_or_else(|| if COLUMNS.contains(&l.key.as_str()) { t(&format!("col.{}", l.key)) } else { l.key.clone() })
}

/// Returns the cards under card `id` in `all`, at any depth, each before its own subcards.
fn under<'a>(all: &'a [Value], id: &str) -> Vec<&'a Value> {
    let mut out = Vec::new();
    for c in all.iter().filter(|c| s(c, "parent") == id) {
        out.push(c);
        out.extend(under(all, &s(c, "id")));
    }
    out
}

/// Redraws the import panel `p` from `st`. Head: the bar (see `bar`); "Go into [column] of <this board>" with the target column to pick (its color dot before it); a card search (title or `#id`) and a source column filter, "All columns" first; the "Cards" tab with the count of top cards (cards that are no subcard of another card of the board). Body: a row that checks or unchecks every card shown, with "K of N selected" (half checked when some are), then one row per top card that matches: checkbox, `#id`, title with "N subcards" under it when it has some, and a pill in its source column's color. Foot: the "Bring the subcards" switch, with how many subcards the checked cards have, and "Import N cards", off with none checked. Counts of one take the singular ("1 subcard", "of the 1 checked card", "Import 1 card"). While cards are checked, a dashed "N cards come in here" box tops the target column of the board (see `ghost`). Typing in the search keeps the focus in it.
fn draw(p: &Element, st: &Rc<RefCell<Pick>>) {
    let x = st.borrow();
    let ids: HashSet<String> = x.cards.iter().map(|c| s(c, "id")).collect();
    let tops: Vec<&Value> = x.cards.iter().filter(|c| !ids.contains(&s(c, "parent"))).collect();
    let q = x.q.to_lowercase();
    let shown: Vec<&Value> = tops.iter().copied().filter(|c| (x.col.is_empty() || s(c, "column") == x.col) && (q.is_empty() || s(c, "title").to_lowercase().contains(&q) || format!("#{}", s(c, "id")).contains(&q))).collect();
    let k = tops.iter().filter(|c| x.on.contains(&s(c, "id"))).count();
    let with_subs: Vec<usize> = tops.iter().filter(|c| x.on.contains(&s(c, "id"))).map(|c| under(&x.cards, &s(c, "id")).len()).filter(|n| *n > 0).collect();
    let dest_color = x.dest_lanes.iter().find(|l| l.key == x.dest).map(lane_color).unwrap_or_default();
    let dests: Vec<El> = x.dest_lanes.iter().map(|l| el("option").a("value", &l.key).flag("selected", l.key == x.dest).c(col_name(&l.key))).collect();
    let cols: Vec<El> = std::iter::once(el("option").a("value", "").c(t("import.all_cols"))).chain(x.src.iter().map(|l| el("option").a("value", &l.key).flag("selected", l.key == x.col).c(src_name(l)))).collect();
    let pick = |f: fn(&mut Pick, String)| {
        let (st, p) = (st.clone(), p.clone());
        move |e: web_sys::Event| {
            let v = e.target().and_then(|t| t.dyn_into::<HtmlSelectElement>().ok()).map(|s| s.value()).unwrap_or_default();
            f(&mut st.borrow_mut(), v);
            draw(&p, &st);
        }
    };
    let typed = {
        let (st, p) = (st.clone(), p.clone());
        move |e: web_sys::Event| {
            st.borrow_mut().q = e.target().and_then(|t| t.dyn_into::<HtmlInputElement>().ok()).map(|i| i.value()).unwrap_or_default();
            draw(&p, &st);
            if let Some(i) = qs("#import .im-q input").and_then(|i| i.dyn_into::<HtmlInputElement>().ok()) {
                focus(&i);
                let n = i.value().chars().count() as u32;
                let _ = i.set_selection_range(n, n);
            }
        }
    };
    let head = el("div.im-h")
        .c(bar(&x.from, &x.color))
        .c(el("div.im-to")
            .c(el("span").c(t("import.into")))
            .c(el("label.chip.im-dest").c(el("span.dot").style(format!("background:{dest_color}"))).c(el("select").a("aria-label", t("import.dest")).on("change", pick(|s, v| s.dest = v)).c(dests)))
            .c(el("span").c(tf("import.into_of", &[("board", &x.here)]))))
        .c(el("div.im-find")
            .c(el("label.im-q").c(icon("search")).c(el("input").a("type", "search").a("value", &x.q).a("placeholder", t("import.find")).a("aria-label", t("import.find")).on("input", typed)))
            .c(el("label.chip.im-col").c(el("select").a("aria-label", t("import.src_col")).on("change", pick(|s, v| s.col = v)).c(cols))))
        .c(crate::panel::tabs(vec![crate::panel::Tab { key: "cards", label: t("import.tab"), count: tops.len() }], "cards", Rc::new(|_| {})));
    let shown_ids: Vec<String> = shown.iter().map(|c| s(c, "id")).collect();
    let all_on = !shown_ids.is_empty() && shown_ids.iter().all(|i| x.on.contains(i));
    let master: HtmlInputElement = el("input").a("type", "checkbox").e().unchecked_into();
    master.set_checked(all_on);
    master.set_indeterminate(!all_on && shown_ids.iter().any(|i| x.on.contains(i)));
    {
        let (st, p) = (st.clone(), p.clone());
        let _ = crate::dom::listen(&master, "change", false, move |_| {
            {
                let mut m = st.borrow_mut();
                for i in &shown_ids {
                    if all_on {
                        m.on.remove(i);
                    } else {
                        m.on.insert(i.clone());
                    }
                }
            }
            draw(&p, &st);
        });
    }
    let rows: Vec<El> = shown
        .iter()
        .map(|c| {
            let id = s(c, "id");
            let subs = under(&x.cards, &id).len();
            let lane = x.src.iter().find(|l| l.key == s(c, "column"));
            let b: HtmlInputElement = el("input").a("type", "checkbox").e().unchecked_into();
            b.set_checked(x.on.contains(&id));
            let (st, p, i2) = (st.clone(), p.clone(), id.clone());
            let _ = crate::dom::listen(&b, "change", false, move |_| {
                {
                    let mut m = st.borrow_mut();
                    if !m.on.remove(&i2) {
                        m.on.insert(i2.clone());
                    }
                }
                draw(&p, &st);
            });
            el("label.im-r")
                .c(Element::from(b))
                .c(el("span.num").c(format!("#{id}")))
                .c(el("span.t").c(s(c, "title")).c((subs > 0).then(|| el("small").c(count(subs, "import.n_sub_one", "import.n_subs")))))
                .c(lane.map(|l| el("span.im-cc").style(format!("background:{}", lane_color(l))).c(src_name(l))))
        })
        .collect();
    let body = el("div.im-ls")
        .c((!shown.is_empty()).then(|| el("label.im-all").c(Element::from(master)).c(tf("import.picked", &[("k", &k), ("n", &tops.len())]))))
        .c(if tops.is_empty() { vec![el("div.ip-none").c(t("import.no_cards"))] } else { rows });
    let sw = {
        let (st, p) = (st.clone(), p.clone());
        el("button.tg").cls(if x.subs { "on" } else { "" }).a("type", "button").a("role", "switch").a("aria-checked", x.subs.to_string()).a("aria-label", t("import.take_subs")).on("click", move |_| {
            let on = !st.borrow().subs;
            st.borrow_mut().subs = on;
            draw(&p, &st);
        })
    };
    let more = with_subs.iter().sum::<usize>();
    let go = {
        let st = st.clone();
        el("button.btn.im-go").a("type", "button").flag("disabled", k == 0).on("click", move |_| {
            let x = st.borrow();
            let chosen: Vec<Value> = x.cards.iter().filter(|c| x.on.contains(&s(c, "id")) && !ids.contains(&s(c, "parent"))).cloned().collect();
            let (to, from_id, dest, all, subs) = (x.to.clone(), x.from_id.clone(), x.dest.clone(), x.cards.clone(), x.subs);
            spawn(async move {
                if bring(to, from_id, dest, chosen, all, subs).await {
                    crate::panel::close(PANEL);
                }
            });
        })
    };
    let foot = el("div.im-ft")
        .c(el("label.im-sw").c(sw).c(el("span").c(t("import.take_subs")).c((more > 0).then(|| el("small").c(tf(if with_subs.len() == 1 { "import.subs_of_one" } else { "import.subs_of" }, &[("subs", &count(more, "import.n_sub_one", "import.n_subs")), ("k", &with_subs.len())]))))))
        .c(go.c(icon("import")).c(count(k, "import.go_one", "import.go")));
    let (dest, n) = (x.dest.clone(), k);
    drop(x);
    crate::panel::fill(p, head, body, Some(foot));
    ghost(&dest, n);
}

/// Puts a dashed "N cards come in here" box at the top of column `dest` of the board on the page, in place of the one there was; none when `n` is zero. The box shows only while the import panel is open.
fn ghost(dest: &str, n: usize) {
    for g in qsa(&crate::dom::doc().into(), ".im-ghost") {
        g.remove();
    }
    let Some(cards) = (n > 0).then(|| qs(&format!(".col[data-col=\"{dest}\"] .cards"))).flatten() else { return };
    let g = el("div.im-ghost").c(icon("import")).c(count(n, "import.ghost_one", "import.ghost")).e();
    let _ = cards.insert_before(&g, cards.first_child().as_ref());
}

/// Adds copies of `cards` of board `from_id` to column `dest` of board `to` in one batch, reading each card's text first: title, text, due date, tags, color, kind and address, the person as assignee for a regular card, and the next free ids in order. With `subs`, each card's subcards in `all` come right after it, at any depth, as subcards of its copy. The source board stays as it was. It says how many came in, or why nothing did, and returns whether they came in.
async fn bring(to: String, from_id: String, dest: String, cards: Vec<Value>, all: Vec<Value>, subs: bool) -> bool {
    let Some(d) = crate::data() else { return false };
    let mut next = arr(&d, "cards").iter().filter_map(|c| s(c, "id").parse::<i64>().ok()).max().unwrap_or(0).max(0) + 1;
    let order: Vec<Value> = cards.iter().flat_map(|c| std::iter::once(c.clone()).chain(if subs { under(&all, &s(c, "id")).into_iter().cloned().collect() } else { vec![] })).collect();
    let mut ids: HashMap<String, String> = HashMap::new();
    let mut list = Vec::new();
    for c in &order {
        let full = crate::api::get(&format!("/api/b/{}/cards/{}?events=1", enc(&from_id), enc(&s(c, "id")))).await.unwrap_or_else(|_| c.clone());
        let mut fields = json!({ "status": dest });
        for k in ["due", "tags", "color", "kind", "url"] {
            if has(&full, k) {
                fields[k] = full[k].clone();
            }
        }
        if let Some(p) = ids.get(&s(c, "parent")) {
            fields["parent"] = json!(p);
        }
        if !has(&full, "kind") {
            fields["assignee"] = json!("user");
        }
        let md = Some(s(&full, "md")).filter(|m| !m.is_empty()).map(Value::from).unwrap_or(Value::Null);
        ids.insert(s(c, "id"), next.to_string());
        list.push(json!({"op": "add", "card": next.to_string(), "title": s(&full, "title"), "fields": fields, "md": md}));
        next += 1;
    }
    let n = list.len();
    crate::write_now(to, list, tf("import.brought", &[("n", &n)])).await
}
