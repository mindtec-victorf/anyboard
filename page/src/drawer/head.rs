use super::*;

pub(super) const CHIPS: [&str; 6] = ["priority", "due", "estimate", "spent", "blocked", "waiting"];

pub(super) const MORE: [&str; 7] = ["title", "next", "situation", "estimate", "spent", "blocked", "waiting"];

/// Returns `secs` seconds as hours and minutes ("2h 05min", "1h", "40min").
pub(super) fn span_text(secs: f64) -> String {
    let m = (secs / 60.0).round() as i64;
    match (m / 60, m % 60) {
        (0, m) => format!("{m}min"),
        (h, 0) => format!("{h}h"),
        (h, m) => format!("{h}h {m:02}min"),
    }
}

/// Returns the chip row under the title, each chip on one line with text too long for it cut with an ellipsis and shown whole on hover: the source board (For you and linked cards; opens the card there), the column and who the card is for (each a one-click select), the parent card of a subtask, open requests, the agent holding the card followed, when its claim leads back to the agent session, by a "Back to the session" button that opens that menu (see `session::open_menu`), one chip per filled field (click to edit), Spent as the typed time plus the time agents spent on the card in their sessions once that is a minute or more (the tooltip splits the two; a click edits the typed part), `+ Priority` and `+ Due` when empty, one chip per tag in its color with × to take it off, `+ Tags` that opens the tag field (see `tags_editor`), and a More menu for the other fields; the field being edited shows as an input that saves on Enter or change and cancels on Escape or leaving it.
pub(super) fn chips() -> El {
    let x = st();
    let d = x.d.clone();
    let ro = x.o.readonly;
    let mut out = el("div.chips");
    if has(&d, "source_board") && x.board != s(&d, "source_board") {
        let label = if has(&d, "source_title") { s(&d, "source_title") } else { s(&d, "source_board") };
        out = out.c(el("a.chip.src").a("href", format!("#/b/{}/c/{}", enc(&s(&d, "source_board")), enc(&s(&d, "source_id")))).a("title", &label).a("aria-label", format!("{} · {label}", t("drawer.open_board"))).c(crate::dom::icon("board")).c(el("span.cv").c(label)));
    }
    let dot = if d.get("state").is_some() { s(&d, "state") } else { s(&d, "column") };
    let col = s(&d, "column");
    let opts: Vec<El> = current_lanes().into_iter().map(|c| el("option").a("value", &c.key).flag("selected", c.key == col).c(col_name(&c.key))).collect();
    out = out.c(el("label.chip.colm").c(el("span.dot").cls(dot)).c(el("select").a("aria-label", t("drawer.column")).flag("disabled", ro).on("change", |e| spawn(move_to(target_value(&e)))).c(opts)));
    if has(&d, "parent") {
        let (b, _) = target(&x.board, &d);
        out = out.c(el("a.chip.par").a("href", format!("#/b/{}/c/{}", enc(&b), enc(&s(&d, "parent")))).c("↳ ").c(tf("drawer.subtask_of", &[("id", &s(&d, "parent"))])));
    }
    let to = s(&d, "assignee");
    let mut choices: Vec<El> = [("", t("assign.none")), ("user", t("assign.user")), ("agent", t("assign.agent"))].into_iter().map(|(v, l)| el("option").a("value", v).flag("selected", to == v).c(l)).collect();
    if !to.is_empty() && to != "user" && to != "agent" {
        choices.push(el("option").a("value", &to).flag("selected", true).c(for_label(&to)));
    }
    let you = to == "user" || to.starts_with("user:");
    out = out.c(el("label.chip.for").cls(if you { "you" } else { "" }).c(crate::dom::icon("user")).c(el("select").a("aria-label", t("f.for")).flag("disabled", ro).on("change", |e| {
        let v = target_value(&e);
        save("assignee", if v.is_empty() { Value::Null } else { Value::String(v) });
    }).c(choices)));
    let reqs = n(&d, "requests_open").unwrap_or(0.0);
    if reqs > 0.0 {
        out = out.c(el("span.chip.ask").c(if reqs == 1.0 { t("drawer.request_one") } else { tf("drawer.requests", &[("n", &num_text(reqs))]) }));
    }
    if has(&d, "claimed_by") {
        let cb = field(&d, "claimed_by");
        let agent = s(cb, "agent");
        let until = s(cb, "until");
        let tail = if until.is_empty() { String::new() } else { format!(" · {}", tf("drawer.until", &[("time", &until.chars().skip(11).take(5).collect::<String>())])) };
        out = out.c(el("span.chip").c(avatar(Some(&agent), None)).c(&agent).c(tail));
        if crate::session::ways(cb).is_some() {
            let claim = cb.clone();
            out = out.c(el("button.chip.back").a("type", "button").a("aria-haspopup", "menu").on("click", move |e| {
                e.stop_propagation();
                if let Some(b) = e.current_target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()) {
                    crate::session::open_menu(&b, &claim);
                }
            }).c(crate::dom::icon("back")).c(t("back.title")).c(crate::dom::icon("chev")));
        }
    }
    let worked = n(&d, "worked").unwrap_or(0.0);
    let agents = worked >= 60.0;
    for k in CHIPS {
        if x.edit.as_deref() == Some(k) {
            out = out.c(editor(k));
        } else if k == "spent" && agents {
            let typed = s(&d, k);
            let v = match crate::card::hours(&typed) {
                Some(h) => span_text(h * 3600.0 + worked),
                None if typed.is_empty() => span_text(worked),
                None => format!("{typed} + {}", span_text(worked)),
            };
            let tip = tf("drawer.worked_tip", &[("typed", &if typed.is_empty() { "0".to_string() } else { typed }), ("agents", &span_text(worked))]);
            out = out.c(el("button.chip").flag("disabled", ro).a("title", tip).on("click", move |_| edit_field(k)).c(el("span.cv").c(format!("{}: {v}", t("f.spent")))));
        } else if has(&d, k) {
            let v = if k == "priority" { prio_label(n(&d, k).unwrap_or(0.0)) } else { s(&d, k) };
            let full = format!("{}: {v}", t(&format!("f.{k}")));
            out = out.c(el("button.chip").flag("disabled", ro).a("title", &full).on("click", move |_| edit_field(k)).c(el("span.cv").c(full)));
        } else if !ro && (k == "priority" || k == "due") {
            out = out.c(el("button.chip.ghost").on("click", move |_| edit_field(k)).c(format!("+ {}", t(&format!("f.{k}")))));
        }
    }
    if x.edit.as_deref() == Some("color") {
        out = out.c(color_editor(&s(&d, "color")));
    } else if !ro {
        let cur = s(&d, "color");
        out = out.c(if cur.is_empty() {
            el("button.chip.ghost").on("click", |_| edit_field("color")).c(format!("+ {}", t("card.color")))
        } else {
            el("button.chip").a("title", t("card.color")).on("click", |_| edit_field("color")).c(el("span.dot").style(format!("background:{cur}"))).c(el("span.cv").c(t("card.color")))
        });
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
    if let Some(k) = x.edit.as_deref().filter(|k| !CHIPS.contains(k) && !["color", "tags"].contains(k)) {
        out = out.c(editor(k));
    }
    if !ro {
        let opts: Vec<El> = MORE.iter().map(|k| el("option").a("value", *k).c(t(&format!("f.{k}")))).collect();
        out = out.c(el("label.chip.ghost").c(format!("+ {}", t("drawer.more"))).c(el("select").a("aria-label", t("drawer.more")).on("change", |e| {
            let v = target_value(&e);
            if let Some(k) = MORE.iter().find(|k| **k == v) {
                edit_field(k);
            }
        }).c(el("option").a("value", "").flag("selected", true).flag("hidden", true)).c(opts)));
    }
    out
}

/// Starts editing field `k` of the open card in the chip row and focuses its input.
pub(super) fn edit_field(k: &'static str) {
    upd(|s| s.edit = Some(k.into()));
    render();
    if let Some(i) = crate::dom::qs(&format!("#drawer .chips [name=\"{k}\"]")) {
        focus(&i);
    }
}

/// Returns the input chip for field `k`: a select of the three priorities (high, medium, low; a priority of 3 or more shows as low) or none, a date for due, text filled with the current value otherwise; Enter (or a picked date or priority) saves a changed value, Escape or leaving it cancels.
pub(super) fn editor(k: &str) -> El {
    let x = st();
    let cur = field(&x.d, k).clone();
    let key_s = k.to_string();
    let done: Rc<dyn Fn(String)> = {
        let (cur, k) = (cur.clone(), key_s.clone());
        Rc::new(move |v: String| {
            upd(|s| s.edit = None);
            let val = if v.is_empty() {
                Value::Null
            } else if k == "priority" {
                v.parse::<f64>().map(crate::val::num).unwrap_or(Value::Null)
            } else {
                Value::String(v)
            };
            let same = match (&cur, &val) {
                (Value::Number(a), Value::Number(b)) => a.as_f64() == b.as_f64(),
                (a, b) => a == b,
            };
            if same { render() } else { save(&k, val) }
        })
    };
    if k == "priority" {
        let now = n(&x.d, "priority").map(|p| if p >= 3.0 { 3.0 } else { p }).unwrap_or(0.0);
        let opts: Vec<El> = [(0.0, t("prio.none")), (1.0, t("prio.high")), (2.0, t("prio.medium")), (3.0, t("prio.low"))]
            .into_iter()
            .map(|(v, l)| el("option").a("value", if v == 0.0 { String::new() } else { num_text(v) }).flag("selected", v == now).c(l))
            .collect();
        let d0 = done.clone();
        return el("label.chip.edit").c(el("span").c(t("f.priority"))).c(el("select").a("name", "priority").a("aria-label", t("f.priority")).on("change", move |e| d0(target_value(&e))).c(opts));
    }
    let ty = match k { "due" => "date", _ => "text" };
    let d1 = done.clone();
    let mut input = el("input").a("name", k).a("value", text(&cur)).a("aria-label", t(&format!("f.{k}"))).a("type", ty)
        .on("keydown", move |e| match key(&e).as_str() {
            "Enter" => d1(target_value(&e).trim().to_string()),
            "Escape" => {
                e.stop_propagation();
                upd(|s| s.edit = None);
                render();
            }
            _ => {}
        });
    if k == "due" {
        let d2 = done.clone();
        input = input.on("change", move |e| d2(target_value(&e)));
    }
    let k2 = key_s.clone();
    input = input.on("blur", move |_| {
        let k3 = k2.clone();
        set_timeout(150, move || {
            let editing = STATE.with(|s| s.borrow().as_ref().is_some_and(|x| x.edit.as_deref() == Some(k3.as_str())));
            if editing {
                upd(|s| s.edit = None);
                render();
            }
        });
    });
    el("span.chip.edit").c(el("span").c(t(&format!("f.{k}")))).c(input)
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

/// Writes field `k` of the open card with the card's etag.
pub(super) fn save(k: &str, v: Value) {
    let mut changes = Map::new();
    changes.insert(k.into(), v);
    write_later(vec![json!({"op": "set", "changes": changes, "etag": s(&st().d, "etag")})]);
}

/// Returns the card color picker shown in place of the color chip: the six board swatches (the card's current colour ringed) and a "no colour" choice; a pick saves the colour (or clears it) and leaves edit mode, while Escape or moving focus out of the picker leaves it unchanged. `edit_field` focuses the picker on open through its `color` name.
pub(super) fn color_editor(cur: &str) -> El {
    let swatches: Vec<El> = crate::board::SWATCHES
        .iter()
        .map(|c| {
            let on = cur.eq_ignore_ascii_case(c);
            let v = c.to_string();
            el("button.sw").cls(if on { "on" } else { "" }).a("aria-label", *c).a("aria-pressed", if on { "true" } else { "false" }).style(format!("background:{c}"))
                .on("click", move |_| {
                    upd(|s| s.edit = None);
                    save("color", Value::String(v.clone()));
                    render();
                })
        })
        .collect();
    let none = el("button.sw.none").a("aria-label", t("card.no_color")).a("title", t("card.no_color"))
        .on("click", |_| {
            upd(|s| s.edit = None);
            save("color", Value::Null);
            render();
        })
        .c("×");
    el("span.chip.edit.colors").a("tabindex", "-1").a("name", "color")
        .on("keydown", |e| {
            if key(&e) == "Escape" {
                e.stop_propagation();
                upd(|s| s.edit = None);
                render();
            }
        })
        .on("focusout", |_| {
            set_timeout(150, || {
                if STATE.with(|s| s.borrow().as_ref().is_some_and(|x| x.edit.as_deref() == Some("color"))) {
                    upd(|s| s.edit = None);
                    render();
                }
            });
        })
        .c(el("span").c(t("card.color"))).c(el("span.sws").c(swatches).c(none))
}
