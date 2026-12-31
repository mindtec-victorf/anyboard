use crate::api::{create_board, get, set_group};
use crate::menu::{icon_act, Item};
use crate::dom::{el, enc, icon, key, modal, set_timeout, spawn, window, El, Kid};
use crate::i18n::{counted, t, tf};
use crate::picker::background_css;
use crate::ui::{ago, toast};
use crate::val::{get as field, has, n, s};
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;
use wasm_bindgen::JsCast;
use web_sys::{HtmlInputElement, MouseEvent};

#[derive(Clone)]
pub struct HomeData {
    pub rows: Vec<Value>,
    pub claims: HashMap<String, usize>,
    pub bgs: HashMap<String, Value>,
}

/// Returns the home of the board rows `rows` (the answer of `/api/boards`) with, for each regular board, how many agents work on it and its background: from the row when it has them (`agents`, `background`), else asked board by board (AnyBoard Cloud).
pub async fn load_home(rows: Vec<Value>) -> HomeData {
    let mut claims = HashMap::new();
    let mut bgs = HashMap::new();
    let live = rows.iter().filter(|r| s(r, "kind") == "board" && !has(r, "archived") && !has(r, "error"));
    let (known, asked): (Vec<&Value>, Vec<&Value>) = live.partition(|r| r.get("agents").is_some());
    for r in known {
        claims.insert(s(r, "id"), n(r, "agents").unwrap_or(0.0) as usize);
        bgs.insert(s(r, "id"), field(r, "background").clone());
    }
    let boards: Vec<String> = asked.into_iter().map(|r| s(r, "id")).collect();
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
    HomeData { rows, claims, bgs }
}

/// Runs two futures of any types at once and returns both outputs.
pub async fn both<A: std::future::Future, B: std::future::Future>(a: A, b: B) -> (A::Output, B::Output) {
    use std::task::Poll;
    let (mut a, mut b) = (Box::pin(a), Box::pin(b));
    let (mut x, mut y) = (None, None);
    std::future::poll_fn(move |cx| {
        if x.is_none() {
            if let Poll::Ready(v) = a.as_mut().poll(cx) {
                x = Some(v);
            }
        }
        if y.is_none() {
            if let Poll::Ready(v) = b.as_mut().poll(cx) {
                y = Some(v);
            }
        }
        match (x.take(), y.take()) {
            (Some(v), Some(w)) => Poll::Ready((v, w)),
            (v, w) => {
                (x, y) = (v, w);
                Poll::Pending
            }
        }
    })
    .await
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

/// Renders the home: a greeting ("Good afternoon, Ana" behind AnyBoard Cloud, with the person's first name and marked `data-cb`, so the Cloud's own script does not add it again; see `share::first_name`) with what waits for the person and how many agents work (see `summary`; while there is no active board, the greeting, "Your space is ready." and the empty state of `welcome`, without the Today tile), the Today tile (see `today::tile`), then the boards grouped by their first repository folder (named by its last folder name, or by the whole path when two groups share that name; "Other" without one), rollouts in their own group, and archived boards behind "Show archived (n)"; a "New board" tile ends the last group that is not the rollouts, for who may create one (see `share::creates` and `templates::new_board`). Each tile shows its background, title, counts and badges (agents working, for you, read only); a right click on a regular board's tile asks for its home group.
pub fn render_home(d: &HomeData, o: HomeOpts) -> web_sys::Element {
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
    let greet = match crate::share::first_name() {
        Some(f) => el("h2").data("cb", "1").c(format!("{greet}, {f}")),
        None => el("h2").c(greet),
    };
    let summary = if first { t("home.ready") } else { summary(crate::mine::waiting(), working, busy) };
    let names: Rc<Vec<(String, String)>> = Rc::new(keys.iter().filter(|k| **k != rollouts && **k != other).map(|k| (k.clone(), name(k))).collect());
    let mut parts: Vec<Kid> = vec![
        el("div.hero").c(greet).c(el("p").c(summary)).into(),
        first.then(|| welcome(o.open.clone())).into(),
        (!first).then(|| el("div.tiles").c(crate::today::tile())).into(),
    ];
    let last = groups.iter().rposition(|(g, _)| *g != rollouts);
    for (i, (g, rows)) in groups.iter().enumerate() {
        let folder = names.iter().find(|(k, _)| k == g).cloned();
        let add = |tag: &str| {
            let folder = folder.clone();
            el(tag).a("aria-haspopup", "dialog").on("click", move |_| crate::templates::new_board(folder.clone())).c(el("span").c(icon("plus")).c(t("btpl.new_board")))
        };
        let nb = (*g != rollouts && crate::share::creates()).then(|| add(if Some(i) == last { "button.tile.nb" } else { "button.tile.nb.hid" }));
        let tiles = el("div.tiles").c(rows.iter().map(|r| tile(r, d, &o, Some(names.clone()))).collect::<Vec<_>>()).c(nb);
        parts.push(el("div.fold").c(el("div.fh").c(el("div.grp").a("title", g).c(name(g)))).c(tiles).into());
    }
    if archived > 0 {
        let f = o.toggle_archived.clone();
        let label = if o.show_archived { t("home.hide_archived") } else { tf("home.show_archived", &[("n", &archived)]) };
        parts.push(el("button.showarch").on("click", move |_| f()).c(label).into());
    }
    el("section.home#home").c(parts).e()
}

/// Returns the line under the greeting: how many things wait for the person and, while agents work, how many on how many boards.
fn summary(waiting: usize, agents: usize, boards: usize) -> String {
    let mut parts = vec![if waiting == 0 { t("home.nothing") } else { counted("home.things", waiting) }];
    if agents > 0 {
        parts.push(format!("{} {}", counted("home.agents", agents), counted("home.in_boards", boards)));
    }
    parts.join(" · ")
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

/// Renders the empty state shown while there is no active board, the same as AnyBoard Cloud's: a card titled "Your boards will show up here" with what Claude Code does once connected, Connect Claude Code (it opens `connect`) and, for who may create one, Create a board, which swaps the two buttons for a form that creates a board from its title and opens it; behind AnyBoard Cloud, a line saying the boards of the desktop app arrive when it syncs; and the picture of a board on the right.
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
                Err(err) => toast(&tf("welcome.failed", &[("err", &err.msg())])),
            }
        });
    }).c(web_sys::Element::from(input.clone())).c(el("button.btn").a("type", "submit").c(t("welcome.create")));
    let card = el("section.welcome").a("aria-label", t("welcome.label")).e();
    let c2 = card.clone();
    let acts = el("div.wl-acts")
        .c(el("button.btn").a("type", "button").a("aria-haspopup", "dialog").data("connect", "").on("click", |_| spawn(connect())).c(icon("link")).c(t("welcome.connect_cc")))
        .c(crate::share::creates().then(|| el("button.btn.g").a("type", "button").data("create", "").on("click", move |_| {
            let _ = c2.class_list().add_1("creating");
            let _ = input.focus();
        }).c(icon("plus")).c(t("welcome.new"))));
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

/// Returns the menu that moves board `r` to another folder of the home: the folders in use `names` with the current one ticked, a new folder (see `new_folder`), or back to the folder of its project; `changed` runs after a save.
fn folder_menu(r: &Value, names: &[(String, String)], changed: &Rc<dyn Fn()>) -> Vec<Item> {
    let (id, now) = (s(r, "id"), s(r, "group_label"));
    let mut items = vec![Item::Head(t("group.title"))];
    for (key, shown) in names {
        let (id, key, changed, here) = (id.clone(), key.clone(), changed.clone(), *key == now);
        items.push(icon_act(if here { "check" } else { "archive" }, shown.clone(), move || {
            if !here {
                spawn(regroup(id.clone(), Some(key.clone()), changed.clone()));
            }
        }));
    }
    items.push(Item::Sep);
    let (id2, changed2) = (id.clone(), changed.clone());
    items.push(icon_act("plus", t("group.new"), move || spawn(new_folder(id2.clone(), changed2.clone()))));
    let changed = changed.clone();
    items.push(icon_act("back", t("group.auto"), move || spawn(regroup(id.clone(), None, changed.clone()))));
    items
}

/// Puts board `id` in the home folder `group` (shown there at once), or back in the folder of its project with None, then runs `changed`, which reads the home again; a failure shows the server's message.
async fn regroup(id: String, group: Option<String>, changed: Rc<dyn Fn()>) {
    if let Some(g) = &group {
        crate::foresee_row(&id, "group_label", json!(g));
    }
    match set_group(&id, group.as_deref()).await {
        Ok(_) => {}
        Err(e) => toast(&tf("toast.fail", &[("err", &e.msg())])),
    }
    changed();
}

/// Asks for the name of a new home folder in a dialog and puts board `id` in it (see `regroup`); an empty name or Cancel changes nothing.
async fn new_folder(id: String, changed: Rc<dyn Fn()>) {
    let v = modal(|close| {
        let input: HtmlInputElement = el("input").a("placeholder", t("group.name")).a("aria-label", t("group.name")).a("maxlength", "60").a("autocomplete", "off").e().unchecked_into();
        let (c0, i0) = (close.clone(), input.clone());
        crate::dom::listen(&input, "keydown", false, move |e| {
            if key(&e) == "Enter" {
                c0(Value::String(i0.value().trim().to_string()));
            }
        });
        let (c1, c2, i2) = (close.clone(), close, input.clone());
        el("div.dialog.group").a("role", "dialog").a("aria-modal", "true").a("aria-label", t("group.new"))
            .c(el("h3").c(t("group.new"))).c(web_sys::Element::from(input))
            .c(el("div.acts")
                .c(el("button.btn.g").a("type", "button").on("click", move |_| c1(Value::Null)).c(t("ui.cancel")))
                .c(el("button.btn").a("type", "button").on("click", move |_| c2(Value::String(i2.value().trim().to_string()))).c(t("group.move"))))
            .e()
    })
    .await;
    if let Some(name) = v.as_str().filter(|x| !x.is_empty()) {
        regroup(id, Some(name.to_string()), changed).await;
    }
}

/// Renders one board tile; `names` (the folders in use, as (stored name, shown name)) is given for regular boards, whose right click opens `folder_menu`.
fn tile(r: &Value, d: &HomeData, o: &HomeOpts, names: Option<Rc<Vec<(String, String)>>>) -> El {
    let id = s(r, "id");
    let count = |k: &str| n(r, k).unwrap_or(0.0) as i64;
    let claims = d.claims.get(&id).copied().unwrap_or(0);
    let tag = if s(r, "kind") == "rollout" {
        Some(t("home.read_only"))
    } else if claims > 0 {
        Some(counted("home.agents", claims as usize))
    } else if count("requests_open") > 0 {
        Some(tf("home.for_you_n", &[("n", &count("requests_open"))]))
    } else {
        None
    };
    let mut sub = vec![counted("home.n_cards", count("cards") as usize)];
    let doing = n(field(r, "counts"), "doing").unwrap_or(0.0) as i64;
    if doing > 0 {
        sub.push(tf("home.doing", &[("n", &doing)]));
    }
    if has(r, "updated") {
        sub.push(tf("home.updated", &[("when", &ago(&s(r, "updated")))]));
    }
    let (open, row) = (o.open.clone(), r.clone());
    let mut b = el("button.tile").cls(if has(r, "archived") { "arch" } else { "" }).data("board", &id).on("click", move |_| open(row.clone()));
    b = b.style(format!("background-image:{}", background_css(d.bgs.get(&id).unwrap_or(&Value::Null), &id, Some(600))));
    if let Some(names) = names.filter(|_| s(r, "kind") == "board") {
        let (row, changed) = (r.clone(), o.changed.clone());
        b = b.on("contextmenu", move |e| {
            e.prevent_default();
            let (x, y) = e.dyn_ref::<MouseEvent>().map(|m| (m.client_x(), m.client_y())).unwrap_or_default();
            crate::menu::open_at(x, y, folder_menu(&row, &names, &changed));
        });
    }
    let title = if has(r, "title") { s(r, "title") } else { id.clone() };
    b.c(tag.map(|x| el("span.tag").c(x))).c(el("div.in").c(el("b").c(title)).c(el("small").c(sub.join(" · "))))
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
