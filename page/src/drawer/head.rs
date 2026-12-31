use super::*;

pub(super) const CHIPS: [&str; 4] = ["priority", "due", "blocked", "waiting"];

pub(super) const MORE: [(&str, &str); 6] = [("next", "arrow"), ("situation", "text"), ("estimate", "cal"), ("spent", "play"), ("blocked", "lock"), ("waiting", "pause")];

/// Returns the priority chip of card `d`: a dropdown (see `ui::priority_dropdown`) that shows the priority tag, or "+ Priority" when there is none, and saves the pick at once (None clears it); when `ro` the tag alone, with nothing to pick.
fn priority_chip(d: &Value, ro: bool) -> El {
    let cur = n(d, "priority").filter(|p| *p != 0.0).map(|p| if p >= 3.0 { "3".to_string() } else { num_text(p) }).unwrap_or_default();
    if ro {
        return el("span.chip.hasp").c(crate::ui::priority_tag(&cur));
    }
    crate::ui::priority_dropdown(&format!("+ {}", t("f.priority")), &cur, |v| save("priority", v.parse::<f64>().map(crate::val::num).unwrap_or(Value::Null))).cls(if cur.is_empty() { "ghost" } else { "hasp" })
}

/// Returns the chip row under the title, each chip on one line with text too long for it cut with an ellipsis and shown whole on hover: why the card is behind when it is (see `today::stale_text`, with when its last note was), the source board (For you and linked cards; opens the card there), the column and who the card is for (each a one-click select), the parent card of a subtask, open requests, the agents on the card (see `pop::crew_chip`) followed, when there is a single one whose claim leads back to its session, by a "Back to the session" button that opens that menu (see `session::open_menu`), one chip per filled field (click to edit; the card color is in the bar's ··· menu, see `bar_actions`), the time spent against the estimate (see `pop::time_chip`), `+ Priority` and `+ Due` when empty, one chip per tag in its color with × to take it off, `+ Tags` that opens the tag field (see `tags_editor`), and a More menu for the other fields; the field being edited shows as an input that saves on Enter or change and cancels on Escape or leaving it.
pub(super) fn chips() -> El {
    let x = st();
    let d = x.d.clone();
    let ro = x.o.readonly;
    let mut out = el("div.chips");
    if let Some(why) = crate::today::stale_text(&d, "stale.long") {
        let st = field(&d, "stale");
        let tail = if s(st, "why") == "commits" { format!(" · {}", crate::ui::ago(&s(st, "since"))) } else { String::new() };
        out = out.c(el("span.chip.old").c(crate::dom::icon("lock")).c(why).c(tail));
    }
    if has(&d, "source_board") && x.board != s(&d, "source_board") {
        let label = if has(&d, "source_title") { s(&d, "source_title") } else { s(&d, "source_board") };
        out = out.c(el("a.chip.src").a("href", format!("#/b/{}/c/{}", enc(&s(&d, "source_board")), enc(&s(&d, "source_id")))).a("title", &label).a("aria-label", format!("{} · {label}", t("drawer.open_board"))).c(crate::dom::icon("board")).c(el("span.cv").c(label)));
    }
    let dot = if d.get("state").is_some() { s(&d, "state") } else { s(&d, "column") };
    let col = s(&d, "column");
    let lanes = current_lanes().into_iter().map(|c| (c.key.clone(), col_name(&c.key))).collect();
    let colm = crate::ui::dropdown(&t("drawer.column"), &col, lanes, |v| spawn(move_to(v))).cls("colm");
    let _ = colm.0.prepend_with_node_1(&el("span.dot").cls(dot).e());
    out = out.c(colm);
    if has(&d, "parent") {
        let (b, _) = target(&x.board, &d);
        out = out.c(el("a.chip.par").a("href", format!("#/b/{}/c/{}", enc(&b), enc(&s(&d, "parent")))).c("↳ ").c(tf("drawer.subtask_of", &[("id", &s(&d, "parent"))])));
    }
    let to = s(&d, "assignee");
    let mut choices: Vec<(String, String)> = [("", "assign.none"), ("user", "assign.user"), ("agent", "assign.agent")].into_iter().map(|(v, l)| (v.to_string(), t(l))).collect();
    if !to.is_empty() && to != "user" && to != "agent" {
        choices.push((to.clone(), for_label(&to)));
    }
    let you = to == "user" || to.starts_with("user:");
    let who = crate::ui::dropdown(&t("f.for"), &to, choices, |v| save("assignee", if v.is_empty() { Value::Null } else { Value::String(v) })).cls("for").cls(if you { "you" } else { "" });
    let _ = who.0.prepend_with_node_1(&crate::dom::icon(crate::board::who_icon(&to)));
    out = out.c(who);
    let reqs = n(&d, "requests_open").unwrap_or(0.0);
    if reqs > 0.0 {
        out = out.c(el("span.chip.ask").c(if reqs == 1.0 { t("drawer.request_one") } else { tf("drawer.requests", &[("n", &num_text(reqs))]) }));
    }
    if has(&d, "claimed_by") {
        let cb = field(&d, "claimed_by");
        out = out.c(crew_chip(&d, ro));
        if crate::crew::agents(&d).len() == 1 && crate::session::ways(cb).is_some() {
            let claim = cb.clone();
            out = out.c(el("button.chip.back").a("type", "button").a("aria-haspopup", "menu").on("click", move |e| {
                e.stop_propagation();
                if let Some(b) = e.current_target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()) {
                    crate::session::open_menu(&b, &claim);
                }
            }).c(crate::dom::icon("back")).c(t("back.title")).c(crate::dom::icon("chev")));
        }
    }
    for k in CHIPS {
        if k == "blocked" {
            out = out.c(time_chip(&d, ro));
        }
        if k == "priority" {
            if !ro || has(&d, k) {
                out = out.c(priority_chip(&d, ro));
            }
        } else if x.edit.as_deref() == Some(k) {
            out = out.c(editor(k));
        } else if has(&d, k) {
            let v = if k == "due" { s(&d, k).replacen('T', " ", 1) } else { s(&d, k) };
            let full = format!("{}: {v}", t(&format!("f.{k}")));
            out = out.c(el("button.chip").a("id", format!("chip-{k}")).flag("disabled", ro).a("title", &full).on("click", move |_| edit_field(k)).c(el("span.cv").c(full)));
        } else if !ro && k == "due" {
            out = out.c(el("button.chip.ghost").a("id", format!("chip-{k}")).on("click", move |_| edit_field(k)).c(format!("+ {}", t(&format!("f.{k}")))));
        }
    }
    for tag in arr(&d, "tags").iter().map(text) {
        let rest: Vec<Value> = arr(&d, "tags").iter().filter(|t2| text(t2) != tag).cloned().collect();
        out = out.c(el("span.chip.tg").a("title", &tag).style(crate::tags::style(&tag)).c(el("span.cv").c(&tag)).c((!ro).then(|| {
            el("button.x").a("aria-label", tf("tags.remove", &[("tag", &tag)])).on("click", move |_| save("tags", Value::Array(rest.clone()))).c("×")
        })));
    }
    if x.edit.as_deref() == Some("tags") {
        out = out.c(tags_editor(&d));
    } else if !ro {
        out = out.c(el("button.chip.ghost#add-tag").on("click", |_| edit_field("tags")).c(format!("+ {}", t("f.tags"))));
    }
    if let Some(k) = x.edit.as_deref().filter(|k| !CHIPS.contains(k) && *k != "tags") {
        out = out.c(editor(k));
    }
    if !ro {
        out = out.c(el("button.chip.ghost#more").a("type", "button").a("aria-haspopup", "menu").on("click", |e| {
            let Some(b) = e.current_target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()) else { return };
            let items = MORE.iter().map(|&(k, ic)| crate::menu::hint_act(ic, t(&format!("f.{k}")), t(&format!("more.{k}")), move || match k {
                "estimate" => open_form(Of::Estimate),
                "spent" => open_form(Of::New),
                _ => edit_field(k),
            })).collect();
            crate::menu::open_under(&b, items);
            if let Some(m) = crate::menu::current() {
                let _ = m.class_list().add_1("ddm");
            }
        }).c(format!("+ {}", t("drawer.more"))));
    }
    out
}

/// Starts editing field `k` of the open card in the chip row, remembering the value it has now, and focuses its input.
pub(super) fn edit_field(k: &str) {
    upd(|s| {
        s.was = field(&s.d, k).clone();
        s.edit = Some(k.into());
    });
    render();
    if let Some(i) = crate::dom::qs(&format!("#drawer .chips [name=\"{k}\"]")) {
        focus(&i);
    }
}

/// Returns the input chip for field `k`: a date typed in the page language's order (see `datefield::date_field`) and an optional time for due (see `due_value`; a picked date saves with the time beside it, a picked time saves once there is a date), text filled with the current value otherwise; Enter (or a picked date or priority) saves a changed value, Escape or leaving it cancels. When someone else changed the field after it was opened (see `edit_field`), the first Enter says so and keeps the editor, and the next one saves; a value the server refuses comes back in the editor.
pub(super) fn editor(k: &str) -> El {
    let x = st();
    let cur = field(&x.d, k).clone();
    let key_s = k.to_string();
    let done: Rc<dyn Fn(String)> = {
        let (cur, k) = (cur.clone(), key_s.clone());
        Rc::new(move |v: String| {
            let val = if v.is_empty() { Value::Null } else { Value::String(v) };
            let same = match (&cur, &val) {
                (Value::Number(a), Value::Number(b)) => a.as_f64() == b.as_f64(),
                (a, b) => a == b,
            };
            if !same && st().was != cur {
                upd(|s| s.was = cur.clone());
                return toast(&tf("drawer.field_changed", &[("now", &text(&cur))]));
            }
            upd(|s| s.edit = None);
            if same {
                return render();
            }
            let (k, x) = (k.clone(), st());
            spawn(async move {
                let typed = text(&val);
                if write(vec![change(&k, val)]).await || !STATE.with(|s| s.borrow().as_ref().is_some_and(|s| s.board == x.board && s.card == x.card && s.edit.is_none())) {
                    return;
                }
                edit_field(&k);
                if let Some(i) = crate::dom::qs(&format!("#drawer .chips [name=\"{k}\"]")).filter(|_| k != "due") {
                    let _ = js_sys::Reflect::set(&i, &"value".into(), &typed.into());
                }
            });
        })
    };
    let due = k == "due";
    let (day, hm) = text(&cur).split_once('T').map(|(a, b)| (a.to_string(), b.to_string())).unwrap_or((text(&cur), String::new()));
    let d1 = done.clone();
    let base = if due { crate::datefield::date_field(&day, &t("f.due")) } else { el("input").a("value", text(&cur)).a("aria-label", t(&format!("f.{k}"))).a("type", "text") };
    let mut input = base.a("name", k)
        .on("keydown", move |e| match key(&e).as_str() {
            "Enter" if due => {
                let v = due_value();
                if !v.is_empty() || target_value(&e).trim().is_empty() {
                    d1(v);
                }
            }
            "Enter" => d1(target_value(&e).trim().to_string()),
            "Escape" => {
                e.stop_propagation();
                upd(|s| s.edit = None);
                render();
            }
            _ => {}
        });
    let blur = {
        let k2 = key_s.clone();
        move |_: web_sys::Event| {
            let k3 = k2.clone();
            set_timeout(150, move || {
                let editing = STATE.with(|s| s.borrow().as_ref().is_some_and(|x| x.edit.as_deref() == Some(k3.as_str())));
                let inside = crate::dom::doc().active_element().is_some_and(|a| a.closest("#drawer .chip.edit").ok().flatten().is_some());
                if editing && !inside {
                    upd(|s| s.edit = None);
                    render();
                }
            });
        }
    };
    if !due {
        return el("span.chip.edit").c(el("span").c(t(&format!("f.{k}")))).c(input.on("blur", blur));
    }
    let d2 = done.clone();
    let d5 = done.clone();
    input = input
        .on("input", move |e| {
            let v = due_value();
            if !v.is_empty() && crate::datefield::page_iso(&target_value(&e)).is_some() {
                d5(v);
            }
        })
        .on("change", move |e| {
            if target_value(&e).trim().is_empty() {
                d2(String::new());
            }
        })
        .on("blur", blur.clone());
    let d3 = done.clone();
    let d4 = done.clone();
    let time = el("input").a("name", "due_time").a("type", "time").a("value", hm).a("aria-label", t("f.due_time"))
        .on("change", move |_| {
            let v = due_value();
            if !v.is_empty() {
                d3(v);
            }
        })
        .on("keydown", move |e| match key(&e).as_str() {
            "Enter" => d4(due_value()),
            "Escape" => {
                e.stop_propagation();
                upd(|s| s.edit = None);
                render();
            }
            _ => {}
        })
        .on("blur", blur);
    el("span.chip.edit").c(el("span").c(t("f.due"))).c(input).c(time)
}

/// Returns the due date typed in the chip being edited: `YYYY-MM-DD`, `YYYY-MM-DDTHH:MM` when the time field has a time too, or empty when there is no date.
fn due_value() -> String {
    let get = |n: &str| crate::dom::qs(&format!("#drawer .chips [name=\"{n}\"]")).map(|e| prop(&e, "value").as_string().unwrap_or_default()).unwrap_or_default();
    let (day, hm) = (crate::datefield::page_iso(&get("due")).unwrap_or_default(), get("due_time"));
    if day.is_empty() || hm.is_empty() { day } else { format!("{day}T{hm}") }
}

/// Returns the tag field of the open card (see `tags::editor`): a picked tag is put on the card, or taken off when the card carries it, with the card's etag, and the field stays open for the next one; a new color goes to the board through the `tag_color` op of the card's write target; closing leaves edit mode while the card is open and still editing its tags.
pub(super) fn tags_editor(d: &Value) -> El {
    let on: Vec<String> = arr(d, "tags").iter().map(text).collect();
    let list = on.clone();
    crate::tags::editor(
        &on,
        Rc::new(move |tag| {
            let next: Vec<Value> = if list.contains(&tag) { list.iter().filter(|x| **x != tag).cloned().map(Value::String).collect() } else { list.iter().cloned().chain([tag]).map(Value::String).collect() };
            save("tags", Value::Array(next));
        }),
        Rc::new(|tag, color| write_later(vec![json!({"op": "tag_color", "tag": tag, "color": color})])),
        Rc::new(|| {
            if STATE.with(|s| s.borrow().as_ref().is_some_and(|x| x.edit.as_deref() == Some("tags"))) {
                upd(|s| s.edit = None);
                render();
            }
        }),
    )
}

/// Returns the change of field `k` of the open card to `v`, with the card's etag.
fn change(k: &str, v: Value) -> Value {
    let mut changes = Map::new();
    changes.insert(k.into(), v);
    json!({"op": "set", "changes": changes, "etag": s(&st().d, "etag")})
}

/// Writes field `k` of the open card (see `change`).
pub(super) fn save(k: &str, v: Value) {
    write_later(vec![change(k, v)]);
}

/// Returns the open card's cover when it is still one of its attachments, else None.
fn cover_of(d: &Value) -> Option<String> {
    let c = s(d, "cover");
    (!c.is_empty() && arr(d, "files").iter().any(|f| s(f, "name") == c)).then_some(c)
}

/// Returns the drawer bar `bar` dressed for the open card: with a cover (see `cover_of`), the class `cov` and the picture behind it, the title over its bottom; with a color, a stripe of it on the left edge (`span.cbar`).
pub(super) fn dress_bar(bar: El, board: &str, d: &Value) -> El {
    let (b, c) = target(board, d);
    let bar = match cover_of(d) {
        Some(name) => bar.cls("cov").style(format!("--cover:url(\"{}\")", crate::card::file_url(&b, &c, &name))),
        None => bar,
    };
    bar.c(hex(d, "color").map(|color| el("span.cbar").style(format!("background:{color}"))))
}

/// Returns the cover choices: one entry per image attached to the open card (a pick makes it the cover) and "Upload image…", which opens the file picker, attaches the picked image and makes it the cover.
fn cover_items() -> Vec<crate::menu::Item> {
    let d = st().d.clone();
    let mut items: Vec<crate::menu::Item> = arr(&d, "files")
        .iter()
        .map(|f| s(f, "name"))
        .filter(|n| n.rsplit_once('.').is_some_and(|(_, e)| ["png", "jpg", "jpeg", "gif", "webp", "svg", "avif"].contains(&e.to_lowercase().as_str())))
        .map(|n| {
            let v = n.clone();
            crate::menu::icon_act("img", n, move || save("cover", Value::String(v.clone())))
        })
        .collect();
    items.push(crate::menu::icon_act("plus", t("capa.upload"), upload_cover));
    items
}

/// Opens the file picker for images; the picked one is attached to the open card's write target and becomes its cover.
fn upload_cover() {
    let x = st();
    let (b, c) = target(&x.board, &x.d);
    let pick: HtmlInputElement = el("input").a("type", "file").a("accept", "image/*").flag("hidden", true)
        .on("change", move |e| {
            let Some(f) = files_of(&prop(&e.target().map(wasm_bindgen::JsValue::from).unwrap_or_default(), "files")).into_iter().next() else { return };
            let (b, c) = (b.clone(), c.clone());
            spawn(async move {
                match upload(&b, &c, f.unchecked_ref::<Blob>()).await {
                    Ok(r) => {
                        write(vec![json!({"op": "set", "changes": {"cover": s(&r, "name")}})]).await;
                    }
                    Err(e) => toast(&tf("toast.fail", &[("err", &e.msg())])),
                }
            });
        })
        .e()
        .unchecked_into();
    pick.click();
}

/// Returns the buttons a writable card adds to the drawer bar (the page CSS puts them after Full width): the cover button, which opens the cover choices under it (see `cover_items`), and ···, which lists "Change cover" (or "Add cover"; a click on it opens the same choices at once under the button, with no flyout), "Remove cover" when the card has a cover, then the section "Card color" with the six board swatches (a click sets the color; a click on the current one clears it). A read-only card gets none.
pub(super) fn bar_actions() -> Vec<El> {
    let x = st();
    if x.o.readonly {
        return Vec::new();
    }
    let has_cover = cover_of(&x.d).is_some();
    let label = t(if has_cover { "capa.change" } else { "capa.add" });
    let anchor = |e: &web_sys::Event| e.current_target().and_then(|t| t.dyn_into::<Element>().ok());
    let cover = el("button.ib.cvr").a("aria-label", &label).a("title", &label).a("aria-haspopup", "menu").on("click", move |e| {
        e.stop_propagation();
        if let Some(b) = anchor(&e) {
            crate::menu::open_under_end(&b, cover_items());
        }
    }).c(crate::dom::icon("img"));
    let more = el("button.ib.dmenu").a("aria-label", t("capa.more")).a("title", t("capa.more")).a("aria-haspopup", "menu").on("click", move |e| {
        e.stop_propagation();
        let Some(b) = anchor(&e) else { return };
        let d = st().d.clone();
        let cur = s(&d, "color");
        let now = cur.clone();
        let mut items = vec![crate::menu::icon_act("img", t(if cover_of(&d).is_some() { "capa.change" } else { "capa.add" }), || {
            if let Some(b) = crate::dom::qs("#drawer .dmenu") {
                crate::menu::open_under_end(&b, cover_items());
            }
        })];
        if cover_of(&d).is_some() {
            items.push(crate::menu::icon_act("x", t("capa.remove"), || save("cover", Value::Null)));
        }
        items.extend([crate::menu::Item::Sep, crate::menu::Item::Head(t("card.color")), crate::menu::swatches(&crate::board::CARD_SWATCHES, &cur, move |c| {
            let same = c.eq_ignore_ascii_case(&now);
            save("color", if same { Value::Null } else { Value::String(c) });
        })]);
        crate::menu::open_under_end(&b, items);
    }).c("···");
    vec![cover, more]
}
