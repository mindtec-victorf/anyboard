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

/// Returns the conversation items of the open card in time order, each with its time in milliseconds: one per message (with its answers) and one per history event other than the card's creation, the messages, answers and reactions themselves; the flag says whether it is a message.
pub(super) fn timeline(d: &Value) -> Vec<(f64, bool, Value)> {
    let at = |v: &Value| {
        let t = parse_date(&s(v, "ts"));
        if t.is_nan() { 0.0 } else { t }
    };
    let mut out: Vec<(f64, bool, Value)> = arr(d, "messages").iter().map(|m| (at(m), true, m.clone())).collect();
    for e in arr(d, "events") {
        if !["create", "message", "reply", "react"].contains(&s(e, "kind").as_str()) {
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

/// Renders the Conversation tab, which opens at the top: the open question to the person with its answer box, if any, then the description as the first post, then messages and history in time order with a line per day (the newest 40 items, "Show N earlier" for the rest), a "Jump to the end" pill with the count of items new since the card was opened while the end is out of view (sitting above the message box, never over it), and the message box with the quoted text, if any.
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
    let first = req.as_ref().map(|r| bubble(r, Some(r), &x));
    for (at, is_msg, v) in shown.iter().filter(|(_, is_msg, v)| !is_msg || req.as_ref().is_none_or(|r| s(r, "n") != s(v, "n"))) {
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

/// Returns the open request to the person, if any and not set aside with "Not now" in this browser session.
pub(super) fn open_request(x: &St) -> Option<Value> {
    let (b, c) = target(&x.board, &x.d);
    arr(&x.d, "messages").iter().find(|m| s(m, "to") == "user" && !has(m, "reply") && session_get(&format!("notnow:{b}:{c}:{}", s(m, "n"))).is_none()).cloned()
}

/// Returns a message: its writer's avatar and a bubble with the time, the "back to the session" button when an agent session wrote it (see `session::back_button`), a mark when it asks the person something, its text as markdown and its reactions (see `reactions`), then its thread under the bubble (see `thread`). Reply, Quote and Delete show on hover; a right click opens the comment menu (see `comment_menu`) with Quote and Delete after its line. Reply opens the thread with a box at its end (on the open request `req`, the answer box that answers it), Delete asks first, then removes the message with its thread.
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
    let actions = vec![(t("drawer.reply_thread"), reply.clone()), (t("drawer.quote"), quote_it), (t("drawer.delete"), delete)];
    let tools = (!ro).then(|| {
        el("span.tools").c(actions.iter().zip(["button.rq", "button.q", "button.q.del"]).map(|((label, f), tag)| {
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
    let to_person = m.get("prev_assignee").is_some() || s(m, "to") == "user";
    let decided = (to_person && arr(m, "replies").iter().any(|r| is_me(&s(r, "by")))).then(|| {
        let (b, c) = target(&x.board, &x.d);
        crate::mine::decision_link(&b, &c, &mn)
    });
    let mut msg = el("div.msg").cls(classes).data("n", &mn).c(face(&by))
        .c(el("div.bub")
            .c(el("div.m").c(el("b").c(writer(m))).c(format!(" · {}", ago(&s(m, "ts")))).c(crate::session::back_button(m, &by)).c(asks.then(|| el("span.tag").c(t("drawer.asks_you")))).c(decided).c(tools))
            .c(render_md(&s(m, "text"), false))
            .c(reactions(m, &mn, false, ro, reply.clone())));
    let (mt, r2) = (s(m, "text"), reply.clone());
    msg = msg.on("contextmenu", move |e| {
        let more = actions[1..].iter().zip(["chat", "x"]).map(|((label, f), ic)| {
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

/// Asks whether to delete message `n` and, on yes, removes it with its thread.
pub(super) fn unsay(n: String) {
    spawn(async move {
        if confirm_dialog(&t("drawer.delete"), &t("drawer.delete_confirm"), &t("drawer.delete")).await {
            let num: Value = serde_json::from_str(&n).unwrap_or(Value::String(n.clone()));
            write(vec![json!({"op": "unsay", "n": num})]).await;
        }
    });
}

/// Returns the thread under message `m`, with `open_box` (a reply or answer box) at its end: every answer in order with its writer's avatar, time, "back to the session" button when an agent session wrote it, and markdown text. A thread of more than two answers with no box open starts folded as one line with the avatars of who answered, "N replies" and the time of the last one, and opens on click (it stays open while the card is open). Returns nothing when there are no answers and no box.
pub(super) fn thread(m: &Value, x: &St, open_box: Option<El>, reply: Rc<dyn Fn()>) -> Option<El> {
    let list: Vec<Value> = if has(m, "replies") { arr(m, "replies").to_vec() } else if has(m, "reply") { vec![field(m, "reply").clone()] } else { Vec::new() };
    if list.is_empty() && open_box.is_none() {
        return None;
    }
    let mn = s(m, "n");
    if list.len() > 2 && open_box.is_none() && !x.threads.contains(&mn) {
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
        el("div.rep").c(face(&by)).c(el("div").c(el("div.m").c(el("b").c(writer(r))).c(format!(" · {}", ago(&s(r, "ts")))).c(crate::session::back_button(r, &by))).c(render_md(&s(r, "text"), false)).c(reactions(r, &mn, true, ro, reply.clone())))
    }).collect::<Vec<_>>()).c(open_box))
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

/// Returns the reply box of message `m`: a text area that offers mentions (see `compose::wire_mentions`), Cancel and Reply; Reply adds the text to the message's thread (an empty text only shows a notice). The text typed is kept as a draft (see `mine::keep_draft`) until it is sent or Cancel.
pub(super) fn reply_box(m: &Value) -> El {
    let area: HtmlTextAreaElement = el("textarea#reply-box").a("aria-label", t("drawer.reply")).a("placeholder", tf("drawer.reply_hint", &[("who", &writer(m))])).e().unchecked_into();
    crate::compose::wire_mentions(&area, Rc::new(mentionable));
    let slot = format!("{}/{}/reply/{}", st().board, st().card, s(m, "n"));
    area.set_value(&crate::mine::draft(&slot).unwrap_or_default());
    {
        let slot = slot.clone();
        crate::dom::listen(&area, "input", false, move |e| crate::mine::keep_draft(&slot, Some(crate::dom::target_value(&e))));
    }
    let (a2, n, sent, dropped) = (area.clone(), s(m, "n"), slot.clone(), slot);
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
        spawn(async move {
            let num: Value = serde_json::from_str(&n).unwrap_or(Value::String(n.clone()));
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

/// Returns a history event as one short line: the writer's avatar, what changed, the "back to the session" button when an agent session wrote it (see `session::back_button`), and the time.
pub(super) fn line(e: &Value) -> El {
    let by = s(e, "by");
    el("div.ev").c(face(&by)).c(el("span").c(el("b").c(writer(e))).c(" ").c(describe(e))).c(crate::session::back_button(e, &by)).c(el("time").a("datetime", s(e, "ts")).a("title", s(e, "ts")).c(ago(&s(e, "ts"))))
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
    upd(|x| x.quote = Some((writer(m), cut)));
    render();
    if let Some(c) = by_id("compose") {
        let _ = c.focus();
    }
}

/// Returns the message box to the agents: the quote being answered (removable), the formatting bar (see `compose::toolbar`; its image button uploads a picture to the card and puts it in the text), a text area that offers mentions (see `compose::wire_mentions`) and Send; the message starts with the quote as a markdown quote (an empty text only shows a notice), and the box empties at once; what is typed stays in the box of its card, also after the card is closed (see `mine::draft`), and a message that could not be sent goes back to it.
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
        let slot = slot.clone();
        spawn(async move {
            let body = match &q {
                Some((by, qt)) => format!("> **{by}**: {qt}\n\n{txt}"),
                None => txt.clone(),
            };
            if write(vec![json!({"op": "message", "text": body})]).await {
                return toast(&t("toast.sent"));
            }
            let back = crate::mine::draft(&slot).map_or(txt.clone(), |now| format!("{txt}\n\n{now}"));
            crate::mine::keep_draft(&slot, Some(back.clone()));
            if shows(&slot, "msg") {
                upd(|s| s.quote = q);
                render();
                if let Some(a) = by_id("compose").and_then(|a| a.dyn_into::<HtmlTextAreaElement>().ok()) {
                    a.set_value(&back);
                }
            }
        });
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
    el("div.compose").c(quote_el).c(bar).c(Element::from(area)).c(Element::from(pick)).c(el("div.acts").c(el("button.btn").on("click", move |_| send()).c(t("ask.send"))))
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

/// Returns the answer box of a request: what holds meanwhile and a button per option of the question (see `mine::choices`), a text area that also takes pasted or dropped files, a file picker, "Not now" and "Send answer"; files upload first and the answer lists their names (an answer with neither text nor files only shows a notice).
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
    let af2 = add_files.clone();
    let pick: HtmlInputElement = el("input").a("type", "file").flag("multiple", true).flag("hidden", true)
        .on("change", move |e| af2(files_of(&prop(&e.target().map(wasm_bindgen::JsValue::from).unwrap_or_default(), "files"))))
        .e()
        .unchecked_into();
    let (a2, f2, rq) = (area.clone(), files.clone(), req.clone());
    let send = move |_| {
        let (txt, fl, rq) = (a2.value().trim().to_string(), f2.borrow().clone(), rq.clone());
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
            if write(vec![json!({"op": "reply", "n": field(&rq, "n"), "text": body})]).await {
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
