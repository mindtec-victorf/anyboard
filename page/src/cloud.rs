use crate::api;
use crate::dom::{by_id, el, focus, icon, q, set_timeout, spawn, window, El};
use crate::i18n::{t, tf};
use crate::menu::{self, Item};
use crate::ui::toast;
use crate::val::{arr, has, n, s};
use serde_json::{json, Value};
use std::cell::RefCell;

thread_local! {
    static CLOUD: RefCell<Value> = const { RefCell::new(Value::Null) };
    static OPEN: RefCell<&'static str> = const { RefCell::new("") };
    static TIMER: RefCell<i32> = const { RefCell::new(0) };
}

/// Returns the last Cloud status read from `GET /api/cloud`.
fn status() -> Value {
    CLOUD.with(|c| c.borrow().clone())
}

/// Returns which Cloud panel is open: `pop` (the indicator's), `settings` or "" for none.
fn open_now() -> &'static str {
    OPEN.with(|o| *o.borrow())
}

/// Returns epoch seconds `at` as the local time `HH:MM`.
fn hhmm(at: f64) -> String {
    let d = js_sys::Date::new(&(at * 1000.0).into());
    format!("{:02}:{:02}", d.get_hours(), d.get_minutes())
}

/// Returns the sync state of status `c` for the indicator: None when not signed in or no board syncs, else (class `ok`, `ing` or `off`, events waiting on the synced boards, the last time one synced, 0 for never). Offline means the last round failed after the last sync.
pub fn state(c: &Value) -> Option<(&'static str, i64, f64)> {
    let on: Vec<Value> = arr(c, "boards").iter().filter(|b| has(b, "on")).cloned().collect();
    if !has(c, "signed") || on.is_empty() {
        return None;
    }
    let waiting: i64 = on.iter().map(|b| n(b, "pending").unwrap_or(0.0) as i64).sum();
    let last = on.iter().filter_map(|b| n(b, "at")).fold(0.0, f64::max);
    let cls = if n(c, "failed").unwrap_or(0.0) > last { "off" } else if waiting > 0 { "ing" } else { "ok" };
    Some((cls, waiting, last))
}

/// Reads the Cloud status again and, when it changed, redraws the top bar and the open panel.
async fn reload() {
    let Ok(v) = api::get("/api/cloud").await else { return };
    let prev = status();
    if v != prev {
        CLOUD.with(|c| *c.borrow_mut() = v.clone());
        if !prev.is_null() && !has(&prev, "signed") && has(&v, "signed") {
            toast(&tf("cloud.connected", &[("cloud", &host(&s(&v, "cloud")))]));
        }
        crate::render_top();
        paint();
    }
}

/// Starts the Cloud part of the page: keeps the status current (see `watch`) and closes the open panel on a click outside it.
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

/// Runs Cloud action `action` with `body` (see `api::cloud`), then shows the new status; a failure becomes a toast.
fn act(action: String, body: Value) {
    spawn(async move {
        match api::cloud(&action, &body).await {
            Ok(v) => {
                if action == "logout" {
                    toast(&t("cloud.disconnected"));
                }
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

/// Returns the top-bar indicator of the sync, None when nothing syncs: Synced, Syncing or Offline with how many changes wait; a click opens its dropdown (see `pop`).
pub fn indicator() -> Option<El> {
    let (cls, waiting, _) = state(&status())?;
    let (ic, label) = match cls {
        "ok" => ("cloud-ok", t("cloud.ok")),
        "ing" => ("sync", t("cloud.ing")),
        _ => ("cloud-off", t("cloud.off")),
    };
    let badge = (cls == "off" && waiting > 0).then(|| el("span.n").c(waiting.to_string()));
    Some(el("button.pill.sy").a("id", "cloud-sync").cls(cls).a("aria-label", t("cloud.label")).a("aria-expanded", (open_now() == "pop").to_string()).on("click", |e| {
        e.stop_propagation();
        toggle("pop");
    }).c(icon(ic)).c(label).c(badge))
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

/// Returns the initials of the person signed in to the Cloud, None when not signed in or the status carries no name.
pub fn avatar_initials() -> Option<String> {
    let c = status();
    Some(initials(&s(&c, "name"))).filter(|i| has(&c, "signed") && !i.is_empty())
}

/// Returns the items of the avatar menu: with the Cloud connected, the person's name and email on top (the Cloud address when the status carries no name), then My account and Notices (each opens the Cloud in a new tab), `deadlines` and Sign out (which disconnects); not connected, `deadlines` alone.
pub fn profile_items(deadlines: Item) -> Vec<Item> {
    let c = status();
    if !has(&c, "signed") {
        return vec![deadlines];
    }
    let url = s(&c, "cloud");
    let name = Some(s(&c, "name")).filter(|n| !n.is_empty()).unwrap_or_else(|| host(&url));
    let who = el("div.mwho").c(el("span.mav").c(initials(&name))).c(el("div").c(el("b").c(name)).c(el("small").c(s(&c, "email"))));
    let open = |u: String| move || {
        let _ = window().open_with_url_and_target(&u, "_blank");
    };
    vec![
        Item::Raw(who),
        Item::Sep,
        menu::icon_act("user", t("avatar.account"), open(url.clone())),
        deadlines,
        menu::icon_act("bell", t("avatar.notices"), open(url)),
        Item::Sep,
        menu::icon_act("logout", t("avatar.sign_out"), || act("logout".into(), json!({}))),
    ]
}

/// Returns the gear of the top bar that opens the settings with the Cloud (see `settings`).
pub fn gear() -> El {
    let on = open_now() == "settings";
    el("button.pill.gear").a("id", "cloud-gear").cls(if on { "on" } else { "" }).a("aria-label", t("cloud.settings")).a("title", t("cloud.settings")).a("aria-expanded", on.to_string()).on("click", |e| {
        e.stop_propagation();
        toggle("settings");
    }).c(icon("gear"))
}

/// Opens panel `which` (`pop` or `settings`), or closes it when it is the one open.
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

/// Draws the open Cloud panel under its trigger in the top bar (a dropdown, never a dialog), or hides it.
fn paint() {
    let Some(panel) = by_id("cloud") else { return };
    let which = open_now();
    let trigger = by_id(if which == "pop" { "cloud-sync" } else { "cloud-gear" });
    let (Some(tr), false) = (trigger, which.is_empty()) else {
        let _ = panel.class_list().remove_1("on");
        if which == "pop" {
            OPEN.with(|o| *o.borrow_mut() = "");
        }
        return;
    };
    let r = tr.get_bounding_client_rect();
    let w = window().inner_width().ok().and_then(|v| v.as_f64()).unwrap_or(0.0);
    let place = if which == "pop" { format!("left:{}px;right:auto", r.left().max(8.0)) } else { format!("right:{}px;left:auto", (w - r.right()).max(8.0)) };
    let _ = panel.set_attribute("style", &format!("top:{}px;{place}", r.bottom() + 8.0));
    let c = status();
    panel.replace_children_with_node_0();
    let body = if which == "pop" { pop(&c) } else { settings(&c) };
    crate::dom::add(&panel, body.into());
    let _ = panel.class_list().add_1("on");
}

/// Returns the title of the sync state of `c`, with the line under it.
fn headline(c: &Value) -> (String, String) {
    let Some((cls, waiting, last)) = state(c) else { return (String::new(), String::new()) };
    let when = if last > 0.0 { hhmm(last) } else { String::new() };
    match cls {
        "off" => (tf("cloud.offline_box", &[("n", &waiting)]), tf("cloud.offline_since", &[("time", &when)])),
        "ing" => (tf("cloud.waiting", &[("n", &waiting)]), if last > 0.0 { tf("cloud.last", &[("time", &when)]) } else { t("cloud.never") }),
        _ => (t("cloud.all_synced"), if last > 0.0 { tf("cloud.last", &[("time", &when)]) } else { t("cloud.never") }),
    }
}

/// Returns the line under a board: how many changes wait, when it last synced, or that it stays on this computer.
fn board_line(b: &Value) -> String {
    let waiting = n(b, "pending").unwrap_or(0.0) as i64;
    match (has(b, "on"), waiting, n(b, "at").unwrap_or(0.0)) {
        (false, _, _) => t("cloud.board_local"),
        (true, w, _) if w > 0 => tf("cloud.board_waiting", &[("n", &w)]),
        (true, _, at) if at > 0.0 => tf("cloud.board_at", &[("time", &hhmm(at))]),
        _ => t("cloud.never"),
    }
}

/// Returns the icon box of a section head, the only place an icon keeps a coloured background.
fn head_icon(name: &str, color: &str) -> El {
    el("span.cb").style(format!("background:{color}")).c(icon(name))
}

/// Returns the dropdown of the indicator: the sync state, each synced board with its changes waiting, "Try now" and the way to the Cloud settings.
fn pop(c: &Value) -> Vec<El> {
    let (title, sub) = headline(c);
    let color = match state(c).map(|s| s.0) {
        Some("off") => "#e0a526",
        Some("ing") => "#2563eb",
        _ => "#16a34a",
    };
    let rows: Vec<El> = arr(c, "boards").iter().filter(|b| has(b, "on")).map(|b| el("div.it").c(icon("board")).c(el("span").c(s(b, "title"))).c(el("small").c(board_line(b)))).collect();
    vec![
        el("div.ti").c(head_icon(if color == "#e0a526" { "cloud-off" } else { "cloud" }, color)).c(el("span").c(title).c(el("small").c(sub))),
        el("hr"),
        el("div.its").c(rows),
        el("div.ac")
            .c(el("button.btn.g").on("click", |_| act("sync".into(), json!({}))).c(icon("sync")).c(t("cloud.retry")))
            .c(el("button.lk").on("click", |e| {
                e.stop_propagation();
                toggle("settings");
            }).c(t("cloud.title"))),
    ]
}

/// Returns the Cloud settings: signed out, the address and "Connect to the Cloud" (with the wait for the browser and the last error); signed in, the sync state with "Try now", the address, the account with "Disconnect" and a switch per board that puts it in the automatic sync.
fn settings(c: &Value) -> Vec<El> {
    let cloud = s(c, "cloud");
    let mut out = vec![el("div.cp-h").c(el("h4").c(t("cloud.title"))).c(el("button.x").a("aria-label", t("ui.close")).on("click", |_| close()).c(icon("x")))];
    let address = vec![el("div.hd").c(head_icon("globe", "#0891b2")).c(t("cloud.address")), el("div.fld").c(el("span.v").c(&cloud))];
    if !has(c, "signed") {
        let waiting = has(c, "connecting");
        let btn = el("button.btn").flag("disabled", waiting).on("click", |_| act("login".into(), json!({}))).c(icon("cloud")).c(if waiting { t("cloud.connecting") } else { t("cloud.connect") });
        out.push(el("div.stt.in").c(head_icon("cloud", "#2563eb")).c(el("div").c(el("b").c(t("cloud.connect_title"))).c(el("small").c(t("cloud.connect_sub")))));
        out.extend(address);
        out.push(el("div.go").c(btn));
        if waiting && !s(c, "start").is_empty() {
            out.push(el("p.hint").c(tf("cloud.open_hint", &[("url", &s(c, "start"))])));
        }
        if !s(c, "error").is_empty() {
            out.push(el("p.hint.err").a("role", "alert").c(tf("cloud.failed", &[("err", &s(c, "error"))])));
        }
        return out;
    }
    let (title, sub) = headline(c);
    if !title.is_empty() {
        let cls = state(c).map_or("ok", |s| s.0);
        let color = match cls {
            "off" => "#e0a526",
            "ing" => "#2563eb",
            _ => "#16a34a",
        };
        out.push(el("div.stt").cls(cls).c(head_icon(if cls == "off" { "cloud-off" } else { "cloud" }, color)).c(el("div").c(el("b").c(title)).c(el("small").c(sub)))
            .c(el("button.btn.g").on("click", |_| act("sync".into(), json!({}))).c(icon("sync")).c(t("cloud.retry"))));
    }
    out.extend(address);
    out.push(el("div.hd").c(head_icon("user", "#7b61ff")).c(t("cloud.account")));
    out.push(el("div.fld").c(el("span.who").c(icon("check")).c(tf("cloud.connected", &[("cloud", &host(&cloud))])))
        .c(el("button").on("click", |_| act("logout".into(), json!({}))).c(t("cloud.disconnect"))));
    out.push(el("div.hd").c(head_icon("sync", "#16a34a")).c(t("cloud.boards")));
    let boards = arr(c, "boards");
    if boards.is_empty() {
        out.push(el("p.hint").c(t("cloud.no_boards")));
    }
    for b in boards {
        let (id, on) = (s(b, "id"), has(b, "on"));
        let path = format!("boards/{}", crate::dom::enc(&id));
        out.push(el("div.bd").c(icon("board")).c(el("span").c(s(b, "title")).c(el("small").c(board_line(b))))
            .c(el("button.tg").cls(if on { "on" } else { "" }).a("role", "switch").a("aria-checked", on.to_string()).a("aria-label", s(b, "title"))
                .on("click", move |e| {
                    if let Some(t) = e.current_target().and_then(|t| wasm_bindgen::JsCast::dyn_into::<web_sys::Element>(t).ok()) {
                        let _ = t.set_attribute("disabled", "");
                    }
                    act(path.clone(), json!({"on": !on}));
                })));
    }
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
}
