use crate::dom::{call, el, enc, icon, prop, spawn, window};
use crate::i18n::{t, tf};
use crate::menu::Item;
use crate::ui::{ago, toast};
use crate::val::{arr, get, has, n, s};
use serde_json::{json, Value};
use web_sys::{Element, HtmlInputElement};
use wasm_bindgen::JsCast;

const GLYPHS: [&str; 6] = ["#d9534f", "#db2777", "#7b61ff", "#16a34a", "#64748b", "#2563eb"];

/// Returns the "Import from another board" entry of the Add menu: a row (glyph, label, a short line and a chevron) whose flyout lists the person's other boards, last changed first (title, when it changed, card count), under a search field, then "From another tool?" with a ready prompt in a box and a Copy prompt button. The prompt names the current board (title and id), gives the `import` batch format and tells the agent to show the person what will come in and wait for an OK before it writes. Choosing a board of the list shows its cards to pick (see `pick`) and rewrites the prompt to bring chosen cards from that board through an agent. Clicks inside the flyout keep the menu open; Copy prompt puts the box's text on the clipboard and says so.
pub fn item() -> Item {
    let d = crate::data().map(|d| get(&d, "board").clone()).unwrap_or_default();
    let (id, title) = (s(&d, "id"), s(&d, "title"));
    let target = if title.is_empty() { id.clone() } else { title };
    let head = el("span").c(t("import.tool")).e();
    let sub = el("p.ip-sub").c(t("import.tool_sub")).e();
    let prompt = el("div.ip-box").c(tf("import.prompt_tool", &[("title", &target), ("id", &id)])).e();
    let mut others: Vec<_> = crate::rows().into_iter().filter(|r| s(r, "kind") == "board" && s(r, "id") != id && !has(r, "archived") && !has(r, "error")).collect();
    others.sort_by_key(|r| std::cmp::Reverse(s(r, "updated")));
    let picker = el("div.ip-pick").flag("hidden", true).e();
    let rows: Vec<Element> = others
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let from = if has(r, "title") { s(r, "title") } else { s(r, "id") };
            let when = has(r, "updated").then(|| tf("home.updated", &[("when", &ago(&s(r, "updated")))]));
            let (from_id, head, sub, prompt, target, id, picker) = (s(r, "id"), head.clone(), sub.clone(), prompt.clone(), target.clone(), id.clone(), picker.clone());
            let label = from.clone();
            el("button.mi.ip-b")
                .data("board", &from_id)
                .on("click", move |e| {
                    if let Some(b) = e.current_target().and_then(|t| t.dyn_into::<Element>().ok()) {
                        for o in b.parent_element().map(|p| crate::dom::qsa(&p, ".ip-b.on")).unwrap_or_default() {
                            let _ = o.class_list().remove_1("on");
                        }
                        let _ = b.class_list().add_1("on");
                    }
                    head.set_text_content(Some(&from));
                    sub.set_text_content(Some(&t("import.board_sub")));
                    prompt.set_text_content(Some(&tf("import.prompt_board", &[("title", &target), ("id", &id), ("from", &from), ("from_id", &from_id)])));
                    pick(&picker, id.clone(), from_id.clone(), from.clone());
                })
                .c(el("span.mi-i").style(format!("color:{}", GLYPHS[i % GLYPHS.len()])).c(icon("board")))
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
        let clip = prop(&window().navigator(), "clipboard");
        if !clip.is_undefined() {
            call(&clip, "writeText", &[p2.text_content().unwrap_or_default().into()]);
        }
        toast(&t("import.copied"));
    });
    let fly = el("div.menu.fly.imp")
        .a("role", "group")
        .a("aria-label", t("import.item"))
        .on("click", |e| e.stop_propagation())
        .c(el("div.mh").c(t("import.from")))
        .c(el("label.ip-s").c(icon("search")).c(Element::from(search)))
        .c(if rows.is_empty() { el("div.ip-none").c(t("import.none")) } else { el("div.ip-l").c(rows) })
        .c(picker)
        .c(el("hr"))
        .c(el("div.ip-foot").c(el("div.ip-h").c(icon("msg")).c(head)).c(sub).c(prompt).c(copy.c(icon("copy")).c(t("import.copy"))));
    let row = el("button.mi.has-sub")
        .a("role", "menuitem")
        .a("aria-haspopup", "true")
        .on("click", |e| e.stop_propagation())
        .c(el("span.mi-i").data("i", "import").c(icon("import")))
        .c(el("span.mi-l").c(t("import.item")).c(el("small").c(t("import.item_hint"))))
        .c(el("span.mi-c").c(icon("chev")));
    Item::Raw(el("div.sub.imps").c(row).c(fly))
}

/// Fills `area` with the cards of board `from_id` (titled `from`) as read from the server, so only a board the person may open answers: one checkbox per card (title and column) and a "Bring N cards" button, off while none is checked. The button adds copies of the checked cards to board `to` in one batch, in list order with the next free ids: title, text, due date, tags and color, the column when `to` has a column of that key (else To do), the person as assignee for a regular card; subcards come as cards of their own and the source board stays as it was. It says how many came in, or why nothing did.
fn pick(area: &Element, to: String, from_id: String, from: String) {
    let area = area.clone();
    let _ = area.toggle_attribute_with_force("hidden", false);
    area.replace_children_with_node_0();
    crate::dom::add(&area, el("div.ip-none").c(t("import.loading")).into());
    spawn(async move {
        let v = match crate::api::get(&format!("/api/b/{}", enc(&from_id))).await {
            Ok(v) => v,
            Err(e) => {
                area.replace_children_with_node_0();
                crate::dom::add(&area, el("div.ip-none").c(tf("toast.fail", &[("err", &e.msg())])).into());
                return;
            }
        };
        let cards: Vec<Value> = arr(&v, "cards").to_vec();
        area.replace_children_with_node_0();
        if cards.is_empty() {
            crate::dom::add(&area, el("div.ip-none").c(t("import.no_cards")).into());
            return;
        }
        let go: Element = el("button.ip-go").a("type", "button").flag("disabled", true).c(icon("import")).c(tf("import.bring", &[("n", &0)])).e();
        let boxes: Vec<HtmlInputElement> = cards.iter().map(|_| el("input").a("type", "checkbox").e().unchecked_into()).collect();
        let list: Vec<Element> = cards
            .iter()
            .zip(&boxes)
            .map(|(c, b)| {
                let (b2, all, go) = (b.clone(), boxes.clone(), go.clone());
                let _ = crate::dom::listen(&b2, "change", false, move |_| {
                    let k = all.iter().filter(|x| x.checked()).count();
                    let _ = go.toggle_attribute_with_force("disabled", k == 0);
                    go.set_text_content(Some(&tf("import.bring", &[("n", &k)])));
                });
                el("label.ip-c").c(Element::from(b.clone())).c(el("span").c(s(c, "title"))).c(el("small").c(crate::board::col_name(&s(c, "column")))).e()
            })
            .collect();
        let (picked, all) = (cards.clone(), boxes.clone());
        let _ = crate::dom::listen(&go, "click", false, move |_| {
            let chosen: Vec<Value> = picked.iter().zip(&all).filter(|(_, b)| b.checked()).map(|(c, _)| c.clone()).collect();
            let (to, from_id) = (to.clone(), from_id.clone());
            spawn(async move { bring(to, from_id, chosen).await });
        });
        crate::dom::add(&area, el("div.mh").c(tf("import.cards_of", &[("from", &from)])).into());
        crate::dom::add(&area, el("div.ip-cl").c(list).into());
        crate::dom::add(&area, go.into());
    });
}

/// Adds copies of `cards` of board `from_id` to board `to` in one batch (see `pick`), reading each card's text first.
async fn bring(to: String, from_id: String, cards: Vec<Value>) {
    let Some(d) = crate::data() else { return };
    let mut next = arr(&d, "cards").iter().filter_map(|c| s(c, "id").parse::<i64>().ok()).max().unwrap_or(0).max(0) + 1;
    let keys: Vec<String> = crate::board::current_lanes().into_iter().map(|l| l.key).collect();
    let mut list = Vec::new();
    for c in &cards {
        let full = crate::api::get(&format!("/api/b/{}/cards/{}?events=1", enc(&from_id), enc(&s(c, "id")))).await.unwrap_or_else(|_| c.clone());
        let mut fields = json!({});
        for k in ["due", "tags", "color", "kind", "url"] {
            if has(&full, k) {
                fields[k] = full[k].clone();
            }
        }
        let col = s(&full, "column");
        if keys.contains(&col) && col != "todo" {
            fields["status"] = json!(col);
        }
        if !has(&full, "kind") {
            fields["assignee"] = json!("user");
        }
        let md = Some(s(&full, "md")).filter(|m| !m.is_empty()).map(Value::from).unwrap_or(Value::Null);
        list.push(json!({"op": "add", "card": next.to_string(), "title": s(&full, "title"), "fields": fields, "md": md}));
        next += 1;
    }
    let n = list.len();
    crate::write_now(to, list, tf("import.brought", &[("n", &n)])).await;
}
