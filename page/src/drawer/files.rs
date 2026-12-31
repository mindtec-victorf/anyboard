use super::*;

/// Returns the files of a `FileList`-like value (an input's `files` or a transfer's `files`).
pub(super) fn files_of(list: &wasm_bindgen::JsValue) -> Vec<File> {
    js_sys::Array::from(list).iter().filter_map(|f| f.dyn_into::<File>().ok()).collect()
}

thread_local! {
    static KIDS: RefCell<(String, Vec<Value>)> = const { RefCell::new((String::new(), Vec::new())) };
}

/// Returns the archived subcards of the open card (cards of its board archived with it as `parent`). They come from `GET /api/b/<board>/archived`, fetched once per load of the card: the first call after a load returns an empty list, starts the fetch and redraws the drawer when it lands.
pub(super) fn kept_kids() -> Vec<Value> {
    let x = st();
    let (b, c) = target(&x.board, &x.d);
    let ptr = Rc::as_ptr(&x.d) as usize;
    let key = format!("{b}/{c}/{ptr}");
    if KIDS.with(|k| k.borrow().0 == key) {
        return KIDS.with(|k| k.borrow().1.clone());
    }
    KIDS.with(|k| *k.borrow_mut() = (key.clone(), Vec::new()));
    spawn(async move {
        let v = get(&format!("/api/b/{}/archived", enc(&b))).await.unwrap_or(Value::Null);
        let kids: Vec<Value> = arr(&v, "cards").iter().filter(|k| s(k, "parent") == c).cloned().collect();
        if kids.is_empty() || KIDS.with(|k| k.borrow().0 != key) {
            return;
        }
        KIDS.with(|k| k.borrow_mut().1 = kids);
        if STATE.with(|s| s.borrow().as_ref().is_some_and(|x| Rc::as_ptr(&x.d) as usize == ptr)) {
            render();
        }
    });
    Vec::new()
}

/// Returns the glyph kind of a file name by its extension: `img`, `pdf`, `doc`, `sheet` or `file`.
fn kind_of(name: &str) -> &'static str {
    let ext = name.rsplit('.').next().filter(|_| name.contains('.')).unwrap_or("").to_lowercase();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "avif" => "img",
        "pdf" => "pdf",
        "doc" | "docx" | "odt" | "md" | "txt" | "rtf" => "doc",
        "xls" | "xlsx" | "csv" | "ods" => "sheet",
        _ => "file",
    }
}

/// Renders the Files tab as a list with three sections: "Attached" (files put on the card, name, author · size · when, with a remove button that asks first), "Sent in the conversation" (files whose name a message or reply mentions, as a thumbnail for pictures, with who sent it and when) and "Archived" (archived subcards, deleted comments and removed attachments, each with Restore on a writable card: `set` with `archived: false`, `resay` or `reattach`). Sections with nothing in them are left out and a card with nothing says so; a writable card also gets a drop zone and picker that upload to the card.
pub(super) fn files() -> Vec<El> {
    let x = st();
    let d = x.d.clone();
    let (b, c) = target(&x.board, &d);
    let url = {
        let (b, c) = (b.clone(), c.clone());
        move |name: &str| format!("/api/b/{}/cards/{}/files/{}", enc(&b), enc(&c), enc(name))
    };
    let up: Rc<dyn Fn(Vec<File>)> = {
        let (b, c, changed) = (b.clone(), c.clone(), x.o.on_changed.clone());
        Rc::new(move |fl: Vec<File>| {
            let (b, c, changed) = (b.clone(), c.clone(), changed.clone());
            spawn(async move {
                for f in &fl {
                    if let Err(e) = upload(&b, &c, f.unchecked_ref::<Blob>()).await {
                        return toast(&tf("toast.fail", &[("err", &e.msg())]));
                    }
                }
                changed();
            });
        })
    };
    let ro = x.o.readonly;
    let said: Vec<(String, String, String)> = arr(&d, "messages")
        .iter()
        .flat_map(|m| std::iter::once(m).chain(arr(m, "replies").iter()))
        .map(|m| (s(m, "text"), s(m, "by"), s(m, "ts")))
        .collect();
    let sent_by = |name: &str| said.iter().find(|(t, _, _)| t.contains(name) || t.contains(&enc(name))).map(|(_, by, ts)| (by.clone(), ts.clone()));
    let glyph = |name: &str| el("span.gi").a("data-k", kind_of(name)).c(crate::dom::icon(if kind_of(name) == "img" { "img" } else { "file" }));
    let row = |lead: El, name: String, meta: String, tail: Option<El>, href: Option<String>| {
        let body = el("div.fm").c(el("span.fn").c(name)).c(el("small").c(meta));
        let main = match href {
            Some(h) => el("a.fb").a("href", h).a("target", "_blank").a("rel", "noopener").c(lead).c(body),
            None => el("div.fb").c(lead).c(body),
        };
        el("div.fr").c(main).c(tail)
    };
    let sect = |icon: &str, label: String, rows: Vec<El>| el("div.fs").c(el("div.fh").c(crate::dom::icon(icon)).c(label)).c(rows);
    let (mut attached, mut sent) = (Vec::new(), Vec::new());
    for f in arr(&d, "files") {
        let name = s(f, "name");
        if let Some((by, ts)) = sent_by(&name).filter(|_| s(f, "mode") != "remote") {
            let lead = if kind_of(&name) == "img" { el("span.gi.th").style(format!("background-image:url(\"{}\")", url(&name))) } else { glyph(&name) };
            sent.push(row(lead, name.clone(), tf("arquivos.in_msg", &[("who", &who(&by)), ("ago", &ago(&ts))]), None, Some(url(&name))));
            continue;
        }
        let rm = (!ro).then(|| {
            let nm = name.clone();
            el("button.rm").a("aria-label", tf("file.remove_aria", &[("name", &name)])).a("title", t("file.remove")).on("click", move |_| {
                let nm = nm.clone();
                spawn(async move {
                    if confirm_dialog(&t("file.remove"), &tf("confirm.remove", &[("name", &nm)]), &t("file.remove")).await {
                        write(vec![json!({"op": "detach", "name": nm})]).await;
                    }
                });
            }).c(crate::dom::icon("x"))
        });
        let away = s(f, "mode") == "remote";
        let src = if away { tf("file.remote", &[("place", &s(f, "place"))]) } else if s(f, "mode") == "link" { t("file.link") } else { who(&s(f, "by")) };
        attached.push(row(glyph(&name), name.clone(), format!("{src} · {} · {}", size(n(f, "size").unwrap_or(0.0)), ago(&s(f, "ts"))), rm, (!away || !s(f, "url").is_empty()).then(|| url(&name))));
    }
    let restore = |op: Value, what: String| {
        (!ro).then(|| {
            el("button.rs").on("click", move |_| {
                let (op, what) = (op.clone(), what.clone());
                spawn(async move {
                    if write(vec![op]).await {
                        toast(&tf("arch.restored_card", &[("what", &what)]));
                    }
                });
            }).c(t("arch.restore"))
        })
    };
    let gone = |v: &Value, k: &str| {
        let (by, day) = (s(&v[k], "by"), crate::table::day_month(&s(&v[k], "ts")));
        if is_me(&by) { tf("arch.gone_me", &[("day", &day)]) } else { tf("arch.gone", &[("who", &who(&by)), ("day", &day)]) }
    };
    let mut kept = Vec::new();
    for k in kept_kids() {
        let id = s(&k, "id");
        let lead = el("span.gi.mute").c(crate::dom::icon("list"));
        let meta = format!("{} · {}", t("arquivos.k_kid"), tf("arquivos.kid_gone", &[("ago", &ago(&s(&k, "updated")))]));
        kept.push(row(lead, format!("#{id} {}", s(&k, "title")), meta, restore(json!({"op": "set", "card": id, "changes": {"archived": false}, "etag": s(&k, "etag")}), format!("#{id}")), None));
    }
    for m in arr(&d, "unsaid") {
        let what = tf("arch.message", &[("n", &s(m, "n"))]);
        let meta = format!("{} · {}", t("arquivos.k_msg"), gone(m, "unsaid"));
        kept.push(row(el("span.gi.mute").c(crate::dom::icon("msg")), s(m, "text"), meta, restore(json!({"op": "resay", "n": m.get("n").cloned().unwrap_or(Value::Null)}), what), None));
    }
    for f in arr(&d, "detached") {
        let name = s(f, "name");
        let meta = format!("{} · {}", t("arquivos.k_file"), gone(f, "detached"));
        kept.push(row(el("span.gi.mute").c(crate::dom::icon("file")), name.clone(), meta, restore(json!({"op": "reattach", "name": name}), name.clone()), None));
    }
    let mut sections = Vec::new();
    for (icon, label, rows) in [("file", t("arquivos.attached"), attached), ("chat", t("arquivos.sent"), sent), ("archive", t("arquivos.archived"), kept)] {
        if !rows.is_empty() {
            sections.push(sect(icon, label, rows));
        }
    }
    if sections.is_empty() {
        sections.push(el("p.muted").c(t("drawer.no_files")));
    }
    if ro {
        return sections;
    }
    let u1 = up.clone();
    let pick: HtmlInputElement = el("input").a("type", "file").flag("multiple", true).flag("hidden", true)
        .on("change", move |e| u1(files_of(&prop(&e.target().map(wasm_bindgen::JsValue::from).unwrap_or_default(), "files"))))
        .e()
        .unchecked_into();
    let zone = el("div.qa").style("text-align:center;background:none").e();
    let (z1, z2, z3, u2) = (zone.clone(), zone.clone(), zone.clone(), up);
    listen(&zone, "dragover", false, move |e| {
        e.prevent_default();
        let _ = z1.class_list().add_1("drop");
    });
    listen(&zone, "dragleave", false, move |_| {
        let _ = z2.class_list().remove_1("drop");
    });
    listen(&zone, "drop", false, move |e| {
        e.prevent_default();
        let _ = z3.class_list().remove_1("drop");
        if let Some(dt) = e.dyn_ref::<DragEvent>().and_then(|d| d.data_transfer()) {
            u2(files_of(&dt.files().map(wasm_bindgen::JsValue::from).unwrap_or_default()));
        }
    });
    let p2 = pick.clone();
    crate::dom::add(&zone, Kid::List(vec![
        t("files.drop").into(),
        " ".into(),
        el("button.a").style("color:var(--focus);font-weight:500").on("click", move |_| p2.click()).c(t("files.pick")).into(),
        Element::from(pick).into(),
    ]));
    {
        let mut out = sections;
        out.push(El(zone));
        out
    }
}

/// Describes one history event in words: claims and releases (forced or not), time added, corrected or chosen, attachments, notes, deleted messages, work started without a checklist and why, moves to a column, what stayed and what left when two machines changed the same thing at once, and the names of the fields an update changed, with its note.
pub(super) fn describe(e: &Value) -> String {
    let ch = field(e, "changes");
    let hhmm = |k: &str| s(e, k).chars().skip(11).take(5).collect::<String>();
    let len = || crate::spent::short(n(e, "seconds").unwrap_or(0.0));
    match s(e, "kind").as_str() {
        "claim" if has(e, "forced_from") => tf("ev.claim_forced", &[("agent", &s(e, "agent")), ("from", &s(e, "forced_from")), ("until", &hhmm("until"))]),
        "claim" if has(e, "item") => tf("ev.claim_item", &[("agent", &s(e, "agent")), ("item", &s(e, "item")), ("until", &hhmm("until"))]),
        "claim" if has(e, "presence") => tf("ev.claim_presence", &[("agent", &s(e, "agent")), ("until", &hhmm("until"))]),
        "time" if n(e, "seconds") == Some(0.0) => tf("ev.time_gone", &[("day", &s(e, "day"))]),
        "time" => tf("ev.time", &[("time", &len()), ("day", &s(e, "day"))]),
        "time_fix" if e.get("seconds").is_none_or(Value::is_null) => t("ev.time_undo"),
        "time_fix" => tf("ev.time_fix", &[("time", &len())]),
        "time_use" => tf("ev.time_use", &[("source", &if s(e, "source") == "agents" { t("time.agents") } else { s(e, "source") }), ("day", &s(e, "day"))]),
        "claim" => tf("ev.claim", &[("agent", &s(e, "agent")), ("until", &hhmm("until"))]),
        "release" if has(e, "forced_from") => tf("ev.release_forced", &[("agent", &s(e, "agent"))]),
        "release" => tf("ev.release", &[("agent", &s(e, "agent"))]),
        "attach" => tf("ev.attach", &[("name", &s(e, "name"))]),
        "detach" => tf("ev.detach", &[("name", &s(e, "name"))]),
        "note" => s(e, "note"),
        "unsay" => tf("ev.unsay", &[("n", &s(e, "n"))]),
        "resay" => tf("ev.resay", &[("n", &s(e, "n"))]),
        "no_checklist" => tf("ev.no_checklist", &[("why", &s(e, "note"))]),
        "text" => t("ev.text"),
        "conflict" => {
            let say = |x: &Value, k: &str| x.get(k).map(|v| crate::cloud::said(v, &Value::Null)).unwrap_or_default();
            let one = |(k, x): (&String, &Value)| if k == "md" { tf("ev.conflict_text", &[("lost", &say(x, "lost"))]) } else { tf("ev.conflict", &[("field", &t(&format!("f.{k}"))), ("kept", &say(x, "kept")), ("lost", &say(x, "lost"))]) };
            field(e, "fields").as_object().into_iter().flatten().filter(|(k, _)| *k != "rank").map(one).collect::<Vec<_>>().join(" · ")
        }
        _ => {
            if let Some(st) = ch.get("status") {
                return tf("ev.moved", &[("col", &col_name(&st.get(1).map(text).unwrap_or_default()))]);
            }
            let keys: Vec<String> = ch.as_object().map(|o| o.keys().map(|k| t(&format!("f.{k}"))).collect()).unwrap_or_default();
            let mut parts = Vec::new();
            if !keys.is_empty() {
                parts.push(tf("ev.updated", &[("fields", &keys.join(", "))]));
            }
            let note = s(e, "note");
            if !note.is_empty() {
                parts.push(note);
            }
            parts.join(" · ")
        }
    }
}

/// Returns a byte count in B, KB or MB.
pub(super) fn size(n: f64) -> String {
    if n < 1024.0 {
        format!("{} B", num_text(n))
    } else if n < 1_048_576.0 {
        format!("{} KB", (n / 1024.0).round())
    } else {
        format!("{:.1} MB", n / 1_048_576.0)
    }
}
