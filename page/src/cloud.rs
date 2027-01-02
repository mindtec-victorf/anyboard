use crate::api;
use crate::dom::{by_id, el, focus, focus_lost, icon, local_get, local_set, modal, q, set_timeout, spawn, window, Close, El, Spot};
use crate::panel::{self, Head, Tab};
use crate::i18n::{counted, t, tf};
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
    static SHOWN: Cell<&'static str> = const { Cell::new("") };
    static CONSENT: RefCell<Option<web_sys::Window>> = const { RefCell::new(None) };
    static CFG: RefCell<Value> = const { RefCell::new(Value::Null) };
    static GOING: Cell<usize> = const { Cell::new(0) };
    static BEFORE: RefCell<Option<Value>> = const { RefCell::new(None) };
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

/// Returns the local day (as the language writes day and month) and the time `HH:MM` of epoch seconds `at`.
fn day_time(at: f64) -> (String, String) {
    let d = js_sys::Date::new(&(at * 1000.0).into());
    let day = tf("cloud.day", &[("d", &format!("{:02}", d.get_date())), ("m", &format!("{:02}", d.get_month() + 1))]);
    (day, format!("{:02}:{:02}", d.get_hours(), d.get_minutes()))
}

/// Returns epoch seconds `at` as the local time `HH:MM`, with the day when it is not today.
fn hhmm(at: f64) -> String {
    let (day, time) = day_time(at);
    if day == day_time(js_sys::Date::now() / 1000.0).0 { time } else { tf("cloud.time_day", &[("time", &time), ("day", &day)]) }
}

/// Returns when the sync of status `c` stopped because the Cloud no longer takes the login of this machine: epoch seconds of the last sync, 0 when none ever ended; None while the login holds.
fn stopped(c: &Value) -> Option<f64> {
    failing(c).iter().any(|b| s(b, "error") == "login").then(|| state(c).map_or(0.0, |x| x.2))
}

/// Returns the button that signs in again after `stopped`; it says it waits for the browser while a sign-in runs.
fn reconnect(c: &Value) -> El {
    let waiting = has(c, "connecting");
    el("button.btn").flag("disabled", waiting).on("click", |_| act("login".into(), json!({}))).c(icon("cloud")).c(if waiting { t("cloud.connecting") } else { t("cloud.reconnect") })
}

/// Returns button `b` with glyph `name` and `label`, which narrow screens show as the glyph alone.
fn short(b: El, name: &str, label: String) -> El {
    b.a("aria-label", label.clone()).a("title", label.clone()).c(icon(name)).c(el("span.lb").c(label))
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
    } else if !bad.is_empty() || (old && n(c, "failed").unwrap_or(0.0) > last) { "off" } else if waiting > 0 || on.iter().any(|b| has(b, "sending")) { "ing" } else { "ok" };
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
        "deleted" => "cloud.why_deleted",
        "space" => "cloud.why_space",
        "full" => "cloud.why_full",
        "busy" => "cloud.why_busy",
        "certificate" => "cloud.why_certificate",
        "offline" => "cloud.why_offline",
        "local" => "cloud.why_local",
        _ => "cloud.why_server",
    }
}

/// Returns why the sign-in of status `c` failed, in the page's language: refused in the browser, not answered in time, or the general reason for the rest.
fn failure(c: &Value) -> String {
    let e = s(c, "error");
    let why = if e.contains("access_denied") { "cloud.why_denied" } else if e.contains("nobody signed in") { "cloud.why_late" } else if e.starts_with("cloud: ") { "cloud.why_offline" } else { "cloud.why_server" };
    web_sys::console::warn_1(&e.into());
    t(why)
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

/// Reads the Cloud status again and, when it changed, redraws the top bar and the open panel; an answer read while the panel shows something the server has not confirmed yet (see `foresee`) is dropped.
async fn reload() {
    let Ok(v) = api::get("/api/cloud").await else { return };
    if BEFORE.with(|b| b.borrow().is_some()) {
        return;
    }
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
            .c(el("div.fld").c(el("a.v").a("href", &link).a("target", "_blank").a("rel", "noopener").c(&link))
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

/// Asks, right after signing in, whether to sync everything: "Connected as <name>" with the space when the Cloud said it, and two choices, Sync everything (every board of this computer and the ones created later go into the automatic sync, see `sync_all`) and Choose board by board (the default: nothing syncs now); Continue applies the choice, Esc or a click outside is the second choice.
async fn ask_dialog(c: Value) {
    let a = account(&c);
    let name = [s(&a, "name"), s(&a, "email")].into_iter().find(|v| !v.is_empty()).unwrap_or_else(|| host(&s(&c, "cloud")));
    let space = s(&a, "space");
    let sub = if space.is_empty() { t("cloud.ask_sub") } else { tf("cloud.ask_sub_space", &[("space", &space)]) };
    let count = arr(&c, "boards").len();
    let all = Rc::new(Cell::new(false));
    let out = modal({
        let all = all.clone();
        move |close| {
            let opt = |id: &'static str, title: String, small: String| {
                let all = all.clone();
                el("label.opt").c(el("input").a("type", "radio").a("name", "ask").a("id", id).flag("checked", id == "ask-each").on("change", move |_| all.set(id == "ask-all")))
                    .c(el("i")).c(el("span").c(el("b").c(title)).c(el("small").c(small)))
            };
            let go = all.clone();
            el("div.dialog.pa").a("role", "dialog").a("aria-modal", "true").a("aria-label", tf("cloud.ask_title", &[("name", &name)]))
                .c(el("div.dh2").c(head_icon("check", "#16a34a")).c(el("h3").c(tf("cloud.ask_title", &[("name", &name)]))))
                .c(el("p").c(&sub))
                .c(el("p.q#ask-q").c(t("cloud.ask_q")))
                .c(el("p").c(t("cloud.ask_why")))
                .c(el("div").a("role", "radiogroup").a("aria-labelledby", "ask-q")
                    .c(opt("ask-all", t("cloud.ask_all"), counted("cloud.ask_all_sub", count)))
                    .c(opt("ask-each", t("cloud.ask_each"), t("cloud.ask_each_sub"))))
                .c(el("div.acts").c(el("button.btn").on("click", move |_| close(json!(go.get()))).c(t("cloud.go_on"))))
                .e()
        }
    })
    .await;
    if out == json!(true) {
        sync_all(true);
    }
}

/// Puts every board of this computer, and the ones created later, into the automatic sync (`on`), or takes every one out, with one `POST /api/cloud/all`; the switches move at once and the answer is the new status, which the top bar and the open panel follow. A failure shows a toast and reads the real status again (see `act`).
fn sync_all(on: bool) {
    foresee(|c| c["boards"].as_array_mut().into_iter().flatten().for_each(|b| switched(b, on)));
    act("all".into(), json!({"on": on}));
}

/// Shows board `b` of the status in the automatic sync or out of it (`on`) and, going in, that its cards are being sent, until the server answers.
fn switched(b: &mut Value, on: bool) {
    let was = has(b, "on");
    b["on"] = json!(on);
    b["error"] = Value::Null;
    if on && !was {
        b["sending"] = json!(true);
    }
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

/// Runs Cloud action `action` with `body` (see `api::cloud`), then shows the new status, once no other action waits for its answer; a failure becomes a toast and takes back what the panel showed ahead of the server (see `foresee`). Behind AnyBoard Cloud, signing out takes the page to the Cloud's sign-in page (`/cloud/`) instead. Signing in, when the server does not open the browser itself (`opens` false), opens a blank tab in the click so the browser lets it, which `follow` sends to the consent page; the tab's `opener` is cleared so the Cloud page cannot reach this one.
fn act(action: String, body: Value) {
    if action == "login" && !has(&status(), "opens") {
        let tab = window().open_with_url_and_target("about:blank", "_blank").ok().flatten();
        if let Some(w) = &tab {
            let _ = w.set_opener(&wasm_bindgen::JsValue::NULL);
        }
        CONSENT.with(|t| *t.borrow_mut() = tab);
    }
    GOING.with(|g| g.set(g.get() + 1));
    spawn(async move {
        let answer = api::cloud(&action, &body).await;
        let last = GOING.with(|g| g.replace(g.get() - 1)) == 1;
        let before = if last { BEFORE.with(|b| b.borrow_mut().take()) } else { None };
        match answer {
            Ok(_) if action == "logout" && crate::behind() => {
                crate::mine::forget_drafts();
                crate::outbox::forget();
                let _ = window().location().set_href("/cloud/");
            }
            Ok(v) => {
                if action == "logout" {
                    toast(&t("cloud.disconnected"));
                }
                follow(&v);
                if last {
                    CLOUD.with(|c| *c.borrow_mut() = v);
                }
                crate::render_top();
                paint();
                if action == "login" {
                    watch();
                }
            }
            Err(e) => {
                toast(&tf("toast.fail", &[("err", &e.msg())]));
                if let Some(v) = before {
                    CLOUD.with(|c| *c.borrow_mut() = v);
                    crate::render_top();
                    paint();
                }
                reload().await;
            }
        }
    });
}

/// Returns the host of Cloud address `url` (`https://anyboard.ocerne.org` gives `anyboard.ocerne.org`).
fn host(url: &str) -> String {
    url.split("://").nth(1).unwrap_or(url).trim_end_matches('/').to_string()
}

/// Returns the top-bar indicator of the sync, None when nothing syncs: Synced, Syncing, Offline with how many changes wait, since which day it is stopped (see `stopped`), or Sync failed with how many boards fail; a click opens its dropdown (see `pop`).
pub fn indicator() -> Option<El> {
    let (cls, waiting, _) = state(&status())?;
    let (ic, label) = match cls {
        "ok" => ("cloud-ok", t("cloud.ok")),
        "ing" => ("sync", t("cloud.ing")),
        "err" => ("cloud-off", t("cloud.err")),
        _ => ("cloud-off", t("cloud.off")),
    };
    let label = match stopped(&status()) {
        Some(at) if at > 0.0 => tf("cloud.stopped_pill", &[("day", &day_time(at).0)]),
        Some(_) => t("cloud.stopped"),
        None => label,
    };
    let count = match cls {
        "err" if stopped(&status()).is_some() => 0,
        "err" => failing(&status()).len() as i64,
        "off" => waiting,
        _ => 0,
    };
    let badge = (count > 0).then(|| el("span.n").c(count.to_string()));
    Some(el("button.pill.sy.cfg").a("title", label.clone()).a("id", "cloud-sync").cls(if cls == "err" { "off" } else { cls }).a("aria-label", format!("{} · {label}", t("cloud.label"))).a("aria-expanded", (open_now() == "pop").to_string()).on("click", |e| {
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

/// Returns the entries of the avatar menu for Cloud status `c`, in order, as `profile_items` draws them: the head, then, signed in, My account, Computers and platforms, Spaces and teams and, when the Cloud gave its address (owners and admins), the management panel, then My deadlines, the theme, Settings and Sign out; signed out, My deadlines, Connect to the Cloud in place of everything that needs the Cloud, the theme and Settings.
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

/// Returns the items of the avatar menu, the same as the AnyBoard Cloud one, in the order of `entries`: the head (see `head`); My account, Computers and platforms (with how many the Cloud counts), Spaces and teams and the management panel, each opening its Cloud address from `links` of the status in a new tab; `deadlines`; Connect to the Cloud, which opens Settings on Cloud and starts the sign-in there (see `act`); the theme, Light or Dark, switched in place; Settings, on the tab last open; and Sign out, which disconnects.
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
                    Some(k) => menu::kbd_act("monitor", t("avatar.agents"), (k as i64).to_string(), open("agents")),
                    None => menu::icon_act("monitor", t("avatar.agents"), open("agents")),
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

/// Draws the open Settings side panel: the bar with its title, the tabs General, Appearance, Cloud, the connected platforms by name, or the one the account may connect (absent without either; Cloud shows in its place) and Agents, and the body of the tab chosen. A redraw keeps the focus and, on the same tab, the scroll.
fn paint_settings() {
    let Some(p) = by_id("settings").filter(|p| p.class_list().contains("on")) else { return };
    let c = status();
    let linked = arr(&c["account"], "platforms");
    let offers: &[Value] = if linked.is_empty() { arr(&c["account"], "offers") } else { &[] };
    let tab = TAB.with(|t| *t.borrow());
    let tab = if tab == "platforms" && linked.is_empty() && offers.is_empty() { "cloud" } else { tab };
    let names = linked.iter().chain(offers).map(|p| s(p, "name")).collect::<Vec<_>>().join(" · ");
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
        "platforms" => linked.iter().flat_map(|p| platform(p, &arr(&c, "boards"))).chain(offers.iter().flat_map(offer)).collect(),
        _ => settings(&c),
    };
    let spot = Spot::now().filter(|x| x.inside(&p));
    let top = q(&p, ".db").map_or(0, |b| b.scroll_top());
    panel::fill(&p, el("div").c(head).c(tabs), el("div.sets").c(body), None);
    if let Some(b) = q(&p, ".db").filter(|_| SHOWN.with(|x| x.replace(tab)) == tab) {
        b.set_scroll_top(top);
    }
    if let Some(x) = spot.filter(|_| focus_lost()) {
        if !x.back() {
            focus(&p);
        }
    }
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
    let wide = window().inner_width().ok().and_then(|w| w.as_f64()).unwrap_or(0.0);
    let _ = panel.set_attribute("style", &format!("top:{}px;left:{}px;right:auto", r.bottom() + 8.0, r.left().min(wide - 428.0).max(8.0)));
    let spot = Spot::now().filter(|x| x.inside(&panel));
    panel.replace_children_with_node_0();
    crate::dom::add(&panel, pop(&status()).into());
    spot.map(|x| x.back());
    let _ = panel.class_list().add_1("on");
}

/// Returns the title of the sync state of `c`, with the line under it.
fn headline(c: &Value) -> (String, String) {
    let Some((cls, waiting, last)) = state(c) else { return (String::new(), String::new()) };
    let when = if last > 0.0 { hhmm(last) } else { String::new() };
    if let Some(at) = stopped(c) {
        let (day, time) = day_time(at);
        return (if at > 0.0 { tf("cloud.stopped_since", &[("day", &day), ("time", &time)]) } else { t("cloud.stopped") }, t("cloud.stopped_why"));
    }
    match cls {
        "err" => match failing(c).as_slice() {
            [one] => (tf("cloud.err_one", &[("board", &s(one, "title"))]), tf("cloud.err_why", &[("why", &t(why(one)))])),
            many => (tf("cloud.err_many", &[("n", &many.len())]), t("cloud.err_each")),
        },
        "off" => (counted("cloud.offline_box", waiting as usize), tf("cloud.offline_since", &[("time", &when)])),
        "ing" if waiting == 0 => (t("cloud.sending"), t("cloud.never")),
        "ing" => (counted("cloud.waiting", waiting as usize), if last > 0.0 { tf("cloud.last", &[("time", &when)]) } else { t("cloud.never") }),
        _ => (t("cloud.all_synced"), if last > 0.0 { tf("cloud.last", &[("time", &when)]) } else { t("cloud.never") }),
    }
}

/// Returns the line under a board: that its cards are being sent right after its switch went on, that it was deleted in the Cloud, why its last sync failed (how many changes wait instead, when what failed is the login of the machine), how many changes wait, when it last synced, or that it stays on this computer.
fn board_line(b: &Value) -> String {
    let waiting = n(b, "pending").unwrap_or(0.0) as i64;
    if has(b, "sending") {
        return t("cloud.sending");
    }
    if s(b, "error") == "deleted" {
        return t(why(b));
    }
    if has(b, "on") && !s(b, "error").is_empty() && (s(b, "error") != "login" || waiting == 0) {
        return t(why(b));
    }
    match (has(b, "on"), waiting, n(b, "at").unwrap_or(0.0)) {
        (false, _, _) => t("cloud.board_local"),
        (true, w, _) if w > 0 => counted("cloud.board_waiting", w as usize),
        (true, _, at) if at > 0.0 => tf("cloud.board_at", &[("time", &hhmm(at))]),
        _ => t("cloud.never"),
    }
}

/// Returns the section icon (`.sec-i`, the only icon with a box) of a settings section head: glyph `name` in white on `color`.
fn head_icon(name: &str, color: &str) -> El {
    el("span.sec-i").style(format!("background:{color};color:#fff")).c(icon(name))
}

/// Returns the dropdown of the indicator: the sync state (offline, only how many changes wait), each synced board with its changes waiting, "Try now", or "Connect again" when `stopped`, and the way to the Cloud settings.
fn pop(c: &Value) -> Vec<El> {
    let (title, sub) = headline(c);
    let title = match state(c) {
        Some(("off", waiting, _)) => counted("cloud.waiting", waiting as usize),
        _ => title,
    };
    let (title, sub, go) = match stopped(c) {
        Some(at) => {
            let (day, time) = day_time(at);
            (t("cloud.stopped"), if at > 0.0 { tf("cloud.stopped_line", &[("day", &day), ("time", &time)]) } else { t("cloud.stopped_never") }, reconnect(c))
        }
        None => (title, sub, el("button.btn").on("click", |_| act("sync".into(), json!({}))).c(icon("sync")).c(t("cloud.retry"))),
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
            .c(go)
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
            .c(short(el("button.btn").on("click", move |_| {
                crate::links::open_web(&sync);
            }), "sync", t("cloud.platform_sync"))),
        el("div.hd").c(of("cloud.platform_boards")),
    ];
    let gets: Vec<String> = arr(p, "boards").iter().filter_map(|b| b.as_str().map(str::to_string)).collect();
    for (i, b) in boards.iter().enumerate().filter(|(_, b)| has(b, "on")) {
        let on = gets.contains(&s(b, "id"));
        let (pid, bid) = (n(p, "id"), s(b, "id"));
        let path = format!("platforms/{}/{}", n(p, "id").unwrap_or(0.0) as i64, crate::dom::enc(&s(b, "id")));
        out.push(el("div.bd.sub").c(head_icon("board", crate::board::SWATCHES[i % crate::board::SWATCHES.len()])).c(el("span").c(s(b, "title")).c(el("small").c(if on { t("cloud.platform_on") } else { of("cloud.platform_off") })))
            .c(el("button.tg").cls(if on { "on" } else { "" }).a("role", "switch").a("aria-checked", on.to_string()).a("aria-label", format!("{name}: {}", s(b, "title")))
                .on("click", move |_| {
                    foresee(|c| {
                        for p in c["account"]["platforms"].as_array_mut().into_iter().flatten().filter(|p| n(p, "id") == pid) {
                            if let Some(l) = p["boards"].as_array_mut() {
                                l.retain(|b| *b != json!(bid));
                                if !on {
                                    l.push(json!(bid));
                                }
                            }
                        }
                    });
                    act(path.clone(), json!({"on": !on}));
                })));
    }
    out.push(el("p.hint").c(of("cloud.platform_keep")));
    out
}

/// Returns the tab of platform `p` ({name, link}) that the account may connect and did not yet: what connecting does, and the button that opens the page of the platform where it connects.
fn offer(p: &Value) -> Vec<El> {
    let (name, link) = (s(p, "name"), s(p, "link"));
    let of = |k: &str| tf(k, &[("name", &name)]);
    vec![
        el("div.stt.in").c(head_icon("chain", "#2563eb")).c(el("div").c(el("b").c(of("cloud.offer_title"))).c(el("small").c(t("cloud.offer_sub")))),
        el("div.go").c(el("button.btn").on("click", move |_| {
            crate::links::open_web(&link);
        }).c(icon("chain")).c(of("cloud.offer_go"))),
        el("p.hint").c(of("cloud.offer_hint")),
    ]
}

/// Changes the Cloud status shown with `f` and redraws the top bar and the panel, before the server answers; the `act` that follows it settles or takes back the change.
fn foresee(f: impl FnOnce(&mut Value)) {
    BEFORE.with(|b| {
        b.borrow_mut().get_or_insert_with(status);
    });
    CLOUD.with(|c| f(&mut c.borrow_mut()));
    crate::render_top();
    paint();
}

/// Returns setting value `v` in words, only what is not also in `than` when both are lists: the text itself up to 140 characters, the title, name, id or address of each entry, the names of a map, or that there is nothing.
pub(crate) fn said(v: &Value, than: &Value) -> String {
    let one = |x: &Value| match x {
        Value::Object(m) => ["title", "name", "id", "url", "key"].iter().find_map(|k| m.get(*k)?.as_str()).unwrap_or_default().to_string(),
        Value::String(x) => x.clone(),
        x => x.to_string(),
    };
    let text = match v {
        Value::Array(l) => {
            let other: Vec<String> = than.as_array().into_iter().flatten().map(one).collect();
            let all: Vec<String> = l.iter().map(one).collect();
            let own: Vec<String> = all.iter().filter(|x| !other.contains(x)).cloned().collect();
            if own.is_empty() { all } else { own }.join(", ")
        }
        Value::Object(m) if m.get("id").is_none() => m.iter().map(|(k, x)| x.as_str().map_or_else(|| k.clone(), |x| format!("{k} {x}"))).collect::<Vec<_>>().join(", "),
        Value::Null => String::new(),
        v => one(v),
    };
    if text.is_empty() {
        return t("cloud.swap_none");
    }
    if text.chars().count() > 140 { text.chars().take(140).chain(['…']).collect() } else { text }
}

/// Returns one setting, or one field of a card, two machines changed at once (see `conflicts` in the status): the board, the card and the setting, both values with who wrote each and when, "Back to mine", which takes the lost value back, and "Fine as it is"; either takes it out of the list at once.
fn swap(x: &Value) -> El {
    let field = s(x, "field");
    let (board, seq, by) = (s(x, "board"), n(x, "seq").unwrap_or(0.0) as i64, s(x, "kept_by"));
    let line = |v: String, who: String, at: f64| el("dd").c(if at > 0.0 { format!("{v} · {who}, {}", hhmm(at)) } else { v });
    let known = ["lanes", "approval_columns", "column_templates", "bookmarks", "tag_colors", "background", "home_group", "brief", "links"].contains(&field.as_str());
    let card = s(x, "card");
    let what = if !card.is_empty() { t(&format!("f.{field}")) } else if known { t(&format!("cloud.set_{field}")) } else { field.clone() };
    let what = if card.is_empty() { what } else { format!("#{card} {} · {what}", s(x, "card_title")) };
    let path = format!("conflicts/{}/{seq}/{field}", crate::dom::enc(&board));
    let button = |b: El, back: bool, label: &str| {
        let (path, me) = (path.clone(), x.clone());
        b.a("type", "button").on("click", move |_| {
            foresee(|c| {
                if let Some(l) = c["conflicts"].as_array_mut() {
                    l.retain(|y| *y != me);
                }
            });
            act(path.clone(), json!({"back": back}));
        }).c(t(label))
    };
    el("div.trade")
        .c(el("b").c(format!("{} · {what}", s(x, "title"))))
        .c(el("small").c(if by.is_empty() { t("cloud.swap_self") } else { tf("cloud.swap_why", &[("name", &by)]) }))
        .c(el("dl")
            .c(el("dt").c(t("cloud.swap_kept"))).c(line(said(&x["kept"], &x["lost"]), if by.is_empty() { t("cloud.you") } else { by.clone() }, n(x, "kept_at").unwrap_or(0.0)))
            .c(el("dt").c(t("cloud.swap_lost"))).c(line(said(&x["lost"], &x["kept"]), t("cloud.you"), n(x, "lost_at").unwrap_or(0.0))))
        .c(el("div.ac").c(button(el("button.btn"), true, "cloud.swap_back")).c(button(el("button.cl-lk"), false, "cloud.swap_ok")))
}

/// Returns the row of board `b` ({id, title, cards}) that is only in the Cloud, with the `i`-th color: Download brings it to this machine and turns its sync on; meanwhile (`coming`) the button waits.
fn far(b: &Value, i: usize) -> El {
    let id = s(b, "id");
    let coming = has(b, "coming");
    let line = n(b, "cards").map_or_else(|| t("cloud.far"), |k| if k == 1.0 { t("cloud.far_card") } else { tf("cloud.far_cards", &[("n", &(k as i64))]) });
    let path = format!("boards/{}", crate::dom::enc(&id));
    el("div.bd.sub").c(head_icon("board", crate::board::SWATCHES[i % crate::board::SWATCHES.len()])).c(el("span").c(s(b, "title")).c(el("small").c(line)))
        .c(el("button.btn").flag("disabled", coming).a("aria-label", format!("{}: {}", t("cloud.download"), s(b, "title"))).on("click", move |_| {
            foresee(|c| {
                for b in c["remote"].as_array_mut().into_iter().flatten().filter(|b| b["id"] == json!(id)) {
                    b["coming"] = json!(true);
                }
            });
            act(path.clone(), json!({"on": true}));
        }).c(icon("import")).c(if coming { t("cloud.downloading") } else { t("cloud.download") }))
}

/// Returns the Cloud tab of the settings: behind AnyBoard Cloud, where nothing syncs, only that the page is connected to the Cloud it is served from and "Disconnect", which signs out; signed out, "Connect to the Cloud" (the button says it waits for the browser while a sign-in runs, with the last error under it) and Advanced, closed unless it was open in the panel being redrawn, with the Cloud address; signed in, the sync state with "Try now", or "Connect again" when `stopped`, the settings two machines changed at once (see `swap`), the boards that are only in the Cloud (see `far`), the boards (Sync everything, a switch that is on when every board syncs and puts all of them in the automatic sync or takes all out, then a switch per board with its glyph in a box colored by its position from the column palette) and Advanced with the address, the key in use (masked, or that the browser login signs) and "Disconnect". The account is not here: the avatar menu shows it.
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
            out.push(el("p.hint.err").a("role", "alert").c(tf("cloud.failed", &[("err", &failure(c))])));
        }
        out.push(advanced(address()));
        return out;
    }
    let (title, sub) = headline(c);
    if let Some((cls, waiting, last)) = state(c) {
        let color = match cls {
            "off" | "err" => "#e0a526",
            "ing" => "#2563eb",
            _ => "#16a34a",
        };
        let sub = if cls == "off" && last > 0.0 { tf("cloud.last", &[("time", &hhmm(last))]) } else { sub };
        let halt = stopped(c).is_some();
        let go = if halt { reconnect(c) } else { short(el("button.btn").on("click", |_| act("sync".into(), json!({}))), "sync", t("cloud.retry")) };
        out.push(el("div.stt").cls(if cls == "err" { "off" } else { cls }).cls(if halt { "halt" } else { "" }).c(head_icon(if color == "#e0a526" { "cloud-off" } else { "cloud" }, color)).c(el("div").c(el("b").c(title)).c(el("small").c(sub))).c(go));
        if halt {
            out.push(el("p.hint").c(if waiting > 0 { counted("cloud.stopped_hint", waiting as usize) } else { t("cloud.stopped_hint_none") }));
            if !s(c, "error").is_empty() {
                out.push(el("p.hint.err").a("role", "alert").c(tf("cloud.failed", &[("err", &failure(c))])));
            }
        }
    }
    let swaps = arr(c, "conflicts");
    if !swaps.is_empty() {
        out.push(el("div.hd").c(t("cloud.swaps")));
        out.extend(swaps.iter().map(swap));
    }
    let away = arr(c, "remote");
    if !away.is_empty() {
        out.push(el("div.hd").c(t("cloud.remote")));
        out.extend(away.iter().enumerate().map(|(i, b)| far(b, i)));
        out.push(el("p.hint").c(t("cloud.remote_hint")));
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
                .on("click", move |_| sync_all(!every))));
    }
    for (i, b) in boards.iter().enumerate() {
        let (id, on) = (s(b, "id"), has(b, "on"));
        let path = format!("boards/{}", crate::dom::enc(&id));
        out.push(el("div.bd.sub").c(head_icon("board", crate::board::SWATCHES[i % crate::board::SWATCHES.len()])).c(el("span").c(s(b, "title")).c(el("small").c(board_line(b))))
            .c(el("button.tg").cls(if on { "on" } else { "" }).a("role", "switch").a("aria-checked", on.to_string()).a("aria-label", s(b, "title"))
                .on("click", move |_| {
                    foresee(|c| c["boards"].as_array_mut().into_iter().flatten().filter(|b| b["id"] == json!(id)).for_each(|b| switched(b, !on)));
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
    fn a_refused_login_stops_the_sync_since_the_last_one() {
        let c = |a: Value, b: Value| json!({"signed": true, "boards": [{"id": "a", "on": true, "at": 100, "error": a}, {"id": "b", "on": true, "at": 200, "error": b}]});
        assert_eq!(stopped(&c(json!("login"), json!("login"))), Some(200.0));
        assert_eq!(stopped(&c(json!("offline"), json!("access"))), None);
        assert_eq!(stopped(&json!({"signed": true, "boards": [{"on": false, "at": 100, "error": "login"}]})), None);
        assert_eq!(stopped(&json!({"signed": true, "boards": [{"on": true, "at": 0, "error": "login"}]})), Some(0.0));
    }

    #[test]
    fn a_swapped_list_says_only_what_differs() {
        let (a, b) = (json!([{"key": "todo", "title": "A fazer"}, {"key": "r", "title": "Revisando"}]), json!([{"key": "todo", "title": "A fazer"}, {"key": "r", "title": "Em revisão"}]));
        assert_eq!(said(&a, &b), "Revisando");
        assert_eq!(said(&b, &a), "Em revisão");
        assert_eq!(said(&json!("Meta nova"), &json!("Meta")), "Meta nova");
        assert_eq!(said(&json!({"kind": "photo", "id": "lago"}), &Value::Null), "lago");
        assert_eq!(said(&json!("a".repeat(200)), &Value::Null).chars().count(), 141);
    }

    #[test]
    fn the_avatar_menu_points_to_the_cloud_with_or_without_an_account() {
        assert_eq!(entries(&json!({"signed": false})), ["head", "sep", "deadlines", "connect", "sep", "theme", "settings"]);
        let signed = |panel: Value| json!({"signed": true, "account": {"name": "Ana"}, "links": {"account": "a", "agents": "b", "teams": "c", "panel": panel}});
        assert_eq!(entries(&signed(json!("d"))), ["head", "sep", "account", "agents", "teams", "panel", "sep", "deadlines", "theme", "settings", "sep", "sign_out"]);
        assert!(!entries(&signed(json!(null))).contains(&"panel"));
    }
}
