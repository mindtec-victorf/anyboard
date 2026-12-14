use crate::dom::{call, el, icon, prop, window};
use crate::i18n::{t, tf};
use crate::menu::Item;
use crate::ui::{ago, toast};
use crate::val::{get, has, n, s};
use web_sys::{Element, HtmlInputElement};
use wasm_bindgen::JsCast;

const GLYPHS: [&str; 6] = ["#d9534f", "#db2777", "#7b61ff", "#16a34a", "#64748b", "#2563eb"];

/// Returns the "Import from another board" entry of the Add menu: a row (glyph, label, a short line and a chevron) whose flyout lists the person's other boards, last changed first (title, when it changed, card count), under a search field, then "From another tool?" with a ready prompt in a box and a Copy prompt button. The prompt names the current board (title and id), gives the `import` batch format and tells the agent to show the person what will come in and wait for an OK before it writes. Choosing a board of the list rewrites the prompt to bring chosen cards from that board, since picking the cards in the menu comes later. Clicks inside the flyout keep the menu open; Copy prompt puts the box's text on the clipboard and says so.
pub fn item() -> Item {
    let d = crate::data().map(|d| get(&d, "board").clone()).unwrap_or_default();
    let (id, title) = (s(&d, "id"), s(&d, "title"));
    let target = if title.is_empty() { id.clone() } else { title };
    let head = el("span").c(t("import.tool")).e();
    let sub = el("p.ip-sub").c(t("import.tool_sub")).e();
    let prompt = el("div.ip-box").c(tf("import.prompt_tool", &[("title", &target), ("id", &id)])).e();
    let mut others: Vec<_> = crate::rows().into_iter().filter(|r| s(r, "kind") == "board" && s(r, "id") != id && !has(r, "archived") && !has(r, "error")).collect();
    others.sort_by_key(|r| std::cmp::Reverse(s(r, "updated")));
    let rows: Vec<Element> = others
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let from = if has(r, "title") { s(r, "title") } else { s(r, "id") };
            let when = has(r, "updated").then(|| tf("home.updated", &[("when", &ago(&s(r, "updated")))]));
            let (from_id, head, sub, prompt, target, id) = (s(r, "id"), head.clone(), sub.clone(), prompt.clone(), target.clone(), id.clone());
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
