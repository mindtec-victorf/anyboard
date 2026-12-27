use crate::api;
use crate::dom::{by_id, el, focus, icon, local_get, local_set, modal, q, set_timeout, spawn, window, Close, El};
use crate::panel::{self, Head, Tab};
use crate::i18n::{t, tf};
use crate::menu::{self, Item};
use crate::ui::toast;
use crate::val::{arr, has, n, s};
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

thread_local! {
    static CLOUD: RefCell<Value> = const { RefCell::new(Value::Null) };
    static OPEN: RefCell<&'static str> = const { RefCell::new("") };
    static TIMER: RefCell<i32> = const { RefCell::new(0) };
    static TAB: RefCell<&'static str> = const { RefCell::new("cloud") };
    static CONSENT: RefCell<Option<web_sys::Window>> = const { RefCell::new(None) };
    static CFG: RefCell<Value> = const { RefCell::new(Value::Null) };
    static WAITING: Cell<bool> = const { Cell::new(false) };
    static CLOSER: RefCell<Option<Close>> = const { RefCell::new(None) };
}

/// Returns the last Cloud status read from `GET /api/cloud`.
fn status() -> Value {
    CLOUD.with(|c| c.borrow().clone())
}

/// Returns which dropdown of the indicator is open: `pop` or "" for none.
fn open_now() -> &'static str {
    OPEN.with(|o| *o.borrow())
}

/// Returns epoch seconds `at` as the local time `HH:MM`.
fn hhmm(at: f64) -> String {
    let d = js_sys::Date::new(&(at * 1000.0).into());
    format!("{:02}:{:02}", d.get_hours(), d.get_minutes())
}

/// Returns the sync state of status `c` for the indicator: None when not signed in or no board syncs, else (class `ok`, `ing`, `off` or `err`, events waiting on the synced boards, the last time one synced, 0 for never). `off` means the Cloud was not reached for any of them, `err` that some board fails (see `failing`). A status without `error` on its boards, from an older server, is `off` when the last round failed after the last sync.
pub fn state(c: &Value) -> Option<(&'static str, i64, f64)> {
    let on: Vec<Value> = arr(c, "boards").iter().filter(|b| has(b, "on")).cloned().collect();
    if !has(c, "signed") || on.is_empty() {
        return None;
    }
    let waiting: i64 = on.iter().map(|b| n(b, "pending").unwrap_or(0.0) as i64).sum();
    let last = on.iter().filter_map(|b| n(b, "at")).fold(0.0, f64::max);
    let bad = failing(c);
    let old = on.iter().all(|b| b.get("error").is_none());
    let cls = if !bad.is_empty() && (bad.len() < on.len() || bad.iter().any(|b| s(b, "error") != "offline")) {
        "err"
    } else if !bad.is_empty() || (old && n(c, "failed").unwrap_or(0.0) > last) { "off" } else if waiting > 0 { "ing" } else { "ok" };
    Some((cls, waiting, last))
}

/// Returns the boards of status `c` that are in the automatic sync and whose last sync failed.
fn failing(c: &Value) -> Vec<Value> {
    arr(c, "boards").iter().filter(|b| has(b, "on") && !s(b, "error").is_empty()).cloned().collect()
}

/// Returns the text key that explains why board `b` failed to sync; a reason this page does not know counts as a problem of the Cloud.
fn why(b: &Value) -> &'static str {
    match s(b, "error").as_str() {
        "login" => "cloud.why_login",
        "access" => "cloud.why_access",
        "certificate" => "cloud.why_certificate",
        "offline" => "cloud.why_offline",
        "local" => "cloud.why_local",
        _ => "cloud.why_server",
    }
}

/// Points the blank tab opened for the sign-in (see `act`) at the consent page once `c` brings its `start`, and closes it when the sign-in ended without one.
fn follow(c: &Value) {
    CONSENT.with(|t| {
        let start = s(c, "start");
        if !start.is_empty() {
            if let Some(w) = t.borrow_mut().take() {
                let _ = w.location().set_href(&start);
            }
        } else if !has(c, "connecting") {
            if let Some(w) = t.borrow_mut().take() {
                let _ = w.close();
            }
        }
    });
}

/// Reads the Cloud status again and, when it changed, redraws the top bar and the open panel.
async fn reload() {
    let Ok(v) = api::get("/api/cloud").await else { return };
    let prev = status();
    if v != prev {
        CLOUD.with(|c| *c.borrow_mut() = v.clone());
        follow(&v);
        dialogs(&prev, &v);
        crate::render_top();
        paint();
    }
}

/// Keeps the sign-in dialogs in step with Cloud status `v`, which came after `prev`: while a sign-in waits for the browser and its link is known, the waiting dialog is open (see `wait_dialog`), and it closes when the wait ends; when this machine has just become signed in (`prev` was a status read before, not signed in), the page asks whether to sync everything (see `ask_dialog`) when there are boards, else only says it is connected in a toast.
fn dialogs(prev: &Value, v: &Value) {
    let waiting = has(v, "connecting") && !s(v, "start").is_empty();
    if waiting && !WAITING.with(|w| w.replace(true)) {
        spawn(wait_dialog(s(v, "start"), host(&s(v, "cloud"))));
    } else if !waiting {
        if let Some(c) = CLOSER.with(|c| c.borrow_mut().take()) {
            c(json!("done"));
        }
    }
    if !prev.is_null() && !has(prev, "signed") && has(v, "signed") {
        if arr(v, "boards").is_empty() {
            toast(&tf("cloud.connected", &[("cloud", &host(&s(v, "cloud")))]));
        } else {
            spawn(ask_dialog(v.clone()));
        }
    }
}

/// Shows the dialog of a sign-in waiting for the browser: why, "Waiting for you in the browser…", the link `start` that opens the consent page, with Copy and Open (so nothing depends on the tab having opened) and Cancel. It closes by itself when the wait ends (see `dialogs`); Cancel, Esc or a click outside while still waiting stops the sign-in on the server (`cancel`).
async fn wait_dialog(start: String, cloud: String) {
    if !has(&status(), "connecting") {
        WAITING.with(|w| w.set(false));
        return;
    }
    let out = modal(move |close| {
        CLOSER.with(|c| *c.borrow_mut() = Some(close.clone()));
        let (copy, open, link) = (start.clone(), start.clone(), start.clone());
        el("div.dialog.pa").a("role", "dialog").a("aria-modal", "true").a("aria-label", t("cloud.wait_title"))
            .c(el("div.dh2").c(head_icon("cloud", "#2563eb")).c(el("h3").c(t("cloud.wait_title"))))
            .c(el("p").c(tf("cloud.wait_sub", &[("cloud", &cloud)])))
            .c(el("div.wait").c(el("span.spin").c(icon("sync"))).c(t("cloud.connecting")))
            .c(el("div.fld").c(el("a.v.lk").a("href", &link).a("target", "_blank").a("rel", "noopener").c(&link))
                .c(el("button").a("type", "button").on("click", move |_| {
                    crate::dom::copy(&copy);
                    toast(&t("welcome.copied"));
                }).c(icon("copy")).c(t("welcome.copy")))
                .c(el("button.p").a("type", "button").on("click", move |_| {
                    let _ = window().open_with_url_and_target(&open, "_blank");
                }).c(icon("ext")).c(t("cloud.open"))))
            .c(el("p.hint").c(t("cloud.wait_hint")))
            .c(el("div.acts").c(el("button.btn.g").on("click", move |_| close(Value::Null)).c(t("ui.cancel"))))
            .e()
    })
    .await;
    WAITING.with(|w| w.set(false));
    CLOSER.with(|c| *c.borrow_mut() = None);
    if out != json!("done") && has(&status(), "connecting") {
        act("cancel".into(), json!({}));
    }
}

/// Asks, right after signing in, whether to sync everything: "Connected as <name>" with the space when the Cloud said it, and two choices, Sync everything (the default: every board of this computer and the ones created later go into the automatic sync, see `sync_all`) and Choose board by board (nothing syncs now); Continue applies the choice, Esc or a click outside is the second choice.
async fn ask_dialog(c: Value) {
    let a = account(&c);
    let name = [s(&a, "name"), s(&a, "email")].into_iter().find(|v| !v.is_empty()).unwrap_or_else(|| host(&s(&c, "cloud")));
    let space = s(&a, "space");
    let sub = if space.is_empty() { t("cloud.ask_sub") } else { tf("cloud.ask_sub_space", &[("space", &space)]) };
    let count = arr(&c, "boards").len();
    let all = Rc::new(Cell::new(true));
    let out = modal({
        let all = all.clone();
        move |close| {
            let opt = |id: &'static str, title: String, small: String| {
                let all = all.clone();
                el("div.opt").a("id", id).a("role", "radio").a("tabindex", "0").a("aria-checked", (id == "ask-all").to_string()).cls(if id == "ask-all" { "on" } else { "" })
                    .on("click", move |_| {
                        all.set(id == "ask-all");
                        for other in ["ask-all", "ask-each"] {
                            if let Some(e) = by_id(other) {
                                let _ = e.set_attribute("aria-checked", &(other == id).to_string());
                                let _ = e.class_list().toggle_with_force("on", other == id);
                            }
                        }
                    })
                    .c(el("i")).c(el("span").c(el("b").c(title)).c(el("small").c(small)))
            };
            let go = all.clone();
            el("div.dialog.pa").a("role", "dialog").a("aria-modal", "true").a("aria-label", tf("cloud.ask_title", &[("name", &name)]))
                .c(el("div.dh2").c(head_icon("check", "#16a34a")).c(el("h3").c(tf("cloud.ask_title", &[("name", &name)]))))
                .c(el("p").c(&sub))
                .c(el("p.q").c(t("cloud.ask_q")))
                .c(el("p").c(t("cloud.ask_why")))
                .c(opt("ask-all", t("cloud.ask_all"), tf("cloud.ask_all_sub", &[("n", &count)])))
                .c(opt("ask-each", t("cloud.ask_each"), t("cloud.ask_each_sub")))
                .c(el("div.acts").c(el("button.btn").on("click", move |_| close(json!(go.get()))).c(t("cloud.go_on"))))
                .e()
        }
    })
    .await;
    if out == json!(true) {
        sync_all(true).await;
    }
}

/// Puts every board of this computer, and the ones created later, into the automatic sync (`on`), or takes every one out, with one `POST /api/cloud/all`; the answer is the new status, which the top bar and the open panel follow. A failure shows a toast and redraws the panel as it was.
async fn sync_all(on: bool) {
    match api::cloud("all", &json!({"on": on})).await {
        Ok(v) => CLOUD.with(|c| *c.borrow_mut() = v),
        Err(e) => toast(&tf("toast.fail", &[("err", &e.msg())])),
    }
    crate::render_top();
    paint();
}

/// Starts the Cloud part of the page: keeps the status current (see `watch`) and closes the indicator's dropdown on a click outside it.
pub fn install() {
    watch();
    crate::dom::listen(&window(), "click", false, |e| {
        let inside = e.target().and_then(|t| wasm_bindgen::JsCast::dyn_into::<web_sys::Node>(t).ok()).is_some_and(|n| by_id("cloud").is_some_and(|p| p.contains(Some(&n))));
        if !inside {
            close();
        }
    });
}

/// Keeps the Cloud status current: reads it now and again every 15 seconds, every 2 while a sign-in waits for the browser.
fn watch() {
    TIMER.with(|t| crate::dom::clear_timeout(*t.borrow()));
    spawn(async {
        reload().await;
        let ms = if has(&status(), "connecting") { 2000 } else { 15000 };
        TIMER.with(|t| *t.borrow_mut() = set_timeout(ms, watch));
    });
}

/// Runs Cloud action `action` with `body` (see `api::cloud`), then shows the new status; a failure becomes a toast. Behind AnyBoard Cloud, signing out takes the page to the Cloud's sign-in page (`/cloud/`) instead. Signing in, when the server does not open the browser itself (`opens` false), opens a blank tab in the click so the browser lets it, which `follow` sends to the consent page; the tab's `opener` is cleared so the Cloud page cannot reach this one.
fn act(action: String, body: Value) {
    if action == "login" && !has(&status(), "opens") {
        let tab = window().open_with_url_and_target("about:blank", "_blank").ok().flatten();
        if let Some(w) = &tab {
            let _ = w.set_opener(&wasm_bindgen::JsValue::NULL);
        }
        CONSENT.with(|t| *t.borrow_mut() = tab);
    }
    spawn(async move {
        match api::cloud(&action, &body).await {
            Ok(_) if action == "logout" && crate::behind() => {
                let _ = window().location().set_href("/cloud/");
            }
            Ok(v) => {
                if action == "logout" {
                    toast(&t("cloud.disconnected"));
                }
                follow(&v);
                CLOUD.with(|c| *c.borrow_mut() = v);
                crate::render_top();
                paint();
                if action == "login" {
                    watch();
                }
            }
            Err(e) => {
                toast(&tf("toast.fail", &[("err", &e.msg())]));
                reload().await;
            }
        }
    });
}

/// Returns the host of Cloud address `url` (`https://anyboard.ocerne.org` gives `anyboard.ocerne.org`).
fn host(url: &str) -> String {
    url.split("://").nth(1).unwrap_or(url).trim_end_matches('/').to_string()
}

/// Returns the top-bar indicator of the sync, None when nothing syncs: Synced, Syncing, Offline with how many changes wait, or Sync failed with how many boards fail; a click opens its dropdown (see `pop`).
pub fn indicator() -> Option<El> {
    let (cls, waiting, _) = state(&status())?;
    let (ic, label) = match cls {
        "ok" => ("cloud-ok", t("cloud.ok")),
        "ing" => ("sync", t("cloud.ing")),
        "err" => ("cloud-off", t("cloud.err")),
        _ => ("cloud-off", t("cloud.off")),
    };
    let count = match cls {
        "err" => failing(&status()).len() as i64,
        "off" => waiting,
        _ => 0,
    };
    let badge = (count > 0).then(|| el("span.n").c(count.to_string()));
    Some(el("button.pill.sy.cfg").a("title", label.clone()).a("id", "cloud-sync").cls(if cls == "err" { "off" } else { cls }).a("aria-label", t("cloud.label")).a("aria-expanded", (open_now() == "pop").to_string()).on("click", |e| {
        e.stop_propagation();
        toggle("pop");
    }).c(icon(ic)).c(el("span.l").c(label)).c(badge))
}

/// Returns the initials of `name`: the first letter of its first and of its last word, uppercased; one letter for a one-word name.
fn initials(name: &str) -> String {
    let w: Vec<&str> = name.split_whitespace().collect();
    let first = |x: &str| x.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default();
    match w.as_slice() {
        [] => String::new(),
        [one] => first(one),
        [a, .., z] => first(a) + &first(z),
    }
}

/// Returns the account of the Cloud status `c` (see `GET /api/cloud`): {name, email, photo}, null when not signed in or the Cloud did not say.
fn account(c: &Value) -> Value {
    if has(c, "signed") { c["account"].clone() } else { Value::Null }
}

/// Returns the avatar of the person signed in to the Cloud, the same in the top bar, the avatar menu and Settings: the profile photo when the Cloud has one, else the initials of the name, else the person glyph.
pub fn avatar() -> El {
    let a = account(&status());
    let photo = s(&a, "photo");
    let i = initials(&s(&a, "name"));
    let m = el("span.mav");
    if !photo.is_empty() {
        m.c(el("img").a("src", photo).a("alt", ""))
    } else if !i.is_empty() {
        m.c(el("b").c(i))
    } else {
        m.c(icon("user"))
    }
}

/// Returns the entries of the avatar menu for Cloud status `c`, in order, as `profile_items` draws them: the head, then, signed in, My account, Connected agents, Spaces and teams and, when the Cloud gave its address (owners and admins), the management panel, then My deadlines, the theme, Settings and Sign out; signed out, My deadlines, Connect to the Cloud in place of everything that needs the Cloud, the theme and Settings.
fn entries(c: &Value) -> Vec<&'static str> {
    if !has(c, "signed") {
        return vec!["head", "sep", "deadlines", "connect", "sep", "theme", "settings"];
    }
    let mut v = vec!["head", "sep", "account", "agents", "teams"];
    if !s(&c["links"], "panel").is_empty() {
        v.push("panel");
    }
    v.extend(["sep", "deadlines", "theme", "settings", "sep", "sign_out"]);
    v
}

/// Returns the head of the avatar menu for Cloud status `c`: signed in, the avatar (see `avatar`), the name (the Cloud address when the Cloud gave none) and the space with the person's role in it (the e-mail when the Cloud gave no space); signed out, the avatar, "This computer" and that it is not connected.
fn head(c: &Value) -> Item {
    if !has(c, "signed") {
        return menu::header(avatar(), t("avatar.local"), t("avatar.local_sub"));
    }
    let a = account(c);
    let name = Some(s(&a, "name")).filter(|n| !n.is_empty()).unwrap_or_else(|| host(&s(c, "cloud")));
    let (space, role) = (s(&a, "space"), s(&a, "role"));
    let line = match (space.is_empty(), role.is_empty()) {
        (true, _) => s(&a, "email"),
        (false, true) => space,
        (false, false) => format!("{space} · {}", t(&format!("avatar.role_{role}"))),
    };
    menu::header(avatar(), name, line)
}

/// Connects to the Cloud, the action of the avatar menu's Connect to the Cloud and of the Cloud links in the template panels: opens Settings on Cloud, focus first on the avatar, and, with no account, starts the sign-in there (see `act`); with an account already connected it only opens Settings on Cloud, where the account is, and starts no new sign-in.
pub(crate) fn connect() {
    settings_from_menu("cloud");
    if !has(&status(), "signed") {
        act("login".into(), json!({}));
    }
}

/// Opens the Settings side panel on tab `tab` from the avatar menu, with the focus first on the avatar so it goes back there when the panel closes.
fn settings_from_menu(tab: &'static str) {
    if let Some(p) = by_id("profile") {
        focus(&p);
    }
    open_settings(tab);
}

/// Returns the items of the avatar menu, the same as the AnyBoard Cloud one, in the order of `entries`: the head (see `head`); My account, Connected agents (with how many the Cloud counts), Spaces and teams and the management panel, each opening its Cloud address from `links` of the status in a new tab; `deadlines`; Connect to the Cloud, which opens Settings on Cloud and starts the sign-in there (see `act`); the theme, Light or Dark, switched in place; Settings, on the tab last open; and Sign out, which disconnects.
pub fn profile_items(deadlines: Item) -> Vec<Item> {
    let c = status();
    let a = account(&c);
    let open = |k: &str| {
        let u = s(&c["links"], k);
        move || {
            let _ = window().open_with_url_and_target(&u, "_blank");
        }
    };
    let theme = window().document().and_then(|d| d.document_element()).and_then(|e| e.get_attribute("data-theme")).unwrap_or_default();
    let mut deadlines = Some(deadlines);
    entries(&c)
        .into_iter()
        .filter_map(|e| {
            Some(match e {
                "head" => head(&c),
                "account" => menu::icon_act("user", t("avatar.account"), open("account")),
                "agents" => match n(&a, "agents") {
                    Some(k) => menu::kbd_act("bot", t("avatar.agents"), (k as i64).to_string(), open("agents")),
                    None => menu::icon_act("bot", t("avatar.agents"), open("agents")),
                },
                "teams" => menu::icon_act("teams", t("avatar.teams"), open("teams")),
                "panel" => menu::icon_act("sliders", t("avatar.panel"), open("panel")),
                "deadlines" => deadlines.take()?,
                "connect" => menu::icon_act("cloud", t("cloud.connect"), connect),
                "theme" => menu::segment("sun", t("ajustes.theme"), vec![("light".into(), t("ajustes.light")), ("dark".into(), t("ajustes.dark"))], theme.clone(), |v| {
                    local_set("devboard.theme", &v);
                    crate::apply_theme();
                }),
                "settings" => menu::icon_act("gear", t("cloud.settings"), || settings_from_menu(TAB.with(|t| *t.borrow()))),
                "sign_out" => menu::icon_act("logout", t("avatar.sign_out"), || act("logout".into(), json!({}))),
                _ => Item::Sep,
            })
        })
        .collect()
}

/// Opens the Settings side panel on tab `tab` (`general`, `look`, `cloud`, `platforms` or `agents`), closing the indicator's dropdown, and reads the page configuration the General tab shows the first time.
pub(crate) fn open_settings(tab: &'static str) {
    close();
    TAB.with(|t| *t.borrow_mut() = tab);
    panel::open("settings", &t("cloud.settings"));
    paint_settings();
    if CFG.with(|c| c.borrow().is_null()) {
        spawn(async {
            if let Ok(v) = api::get("/api/config").await {
                CFG.with(|c| *c.borrow_mut() = v);
                paint_settings();
            }
        });
    }
}

/// Draws the open Settings side panel: the bar with its title, the tabs General, Appearance, Cloud, the connected platforms by name (absent without one; Cloud shows in its place) and Agents, and the body of the tab chosen.
fn paint_settings() {
    let Some(p) = by_id("settings").filter(|p| p.class_list().contains("on")) else { return };
    let c = status();
    let linked = arr(&c["account"], "platforms");
    let tab = TAB.with(|t| *t.borrow());
    let tab = if tab == "platforms" && linked.is_empty() { "cloud" } else { tab };
    let names = linked.iter().map(|p| s(p, "name")).collect::<Vec<_>>().join(" · ");
    let head = panel::bar(Head { icon: None, title: t("cloud.settings"), back: None, actions: vec![], on_close: Rc::new(|| panel::close("settings")) });
    let list = [("general", t("ajustes.general")), ("look", t("ajustes.look")), ("cloud", t("ajustes.cloud")), ("platforms", names), ("agents", t("ajustes.agents"))].into_iter().filter(|(_, label)| !label.is_empty()).map(|(key, label)| Tab { key, label, count: 0 }).collect();
    let tabs = panel::tabs(list, tab, Rc::new(|k| {
        TAB.with(|t| *t.borrow_mut() = k);
        paint_settings();
    }));
    let body = match tab {
        "general" => general(),
        "look" => look(),
        "agents" => agents(),
        "platforms" => linked.iter().flat_map(|p| platform(p, &arr(&c, "boards"))).collect(),
        _ => settings(&c),
    };
    panel::fill(&p, el("div").c(head).c(tabs), el("div.sets").c(body), None);
}

/// Returns the General tab: the page language and the data folder of this machine.
fn general() -> Vec<El> {
    let cfg = CFG.with(|c| c.borrow().clone());
    vec![
        el("div.hd").c(head_icon("globe", "#0891b2")).c(t("ajustes.lang")),
        el("div.fld").c(el("span.v").c(s(&cfg, "lang"))),
        el("p.hint").c(t("ajustes.lang_hint")),
        el("div.hd").c(head_icon("drive", "#64748b")).c(t("ajustes.data")),
        el("div.fld").c(el("span.v").c(s(&cfg, "home"))),
    ]
}

/// Returns the Appearance tab: the theme, light, dark or the system's, saved in this browser.
fn look() -> Vec<El> {
    let now = local_get("devboard.theme").unwrap_or_else(|| "system".into());
    let opts: Vec<El> = [("light", "ajustes.light"), ("dark", "ajustes.dark"), ("system", "ajustes.system")].into_iter().map(|(v, label)| {
        el("button").a("role", "radio").a("aria-checked", (now == v).to_string()).cls(if now == v { "on" } else { "" }).on("click", move |_| {
            match v {
                "system" => {
                    if let Some(st) = window().local_storage().ok().flatten() {
                        let _ = st.remove_item("devboard.theme");
                    }
                }
                _ => local_set("devboard.theme", v),
            }
            crate::apply_theme();
            paint_settings();
        }).c(t(label))
    }).collect();
    vec![el("div.hd").c(head_icon("sun", "#e0a526")).c(t("ajustes.theme")), el("div.seg").a("role", "radiogroup").a("aria-label", t("ajustes.theme")).c(opts)]
}

/// Returns the Agents tab: how to connect an agent to the boards of this machine (the Claude Code plugin commands and this server's MCP address), each line with a copy button.
fn agents() -> Vec<El> {
    let origin = window().location().origin().unwrap_or_default();
    let line = |txt: String| {
        let tx = txt.clone();
        el("div.fld").c(el("span.v").c(&txt)).c(el("button").a("type", "button").on("click", move |_| {
            crate::dom::copy(&tx);
            toast(&t("welcome.copied"));
        }).c(icon("copy")).c(t("welcome.copy")))
    };
    vec![
        el("div.hd").c(head_icon("bot", "#7b61ff")).c(t("welcome.connect")),
        line("/plugin marketplace add mindtec-victorf/anyboard".into()),
        line("/plugin install devboard@devboard".into()),
        el("div.hd").c(head_icon("chain", "#2563eb")).c(t("welcome.mcp")),
        line(format!("{origin}/mcp")),
    ]
}

/// Opens the indicator's dropdown `which` (`pop`), or closes it when it is the one open.
fn toggle(which: &'static str) {
    let next = if open_now() == which { "" } else { which };
    OPEN.with(|o| *o.borrow_mut() = next);
    crate::render_top();
    paint();
    if let Some(b) = by_id("cloud").filter(|_| !next.is_empty()).and_then(|p| q(&p, "button")) {
        focus(&b);
    }
}

/// Closes the open Cloud panel, if any.
pub fn close() {
    if !open_now().is_empty() {
        toggle(open_now());
    }
}

/// Draws the indicator's dropdown under it in the top bar (never a dialog), or hides it, and redraws the Settings side panel when open.
fn paint() {
    paint_settings();
    let Some(panel) = by_id("cloud") else { return };
    let (Some(tr), false) = (by_id("cloud-sync"), open_now().is_empty()) else {
        let _ = panel.class_list().remove_1("on");
        OPEN.with(|o| *o.borrow_mut() = "");
        return;
    };
    let r = tr.get_bounding_client_rect();
    let _ = panel.set_attribute("style", &format!("top:{}px;left:{}px;right:auto", r.bottom() + 8.0, r.left().max(8.0)));
    panel.replace_children_with_node_0();
    crate::dom::add(&panel, pop(&status()).into());
    let _ = panel.class_list().add_1("on");
}

/// Returns the title of the sync state of `c`, with the line under it.
fn headline(c: &Value) -> (String, String) {
    let Some((cls, waiting, last)) = state(c) else { return (String::new(), String::new()) };
    let when = if last > 0.0 { hhmm(last) } else { String::new() };
    match cls {
        "err" => match failing(c).as_slice() {
            [one] => (tf("cloud.err_one", &[("board", &s(one, "title"))]), tf("cloud.err_why", &[("why", &t(why(one)))])),
            many => (tf("cloud.err_many", &[("n", &many.len())]), t("cloud.err_each")),
        },
        "off" => (tf("cloud.offline_box", &[("n", &waiting)]), tf("cloud.offline_since", &[("time", &when)])),
        "ing" => (tf("cloud.waiting", &[("n", &waiting)]), if last > 0.0 { tf("cloud.last", &[("time", &when)]) } else { t("cloud.never") }),
        _ => (t("cloud.all_synced"), if last > 0.0 { tf("cloud.last", &[("time", &when)]) } else { t("cloud.never") }),
    }
}

/// Returns the line under a board: why its last sync failed, how many changes wait, when it last synced, or that it stays on this computer.
fn board_line(b: &Value) -> String {
    if has(b, "on") && !s(b, "error").is_empty() {
        return t(why(b));
    }
    let waiting = n(b, "pending").unwrap_or(0.0) as i64;
    match (has(b, "on"), waiting, n(b, "at").unwrap_or(0.0)) {
        (false, _, _) => t("cloud.board_local"),
        (true, w, _) if w > 0 => tf("cloud.board_waiting", &[("n", &w)]),
        (true, _, at) if at > 0.0 => tf("cloud.board_at", &[("time", &hhmm(at))]),
        _ => t("cloud.never"),
    }
}

/// Returns the section icon (`.sec-i`, the only icon with a box) of a settings section head: glyph `name` in white on `color`.
fn head_icon(name: &str, color: &str) -> El {
    el("span.sec-i").style(format!("background:{color};color:#fff")).c(icon(name))
}

/// Returns the dropdown of the indicator: the sync state (offline, only how many changes wait), each synced board with its changes waiting, "Try now" and the way to the Cloud settings.
fn pop(c: &Value) -> Vec<El> {
    let (title, sub) = headline(c);
    let title = match state(c) {
        Some(("off", waiting, _)) => tf("cloud.waiting", &[("n", &waiting)]),
        _ => title,
    };
    let color = match state(c).map(|s| s.0) {
        Some("off" | "err") => "#e0a526",
        Some("ing") => "#2563eb",
        _ => "#16a34a",
    };
    let rows: Vec<El> = arr(c, "boards").iter().filter(|b| has(b, "on")).map(|b| el("div.it").c(icon("board")).c(el("span").c(s(b, "title"))).c(el("small").c(board_line(b)))).collect();
    vec![
        el("div.ti").c(head_icon(if color == "#e0a526" { "cloud-off" } else { "cloud" }, color)).c(el("span").c(title).c(el("small").c(sub))),
        el("hr"),
        el("div.its").c(rows),
        el("div.ac")
            .c(el("button.btn").on("click", |_| act("sync".into(), json!({}))).c(icon("sync")).c(t("cloud.retry")))
            .c(el("button.cl-lk").on("click", |e| {
                e.stop_propagation();
                open_settings("cloud");
            }).c(t("cloud.title"))),
    ]
}

/// Returns the section of platform `p` in its settings tab: when it last exchanged, "Sync now", which opens the platform's own page, and a switch for each board of `boards` that syncs with the Cloud, on for those the platform receives.
fn platform(p: &Value, boards: &[Value]) -> Vec<El> {
    let (name, sync, at) = (s(p, "name"), s(p, "sync"), n(p, "at").unwrap_or(0.0));
    let of = |k: &str| tf(k, &[("name", &name)]);
    let mut out = vec![
        el("div.stt.ok").c(head_icon("sync", "#16a34a")).c(el("div").c(el("b").c(of("cloud.platform"))).c(el("small").c(tf("cloud.platform_at", &[("time", &hhmm(at))]))))
            .c(el("button.btn").on("click", move |_| {
                let _ = window().open_with_url_and_target_and_features(&sync, "_blank", "noopener");
            }).c(icon("sync")).c(t("cloud.platform_sync"))),
        el("div.hd").c(of("cloud.platform_boards")),
    ];
    let gets: Vec<String> = arr(p, "boards").iter().filter_map(|b| b.as_str().map(str::to_string)).collect();
    for (i, b) in boards.iter().enumerate().filter(|(_, b)| has(b, "on")) {
        let on = gets.contains(&s(b, "id"));
        let path = format!("platforms/{}/{}", n(p, "id").unwrap_or(0.0) as i64, crate::dom::enc(&s(b, "id")));
        out.push(el("div.bd.sub").c(head_icon("board", crate::board::SWATCHES[i % crate::board::SWATCHES.len()])).c(el("span").c(s(b, "title")).c(el("small").c(if on { t("cloud.platform_on") } else { of("cloud.platform_off") })))
            .c(el("button.tg").cls(if on { "on" } else { "" }).a("role", "switch").a("aria-checked", on.to_string()).a("aria-label", format!("{name}: {}", s(b, "title")))
                .on("click", move |e| {
                    if let Some(t) = e.current_target().and_then(|t| wasm_bindgen::JsCast::dyn_into::<web_sys::Element>(t).ok()) {
                        let _ = t.set_attribute("disabled", "");
                    }
                    act(path.clone(), json!({"on": !on}));
                })));
    }
    out.push(el("p.hint").c(of("cloud.platform_keep")));
    out
}

/// Returns the Cloud tab of the settings: behind AnyBoard Cloud, where nothing syncs, only that the page is connected to the Cloud it is served from and "Disconnect", which signs out; signed out, "Connect to the Cloud" (the button says it waits for the browser while a sign-in runs, with the last error under it) and Advanced, closed unless it was open in the panel being redrawn, with the Cloud address; signed in, the sync state with "Try now", the boards (Sync everything, a switch that is on when every board syncs and puts all of them in the automatic sync or takes all out, then a switch per board with its glyph in a box colored by its position from the column palette) and Advanced with the address, the key in use (masked, or that the browser login signs) and "Disconnect". The account is not here: the avatar menu shows it.
fn settings(c: &Value) -> Vec<El> {
    if crate::behind() {
        let here = window().location().host().unwrap_or_default();
        return vec![el("div.acct").c(el("span.who").c(icon("check")).c(tf("cloud.connected", &[("cloud", &here)]))).c(el("button.cl-lk").on("click", |_| act("logout".into(), json!({}))).c(t("cloud.disconnect")))];
    }
    let cloud = s(c, "cloud");
    let mut out = vec![];
    let adv_open = by_id("settings").and_then(|p| q(&p, ".adv[open]")).is_some();
    let address = || vec![el("div.hd").c(head_icon("globe", "#0891b2")).c(t("cloud.address")), el("div.fld").c(el("span.v").c(&cloud)), el("p.hint").c(t("cloud.address_hint"))];
    let advanced = |kids: Vec<El>| {
        let d = el("details.adv").flag("open", adv_open).c(el("summary").c(icon("chev")).c(t("ajustes.advanced")));
        kids.into_iter().fold(d, |d, k| d.c(k))
    };
    if !has(c, "signed") {
        let waiting = has(c, "connecting");
        let btn = el("button.btn").flag("disabled", waiting).on("click", |_| act("login".into(), json!({}))).c(icon("cloud")).c(if waiting { t("cloud.connecting") } else { t("cloud.connect") });
        out.push(el("div.stt.in").c(head_icon("cloud", "#2563eb")).c(el("div").c(el("b").c(t("cloud.connect_title"))).c(el("small").c(t("cloud.connect_sub")))));
        out.push(el("div.go").c(btn));
        if !s(c, "error").is_empty() {
            out.push(el("p.hint.err").a("role", "alert").c(tf("cloud.failed", &[("err", &s(c, "error"))])));
        }
        out.push(advanced(address()));
        return out;
    }
    let (title, sub) = headline(c);
    if let Some((cls, _, last)) = state(c) {
        let color = match cls {
            "off" | "err" => "#e0a526",
            "ing" => "#2563eb",
            _ => "#16a34a",
        };
        let sub = if cls == "off" && last > 0.0 { tf("cloud.last", &[("time", &hhmm(last))]) } else { sub };
        out.push(el("div.stt").cls(if cls == "err" { "off" } else { cls }).c(head_icon(if color == "#e0a526" { "cloud-off" } else { "cloud" }, color)).c(el("div").c(el("b").c(title)).c(el("small").c(sub)))
            .c(el("button.btn").on("click", |_| act("sync".into(), json!({}))).c(icon("sync")).c(t("cloud.retry"))));
    }
    let connected = tf("cloud.connected", &[("cloud", &host(&cloud))]);
    out.push(el("div.hd").c(t("cloud.boards")));
    let boards = arr(c, "boards");
    if boards.is_empty() {
        out.push(el("p.hint").c(t("cloud.no_boards")));
    } else {
        let every = boards.iter().all(|b| has(b, "on"));
        out.push(el("div.bd.all").c(head_icon("sync", "#2563eb")).c(el("span").c(el("b").c(t("cloud.ask_all"))).c(el("small").c(t("cloud.sync_all_sub"))))
            .c(el("button.tg").cls(if every { "on" } else { "" }).a("role", "switch").a("aria-checked", every.to_string()).a("aria-label", t("cloud.ask_all"))
                .on("click", move |e| {
                    if let Some(t) = e.current_target().and_then(|t| wasm_bindgen::JsCast::dyn_into::<web_sys::Element>(t).ok()) {
                        let _ = t.set_attribute("disabled", "");
                    }
                    spawn(sync_all(!every));
                })));
    }
    for (i, b) in boards.iter().enumerate() {
        let (id, on) = (s(b, "id"), has(b, "on"));
        let path = format!("boards/{}", crate::dom::enc(&id));
        out.push(el("div.bd.sub").c(head_icon("board", crate::board::SWATCHES[i % crate::board::SWATCHES.len()])).c(el("span").c(s(b, "title")).c(el("small").c(board_line(b))))
            .c(el("button.tg").cls(if on { "on" } else { "" }).a("role", "switch").a("aria-checked", on.to_string()).a("aria-label", s(b, "title"))
                .on("click", move |e| {
                    if let Some(t) = e.current_target().and_then(|t| wasm_bindgen::JsCast::dyn_into::<web_sys::Element>(t).ok()) {
                        let _ = t.set_attribute("disabled", "");
                    }
                    act(path.clone(), json!({"on": !on}));
                })));
    }
    let key = s(c, "key");
    let mut kids = address();
    kids.push(el("div.hd").c(head_icon("key", "#7b61ff")).c(t("ajustes.key")));
    kids.push(el("div.fld").c(if key.is_empty() { el("span.v.none").c(t("ajustes.no_key")) } else { el("span.v").c(key) }));
    kids.push(el("div.acct").c(el("span.who").c(icon("check")).c(connected))
        .c(el("button.cl-lk").on("click", |_| act("logout".into(), json!({}))).c(t("cloud.disconnect"))));
    out.push(advanced(kids));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_indicator_is_offline_only_after_a_failed_round() {
        let c = |failed: i64, pending: i64| json!({"signed": true, "failed": failed, "boards": [{"id": "a", "on": true, "pending": pending, "at": 100}, {"id": "b", "on": false, "pending": 9, "at": 0}]});
        assert_eq!(state(&c(0, 0)), Some(("ok", 0, 100.0)));
        assert_eq!(state(&c(50, 2)), Some(("ing", 2, 100.0)));
        assert_eq!(state(&c(200, 2)), Some(("off", 2, 100.0)));
        assert_eq!(state(&json!({"signed": false, "boards": [{"on": true}]})), None);
        assert_eq!(state(&json!({"signed": true, "boards": [{"on": false}]})), None);
    }

    #[test]
    fn a_failing_board_shows_even_when_another_syncs_later() {
        let c = |a: Value, b: Value| json!({"signed": true, "failed": 100, "boards": [{"id": "a", "title": "Site", "on": true, "pending": 0, "at": 100, "error": a}, {"id": "b", "title": "App", "on": true, "pending": 0, "at": 200, "error": b}]});
        let cls = |v: Value| state(&v).unwrap().0;
        assert_eq!(cls(c(json!("access"), json!(null))), "err");
        assert_eq!(cls(c(json!("offline"), json!(null))), "err");
        assert_eq!(cls(c(json!("offline"), json!("offline"))), "off");
        assert_eq!(cls(c(json!("login"), json!("login"))), "err");
        assert_eq!(cls(c(json!(null), json!(null))), "ok");
        assert_eq!(failing(&c(json!("access"), json!(null))).len(), 1);
        assert_eq!(why(&json!({"error": "access"})), "cloud.why_access");
        assert_eq!(why(&json!({"error": "novidade"})), "cloud.why_server");
        let off = json!({"signed": true, "boards": [{"on": true, "at": 100, "error": null}, {"on": false, "at": 0, "error": "access"}]});
        assert_eq!(cls(off), "ok");
    }

    #[test]
    fn the_avatar_menu_points_to_the_cloud_with_or_without_an_account() {
        assert_eq!(entries(&json!({"signed": false})), ["head", "sep", "deadlines", "connect", "sep", "theme", "settings"]);
        let signed = |panel: Value| json!({"signed": true, "account": {"name": "Ana"}, "links": {"account": "a", "agents": "b", "teams": "c", "panel": panel}});
        assert_eq!(entries(&signed(json!("d"))), ["head", "sep", "account", "agents", "teams", "panel", "sep", "deadlines", "theme", "settings", "sep", "sign_out"]);
        assert!(!entries(&signed(json!(null))).contains(&"panel"));
    }
}
