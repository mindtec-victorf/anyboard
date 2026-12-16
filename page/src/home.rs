use crate::api::{create_board, get, set_group};
use crate::dom::{el, enc, icon, key, modal, spawn, window, El, Kid};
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

/// Renders the home: a greeting with what waits for the person and how many agents work (just the greeting, then the first-run panel, while there is no active board), the For you tile first with the My deadlines tile beside it (see `deadlines::tile`, left out on first run), then the boards grouped by their first repository folder (named by its last folder name, or by the whole path when two groups share that name; "Other" without one), rollouts in their own group, and archived boards behind "Show archived (n)"; a "New board" tile ends the last group that is not the rollouts (see `templates::new_board`). Each tile shows its background, title, counts and badges (agents working, for you, read only); a right click on a regular board's tile asks for its home group.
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
    let first = !boards.iter().any(|r| s(r, "kind") == "board" && !has(r, "archived"));
    let greet = t(if hour < 12 { "home.morning" } else if hour < 18 { "home.afternoon" } else { "home.evening" });
    let cards_of = |r: Option<&Value>| r.and_then(|r| n(r, "cards")).unwrap_or(0.0) as i64;
    let summary = if first { " ".to_string() } else { tf("home.summary", &[("waiting", &cards_of(user)), ("agents", &working), ("boards", &busy)]) };
    let names: Vec<String> = keys.iter().filter(|k| **k != rollouts && **k != other).cloned().collect();
    let fy = json!({"id": "user", "kind": "user", "title": t("home.for_you"), "cards": cards_of(user), "requests_open": user.and_then(|u| n(u, "requests_open")).unwrap_or(0.0)});
    let mut parts: Vec<Kid> = vec![
        el("div.hero").c(el("h2").c(greet)).c(el("p").c(summary)).into(),
        first.then(|| welcome(o.open.clone())).into(),
        el("div.tiles").c(tile(&fy, d, &o, None)).c((!first).then(crate::deadlines::tile)).into(),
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

/// Renders the first-run panel shown while there is no active board: how to connect an agent (the Claude Code plugin commands and this server's MCP address, each with a copy button), a form that creates a board from its title and opens it, and the sentence to ask an agent instead.
fn welcome(open: Rc<dyn Fn(Value)>) -> El {
    let line = |label: String, txt: String| {
        let tx = txt.clone();
        el("div.wl-line").c(el("small").c(label)).c(el("code").c(&txt)).c(el("button.wl-copy").a("type", "button").on("click", move |_| {
            crate::dom::copy(&tx);
            toast(&t("welcome.copied"));
        }).c(t("welcome.copy")))
    };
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
    }).c(web_sys::Element::from(input)).c(el("button.btn").a("type", "submit").c(t("welcome.create")));
    let origin = window().location().origin().unwrap_or_default();
    el("section.welcome").a("aria-label", t("welcome.title"))
        .c(el("h3").c(t("welcome.title"))).c(el("p").c(t("welcome.intro")))
        .c(el("h4").c("1 · ").c(t("welcome.connect")))
        .c(line("Claude Code".into(), "/plugin marketplace add mindtec-victorf/anyboard".into()))
        .c(line(String::new(), "/plugin install devboard@devboard".into()))
        .c(line(t("welcome.mcp"), format!("{origin}/mcp")))
        .c(el("h4").c("2 · ").c(t("welcome.create_title"))).c(form)
        .c(el("p.wl-hint").c(t("welcome.ask")))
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
