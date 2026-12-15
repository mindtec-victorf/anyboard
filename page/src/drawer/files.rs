use super::*;

/// Returns the files of a `FileList`-like value (an input's `files` or a transfer's `files`).
pub(super) fn files_of(list: &wasm_bindgen::JsValue) -> Vec<File> {
    js_sys::Array::from(list).iter().filter_map(|f| f.dyn_into::<File>().ok()).collect()
}

/// Renders the Files tab: previews of every attachment (images as pictures, others by extension) with a remove button that asks first, plus a drop zone and picker that upload to the card.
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
    let grid: Vec<El> = arr(&d, "files")
        .iter()
        .map(|f| {
            let name = s(f, "name");
            let ext = name.rsplit('.').next().filter(|_| name.contains('.')).unwrap_or("").to_lowercase();
            let image = ["png", "jpg", "jpeg", "gif", "webp", "svg", "avif"].contains(&ext.as_str());
            let pv = if image {
                el("div.pv").style(format!("background-image:url(\"{}\")", url(&name)))
            } else {
                el("div.pv").c(name.rsplit('.').next().unwrap_or("").to_uppercase().chars().take(4).collect::<String>())
            };
            let size_txt = size(n(f, "size").unwrap_or(0.0));
            let src = if s(f, "mode") == "link" { t("file.link") } else { s(f, "by") };
            let rm = (!ro).then(|| {
                let nm = name.clone();
                el("button.rm").a("aria-label", tf("file.remove_aria", &[("name", &name)])).on("click", move |_| {
                    let nm = nm.clone();
                    spawn(async move {
                        if confirm_dialog(&t("file.remove"), &tf("confirm.remove", &[("name", &nm)]), &t("file.remove")).await {
                            write(vec![json!({"op": "detach", "name": nm})]).await;
                        }
                    });
                }).c(crate::dom::icon("x"))
            });
            el("div.file").c(el("a").a("href", url(&name)).a("target", "_blank").a("rel", "noopener").style("color:inherit;text-decoration:none")
                .c(pv).c(el("div.nm").c(&name).c(el("small").c(format!("{size_txt} · {src}"))))).c(rm)
        })
        .collect();
    let section = el("div.sec").c(if grid.is_empty() { Kid::from(el("p.muted").c(t("drawer.no_files"))) } else { el("div.files").c(grid).into() });
    if ro {
        return vec![section];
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
    vec![section, El(zone)]
}

/// Returns the Archived tab of the card: its deleted messages (number, author, text, who deleted it and when) and its detached files that can come back (name, size, who removed it and when), each with Restore on a writable card; a restore sends `resay` or `reattach` and says so. Says so when nothing is archived.
pub(super) fn archived() -> Vec<El> {
    let x = st();
    let ro = x.o.readonly;
    let restore = |op: Value, what: String| {
        (!ro).then(|| {
            el("button").on("click", move |_| {
                let (op, what) = (op.clone(), what.clone());
                spawn(async move {
                    if write(vec![op]).await {
                        toast(&tf("arch.restored_card", &[("what", &what)]));
                    }
                });
            }).c(t("arch.restore"))
        })
    };
    let gone = |v: &Value, k: &str| tf("arch.gone", &[("who", &who(&s(&v[k], "by"))), ("ago", &ago(&s(&v[k], "ts")))]);
    let mut out = Vec::new();
    let msgs = arr(&x.d, "unsaid");
    if !msgs.is_empty() {
        out.push(el("div.sh").c(t("arch.messages")));
        for m in msgs {
            let n = s(m, "n");
            let what = tf("arch.message", &[("n", &n)]);
            out.push(el("div.r").c(el("span.ri").c(crate::dom::icon("msg")))
                .c(el("div").c(el("span").c(format!("#{n} {} · {}", who(&s(m, "by")), s(m, "text")))).c(el("small").c(gone(m, "unsaid"))))
                .c(restore(json!({"op": "resay", "n": m.get("n").cloned().unwrap_or(Value::Null)}), what)));
        }
    }
    let gone_files = arr(&x.d, "detached");
    if !gone_files.is_empty() {
        out.push(el("div.sh").c(t("arch.files")));
        for f in gone_files {
            let name = s(f, "name");
            out.push(el("div.r").c(el("span.ri").c(crate::dom::icon("clip")))
                .c(el("div").c(el("span").c(&name)).c(el("small").c(format!("{} · {}", size(n(f, "size").unwrap_or(0.0)), gone(f, "detached")))))
                .c(restore(json!({"op": "reattach", "name": name}), name.clone())));
        }
    }
    if out.is_empty() {
        out.push(el("p.muted").c(t("arch.card_empty")));
    }
    out
}

/// Describes one history event in words: claims and releases (forced or not), attachments, notes, deleted messages, work started without a checklist and why, moves to a column, and the names of the fields an update changed, with its note.
pub(super) fn describe(e: &Value) -> String {
    let ch = field(e, "changes");
    let hhmm = |k: &str| s(e, k).chars().skip(11).take(5).collect::<String>();
    match s(e, "kind").as_str() {
        "claim" if has(e, "forced_from") => tf("ev.claim_forced", &[("agent", &s(e, "agent")), ("from", &s(e, "forced_from")), ("until", &hhmm("until"))]),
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
