use super::*;

/// Returns the first post of the conversation: who created the card and when, the Description mark, the card text (cut to a few lines with "See all" when longer), its checklist with progress and, on a card agents divided, who has each item (see `owner`), ending in "+ Add item" on a writable card, and its subtask tree (each row indented by depth, ▾ on a row with subtasks under it, a progress bar and percentage; the head counts done subtasks and shows the card's progress) ending in "+ Add subcard" on a writable card of its own board; a card with none of the first two says it has no description.
pub(super) fn opening(x: &St) -> El {
    let d = x.d.clone();
    let created = arr(&d, "events").iter().find(|e| s(e, "kind") == "create").cloned();
    let md = s(&d, "md");
    let items = checklist(&md);
    let txt = render_md(&md, true);
    let has_text = txt.child_element_count() > 0;
    let body = el("div.optext").cls(if x.full { "full" } else { "" }).c(txt).e();
    let more = el("button.see").on("click", |_| {
        upd(|s| s.full = !s.full);
        render();
    }).c(if x.full { t("drawer.see_less") } else { t("drawer.see_all") }).e();
    if !x.full {
        let (b, m) = (body.clone(), more.clone());
        next_frame(move || {
            if b.scroll_height() <= b.client_height() + 2 {
                m.remove();
            }
        });
    }
    let done = items.iter().filter(|i| i.0).count();
    let etag = s(&d, "etag");
    let ro = x.o.readonly;
    let mut checks: Vec<El> = items
        .iter()
        .enumerate()
        .map(|(i, (ok, label))| {
            let (ok, et) = (*ok, etag.clone());
            el("li").cls(if ok { "d" } else { "" }).c(el("button").a("role", "checkbox").a("aria-checked", if ok { "true" } else { "false" }).flag("disabled", ro)
                .on("click", move |_| write_later(vec![json!({"op": "check", "item": i + 1, "done": !ok, "etag": et})]))
                .c(el("span.bx").cls(if ok { "on" } else { "" })).c(el("span").c(label))).c(owner(&d, i, ok, label))
        })
        .collect();
    if !ro {
        checks.push(add_line("item", "add-item", t("drawer.add_item"), x.listing, |s, on| s.listing = on, add_item));
    }
    let subs = arr(&d, "subtasks");
    let base = format!("#/b/{}/c/", enc(&target(&x.board, &d).0));
    let mut sub_items: Vec<El> = subs
        .iter()
        .enumerate()
        .map(|(i, st)| {
            let depth = n(st, "depth").unwrap_or(0.0);
            let opens = subs.get(i + 1).is_some_and(|nx| n(nx, "depth").unwrap_or(0.0) > depth);
            let pct = if s(st, "column") == "done" { 100.0 } else { n(st, "progress").unwrap_or(0.0) };
            el("li").cls(if s(st, "column") == "done" { "d" } else { "" })
                .c(el("span.ind").a("style", format!("width:{}px", depth * 18.0)))
                .c(el("span.tw").c(if opens { "▾" } else { "" }))
                .c(el("a").a("href", format!("{base}{}", enc(&s(st, "id")))).a("title", col_name(&s(st, "column")))
                    .c(el("span.num").c(format!("#{}", s(st, "id")))).c(" ").c(s(st, "title")))
                .c(el("span.bar").c(el("i").a("style", format!("width:{}%", num_text(pct)))))
                .c(el("span.pc").c(format!("{}%", num_text(pct))))
        })
        .collect();
    let can_add = !ro && !has(&d, "source_board");
    if can_add {
        sub_items.push(add_line("subcard", "add-sub", t("drawer.add_subcard"), x.adding, |s, on| s.adding = on, add_subcard));
    }
    let children_done = subs.iter().filter(|k| s(k, "column") == "done").count();
    let sub_head = format!("{} · {}%", tf("drawer.of", &[("done", &children_done), ("total", &subs.len())]), n(&d, "progress").map(num_text).unwrap_or_else(|| "0".into()));
    let edited = arr(&d, "events").iter().rev().find(|e| s(e, "kind") == "text").map(|e| el("span.edited").c(tf("drawer.edited", &[("who", &who(&s(e, "by"))), ("when", &ago(&s(e, "ts")))])));
    let pen = (!ro && !x.writing).then(|| el("button.pen#edit-text").on("click", |_| {
        upd(|s| s.writing = true);
        render();
        if let Some(a) = by_id("text-box") {
            let _ = a.focus();
        }
    }).c(crate::dom::icon("pen")).c(t("drawer.edit_text")));
    let meta = match &created {
        Some(c) => el("div.m").c(face(&s(c, "by"))).c(el("b").c(who(&s(c, "by")))).c(tf("drawer.created", &[("when", &ago(&s(c, "ts")))])),
        None => el("div.m"),
    }
    .c(el("span.pin").c(t("drawer.description")))
    .c(edited)
    .c(pen);
    let text_part: Kid = if x.writing && !ro {
        text_box(&md, &etag).into()
    } else if has_text {
        Kid::List(vec![body.into(), more.into()])
    } else if items.is_empty() {
        el("p.muted").c(t("drawer.no_description")).into()
    } else {
        Kid::Skip
    };
    let count = (!items.is_empty()).then(|| el("span").c(tf("drawer.of", &[("done", &done), ("total", &items.len())])));
    el("div.op").c(meta).c(text_part)
        .c((!items.is_empty() || !ro).then(|| el("div.opcl").c(el("div.sh").c(t("f.checklist")).c(count)).c(el("ul.cl").c(checks))))
        .c(relations(x))
        .c((!subs.is_empty() || can_add).then(|| el("div.opcl.subs").c(el("div.sh").c(t("f.subtasks")).c((!subs.is_empty()).then(|| el("span").c(sub_head)))).c(el("ul.tree").c(sub_items))))
}

/// Returns who has item `i` (from 0) of the checklist of card `d`, on a card agents divided among themselves (see `crew::divided`): the agent holding it, "Free" when nobody does, or whoever ticked it when it is done; None on any other card.
fn owner(d: &Value, i: usize, done: bool, label: &str) -> Option<El> {
    if !crate::crew::divided(d) {
        return None;
    }
    if done {
        let note = format!("[x] {label}");
        let by = arr(d, "events").iter().rev().find(|e| s(e, "kind") == "check" && s(e, "note") == note).map(|e| s(e, "by"))?;
        return Some(el("span.own").c(face(&by)).c(who(&by)));
    }
    let held = crate::crew::agents(d).into_iter().find(|a| n(a, "n") == Some(i as f64 + 1.0));
    Some(match held {
        Some(a) => {
            let name = s(&a, "agent");
            crate::card::tipped(el("span.own.mine").c(avatar(Some(&name), None).a("title", "")).c(crate::crew::called(&a, "agent")), vec![crate::crew::tip(&a)])
        }
        None => el("span.own.open").c(t("crew.open")),
    })
}

/// Closes the description editor of the drawer state.
fn stop_writing(s: &mut St) {
    s.writing = false;
    s.warned = false;
}

/// Returns the description editor: a text area with the card text, Cancel and Save; Save closes the editor and replaces the text (op `text`, with the card's etag); when that is refused, the editor opens again with what was typed. What is typed is kept as a draft with the text and the etag it started from (see `mine::draft`), through a redraw and after the card is closed, until Save or Cancel; when the card text changed meanwhile, saving is refused once, with a notice, so nobody's text is replaced unseen, and the next Save goes through.
pub(super) fn text_box(md: &str, etag: &str) -> El {
    let x = st();
    let slot = draft_key(&x.board, &x.d, "text");
    let area: HtmlTextAreaElement = el("textarea#text-box").a("aria-label", t("drawer.edit_text")).e().unchecked_into();
    let kept = crate::mine::draft(&slot).and_then(|j| serde_json::from_str::<[String; 3]>(&j).ok()).filter(|[v, was, _]| *v != was.replace("\r\n", "\n"));
    let old = kept.as_ref().filter(|[_, was, _]| was != md && !x.warned);
    let (was, etag) = old.map_or_else(|| (md.to_string(), etag.to_string()), |[_, was, et]| (was.clone(), et.clone()));
    area.set_value(kept.as_ref().map_or(md, |k| &k[0]));
    let keep: Rc<dyn Fn(&str)> = {
        let (slot, was, etag) = (slot.clone(), was, etag.clone());
        Rc::new(move |v| crate::mine::keep_draft(&slot, Some(json!([v, was, etag]).to_string())))
    };
    let (k2, a2) = (keep.clone(), area.clone());
    listen(&area, "input", false, move |_| k2(&a2.value()));
    let (a2, drop) = (area.clone(), slot.clone());
    el("div.qa").c(Element::from(area)).c(el("div.acts")
        .c(el("button.btn.g").on("click", move |_| {
            crate::mine::keep_draft(&drop, None);
            upd(stop_writing);
            render();
        }).c(t("drawer.cancel")))
        .c(el("button.btn#save-text").on("click", move |_| {
            let (md, et, keep, slot) = (a2.value(), etag.clone(), keep.clone(), slot.clone());
            crate::mine::keep_draft(&slot, None);
            upd(stop_writing);
            spawn(async move {
                if write(vec![json!({"op": "text", "md": md, "etag": et})]).await {
                    return;
                }
                keep(&md);
                if shows(&slot, "text") {
                    upd(|s| {
                        s.writing = true;
                        s.warned = true;
                    });
                    render();
                }
            });
        }).c(t("drawer.save"))))
}

/// Returns the Links section of the first post, in the look of the checklist: its count and "+ Link" (which opens a card search under it, see `link_search`), then the cards this one links to (→, with × to remove the link) and the cards that link to it (←), each as `#id title` opening that card, with its board and column; a card the person may not see shows only "Card you cannot open", a removed one says it is gone. Nothing on a read-only card without links.
pub(super) fn relations(x: &St) -> Option<El> {
    let ro = x.o.readonly;
    let list = arr(&x.d, "related_cards");
    if list.is_empty() && ro {
        return None;
    }
    let rows: Vec<El> = list
        .iter()
        .map(|r| {
            let out = s(r, "dir") == "out";
            let rf = s(r, "ref");
            let body: Kid = if has(r, "hidden") {
                el("span.muted").c(t("drawer.link_hidden")).into()
            } else if has(r, "missing") {
                el("span.muted").c(tf("drawer.link_missing", &[("ref", &rf)])).into()
            } else {
                let col = s(r, "column");
                let col = if crate::board::COLUMNS.contains(&col.as_str()) { t(&format!("col.{col}")) } else { col };
                Kid::List(vec![
                    el("a").a("href", format!("#/b/{}/c/{}", enc(&s(r, "board")), enc(&s(r, "id")))).c(format!("#{} {}", s(r, "id"), s(r, "title"))).into(),
                    el("span.q").c(format!("{} · {col}", s(r, "board_title"))).into(),
                ])
            };
            let rm = (out && !ro).then(|| el("button.x").a("aria-label", t("drawer.unlink")).a("title", t("drawer.unlink")).on("click", move |_| write_later(vec![json!({"op": "unrelate", "to": rf})]))
                .c(crate::dom::icon("x")));
            el("li").c(el("span.d").c(if out { "→" } else { "←" })).c(el("span.ri").cls(if out { "out" } else { "in" }).c(crate::dom::icon("ref"))).c(body).c(rm)
        })
        .collect();
    let add = (!ro).then(|| el("button.vlk#link-add").on("click", |_| {
        upd(|s| s.linking = !s.linking);
        render();
        if let Some(i) = by_id("link-q") {
            let _ = i.focus();
        }
    }).c(format!("+ {}", t("drawer.link_add"))));
    let count = (!list.is_empty()).then(|| format!("{} · ", list.len()));
    Some(el("div.opcl.vin").c(el("div.sh").c(t("drawer.links")).c(el("span").c(count).c(add))).c((x.linking && !ro).then(|| link_search(x))).c(el("ul").c(rows)))
}

/// Returns the card search of Links: a field whose text searches cards across boards (the query language of search) and a dropdown under it with up to 8 of them, leaving out the open card and the cards it already links to; a pick links the open card to it and closes the search, Enter picks the first, Escape or leaving the field closes it.
pub(super) fn link_search(x: &St) -> El {
    let (b, c) = target(&x.board, &x.d);
    let skip: Vec<String> = arr(&x.d, "related_cards").iter().filter(|r| s(r, "dir") == "out").map(|r| s(r, "ref")).chain([format!("{b}:{c}")]).collect();
    let res = el("div.menu.vres").a("role", "listbox").e();
    let close = || {
        upd(|s| s.linking = false);
        render();
    };
    let pick = |to: String| {
        upd(|s| s.linking = false);
        write_later(vec![json!({"op": "relate", "to": to})]);
    };
    let r2 = res.clone();
    let input = el("input#link-q").a("aria-label", t("drawer.link_search")).a("placeholder", t("drawer.link_search")).a("autocomplete", "off")
        .on("input", move |e| {
            let (q, res, skip) = (target_value(&e).trim().to_string(), r2.clone(), skip.clone());
            let inp = e.target().and_then(|t| t.dyn_into::<HtmlInputElement>().ok());
            spawn(async move {
                let found = if q.is_empty() { Vec::new() } else { crate::api::search(&q).await.unwrap_or_default() };
                if inp.is_some_and(|f| f.value().trim() != q) {
                    return;
                }
                let rows: Vec<El> = found
                    .iter()
                    .map(|f| (s(f, "board"), field(&f, "card").clone()))
                    .filter(|(b, cd)| !skip.contains(&format!("{b}:{}", s(cd, "id"))))
                    .take(8)
                    .map(|(b, cd)| {
                        let to = format!("{b}:{}", s(&cd, "id"));
                        el("button.mi").a("role", "option").data("ref", &to).on("mousedown", |e| e.prevent_default()).on("click", move |_| pick(to.clone()))
                            .c(el("span.mi-l").c(format!("#{} {}", s(&cd, "id"), s(&cd, "title")))).c(el("span.mi-k").c(b))
                    })
                    .collect();
                res.replace_children_with_node_0();
                let empty = rows.is_empty() && !q.is_empty();
                crate::dom::add(&res, Kid::List(vec![rows.into(), empty.then(|| el("div.mh").c(t("drawer.link_none"))).into()]));
            });
        })
        .on("keydown", move |e| match key(&e).as_str() {
            "Escape" => {
                e.stop_propagation();
                close();
            }
            "Enter" => {
                if let Some(first) = crate::dom::qs("#drawer .vres button") {
                    pick(first.get_attribute("data-ref").unwrap_or_default());
                }
            }
            _ => {}
        })
        .on("blur", |_| {
            set_timeout(150, || {
                if STATE.with(|s| s.borrow().as_ref().is_some_and(|x| x.linking)) {
                    upd(|s| s.linking = false);
                    render();
                }
            });
        });
    el("div.vpick").c(input).c(El(res))
}

/// Returns a description edit as two items: the version it replaced (number `n`, with who wrote it and when, from `from`: the edit before it or the card's creation), summed up in one line (see `one_line`, the full text on hover), whose right click opens the comment menu (see `talk::comment_menu`: Reply quotes it, Set as description writes that text back as a new edit, Copy text) and which shows Set as description and Copy text on hover; then who edited and when, with the lines it took out and the lines it added.
pub(super) fn version(e: &Value, n: usize, from: Option<&Value>, ro: bool) -> El {
    let was = s(e, "was");
    let set: Rc<dyn Fn()> = {
        let was = was.clone();
        Rc::new(move || write_later(vec![json!({"op": "text", "md": was, "etag": s(&st().d, "etag")})]))
    };
    let copy: Rc<dyn Fn()> = {
        let was = was.clone();
        Rc::new(move || {
            crate::dom::copy(&was);
            toast(&t("welcome.copied"));
        })
    };
    let mut actions = vec![("copy", t("drawer.copy_text"), copy)];
    if !ro {
        actions.insert(0, ("type", t("drawer.set_text"), set));
    }
    let tools = el("span.tools").c(actions.iter().map(|(_, label, f)| {
        let f = f.clone();
        el("button.q").a("title", label.clone()).on("click", move |_| f()).c(label.clone())
    }).collect::<Vec<_>>());
    let by0 = from.map(|f| s(f, "by")).unwrap_or_default();
    let (b2, w2) = (by0.clone(), was.clone());
    let old = el("div.vold.one").a("title", one_line(&was)).c(crate::md::inline(&one_line(&was))).on("contextmenu", move |ev| super::talk::comment_menu(&ev, &b2, &w2, None, Vec::new(), ro));
    let when0 = from.map(|f| ago(&s(f, "ts"))).unwrap_or_default();
    let head = el("div.m").c(el("b").c(who(&by0))).c(format!(" · {when0} · {}", tf("drawer.version", &[("n", &n)]))).c(tools);
    let by = s(e, "by");
    let edit = el("div.m").c(el("b").c(who(&by))).c(format!(" {} · {}", t("ev.text"), ago(&s(e, "ts")))).c(crate::session::back_button(e, &by));
    el("div.ver")
        .c(el("div.vr").c(face(&by0)).c(el("div").c(head).c(old)))
        .c(el("div.vr").c(face(&by)).c(el("div").c(edit).c(text_diff(&was, &s(e, "md")))))
}

/// Returns Markdown `md` as one line: its non-blank lines joined by spaces, without heading or quote marks, each list item led by "•" in place of its marker (and checkbox).
fn one_line(md: &str) -> String {
    md.lines()
        .map(|l| l.trim().trim_start_matches(['#', '>']).trim())
        .filter(|l| !l.is_empty())
        .map(|l| {
            let item = ["- ", "* ", "+ "].iter().find_map(|m| l.strip_prefix(m));
            match item {
                Some(i) => format!("• {}", i.trim_start_matches("[ ] ").trim_start_matches("[x] ").trim_start_matches("[X] ")),
                None => l.to_string(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Returns the lines of `was` that `now` no longer has (struck out) followed by the lines `now` added, blank lines left out and each shown without its heading, list or quote mark.
pub(super) fn text_diff(was: &str, now: &str) -> El {
    let lines = |t: &str| t.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect::<Vec<_>>();
    let (a, b) = (lines(was), lines(now));
    let shown = |l: &str| l.trim_start_matches(['#', '-', '*', '>']).trim().to_string();
    let gone = a.iter().filter(|l| !b.contains(l)).map(|l| el("div.del").c(el("b").c("−")).c(el("s").c(shown(l))));
    let new = b.iter().filter(|l| !a.contains(l)).map(|l| el("div.add").c(el("b").c("+")).c(shown(l)));
    el("div.vdiff").c(gone.chain(new).collect::<Vec<_>>())
}

/// Returns the last line of a list that grows: button `id` labelled `label`, or, once `open`, the field `name` that Enter sends to `send` (which closes it) and Escape closes; `turn` opens or closes it in the drawer state.
fn add_line(name: &'static str, id: &str, label: String, open: bool, turn: fn(&mut St, bool), send: fn(String)) -> El {
    if open {
        return el("li.add").c(el("span.tw").c("+")).c(el("input").a("name", name).a("aria-label", &label).a("placeholder", &label)
            .on("keydown", move |e| match key(&e).as_str() {
                "Enter" => send(target_value(&e).trim().to_string()),
                "Escape" => {
                    e.stop_propagation();
                    upd(|s| turn(s, false));
                    render();
                }
                _ => {}
            }));
    }
    el("li.add").c(el("button").a("id", id).on("click", move |_| {
        upd(|s| turn(s, true));
        render();
        if let Some(i) = crate::dom::qs(&format!("#drawer [name=\"{name}\"]")) {
            focus(&i);
        }
    }).c(el("span.tw").c("+")).c(label))
}

/// Adds `text` as the last item of the open card's checklist and closes the box, as an empty text does; when the server refuses it, the box opens again with the text.
fn add_item(text: String) {
    upd(|s| s.listing = false);
    if text.is_empty() {
        return render();
    }
    let x = st();
    let slot = draft_key(&x.board, &x.d, "item");
    spawn(async move {
        if !write(vec![json!({"op": "set", "items": [text]})]).await && shows(&slot, "item") {
            upd(|s| s.listing = true);
            render();
            if let Some(i) = crate::dom::qs("#drawer [name=\"item\"]") {
                let _ = js_sys::Reflect::set(&i, &"value".into(), &text.into());
            }
        }
    });
}

/// Creates a subcard of the open card titled `title`, for the person who creates it, with the next free numeric id of the board shown (an empty title only closes the box) and closes the box; when the server refuses it, the box opens again with the title.
pub(super) fn add_subcard(title: String) {
    upd(|s| s.adding = false);
    if title.is_empty() {
        return render();
    }
    let x = st();
    let next = crate::data().map(|b| crate::next_id(&b)).unwrap_or(1);
    let parent = target(&x.board, &x.d).1;
    let slot = draft_key(&x.board, &x.d, "subcard");
    spawn(async move {
        if !write(vec![json!({"op": "add", "card": next.to_string(), "title": title, "fields": {"parent": parent, "assignee": "user"}})]).await && shows(&slot, "subcard") {
            upd(|s| s.adding = true);
            render();
            if let Some(i) = crate::dom::qs("#drawer [name=\"subcard\"]") {
                let _ = js_sys::Reflect::set(&i, &"value".into(), &title.into());
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::one_line;

    #[test]
    fn one_line_flattens_markdown() {
        assert_eq!(one_line("## Goal\n\nShow the oven.\n\n- Wide shot\n* [x] Close-up\n> quoted"), "Goal Show the oven. • Wide shot • Close-up quoted");
    }
}
