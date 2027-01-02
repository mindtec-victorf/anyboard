use super::*;

/// Returns whether `by` is the person using this page (`human` or `user`) rather than someone named.
pub(super) fn is_me(by: &str) -> bool {
    by == "human" || by == "user"
}

/// Returns the avatar of whoever wrote something: the person's own for the person, the initial of the name for `user:<name>` (see `compose::person`), else the agent's.
pub(super) fn face(by: &str) -> El {
    if is_me(by) { avatar(None, None) } else if crate::ui::is_person(by, &people()) { crate::compose::person(&who(by)) } else { avatar(Some(by), None) }
}

/// Returns the display name of a writer: "You" for the person, the name of `user:<name>`, "Sync" for what a sync itself wrote, else the agent's name without `agent:`.
pub(super) fn who(by: &str) -> String {
    match by.strip_prefix("user:") {
        Some(name) => name.to_string(),
        None if is_me(by) => t("drawer.you"),
        None if by == "sync" => t("ev.sync"),
        None => by.strip_prefix("agent:").unwrap_or(by).to_string(),
    }
}

/// Returns the display name of who wrote `v`, an event, a message or an answer (see `who`): "Agent of Ana" for the agent of someone else (see `crew::called`).
fn writer(v: &Value) -> String {
    if has(v, "theirs") { crate::crew::called(v, "by") } else { who(&s(v, "by")) }
}

/// Returns what to show beside the writer of `v`, an event, a message or an answer, when AnyBoard Cloud could not tell it came from the window of the app: `unproven` is true, or `unsworn` is on a note whose `unproven` lists points; None otherwise.
fn outside(v: &Value) -> Option<String> {
    ["unproven", "unsworn"].iter().any(|k| *field(v, k) == json!(true)).then(|| format!(" · {}", t("drawer.outside")))
}

/// Returns the conversation items of the open card in time order, each with its time in milliseconds: one per message (with its answers) and one per history event other than the card's creation, the messages, answers, their edits and reactions themselves; the flag says whether it is a message.
pub(super) fn timeline(d: &Value) -> Vec<(f64, bool, Value)> {
    let at = |v: &Value| {
        let t = parse_date(&s(v, "ts"));
        if t.is_nan() { 0.0 } else { t }
    };
    let mut out: Vec<(f64, bool, Value)> = arr(d, "messages").iter().map(|m| (at(m), true, m.clone())).collect();
    for e in arr(d, "events") {
        if !["create", "message", "reply", "react", "reword"].contains(&s(e, "kind").as_str()) {
            out.push((at(e), false, e.clone()));
        }
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out
}

/// Returns the day of a time in the page language, as "5 December".
pub(super) fn day_of(ms: f64) -> String {
    let lang = crate::dom::doc().document_element().and_then(|e| e.get_attribute("lang")).unwrap_or_default();
    let locales = js_sys::Array::of1(&lang.into());
    let opts = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&opts, &"day".into(), &"numeric".into());
    let _ = js_sys::Reflect::set(&opts, &"month".into(), &"long".into());
    let f = js_sys::Intl::DateTimeFormat::new(&locales, &opts).format();
    f.call1(&wasm_bindgen::JsValue::NULL, &js_sys::Date::new(&ms.into())).ok().and_then(|v| v.as_string()).unwrap_or_default()
}

/// Renders the Conversation tab, which opens at the top: the approval the card waits for (see `approval`) and the open question to the person with its answer box, if any, then the description as the first post, then messages and history in time order with a line per day (the newest 40 items, "Show N earlier" for the rest), a "Jump to the end" pill with the count of items new since the card was opened while the end is out of view (sitting above the message box, never over it), and the message box with the quoted text, if any.
pub(super) fn conversation() -> Element {
    let x = st();
    let items = timeline(&x.d);
    let total = items.len();
    if x.seen.is_none() {
        upd(|s| s.seen = Some(total));
    }
    let seen = x.seen.unwrap_or(total);
    let shown: &[(f64, bool, Value)] = if x.all { &items } else { &items[total.saturating_sub(SHOWN)..] };
    let req = if x.o.readonly { None } else { open_request(&x) };
    let mut list: Vec<El> = Vec::new();
    let mut day = String::new();
    let versions: Vec<&Value> = arr(&x.d, "events").iter().filter(|e| s(e, "kind") == "text").collect();
    let asked = approval_request(&x);
    let approves = |v: &Value| asked.as_ref().is_some_and(|a| has(a, "n") && s(a, "n") == s(v, "n"));
    let first: Vec<El> = asked.iter().map(|a| approval(a, &x)).chain(req.iter().map(|r| bubble(r, Some(r), &x))).collect();
    for (at, is_msg, v) in shown.iter().filter(|(_, is_msg, v)| !is_msg || !approves(v) && req.as_ref().is_none_or(|r| s(r, "n") != s(v, "n"))) {
        let dd = day_of(*at);
        if dd != day {
            day = dd.clone();
            list.push(el("div.day").c(dd));
        }
        list.push(if *is_msg {
            bubble(v, req.as_ref(), &x)
        } else if s(v, "kind") == "text" {
            let n = versions.iter().position(|e| s(e, "ts") == s(v, "ts") && s(e, "md") == s(v, "md")).unwrap_or(0);
            let from = if n == 0 { arr(&x.d, "events").iter().find(|e| s(e, "kind") == "create") } else { versions.get(n - 1).copied() };
            version(v, n + 1, from, x.o.readonly)
        } else {
            line(v)
        });
    }
    list.extend(waiting(&x).iter().filter(|w| s(field(w, "op"), "op") == "message").map(|w| el("div.mw").c(el("div.msg.me").c(face("human")).c(el("div.bub").c(waiting_head(w)).c(render_md(&s(field(w, "op"), "text"), false))))));
    let fresh = total as i64 - seen as i64;
    let db = el("div.db.conv").a("role", "tabpanel").e();
    let db2 = db.clone();
    let jump = el("button.jump").on("click", move |_| db2.set_scroll_top(db2.scroll_height())).c("↓ ").c(t("drawer.jump")).c((fresh > 0).then(|| el("span").c(format!(" · {}", tf("drawer.new", &[("n", &fresh)]))))).e();
    let (db3, j2) = (db.clone(), jump.clone());
    listen(&db, "scroll", false, move |_| {
        let end = db3.scroll_height() - db3.scroll_top() - db3.client_height() < 60;
        let _ = j2.class_list().toggle_with_force("on", !end);
        if end {
            upd(|s| s.seen = Some(total));
        }
    });
    let more = (total > shown.len()).then(|| el("button.more").on("click", |_| {
        upd(|s| s.all = true);
        render();
    }).c(tf("drawer.older", &[("n", &(total - shown.len()))])));
    let tail: Kid = if x.o.readonly { jump.into() } else { composer().c(jump).into() };
    let parts: Vec<Kid> = vec![first.into(), opening(&x).into(), more.into(), list.into(), tail];
    crate::dom::add(&db, Kid::List(parts));
    let db4 = db.clone();
    next_frame(move || {
        if let Ok(e) = web_sys::Event::new("scroll") {
            let _ = db4.dispatch_event(&e);
        }
    });
    db
}

/// Returns whether card `d` shows a comment or an answer written with the id `eid`.
pub(super) fn written(d: &Value, eid: &str) -> bool {
    arr(d, "messages").iter().any(|m| s(m, "eid") == eid || arr(m, "replies").iter().any(|r| s(r, "eid") == eid))
}

/// Returns the comments of the person not sent yet to the open card (see `outbox::of`) that it does not show already.
fn waiting(x: &St) -> Vec<Value> {
    let (b, c) = target(&x.board, &x.d);
    crate::outbox::of(&b, &c).into_iter().filter(|w| !written(&x.d, &s(w, "eid"))).collect()
}

/// Returns the line over comment `w`, not sent yet: the person and its time or, when it waits for the connection, that it does, with a button that gives up sending it and puts its text back in its box.
fn waiting_head(w: &Value) -> El {
    let (late, eid) = (w["late"] == true, s(w, "eid"));
    let when = if late { t("wait.mark") } else { ago(&String::from(js_sys::Date::new(&n(w, "at").unwrap_or(0.0).into()).to_iso_string())) };
    el("div.m").c(el("b").c(who("human"))).c(format!(" · {when}")).c(late.then(|| el("button.edited.unsend").a("type", "button").on("click", move |_| {
        if let Some(x) = crate::outbox::take(&eid) {
            give_back(&x);
        }
    }).c(t("wait.stop"))))
}

/// Returns whether message `m` is, or was, a question to the person: an answer to it may settle what the card asks, so it never waits for the connection.
fn asked_person(m: &Value) -> bool {
    m.get("prev_assignee").is_some() || s(m, "to") == "user"
}

/// Returns the approval the open card waits for from who reads it (`approval_request` of the card), None without one or on a read-only card.
fn approval_request(x: &St) -> Option<Value> {
    Some(field(&x.d, "approval_request")).filter(|a| a.is_object() && !x.o.readonly).cloned()
}

/// Returns the open request to the person, if any and not set aside with "Not now" in this browser session; the question that asks for the approval of the card is not one (see `approval`).
pub(super) fn open_request(x: &St) -> Option<Value> {
    let (b, c) = target(&x.board, &x.d);
    let asked = approval_request(x).filter(|a| has(a, "n")).map(|a| s(&a, "n"));
    arr(&x.d, "messages").iter().filter(|m| asked.as_deref() != Some(s(m, "n").as_str())).find(|m| s(m, "to") == "user" && !has(m, "reply") && session_get(&format!("notnow:{b}:{c}:{}", s(m, "n"))).is_none()).cloned()
}

/// Returns a message: its writer's avatar and a bubble with the time, whether it came from outside the window of the app (see `outside`), the "back to the session" button when an agent session wrote it (see `session::back_button`), a mark when it asks the person something, its text as markdown and its reactions (see `reactions`), then its thread under the bubble (see `thread`). A text who reads may edit (`mine`) has Edit, which puts the edit box in its place (see `reword_box`), and an edited one says so (see `edited_mark`). Reply, Edit, Quote and Delete show on hover; a right click opens the comment menu (see `comment_menu`) with Edit, Quote and Delete after its line. Reply opens the thread with a box at its end (on the open request `req`, the answer box that answers it), Delete asks first, then removes the message with its thread.
pub(super) fn bubble(m: &Value, req: Option<&Value>, x: &St) -> El {
    let asks = s(m, "to") == "user" && !has(m, "reply");
    let mn = s(m, "n");
    let is_req = req.is_some_and(|r| s(r, "n") == mn);
    let ro = x.o.readonly;
    let by = s(m, "by");
    let reply: Rc<dyn Fn()> = {
        let n = mn.clone();
        Rc::new(move || start_reply(&n, is_req))
    };
    let quote_it: Rc<dyn Fn()> = {
        let m = m.clone();
        Rc::new(move || quote(&m))
    };
    let delete: Rc<dyn Fn()> = {
        let n = mn.clone();
        Rc::new(move || unsay(n.clone()))
    };
    let key = reword_key(&mn, None);
    let mut actions = vec![(t("drawer.reply_thread"), reply.clone(), "button.rq", "reply"), (t("drawer.quote"), quote_it, "button.q", "chat"), (t("drawer.delete"), delete, "button.q.del", "x")];
    if has(m, "mine") {
        let k = key.clone();
        actions.insert(1, (t("drawer.reword"), Rc::new(move || start_reword(&k)), "button.q", "type"));
    }
    let editing = !ro && x.rewording.as_ref() == Some(&key);
    let tools = (!ro && !editing).then(|| {
        el("span.tools").c(actions.iter().map(|(label, f, tag, _)| {
            let f = f.clone();
            el(tag).a("title", label.clone()).on("click", move |_| f()).c(label.clone())
        }).collect::<Vec<_>>())
    });
    let classes = format!("{} {}", if is_me(&by) { "me" } else { "" }, if asks { "ask" } else { "" });
    let open_box = if is_req {
        Some(answer_box(req.cloned().unwrap_or_default()))
    } else if !ro && x.replying.as_deref() == Some(mn.as_str()) {
        Some(reply_box(m))
    } else {
        None
    };
    let decided = (asked_person(m) && arr(m, "replies").iter().any(|r| is_me(&s(r, "by")))).then(|| {
        let (b, c) = target(&x.board, &x.d);
        crate::mine::decision_link(&b, &c, &mn)
    });
    let mut msg = el("div.msg").cls(classes).data("n", &mn).c(face(&by))
        .c(el("div.bub")
            .c(el("div.m").c(el("b").c(writer(m))).c(format!(" · {}", ago(&s(m, "ts")))).c(outside(m)).c(crate::session::back_button(m, &by)).c(edited_mark(m, &key, x)).c(asks.then(|| el("span.tag").c(t("drawer.asks_you")))).c(decided).c(tools))
            .c(said(m, &mn, None, editing, x))
            .c((!editing).then(|| reactions(m, &mn, false, ro, reply.clone())).flatten()));
    let (mt, r2) = (s(m, "text"), reply.clone());
    msg = msg.on("contextmenu", move |e| {
        let more = actions[1..].iter().map(|(label, f, _, ic)| {
            let f = f.clone();
            crate::menu::icon_act(ic, label.clone(), move || f())
        }).collect();
        comment_menu(&e, &by, &mt, Some(r2.clone()), more, ro);
    });
    el("div.mw").c(msg).c(thread(m, x, open_box, reply))
}

/// Opens the right-click menu of a comment written by `by` with markdown `md`: Reply (runs `reply`, or quotes the comment in the message box when None), Set as description (writes `md` back as the card's description), Copy text (puts `md` on the clipboard and says so), then the `more` items after a line; each item has its glyph without a box. Read-only shows Copy text only.
pub(super) fn comment_menu(e: &web_sys::Event, by: &str, md: &str, reply: Option<Rc<dyn Fn()>>, more: Vec<crate::menu::Item>, ro: bool) {
    use crate::menu::{icon_act, Item};
    let copy = {
        let md = md.to_string();
        icon_act("copy", t("drawer.copy_text"), move || {
            crate::dom::copy(&md);
            toast(&t("welcome.copied"));
        })
    };
    let mut items = Vec::new();
    if !ro {
        let quoted = json!({"by": by, "text": md});
        let reply = reply.unwrap_or_else(|| Rc::new(move || quote(&quoted)));
        let md = md.to_string();
        items.push(icon_act("reply", t("drawer.reply"), move || reply()));
        items.push(icon_act("type", t("drawer.set_text"), move || write_later(vec![json!({"op": "text", "md": md, "etag": s(&st().d, "etag")})])));
    }
    items.push(copy);
    if !ro && !more.is_empty() {
        items.push(Item::Sep);
        items.extend(more);
    }
    crate::menu::open(e, items);
    if let Some(m) = crate::menu::current() {
        let _ = m.class_list().add_1("cmt");
    }
}

/// Starts a reply to message `n`: on the open request it focuses the answer box under it; otherwise it opens the message's thread with a reply box at its end and focuses the box.
pub(super) fn start_reply(n: &str, is_req: bool) {
    if !is_req {
        let n = n.to_string();
        upd(|s| {
            s.replying = Some(n.clone());
            s.threads.insert(n.clone());
        });
        render();
    }
    if let Some(b) = by_id(if is_req { "answer" } else { "reply-box" }) {
        b.scroll_into_view_with_bool(false);
        let _ = b.focus();
    }
}

/// Returns what names the text of message `n`, or of its answer `reply`, for the edit box and the mark of an edit.
fn reword_key(n: &str, reply: Option<&Value>) -> String {
    reply.map_or(n.to_string(), |r| format!("{n}|{}|{}", s(r, "ts"), s(r, "by")))
}

/// Opens the edit box of the text `key` (see `reword_key`) and focuses it, with the caret at its end.
fn start_reword(key: &str) {
    upd(|s| s.rewording = Some(key.into()));
    render();
    if let Some(a) = by_id("reword-box").and_then(|a| a.dyn_into::<HtmlTextAreaElement>().ok()) {
        a.scroll_into_view_with_bool(false);
        let _ = a.focus();
        let end = a.value().encode_utf16().count() as u32;
        let _ = a.set_selection_range(end, end);
    }
}

/// Returns the text of message or answer `v` as markdown, with the text it had before the last edit under it while `edited` is open (see `edited_mark`), or its edit box while `editing`; `n` is the message and `reply` the answer when `v` is one.
fn said(v: &Value, n: &str, reply: Option<&Value>, editing: bool, x: &St) -> El {
    if editing {
        return reword_box(v, n, reply);
    }
    let e = field(v, "edited");
    let was = (e.is_object() && x.before.contains(&reword_key(n, reply))).then(|| el("div.was").c(el("b").c(tf("drawer.before", &[("when", &ago(&s(e, "ts")))]))).c(render_md(&s(e, "was"), false)));
    el("div").c(render_md(&s(v, "text"), false)).c(was)
}

/// Returns "edited" beside the time of text `v`, None when it was never edited: a button that shows or hides, under the text, what it said before.
fn edited_mark(v: &Value, key: &str, x: &St) -> Option<El> {
    if !field(v, "edited").is_object() {
        return None;
    }
    let (open, k) = (x.before.contains(key), key.to_string());
    Some(el("button.edited").a("type", "button").a("aria-expanded", if open { "true" } else { "false" }).on("click", move |_| {
        upd(|s| {
            if !s.before.remove(&k) {
                s.before.insert(k.clone());
            }
        });
        render();
    }).c(t("drawer.edited")))
}

/// Returns the edit box of the text of `v`, message `n` or its answer `reply`: a text area with the text, Cancel (Esc does the same) and Save (Ctrl+Enter or Cmd+Enter too), which writes the new text (op `reword`), shown at once. An empty text only shows a notice and the same text writes nothing. What is typed is kept as a draft (see `mine::keep_draft`) until it is saved or canceled, and a refused edit opens the box again with it.
fn reword_box(v: &Value, n: &str, reply: Option<&Value>) -> El {
    let x = st();
    let key = reword_key(n, reply);
    let slot = draft_key(&x.board, &x.d, &format!("reword/{key}"));
    let old = s(v, "text");
    let area: HtmlTextAreaElement = el("textarea#reword-box").a("name", &key).a("aria-label", t("drawer.reword")).e().unchecked_into();
    area.set_value(&crate::mine::draft(&slot).unwrap_or_else(|| old.clone()));
    crate::compose::wire_mentions(&area, Rc::new(mentionable));
    {
        let slot = slot.clone();
        listen(&area, "input", false, move |e| crate::mine::keep_draft(&slot, Some(target_value(&e))));
    }
    let close: Rc<dyn Fn()> = {
        let slot = slot.clone();
        Rc::new(move || {
            crate::mine::keep_draft(&slot, None);
            upd(|s| s.rewording = None);
            render();
        })
    };
    let mut op = json!({"op": "reword", "n": field(v, "n")});
    if let Some(r) = reply {
        op["n"] = serde_json::from_str(n).unwrap_or(Value::String(n.into()));
        op["reply_ts"] = field(r, "ts").clone();
        op["reply_by"] = field(r, "by").clone();
    }
    let (a2, shut) = (area.clone(), close.clone());
    let save: Rc<dyn Fn()> = Rc::new(move || {
        let txt = a2.value().trim().to_string();
        if txt.is_empty() {
            return toast(&t("err.empty"));
        }
        shut();
        if txt == old.trim() {
            return;
        }
        let (mut op, slot, key) = (op.clone(), slot.clone(), key.clone());
        op["text"] = json!(txt);
        spawn(async move {
            if write(vec![op]).await {
                return;
            }
            crate::mine::keep_draft(&slot, Some(txt));
            let x = STATE.with(|s| s.borrow().clone());
            if x.is_some_and(|x| x.rewording.is_none() && draft_key(&x.board, &x.d, &format!("reword/{key}")) == slot) {
                start_reword(&key);
            }
        });
    });
    let (go, shut) = (save.clone(), close.clone());
    listen(&area, "keydown", false, move |e| {
        let held = |k: &str| prop(&e, k).as_bool().unwrap_or(false);
        if e.default_prevented() || held("isComposing") {
            return;
        }
        match crate::dom::key(&e).as_str() {
            "Escape" => {
                e.prevent_default();
                e.stop_propagation();
                shut();
            }
            "Enter" if held("ctrlKey") || held("metaKey") => {
                e.prevent_default();
                e.stop_propagation();
                go();
            }
            _ => {}
        }
    });
    el("div.qa").c(Element::from(area)).c(el("div.acts")
        .c(el("button.btn.g").a("type", "button").on("click", move |_| close()).c(t("drawer.cancel")))
        .c(el("button.btn#save-reword").a("type", "button").on("click", move |_| save()).c(t("drawer.save"))))
}

/// Returns the lines that say what approval `a` covers, one per kind of thing: the parts of the text together with how many checklist items, each link and reference, and the attachments together. When the card changed since the yes, a line per change says what it was and what it is.
fn covered(a: &Value) -> Vec<String> {
    let all = arr(a, "covers");
    let capital = |v: String| v.chars().take(1).flat_map(char::to_uppercase).chain(v.chars().skip(1)).collect::<String>();
    if s(a, "state") == "changed" {
        return all.iter().map(|c| {
            let name = if s(c, "kind") == "text" { capital(t(&format!("ap.text_{}", s(c, "label")))) } else { t(&format!("ap.{}", s(c, "kind"))) };
            let (from, to) = (s(c, "from"), s(c, "to"));
            match (from.is_empty(), to.is_empty()) {
                (false, false) => tf("ap.was_to", &[("name", &name), ("from", &from), ("to", &to)]),
                (true, false) => tf("ap.added", &[("name", &name), ("to", &to)]),
                (false, true) => tf("ap.removed", &[("name", &name), ("from", &from)]),
                _ if s(c, "kind") == "text" => tf("ap.changed_one", &[("name", &name)]),
                _ => tf("ap.changed_one", &[("name", &format!("{name} {}", s(c, "label")))]),
            }
        }).collect();
    }
    let of = |kind: &str| all.iter().filter(|c| s(c, "kind") == kind).map(|c| s(c, "label")).collect::<Vec<_>>();
    let mut head: Vec<String> = of("text").iter().map(|l| t(&format!("ap.text_{l}"))).collect();
    let items = of("items").iter().filter_map(|l| l.parse::<usize>().ok()).sum::<usize>();
    if items > 0 {
        head.push(crate::i18n::counted("ap.n_items", items));
    }
    let last = head.pop();
    let head = last.map(|l| if head.is_empty() { l.clone() } else { tf("ap.and", &[("list", &head.join(", ")), ("last", &l)]) });
    let first = head.map(capital);
    let files = of("file");
    let mut out: Vec<String> = first.into_iter().collect();
    out.extend(["link", "ref"].iter().flat_map(|k| of(k).into_iter().map(|l| format!("{}: {l}", t(&format!("ap.{k}")))).collect::<Vec<_>>()));
    if !files.is_empty() {
        out.push(format!("{}: {}", crate::i18n::counted("ap.n_files", files.len()), files.join(", ")));
    }
    out
}

/// Returns the box of approval `a` the card waits for: who asked and when, when a question asked for it (its number is `n`), a mark, what the yes covers or what changed since the last one (see `covered`), a text area for a word along with it, kept as a draft, and "Do not approve" and "Approve"; on a page whose yes does not count (see `api::decides`), a line that says so and a link that opens the card in the app instead. The answer goes with the etag the box was drawn with (op `approve`), so a yes only counts for what the person saw: when the card changed meanwhile nothing is approved, the card is read again and a notice says so.
fn approval(a: &Value, x: &St) -> El {
    let again = s(a, "state") == "changed";
    let none = Value::Null;
    let m = arr(&x.d, "messages").iter().find(|m| has(a, "n") && s(m, "n") == s(a, "n")).unwrap_or(&none);
    let mn = s(m, "n");
    let slot = draft_key(&x.board, &x.d, "yes");
    let area: HtmlTextAreaElement = el("textarea#approval").a("aria-label", t("ap.word")).a("placeholder", t("ap.word")).e().unchecked_into();
    area.set_value(&crate::mine::draft(&slot).unwrap_or_default());
    {
        let slot = slot.clone();
        listen(&area, "input", false, move |e| crate::mine::keep_draft(&slot, Some(target_value(&e))));
    }
    let give: Rc<dyn Fn(bool)> = {
        let (area, etag, n) = (area.clone(), field(a, "etag").clone(), field(a, "n").clone());
        Rc::new(move |yes| {
            let (txt, slot) = (area.value().trim().to_string(), slot.clone());
            let mut op = json!({"op": "approve", "yes": yes, "etag": etag, "shows": n});
            if !txt.is_empty() {
                op["text"] = json!(txt);
            }
            spawn(async move {
                if write(vec![op]).await {
                    crate::mine::keep_draft(&slot, None);
                    toast(&t(if yes { "ap.done_yes" } else { "ap.done_no" }));
                }
            });
        })
    };
    let (no, yes) = (give.clone(), give);
    let boxed = if !crate::api::decides() {
        let (board, card) = target(&x.board, &x.d);
        el("div.qa").c(el("p").c(t("ap.window"))).c(el("div.acts").c(el("a.btn").a("href", format!("anyboard://b/{board}/c/{card}")).c(t("ap.open_app"))))
    } else { el("div.qa").c(Element::from(area.clone())).c(el("div.acts")
        .c(el("button.btn.g#say-no").a("type", "button").on("click", move |_| no(false)).c(t("ap.no")))
        .c(el("button.btn#say-yes").a("type", "button").on("click", move |_| yes(true)).c(t(if again { "ap.yes_again" } else { "ap.yes" })))) };
    let says = if again {
        let by = if has(a, "by") { who(&s(a, "by")) } else { t("ap.someone") };
        tf("ap.changed", &[("when", &ago(&s(a, "approved_at"))), ("who", &by)])
    } else {
        t("ap.ask")
    };
    let known = m.is_object();
    let by = s(m, "by");
    let reply: Rc<dyn Fn()> = {
        let area = area.clone();
        Rc::new(move || {
            let _ = area.focus();
        })
    };
    let head = el("div.m").c(known.then(|| el("b").c(writer(m)))).c(known.then(|| format!(" · {}", ago(&s(m, "ts"))))).c(crate::session::back_button(m, &by)).c(el("span.tag").c(t(if again { "ap.tag_again" } else { "ap.tag" })));
    let msg = el("div.msg.ask.appr").data("n", &mn).c(known.then(|| face(&by)))
        .c(el("div.bub").c(head).c(el("p").c(says)).c(el("ul.ap").c(covered(a).into_iter().map(|l| el("li").c(l)).collect::<Vec<_>>())).c(known.then(|| reactions(m, &mn, false, false, reply.clone())).flatten()));
    el("div.mw").c(msg).c(thread(m, x, Some(boxed), reply))
}

/// Asks whether to delete message `n` and, on yes, removes it with its thread.
pub(super) fn unsay(n: String) {
    spawn(async move {
        if confirm_dialog(&t("drawer.delete"), &t("drawer.delete_confirm"), &t("drawer.delete")).await {
            let num: Value = serde_json::from_str(&n).unwrap_or(Value::String(n.clone()));
            write(vec![json!({"op": "unsay", "n": num})]).await;
        }
    });
}

/// Returns the thread under message `m`, with `open_box` (a reply or answer box) at its end: every answer in order with its writer's avatar, time, whether it came from outside the window of the app (see `outside`), "back to the session" button when an agent session wrote it, and markdown text, edited as a message is (see `bubble`). A thread of more than two answers with no box open starts folded as one line with the avatars of who answered, "N replies" and the time of the last one, and opens on click (it stays open while the card is open). The answers not sent yet come after the others and keep the thread open. Returns nothing when there are no answers and no box.
pub(super) fn thread(m: &Value, x: &St, open_box: Option<El>, reply: Rc<dyn Fn()>) -> Option<El> {
    let list: Vec<Value> = if has(m, "replies") { arr(m, "replies").to_vec() } else if has(m, "reply") { vec![field(m, "reply").clone()] } else { Vec::new() };
    let mn = s(m, "n");
    let late: Vec<El> = waiting(x).iter().filter(|w| s(field(w, "op"), "op") == "reply" && s(field(w, "op"), "n") == mn)
        .map(|w| el("div.rep").c(face("human")).c(el("div").c(waiting_head(w)).c(render_md(&s(field(w, "op"), "text"), false)))).collect();
    if list.is_empty() && late.is_empty() && open_box.is_none() {
        return None;
    }
    if list.len() > 2 && late.is_empty() && open_box.is_none() && !x.threads.contains(&mn) {
        let mut people: Vec<String> = Vec::new();
        for r in &list {
            let b = s(r, "by");
            if !people.contains(&b) {
                people.push(b);
            }
        }
        people.truncate(3);
        let last = list.last().map(|r| s(r, "ts")).unwrap_or_default();
        return Some(el("button.tlink").on("click", move |_| {
            upd(|s| {
                s.threads.insert(mn.clone());
            });
            render();
        })
        .c(el("span.avs").c(people.iter().map(|p| face(p)).collect::<Vec<_>>()))
        .c(tf("drawer.replies", &[("n", &list.len())]))
        .c(el("span").c(format!(" · {}", tf("drawer.last", &[("when", &ago(&last))])))));
    }
    let ro = x.o.readonly;
    Some(el("div.thr").c(list.iter().map(|r| {
        let by = s(r, "by");
        let key = reword_key(&mn, Some(r));
        let editing = !ro && x.rewording.as_ref() == Some(&key);
        let edit = (!ro && !editing && has(r, "mine")).then(|| {
            let k = key.clone();
            el("span.tools").c(el("button.q").a("title", t("drawer.reword")).on("click", move |_| start_reword(&k)).c(t("drawer.reword")))
        });
        el("div.rep").c(face(&by)).c(el("div").c(el("div.m").c(el("b").c(writer(r))).c(format!(" · {}", ago(&s(r, "ts")))).c(outside(r)).c(crate::session::back_button(r, &by)).c(edited_mark(r, &key, x)).c(edit)).c(said(r, &mn, Some(r), editing, x)).c((!editing).then(|| reactions(r, &mn, true, ro, reply.clone())).flatten()))
    }).collect::<Vec<_>>()).c(late).c(open_box))
}

/// Returns the reactions row of message `n` held in `v`, or of its answer `v` when `answer` (named by its writer and time, see `Board::react`): one chip per emoji with its count (marked when the person is among who reacted, whose names show on hover) that turns the person's reaction on or off, a button that opens the emoji row (see `compose::emoji_menu`) to add one, and Reply, which runs `reply`. Read-only shows the chips only, and nothing when there are none.
pub(super) fn reactions(v: &Value, n: &str, answer: bool, ro: bool, reply: Rc<dyn Fn()>) -> Option<El> {
    let list = arr(v, "reactions");
    if ro && list.is_empty() {
        return None;
    }
    let react: Rc<dyn Fn(String)> = {
        let n = n.to_string();
        let (rb, rt) = if answer { (Some(s(v, "by")), Some(s(v, "ts"))) } else { (None, None) };
        Rc::new(move |emoji| {
            let num: Value = serde_json::from_str(&n).unwrap_or(Value::String(n.clone()));
            write_later(vec![json!({"op": "react", "n": num, "reply_by": rb, "reply_ts": rt, "emoji": emoji})]);
        })
    };
    let chips: Vec<El> = list.iter().map(|x| {
        let emoji = s(x, "emoji");
        let by = arr(x, "by");
        let mine = by.iter().any(|b| is_me(&text(b)));
        let names: Vec<String> = by.iter().map(|b| who(&text(b))).collect();
        let (react, e2) = (react.clone(), emoji.clone());
        el("button.rxe").cls(if mine { "me" } else { "" }).a("aria-pressed", if mine { "true" } else { "false" }).a("title", names.join(", ")).flag("disabled", ro)
            .on("click", move |_| react(e2.clone()))
            .c(format!("{emoji} {}", by.len()))
    }).collect();
    let add = (!ro).then(|| {
        el("button.rxa").a("aria-label", t("react.add")).a("title", t("react.add"))
            .on("click", move |e| {
                e.stop_propagation();
                let react = react.clone();
                if let Some(b) = e.current_target().and_then(|t| t.dyn_into::<Element>().ok()) {
                    crate::compose::emoji_menu(&b, Rc::new(move |em| react(em.to_string())));
                }
            })
            .c(crate::dom::icon("smile"))
    });
    let respond = (!ro).then(|| el("button.rxr").on("click", move |_| reply()).c(crate::dom::icon("reply")).c(t("drawer.reply")));
    Some(el("div.rx").c(chips).c(add).c(respond))
}

/// Returns the reply box of message `m`: a text area that offers mentions (see `compose::wire_mentions`), Cancel and Reply; Reply adds the text to the message's thread (an empty text only shows a notice), waiting for the connection when there is none (see `outbox::add`) unless the message is a question to the person (see `asked_person`), whose answer comes back to the box. The text typed is kept as a draft (see `mine::keep_draft`) until it is sent or Cancel.
pub(super) fn reply_box(m: &Value) -> El {
    let area: HtmlTextAreaElement = el("textarea#reply-box").a("aria-label", t("drawer.reply")).a("placeholder", tf("drawer.reply_hint", &[("who", &writer(m))])).e().unchecked_into();
    crate::compose::wire_mentions(&area, Rc::new(mentionable));
    let slot = format!("{}/{}/reply/{}", st().board, st().card, s(m, "n"));
    area.set_value(&crate::mine::draft(&slot).unwrap_or_default());
    {
        let slot = slot.clone();
        crate::dom::listen(&area, "input", false, move |e| crate::mine::keep_draft(&slot, Some(crate::dom::target_value(&e))));
    }
    let (a2, n, sent, dropped, question) = (area.clone(), s(m, "n"), slot.clone(), slot, asked_person(m));
    let send: Rc<dyn Fn()> = Rc::new(move || {
        let txt = a2.value().trim().to_string();
        if txt.is_empty() {
            return toast(&t("req.empty"));
        }
        let (n, slot) = (n.clone(), sent.clone());
        crate::mine::keep_draft(&slot, None);
        upd(|s| {
            s.replying = None;
            s.threads.insert(n.clone());
        });
        let num: Value = serde_json::from_str(&n).unwrap_or(Value::String(n.clone()));
        if !question {
            let (x, op) = (st(), json!({"op": "reply", "n": num, "text": txt}));
            let (b, c) = target(&x.board, &x.d);
            crate::outbox::add(&b, &c, op, &txt, Value::Null, &slot);
            return render();
        }
        spawn(async move {
            if !write(vec![json!({"op": "reply", "n": num, "text": txt})]).await {
                crate::mine::keep_draft(&slot, Some(txt.clone()));
                if !drawer_open() {
                    return;
                }
                upd(|s| s.replying = Some(n));
                render();
                if let Some(a) = by_id("reply-box").and_then(|a| a.dyn_into::<HtmlTextAreaElement>().ok()) {
                    a.set_value(&txt);
                }
            }
        });
    });
    crate::compose::enter_sends(&area, send.clone());
    el("div.qa").c(Element::from(area)).c(el("div.acts")
        .c(el("button.btn.g").on("click", move |_| {
            crate::mine::keep_draft(&dropped, None);
            upd(|s| s.replying = None);
            render();
        }).c(t("drawer.cancel")))
        .c(el("button.btn#send-reply").on("click", move |_| send()).c(t("drawer.reply"))))
}

/// Returns a history event as one short line: the writer's avatar, what changed, whether it came from outside the window of the app (see `outside`), the "back to the session" button when an agent session wrote it (see `session::back_button`), and the time.
pub(super) fn line(e: &Value) -> El {
    let by = s(e, "by");
    el("div.ev").c(face(&by)).c(el("span").c(el("b").c(writer(e))).c(" ").c(describe(e)).c(outside(e))).c(crate::session::back_button(e, &by)).c(el("time").a("datetime", s(e, "ts")).a("title", s(e, "ts")).c(ago(&s(e, "ts"))))
}

/// Sets the quote of the message box to the first 200 characters of message `m` (whitespace runs as one space) and focuses the box.
pub(super) fn quote(m: &Value) {
    let mut flat = String::new();
    for ch in s(m, "text").chars() {
        if ch.is_whitespace() {
            if !flat.ends_with(' ') {
                flat.push(' ');
            }
        } else {
            flat.push(ch);
        }
    }
    let cut: String = flat.chars().take(200).collect();
    upd(|x| {
        x.quote = Some((writer(m), cut));
        x.talk = true;
    });
    render();
    if let Some(c) = by_id("compose") {
        let _ = c.focus();
    }
}

/// Returns the message box to the agents: the quote being answered (removable), the formatting bar (see `compose::toolbar`; its image button uploads a picture to the card and puts it in the text), a text area that offers mentions (see `compose::wire_mentions`) and Send; the message starts with the quote as a markdown quote (an empty text only shows a notice), and the box empties at once; what is typed stays in the box of its card, also after the card is closed (see `mine::draft`), a message waits for the connection when there is none (see `outbox::add`) and one the server refuses goes back to the box. On a short phone it all stays closed under a button until the person opens it (see `fold`).
pub(super) fn composer() -> El {
    let x = st();
    let area: HtmlTextAreaElement = el("textarea#compose").a("aria-label", t("ask.title")).a("placeholder", t("ask.placeholder")).data("card", format!("{}/{}", x.board, x.card)).e().unchecked_into();
    crate::compose::wire_mentions(&area, Rc::new(mentionable));
    let slot = draft_key(&x.board, &x.d, "msg");
    area.set_value(&crate::mine::draft(&slot).unwrap_or_default());
    let (a2, s2) = (area.clone(), slot.clone());
    listen(&area, "input", false, move |_| crate::mine::keep_draft(&s2, Some(a2.value())));
    let a2 = area.clone();
    let send: Rc<dyn Fn()> = Rc::new(move || {
        let txt = a2.value().trim().to_string();
        if txt.is_empty() {
            return toast(&t("ask.empty"));
        }
        let q = st().quote;
        upd(|s| s.quote = None);
        a2.set_value("");
        crate::mine::keep_draft(&slot, None);
        let body = match &q {
            Some((by, qt)) => format!("> **{by}**: {qt}\n\n{txt}"),
            None => txt.clone(),
        };
        let x = st();
        let (b, c) = target(&x.board, &x.d);
        crate::outbox::add(&b, &c, json!({"op": "message", "text": body}), &txt, json!(q), &slot);
        comments_changed();
    });
    crate::compose::enter_sends(&area, send.clone());
    let a4 = area.clone();
    let pick: HtmlInputElement = el("input").a("type", "file").a("accept", "image/*").flag("hidden", true)
        .on("change", move |e| {
            let Some(f) = files_of(&prop(&e.target().map(wasm_bindgen::JsValue::from).unwrap_or_default(), "files")).into_iter().next() else { return };
            let a = a4.clone();
            spawn(async move {
                let x = st();
                let (b, c) = target(&x.board, &x.d);
                match upload(&b, &c, f.unchecked_ref::<Blob>()).await {
                    Ok(r) => {
                        let name = s(&r, "name");
                        crate::compose::insert(&a, &format!("![{name}](/api/b/{}/cards/{}/files/{})", enc(&b), enc(&c), enc(&name)));
                    }
                    Err(e) => toast(&tf("toast.fail", &[("err", &e.msg())])),
                }
            });
        })
        .e()
        .unchecked_into();
    let p2 = pick.clone();
    let bar = crate::compose::toolbar(&area, Rc::new(move || p2.click()));
    let quote_el = x.quote.as_ref().map(|(by, qt)| {
        el("div.quote").c(el("blockquote").c(el("b").c(by)).c(format!(": {qt}")))
            .c(el("button.ib").a("aria-label", t("drawer.unquote")).a("title", t("drawer.unquote")).on("click", |_| {
                upd(|s| s.quote = None);
                render();
            }).c(crate::dom::icon("x")))
    });
    let toggle = x.low.then(|| fold("fold-talk", "card-talk", t("ask.title"), x.talk, |s| s.talk = !s.talk).on("click", |_| {
        if let Some(a) = by_id("compose").filter(|_| st().talk) {
            focus(&a);
        }
    }));
    el("div.compose").cls(if x.low { "low" } else { "" }).c(toggle).c(el("div").a("id", "card-talk").flag("hidden", !x.talk)
        .c(quote_el).c(bar).c(Element::from(area)).c(Element::from(pick)).c(el("div.acts").c(el("button.btn").on("click", move |_| send()).c(t("ask.send")))))
}

/// Returns the ids of the people `mentionable` offers, the list `ui::is_person` checks an author against.
pub(super) fn people() -> Vec<String> {
    mentionable().into_iter().filter(|w| w.kind == "user").map(|w| w.id).collect()
}

/// Returns the handles of the members of the space, as AnyBoard Cloud sent them (see `/api/config`); empty outside it.
fn members() -> Vec<String> {
    crate::with(|s| s.people.clone())
}

/// Returns who and what a message can mention: the people (`user:<name>`, and the handles of the space's members behind AnyBoard Cloud) and agents that wrote on the open card or hold, or are named on, a card of the board shown, and the boards of the home that are not archived.
pub(super) fn mentionable() -> Vec<crate::compose::Who> {
    use crate::compose::Who;
    let x = st();
    let mut names: Vec<String> = Vec::new();
    for m in arr(&x.d, "messages") {
        names.push(s(m, "by"));
        names.extend(arr(m, "replies").iter().map(|r| s(r, "by")));
    }
    names.extend(arr(&x.d, "events").iter().map(|e| s(e, "by")));
    if let Some(b) = crate::data() {
        for c in arr(&b, "cards") {
            names.push(s(c, "assignee"));
            names.extend(crate::crew::agents(c).iter().map(|a| s(a, "agent")));
        }
    }
    let mut members = members();
    let replies = arr(&x.d, "messages").iter().flat_map(|m| arr(m, "replies"));
    members.extend(arr(&x.d, "messages").iter().chain(arr(&x.d, "events")).chain(replies).filter(|v| crate::ui::is_self(v)).map(|v| s(v, "by")));
    let mut out: Vec<Who> = Vec::new();
    for n in names {
        let (kind, id) = match n.strip_prefix("user:") {
            Some(p) => ("user", p.to_string()),
            None if members.contains(&n) => ("user", n.clone()),
            None if is_me(&n) || ["", "agent", "sync"].contains(&n.as_str()) => continue,
            None => ("agent", n.strip_prefix("agent:").unwrap_or(&n).to_string()),
        };
        if !id.is_empty() && !out.iter().any(|w| w.kind == kind && w.id == id) {
            out.push(Who { kind, label: id.clone(), id });
        }
    }
    for m in members {
        if !out.iter().any(|w| w.kind == "user" && w.id == m) {
            out.push(Who { kind: "user", label: m.clone(), id: m });
        }
    }
    for r in crate::rows() {
        if s(&r, "kind") != "user" && !has(&r, "archived") && !has(&r, "error") {
            let label = if has(&r, "title") { s(&r, "title") } else { s(&r, "id") };
            out.push(Who { kind: "board", id: s(&r, "id"), label });
        }
    }
    out
}

/// Returns the answer box of a request: what holds meanwhile and a button per option of the question (see `mine::choices`), a text area that also takes pasted or dropped files, a file picker, "Not now" and "Send answer"; files upload first and the answer lists their names (an answer with neither text nor files only shows a notice). The text is kept as a draft until the server takes it, so one that did not go comes back to the box.
pub(super) fn answer_box(req: Value) -> El {
    let files: Rc<RefCell<Vec<File>>> = Rc::default();
    let names = el("span.files-in").e();
    let add_files: Rc<dyn Fn(Vec<File>)> = {
        let (files, names) = (files.clone(), names.clone());
        Rc::new(move |fl: Vec<File>| {
            files.borrow_mut().extend(fl);
            let list: Vec<String> = files.borrow().iter().map(|f| if f.name().is_empty() { t("reply.pasted") } else { f.name() }).collect();
            names.set_text_content(Some(&if list.is_empty() { String::new() } else { tf("reply.attached", &[("names", &list.join(", "))]) }));
        })
    };
    let af = add_files.clone();
    let area: HtmlTextAreaElement = el("textarea#answer").a("aria-label", t("req.placeholder")).a("placeholder", tf("drawer.answer_hint", &[("agent", &who(&s(&req, "by")))]))
        .on("paste", move |e| {
            let fl = files_of(&prop(&prop(&e, "clipboardData"), "files"));
            if !fl.is_empty() {
                e.prevent_default();
                af(fl);
            }
        })
        .e()
        .unchecked_into();
    let slot = draft_key(&st().board, &st().d, &format!("answer/{}", s(&req, "n")));
    area.set_value(&crate::mine::draft(&slot).unwrap_or_default());
    {
        let slot = slot.clone();
        listen(&area, "input", false, move |e| crate::mine::keep_draft(&slot, Some(target_value(&e))));
    }
    let af2 = add_files.clone();
    let pick: HtmlInputElement = el("input").a("type", "file").flag("multiple", true).flag("hidden", true)
        .on("change", move |e| af2(files_of(&prop(&e.target().map(wasm_bindgen::JsValue::from).unwrap_or_default(), "files"))))
        .e()
        .unchecked_into();
    let (a2, f2, rq) = (area.clone(), files.clone(), req.clone());
    let send = move |_| {
        let (txt, fl, rq, slot) = (a2.value().trim().to_string(), f2.borrow().clone(), rq.clone(), slot.clone());
        if txt.is_empty() && fl.is_empty() {
            return toast(&t("req.empty"));
        }
        spawn(async move {
            let x = st();
            let (b, c) = target(&x.board, &x.d);
            let mut up = Vec::new();
            for f in &fl {
                match upload(&b, &c, f.unchecked_ref::<Blob>()).await {
                    Ok(r) => up.push(s(&r, "name")),
                    Err(e) => return toast(&tf("toast.fail", &[("err", &e.msg())])),
                }
            }
            let mut body = txt;
            if !up.is_empty() {
                let sep = if body.is_empty() { "" } else { "\n\n" };
                body = format!("{body}{sep}{}", tf("reply.files", &[("names", &up.join(", "))]));
            }
            crate::mine::keep_draft(&slot, Some(body.clone()));
            if write(vec![json!({"op": "reply", "n": field(&rq, "n"), "text": body})]).await {
                crate::mine::keep_draft(&slot, None);
                toast(&t("toast.answered"));
            }
        });
    };
    let p2 = pick.clone();
    let rn = s(&req, "n");
    let boxed = el("div.qa").data("n", &rn).e();
    let (b1, b2, b3, af3) = (boxed.clone(), boxed.clone(), boxed.clone(), add_files);
    listen(&boxed, "dragover", false, move |e| {
        e.prevent_default();
        let _ = b1.class_list().add_1("drop");
    });
    listen(&boxed, "dragleave", false, move |_| {
        let _ = b2.class_list().remove_1("drop");
    });
    listen(&boxed, "drop", false, move |e| {
        e.prevent_default();
        let _ = b3.class_list().remove_1("drop");
        if let Some(dt) = e.dyn_ref::<DragEvent>().and_then(|d| d.data_transfer()) {
            af3(files_of(&dt.files().map(wasm_bindgen::JsValue::from).unwrap_or_default()));
        }
    });
    let acts = el("div.acts").c(names).c(Element::from(pick))
        .c(el("button.btn.g").on("click", move |_| p2.click()).c(crate::dom::icon("clip")).c(t("files.pick_short")))
        .c(el("button.btn.g").on("click", move |_| {
            let x = st();
            let (b, c) = target(&x.board, &x.d);
            session_set(&format!("notnow:{b}:{c}:{rn}"), "1");
            render();
        }).c(t("req.not_now")))
        .c(el("button.btn#send-answer").on("click", send).c(t("req.send")));
    let rq = req.clone();
    let picks = crate::mine::choices(&req, Rc::new(move |text| {
        let op = json!({"op": "reply", "n": field(&rq, "n"), "text": text});
        spawn(async move {
            if write(vec![op]).await {
                toast(&t("toast.answered"));
            }
        });
    }), None);
    crate::dom::add(&boxed, Kid::List(vec![picks.into(), Element::from(area).into(), acts.into()]));
    El(boxed)
}
