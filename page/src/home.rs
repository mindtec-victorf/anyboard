use crate::api::{create_board, get, set_group};
use crate::dom::{el, enc, icon, key, modal, set_timeout, spawn, window, El, Kid};
use crate::i18n::{t, tf};
use crate::picker::background_css;
use crate::ui::{ago, toast};
use crate::val::{get as field, has, n, s};
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;
use wasm_bindgen::JsCast;
use web_sys::{HtmlInputElement, MouseEvent};

pub struct HomeData {
    pub rows: Vec<Value>,
    pub claims: HashMap<String, usize>,
    pub bgs: HashMap<String, Value>,
}

/// Loads the home rows (`/api/boards`) and, for each regular board, its active claims (to count the agents working) and its background.
pub async fn load_home() -> Result<HomeData, crate::api::ApiErr> {
    let rows = get("/api/boards").await?.as_array().cloned().unwrap_or_default();
    let mut claims = HashMap::new();
    let mut bgs = HashMap::new();
    let boards: Vec<String> = rows.iter().filter(|r| s(r, "kind") == "board" && !has(r, "archived") && !has(r, "error")).map(|r| s(r, "id")).collect();
    let jobs = boards.iter().map(|id| async move {
        let cl = get(&format!("/api/b/{}/claims", enc(id))).await;
        let b = get(&format!("/api/b/{}", enc(id))).await;
        let agents: BTreeSet<String> = cl.ok().and_then(|v| v.as_array().cloned()).unwrap_or_default().iter().map(|c| s(c, "agent")).collect();
        (id.clone(), agents.len(), b.ok().map(|b| field(field(&b, "board"), "background").clone()).unwrap_or(Value::Null))
    });
    for (id, count, bg) in join_all(jobs.collect()).await {
        claims.insert(id.clone(), count);
        bgs.insert(id, bg);
    }
    Ok(HomeData { rows, claims, bgs })
}

/// Runs futures at once and returns their outputs in order.
pub async fn join_all<F: std::future::Future>(fs: Vec<F>) -> Vec<F::Output> {
    use std::task::{Context, Poll};
    let mut fs: Vec<std::pin::Pin<Box<F>>> = fs.into_iter().map(Box::pin).collect();
    let mut out: Vec<Option<F::Output>> = fs.iter().map(|_| None).collect();
    std::future::poll_fn(move |cx: &mut Context<'_>| {
        let mut pending = false;
        for (i, f) in fs.iter_mut().enumerate() {
            if out[i].is_none() {
                match f.as_mut().poll(cx) {
                    Poll::Ready(v) => out[i] = Some(v),
                    Poll::Pending => pending = true,
                }
            }
        }
        if pending { Poll::Pending } else { Poll::Ready(out.iter_mut().map(|o| o.take().expect("ready")).collect()) }
    })
    .await
}

pub struct HomeOpts {
    pub show_archived: bool,
    pub toggle_archived: Rc<dyn Fn()>,
    pub open: Rc<dyn Fn(Value)>,
    pub changed: Rc<dyn Fn()>,
}

/// Returns the last folder name of a group path, or the whole path when it has none.
fn last(g: &str) -> &str {
    g.split(['\\', '/']).rfind(|x| !x.is_empty()).unwrap_or(g)
}

/// Renders the home: a greeting ("Good afternoon, Ana" behind AnyBoard Cloud, with the person's first name; see `share::first_name`) with what waits for the person and how many agents work (while there is no active board, the greeting, "Your space is ready." and the empty state of `welcome`, without the For you and My deadlines tiles), the For you tile first with the My deadlines tile beside it (see `deadlines::tile`), then the boards grouped by their first repository folder (named by its last folder name, or by the whole path when two groups share that name; "Other" without one), rollouts in their own group, and archived boards behind "Show archived (n)"; a "New board" tile ends the last group that is not the rollouts (see `templates::new_board`). Each tile shows its background, title, counts and badges (agents working, for you, read only); a right click on a regular board's tile asks for its home group.
pub fn render_home(d: &HomeData, o: HomeOpts) -> web_sys::Element {
    let user = d.rows.iter().find(|r| s(r, "kind") == "user");
    let boards: Vec<&Value> = d.rows.iter().filter(|r| s(r, "kind") != "user").collect();
    let visible: Vec<&Value> = boards.iter().copied().filter(|r| o.show_archived || !has(r, "archived")).collect();
    let working: usize = d.claims.values().sum();
    let busy = d.claims.values().filter(|c| **c > 0).count();
    let hour = js_sys::Date::new_0().get_hours();
    let (rollouts, other) = (t("home.rollouts"), t("home.other"));
    let mut groups: Vec<(String, Vec<&Value>)> = Vec::new();
    for r in &visible {
        let g = if s(r, "kind") == "rollout" { rollouts.clone() } else if has(r, "group_label") { s(r, "group_label") } else { other.clone() };
        match groups.iter_mut().find(|(k, _)| *k == g) {
            Some((_, v)) => v.push(r),
            None => groups.push((g, vec![r])),
        }
    }
    groups.sort_by(|(a, _), (b, _)| {
        (*a == rollouts).cmp(&(*b == rollouts)).then((*a == other).cmp(&(*b == other))).then_with(|| {
            let c = js_sys::JsString::from(a.as_str()).locale_compare(b, &js_sys::Array::new(), &js_sys::Object::new());
            c.cmp(&0)
        })
    });
    let keys: Vec<String> = groups.iter().map(|(k, _)| k.clone()).collect();
    let name = |g: &str| if keys.iter().filter(|k| last(k) == last(g)).count() > 1 { g.to_string() } else { last(g).to_string() };
    let archived = boards.iter().filter(|r| has(r, "archived")).count();
    let first = !has_board(&d.rows);
    let greet = t(if hour < 12 { "home.morning" } else if hour < 18 { "home.afternoon" } else { "home.evening" });
    let greet = crate::share::first_name().map_or(greet.clone(), |f| format!("{greet}, {f}"));
    let cards_of = |r: Option<&Value>| r.and_then(|r| n(r, "cards")).unwrap_or(0.0) as i64;
    let summary = if first { t("home.ready") } else { tf("home.summary", &[("waiting", &cards_of(user)), ("agents", &working), ("boards", &busy)]) };
    let names: Vec<String> = keys.iter().filter(|k| **k != rollouts && **k != other).cloned().collect();
    let fy = json!({"id": "user", "kind": "user", "title": t("home.for_you"), "cards": cards_of(user), "requests_open": user.and_then(|u| n(u, "requests_open")).unwrap_or(0.0)});
    let mut parts: Vec<Kid> = vec![
        el("div.hero").c(el("h2").c(greet)).c(el("p").c(summary)).into(),
        first.then(|| welcome(o.open.clone())).into(),
        (!first).then(|| el("div.tiles").c(crate::today::tile()).c(tile(&fy, d, &o, None)).c(crate::deadlines::tile())).into(),
    ];
    let last = groups.iter().rposition(|(g, _)| *g != rollouts);
    for (i, (g, rows)) in groups.iter().enumerate() {
        parts.push(el("div.grp").a("title", g).c(name(g)).into());
        let names = Rc::new(names.clone());
        let nb = (Some(i) == last).then(|| el("button.tile.nb").a("aria-haspopup", "dialog").on("click", |_| crate::templates::new_board()).c(el("span").c(icon("plus")).c(t("btpl.new_board"))));
        parts.push(el("div.tiles").c(rows.iter().map(|r| tile(r, d, &o, Some(names.clone()))).collect::<Vec<_>>()).c(nb).into());
    }
    if archived > 0 {
        let f = o.toggle_archived.clone();
        let label = if o.show_archived { t("home.hide_archived") } else { tf("home.show_archived", &[("n", &archived)]) };
        parts.push(el("button.showarch").on("click", move |_| f()).c(label).into());
    }
    el("section.home#home").c(parts).e()
}

/// Returns a board id made from a title: accents dropped, lowercase, every run of other characters turned into `-`, at most 40 characters; `board` when nothing is left.
pub fn slug(title: &str) -> String {
    let nfd: String = js_sys::JsString::from(title).normalize("NFD").into();
    slug_of_nfd(&nfd)
}

/// Builds the id of `slug` from a title already in Unicode NFD form.
fn slug_of_nfd(nfd: &str) -> String {
    let base: String = nfd.chars().filter(|c| !('\u{300}'..='\u{36f}').contains(c)).collect::<String>().to_lowercase();
    let mut s = String::new();
    for ch in base.chars() {
        if ch.is_ascii_lowercase() || ch.is_ascii_digit() {
            s.push(ch);
        } else if !s.ends_with('-') {
            s.push('-');
        }
    }
    let s: String = s.trim_matches('-').chars().take(40).collect();
    let s = s.trim_end_matches('-').to_string();
    if s.is_empty() { "board".into() } else { s }
}

/// Returns whether the home rows hold an active board: a regular board that is not archived.
fn has_board(rows: &[Value]) -> bool {
    rows.iter().any(|r| s(r, "kind") == "board" && !has(r, "archived"))
}

/// Renders the empty state shown while there is no active board, the same as AnyBoard Cloud's: a card titled "Your boards will show up here" with what Claude Code does once connected, Connect Claude Code (it opens `connect`) and Create a board, which swaps the two buttons for a form that creates a board from its title and opens it; behind AnyBoard Cloud, a line saying the boards of the desktop app arrive when it syncs; and the picture of a board on the right.
fn welcome(open: Rc<dyn Fn(Value)>) -> El {
    let input: HtmlInputElement = el("input").a("name", "title").a("placeholder", t("welcome.board_ph")).a("aria-label", t("welcome.board_label")).a("autocomplete", "off").e().unchecked_into();
    let i2 = input.clone();
    let form = el("form.wl-form").on("submit", move |e| {
        e.prevent_default();
        let title = i2.value().trim().to_string();
        if title.is_empty() {
            let _ = i2.focus();
            return;
        }
        let open = open.clone();
        spawn(async move {
            let id = slug(&title);
            match create_board(&id, &title, None).await {
                Ok(_) => open(json!({"id": id, "kind": "board"})),
                Err(err) => toast(&if s(&err.body, "error").is_empty() { t("welcome.failed") } else { s(&err.body, "error") }),
            }
        });
    }).c(web_sys::Element::from(input.clone())).c(el("button.btn").a("type", "submit").c(t("welcome.create")));
    let card = el("section.welcome").a("aria-label", t("welcome.label")).e();
    let c2 = card.clone();
    let acts = el("div.wl-acts")
        .c(el("button.btn").a("type", "button").a("aria-haspopup", "dialog").data("connect", "").on("click", |_| spawn(connect())).c(icon("link")).c(t("welcome.connect_cc")))
        .c(el("button.btn.g").a("type", "button").data("create", "").on("click", move |_| {
            let _ = c2.class_list().add_1("creating");
            let _ = input.focus();
        }).c(icon("plus")).c(t("welcome.new")));
    let mini = el("div.wl-mini").a("aria-hidden", "true")
        .c(el("div").c(el("i")).c(el("b")).c(el("b")))
        .c(el("div").c(el("i")).c(el("b.ag").c(el("em").c("claude"))))
        .c(el("div").c(el("i")).c(el("b")))
        .c(el("div").c(el("i")).c(el("b")).c(el("b")));
    let text = el("div").c(el("h3").c(t("welcome.head"))).c(el("p").c(t("welcome.body"))).c(acts).c(form)
        .c(crate::behind().then(|| el("p.wl-later").c(icon("sync")).c(t("welcome.later"))));
    El(card).c(text).c(mini)
}

/// Opens the Connect Claude Code dialog: three numbered steps (copy the message that points Claude Code to this page's `<origin>/setup`, with Copy, which puts it on the clipboard and then reads Copied; paste it in Claude Code; open a new conversation, and behind AnyBoard Cloud authorize the AnyBoard there) and a line that waits for Claude Code; at its foot, "Other agent?" with a key (behind AnyBoard Cloud, a link to the Cloud's Agents and keys) or this server's MCP address (`<origin>/mcp`, which a click copies), and Close. While it is open it reads `/api/boards` every 3 seconds (a read that fails counts as no board); when an active board appears (see `has_board`), the steps show checked, the line says Claude Code connected and Close becomes Done. Close, Done, Escape or a click outside closes it.
async fn connect() {
    let origin = window().location().origin().unwrap_or_default();
    let msg = tf("welcome.message", &[("url", &format!("{origin}/setup"))]);
    let behind = crate::behind();
    modal(|close| {
        let m2 = msg.clone();
        let copied = el("span").c(t("welcome.copy")).e();
        let cp = copied.clone();
        let step = |title: String, body: El| el("li").c(el("div").c(el("b").c(title)).c(body));
        let (s3, b3) = if behind { ("welcome.step3", "welcome.step3_body") } else { ("welcome.step3_local", "welcome.step3_local_body") };
        let steps = el("ol.cc-steps")
            .c(step(t("welcome.step1"), el("div.cc-msg").c(el("q").c(&msg)).c(el("button.btn").a("type", "button").on("click", move |_| {
                crate::dom::copy(&m2);
                cp.set_text_content(Some(&t("welcome.copied")));
            }).c(icon("copy")).c(copied))))
            .c(step(t("welcome.step2"), el("p").c(t("welcome.step2_body"))))
            .c(step(t(s3), el("p").c(t(b3))));
        let wait = el("div.cc-wait").a("role", "status").c(el("i")).c(el("span").c(t("welcome.waiting")));
        let other = if behind {
            el("a.l").a("href", "/cloud/#/agentes").c(t("welcome.other_key"))
        } else {
            let mcp = format!("{origin}/mcp");
            el("button.l").a("type", "button").on("click", move |_| {
                crate::dom::copy(&mcp);
                toast(&t("welcome.copied"));
            }).c(tf("welcome.other_mcp", &[("url", &format!("{origin}/mcp"))]))
        };
        let (c1, c2) = (close.clone(), close);
        let done = el("button.btn.g").a("type", "button").on("click", move |_| c1(Value::Null)).c(t("ui.close")).e();
        let dlg = el("div.dialog.cc").a("role", "dialog").a("aria-modal", "true").a("aria-label", t("welcome.connect_cc"))
            .c(el("div.hd").c(el("h3").c(t("welcome.connect_cc"))).c(el("button.ib").a("type", "button").a("aria-label", t("ui.close")).on("click", move |_| c2(Value::Null)).c(icon("x"))))
            .c(steps).c(wait).c(el("div.acts").c(other).c(done.clone())).e();
        watch(dlg.clone(), done);
        dlg
    })
    .await;
}

/// Reads `/api/boards` 3 seconds from now, and again every 3 seconds while `dlg` stays on the page and no active board has appeared; once one appears, marks the steps of `dlg` done, turns its waiting line into the connected one and `done` into Done.
fn watch(dlg: web_sys::Element, done: web_sys::Element) {
    set_timeout(3000, move || {
        if !dlg.is_connected() {
            return;
        }
        spawn(async move {
            let rows = get("/api/boards").await.ok().and_then(|v| v.as_array().cloned()).unwrap_or_default();
            if !dlg.is_connected() {
                return;
            }
            if !has_board(&rows) {
                return watch(dlg, done);
            }
            if let Ok(li) = dlg.query_selector_all(".cc-steps > li") {
                for i in 0..li.length() {
                    if let Some(e) = li.item(i).and_then(|n| n.dyn_into::<web_sys::Element>().ok()) {
                        let _ = e.class_list().add_1("done");
                    }
                }
            }
            if let Ok(Some(w)) = dlg.query_selector(".cc-wait") {
                let _ = w.class_list().add_1("ok");
                if let Some(sp) = w.last_element_child() {
                    sp.set_text_content(Some(&t("welcome.connected")));
                }
            }
            done.set_text_content(Some(&t("welcome.done")));
        });
    });
}

/// Asks for the home group of a board in a dialog (a name field suggesting the groups in use, Save, Automatic to group it by its repository folder again, Cancel) and saves the answer; `changed` runs after a save.
async fn regroup(r: Value, names: Rc<Vec<String>>, changed: Rc<dyn Fn()>) {
    let label = if has(&r, "title") { s(&r, "title") } else { s(&r, "id") };
    let v = modal(|close| {
        let input: HtmlInputElement = el("input").a("value", s(&r, "group_label")).a("list", "grp-names").a("aria-label", t("group.name")).a("autocomplete", "off").e().unchecked_into();
        let (c0, i0) = (close.clone(), input.clone());
        crate::dom::listen(&input, "keydown", false, move |e| {
            if key(&e) == "Enter" {
                c0(Value::String(i0.value().trim().to_string()));
            }
        });
        let (c1, c2, c3, i3) = (close.clone(), close.clone(), close, input.clone());
        let title = tf("group.title", &[("board", &label)]);
        el("div.dialog.group").a("role", "dialog").a("aria-modal", "true").a("aria-label", &title)
            .c(el("h3").c(&title)).c(el("p.muted").c(t("group.body"))).c(web_sys::Element::from(input))
            .c(el("datalist#grp-names").c(names.iter().map(|n| el("option").a("value", n)).collect::<Vec<_>>()))
            .c(el("div.acts")
                .c(el("button.btn.g").a("type", "button").on("click", move |_| c1(Value::Null)).c(t("ui.cancel")))
                .c(el("button.btn.g").a("type", "button").on("click", move |_| c2(Value::String(String::new()))).c(t("group.auto")))
                .c(el("button.btn").a("type", "button").on("click", move |_| c3(Value::String(i3.value().trim().to_string()))).c(t("ui.save"))))
            .e()
    })
    .await;
    let Value::String(g) = v else { return };
    match set_group(&s(&r, "id"), Some(g.as_str()).filter(|x| !x.is_empty())).await {
        Ok(_) => changed(),
        Err(e) => toast(&if s(&e.body, "error").is_empty() { e.status.to_string() } else { s(&e.body, "error") }),
    }
}

/// Renders one board tile; `names` (the groups in use) is given for regular boards, whose tile asks for its home group on a right click.
fn tile(r: &Value, d: &HomeData, o: &HomeOpts, names: Option<Rc<Vec<String>>>) -> El {
    let fy = s(r, "kind") == "user";
    let id = s(r, "id");
    let count = |k: &str| n(r, k).unwrap_or(0.0) as i64;
    let claims = d.claims.get(&id).copied().unwrap_or(0);
    let tag = if fy {
        (count("cards") > 0).then(|| tf("home.waiting", &[("n", &count("cards"))]))
    } else if s(r, "kind") == "rollout" {
        Some(t("home.read_only"))
    } else if claims > 0 {
        Some(tf("home.agents", &[("n", &claims)]))
    } else if count("requests_open") > 0 {
        Some(tf("home.for_you_n", &[("n", &count("requests_open"))]))
    } else {
        None
    };
    let sub = if fy {
        t("home.fy_sub")
    } else {
        let mut v = vec![tf("home.n_cards", &[("n", &count("cards"))])];
        let doing = n(field(r, "counts"), "doing").unwrap_or(0.0) as i64;
        if doing > 0 {
            v.push(tf("home.doing", &[("n", &doing)]));
        }
        if has(r, "updated") {
            v.push(tf("home.updated", &[("when", &ago(&s(r, "updated")))]));
        }
        v.join(" · ")
    };
    let classes = [if fy { "fy" } else { "" }, if has(r, "archived") { "arch" } else { "" }].join(" ");
    let (open, row) = (o.open.clone(), r.clone());
    let mut b = el("button.tile").cls(classes).data("board", &id).on("click", move |_| open(row.clone()));
    if !fy {
        b = b.style(format!("background-image:{}", background_css(d.bgs.get(&id).unwrap_or(&Value::Null), &id, Some(600))));
    }
    if let Some(names) = names.filter(|_| s(r, "kind") == "board") {
        let (row, changed) = (r.clone(), o.changed.clone());
        b = b.on("contextmenu", move |e| {
            e.prevent_default();
            let _ = e.dyn_ref::<MouseEvent>();
            spawn(regroup(row.clone(), names.clone(), changed.clone()));
        });
    }
    let title = if has(r, "title") { s(r, "title") } else { id.clone() };
    b.c(tag.map(|x| el("span.tag").c(x))).c(el("div.in").c(el("b").c(title)).c(el("small").c(sub)))
}

#[cfg(test)]
mod tests {
    #[test]
    fn slugs_keep_letters_digits_and_dashes() {
        assert_eq!(super::slug_of_nfd("Ac\u{301}me Checkout · v2!"), "acme-checkout-v2");
        assert_eq!(super::slug_of_nfd("???"), "board");
        assert_eq!(super::slug_of_nfd(&"a".repeat(39).to_string().chars().chain(" b".chars()).collect::<String>()), "a".repeat(39));
    }
}
