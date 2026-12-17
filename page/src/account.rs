use crate::api::{self, ApiErr};
use crate::dom::{by_id, copy, doc, el, focus, icon, key, listen, modal, set_timeout, spawn, target_value, window, El};
use crate::i18n::{t, tf};
use crate::ui::toast;
use crate::val::{arr, get, has, n, s};
use serde_json::{json, Value};
use std::cell::RefCell;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::HtmlInputElement;

const COLORS: [&str; 8] = ["#9065b0", "#337ea9", "#d44c47", "#448361", "#d9730d", "#2d7d8a", "#c14c8a", "#787774"];
const LEVEL: [&str; 4] = ["viewer", "commenter", "editor", "admin"];

#[derive(Clone)]
enum View {
    Loading,
    Out { again: bool },
    Failed(String),
    Ready { me: Value, space: Value, titles: Value },
}

thread_local! {
    static SCREEN: RefCell<&'static str> = const { RefCell::new("conta") };
    static VIEW: RefCell<View> = const { RefCell::new(View::Loading) };
    static ESC: RefCell<Option<JsValue>> = const { RefCell::new(None) };
    static PREV: RefCell<Option<web_sys::Element>> = const { RefCell::new(None) };
}

/// Opens the account window over the page on screen `screen` (`conta` for My account, `agentes` for Agents and keys), the same window the AnyBoard Cloud shows over its boards: the side menu on the left, the screen on the right. It reads the account again each time it opens (see `load`); while open, Escape that no dialog stopped, the close button or a click on the dimmed page around it closes it (see `close`), and the focus goes back where it was.
pub(crate) fn open(screen: &'static str) {
    SCREEN.with(|s| *s.borrow_mut() = screen);
    if by_id("conta").is_none() {
        PREV.with(|p| *p.borrow_mut() = doc().active_element());
        VIEW.with(|v| *v.borrow_mut() = View::Loading);
        let w = el("div#conta.cscrim").a("role", "dialog").a("aria-label", t("conta.window")).on("click", |e| {
            if e.target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()).is_some_and(|t| t.id() == "conta") {
                close();
            }
        }).e();
        crate::dom::add(&doc().body().expect("body"), w.into());
        let f = listen(&window(), "keydown", false, |e| {
            if key(&e) == "Escape" && by_id("veil").is_none_or(|v| !v.class_list().contains("on")) {
                close();
            }
        });
        ESC.with(|x| *x.borrow_mut() = Some(f));
        spawn(load());
    }
    paint();
}

/// Closes the account window, if open, and gives the focus back to the element that had it when the window opened.
pub(crate) fn close() {
    let Some(w) = by_id("conta") else { return };
    w.remove();
    if let Some(f) = ESC.with(|x| x.borrow_mut().take()) {
        let _ = window().remove_event_listener_with_callback("keydown", f.unchecked_ref());
    }
    if let Some(p) = PREV.with(|p| p.borrow_mut().take()) {
        focus(&p);
    }
}

/// Returns where the panel routes of the Cloud answer for this page: `/cloud/api/` on the Cloud itself behind AnyBoard Cloud, else `/api/cloud/api/`, the local copy of this machine's server.
pub(crate) fn base() -> &'static str {
    if crate::behind() { "/cloud/api/" } else { "/api/cloud/api/" }
}

/// Reads the person (`me`), the space (`space`) and the titles of the boards (`/api/boards`; a failed read leaves the ids) and redraws the open window. A 401 shows the invitation to connect or sign in (see `invite`), to connect again when it says `signed` (the login of this machine lacks the account scope, `reconnect`, or the Cloud refused it); a 503 with `pending`, the local copy reading the Cloud for the first time, keeps it loading and reads again in one second; any other failure shows its message. Nothing happens when the window was closed meanwhile.
async fn load() {
    let read = async {
        let me = api::get(&format!("{}me", base())).await?;
        let space = api::get(&format!("{}space", base())).await?;
        Ok::<_, ApiErr>((me, space))
    };
    let next = match read.await {
        Ok((me, space)) => {
            let titles = api::get("/api/boards").await.map(|l| Value::Object(l.as_array().map(|a| a.iter().map(|b| (s(b, "id"), json!(s(b, "title")))).collect()).unwrap_or_default())).unwrap_or(Value::Null);
            View::Ready { me, space, titles }
        }
        Err(e) if e.status == 401 => View::Out { again: has(&e.body, "signed") },
        Err(e) if e.status == 503 && has(&e.body, "pending") => {
            set_timeout(1000, || {
                if by_id("conta").is_some() {
                    spawn(load());
                }
            });
            View::Loading
        }
        Err(e) => View::Failed(e.msg()),
    };
    if by_id("conta").is_none() {
        return;
    }
    VIEW.with(|v| *v.borrow_mut() = next);
    paint();
}

/// Sends `body` to panel route `route` of the Cloud (see `base`) and reads the account again; a failure shows a toast, and a 401 the invitation to connect.
fn send(route: String, body: Value) {
    spawn(async move {
        if let Err(e) = api::panel_post(&format!("{}{route}", base()), &body).await {
            toast(&tf("toast.fail", &[("err", &e.msg())]));
        }
        load().await;
    });
}

/// Draws the open window: the close button, the side menu (see `side`) and the screen chosen, under its title.
fn paint() {
    let Some(w) = by_id("conta") else { return };
    let screen = SCREEN.with(|s| *s.borrow());
    let view = VIEW.with(|v| v.borrow().clone());
    let title = t(if screen == "agentes" { "conta.agents" } else { "conta.title" });
    let body: Vec<El> = match &view {
        View::Loading => vec![el("p.muted").c(t("conta.loading"))],
        View::Out { again } => vec![invite(*again)],
        View::Failed(m) => vec![el("p.err").a("role", "alert").c(m)],
        View::Ready { me, space, titles } if screen == "agentes" => agents(me, space, titles),
        View::Ready { me, space, .. } => account(me, space),
    };
    w.replace_children_with_node_0();
    crate::dom::add(&w, el("div.nm")
        .c(el("button.ib.shut").a("aria-label", t("drawer.close")).a("title", t("drawer.close")).on("click", |_| close()).c(icon("x")))
        .c(side(&view, screen))
        .c(el("section").c(el("h1").c(title)).c(body))
        .into());
}

/// Returns the side menu of the window: with the account read, the head with the person's avatar, name and e-mail; the link My account, the space's name and the link Agents and keys (the one open highlighted), and Sign out at the bottom; signed out or still loading, only the two links.
fn side(view: &View, on: &'static str) -> El {
    let link = |id: &'static str, ic: &str, label: String| {
        el("a").cls(if on == id { "on" } else { "" }).a("href", "#").on("click", move |e| {
            e.prevent_default();
            open(id);
        }).c(icon(ic)).c(label)
    };
    let ready = match view {
        View::Ready { me, space, .. } => Some((me, space)),
        _ => None,
    };
    let head = ready.map(|(me, space)| {
        let m = member(me, space);
        el("div.me").c(av(&name_of(&m), "", &s(&m, "photo"))).c(el("div").c(el("b").c(name_of(&m))).c(el("span").c(s(get(me, "user"), "email"))))
    });
    let space_name = ready.map(|(_, v)| tf("conta.space", &[("name", &s(get(v, "space"), "name"))])).unwrap_or_else(|| t("conta.space_none"));
    let out = ready.map(|_| el("a").a("href", "#").on("click", |e| {
        e.prevent_default();
        sign_out();
    }).c(icon("logout")).c(t("avatar.sign_out")));
    el("aside")
        .c(el("div.sec").c(t("conta.account")))
        .c(head)
        .c(link("conta", "user", t("conta.title")))
        .c(el("div.sec").c(space_name))
        .c(link("agentes", "bot", t("conta.agents")))
        .c(el("span.sp"))
        .c(out)
}

/// Signs this machine out of the Cloud (behind AnyBoard Cloud, the browser's session, which takes the page to the Cloud's sign-in), the action of Sign out in the window, and closes the window.
fn sign_out() {
    close();
    crate::cloud::act("logout".into(), json!({}));
}

/// Returns the invitation the window shows in place of the account when the Cloud answers 401: on this computer not signed in, to connect it to the Cloud (Connect to the Cloud closes the window and starts the sign-in, see `cloud::connect`); on this computer signed in with a login that does not reach the account (`again`), to connect again (Sign in again closes the window, opens Settings on Cloud and starts a new sign-in, see `cloud::act`); behind AnyBoard Cloud, whose session ended, to sign in again on the Cloud's sign-in page (`/cloud/`).
fn invite(again: bool) -> El {
    let behind = crate::behind();
    let (title, text, label) = match (behind, again) {
        (true, _) => ("conta.relogin_title", "conta.relogin_text", "conta.sign_in"),
        (false, true) => ("conta.reconnect_title", "conta.reconnect_text", "conta.reconnect"),
        _ => ("conta.connect_title", "conta.connect_text", "cloud.connect"),
    };
    el("div.invite")
        .c(el("span.sec-i").style("background:#2563eb;color:#fff").c(icon("cloud")))
        .c(el("b").c(t(title)))
        .c(el("p").c(t(text)))
        .c(el("button.btn.pri").on("click", move |_| {
            if behind {
                let _ = window().location().set_href("/cloud/");
            } else if again {
                close();
                crate::cloud::open_settings("cloud");
                crate::cloud::act("login".into(), json!({}));
            } else {
                close();
                crate::cloud::connect();
            }
        }).c(icon("cloud")).c(t(label)))
}

/// Returns the person's member of the space in answer `space` of `/cloud/api/space` (the one whose id is the user's in answer `me` of `/cloud/api/me`), else the user of `me`.
fn member(me: &Value, space: &Value) -> Value {
    let id = get(get(me, "user"), "id");
    arr(space, "members").iter().find(|m| get(m, "id") == id).cloned().unwrap_or_else(|| get(me, "user").clone())
}

/// Returns the name shown for a person: the name, else the part of the e-mail before `@`, else `?`.
fn name_of(m: &Value) -> String {
    let name = s(m, "name");
    if !name.is_empty() {
        return name;
    }
    s(m, "email").split('@').next().filter(|x| !x.is_empty()).unwrap_or("?").to_string()
}

/// Returns the colour of `COLORS` picked from text `s`, the same for the same text: the sum of its character codes modulo the number of colours.
fn pick(s: &str) -> &'static str {
    COLORS[(s.chars().map(|c| c as usize).sum::<usize>()) % COLORS.len()]
}

/// Returns the round avatar `.av` of `title` (the square one of agents with `cls` `bot`, the small one with `s`): the photo at address `photo` filling it, else the initials of `title` (see `cloud::initials`) on its colour (see `pick`); the tooltip is `title`.
fn av(title: &str, cls: &str, photo: &str) -> El {
    let a = el("span.av").cls(cls).a("title", title);
    if photo.is_empty() {
        a.style(format!("background:{}", pick(title))).c(crate::cloud::initials(title))
    } else {
        a.style(format!("background:url('{}') center/cover", photo.replace('\'', "%27")))
    }
}

/// Returns the lockup of a row: `logo` beside `title` in bold and `sub` under it, one line without `sub`; `cls` `head` gives the larger lockup that heads a screen.
fn who(logo: El, title: String, sub: Option<String>, cls: &str) -> El {
    el("div.who").cls(if sub.is_none() { "one" } else { "" }).cls(cls).c(logo).c(el("div").c(el("b").c(title)).c(sub.map(|x| el("span").c(x))))
}

/// Returns a row of the account: `title` in bold with `sub` under it, and `act` at the right end.
fn row(title: String, sub: String, act: Option<El>) -> El {
    el("div.row").c(el("div").c(el("b").c(title)).c(el("span.d").c(sub))).c(act)
}

/// Returns how long ago epoch milliseconds `at` was, in words: now, minutes, hours, yesterday or days.
fn ago(at: f64) -> String {
    let m = ((crate::dom::now() - at) / 60000.0).round() as i64;
    if m < 1 {
        t("conta.ago_now")
    } else if m < 60 {
        tf("conta.ago_min", &[("n", &m)])
    } else if m < 1440 {
        tf("conta.ago_h", &[("n", &((m as f64 / 60.0).round() as i64))])
    } else if m < 2880 {
        t("conta.ago_yesterday")
    } else {
        tf("conta.ago_days", &[("n", &((m as f64 / 1440.0).round() as i64))])
    }
}

/// Tells the most an agent key may do and where, as the Cloud does: the boards of answer `space` it reaches (`want` `*` or a list of ids) other than those whose rule for the person's agents is `none`, each with the person's role lowered to that rule and never above editor. Returns their ids and the highest role among them, None with none.
fn reach(space: &Value, want: &Value) -> (Vec<String>, Option<&'static str>) {
    let rank = |r: &str| LEVEL.iter().position(|x| *x == r).unwrap_or(0);
    let all = want.as_str() == Some("*");
    let rows: Vec<(String, &'static str)> = arr(space, "boards").iter()
        .filter(|b| (all || want.as_array().is_some_and(|l| l.iter().any(|x| x.as_str() == Some(s(b, "board").as_str())))) && s(b, "rule") != "none")
        .map(|b| {
            let (role, rule) = (s(b, "role"), s(b, "rule"));
            let r = if !rule.is_empty() && rank(&rule) < rank(&role) { rank(&rule) } else { rank(&role) };
            (s(b, "board"), LEVEL[r.min(2)])
        })
        .collect();
    let top = rows.iter().map(|r| r.1).max_by_key(|r| rank(r));
    (rows.into_iter().map(|r| r.0).collect(), top)
}

/// Returns the command that installs the AnyBoard MCP of the Cloud at `origin` in Claude Code, for every project, signed with agent key `key`.
fn key_command(origin: &str, key: &str) -> String {
    format!("claude mcp add --scope user anyboard {origin}/mcp --header \"Authorization: Bearer {key}\"")
}

/// Returns a button of the panel, `.btn` with `kind` (`pri`, `act`, `sm`…), the icon `ic` when given before `label`, running `run` on a click.
fn btn(kind: &str, ic: Option<&str>, label: String, run: impl Fn() + 'static) -> El {
    el("button.btn").a("type", "button").cls(kind).on("click", move |_| run()).c(ic.map(icon)).c(label)
}

/// Returns the My account screen, as the Cloud draws it: the avatar, a button that changes the profile photo (a camera over it on hover and focus; the picked PNG, JPEG, GIF or WebP goes to `POST me/photo`), with the name and the role in the space; the e-mail; how to sign in, with the session and Sign out; the person's agents with an active key (each with Manage, or Create key with none), both opening Agents and keys; the agents connected by OAuth with Revoke (`POST apps/<id>/revoke`); and the message that sets Claude Code up from the Cloud's address (`origin` of `me`), with Copy.
fn account(me: &Value, space: &Value) -> Vec<El> {
    let m = member(me, space);
    let name = name_of(&m);
    let input: HtmlInputElement = el("input#photo").a("type", "file").a("accept", "image/png,image/jpeg,image/gif,image/webp").flag("hidden", true).e().unchecked_into();
    let pick_photo = input.clone();
    let on_file = input.clone();
    input.set_onchange(Some(wasm_bindgen::closure::Closure::<dyn FnMut()>::new(move || {
        if let Some(f) = on_file.files().and_then(|l| l.get(0)) {
            spawn(async move {
                if let Err(e) = api::panel_upload(&format!("{}me/photo", base()), &f).await {
                    toast(&tf("toast.fail", &[("err", &e.msg())]));
                }
                load().await;
            });
        }
    }).into_js_value().unchecked_ref()));
    let photo = el("button.ph").a("type", "button").a("aria-label", t("conta.photo")).a("title", t("conta.photo_hint")).on("click", move |_| pick_photo.click())
        .c(av(&name, "", &s(&m, "photo"))).c(icon("camera"));
    let role = t(&format!("conta.role_{}", s(space, "role")));
    let head = who(photo, name.clone(), Some(tf("conta.head_sub", &[("role", &role), ("space", &s(get(space, "space"), "name"))])), "head");
    let session = if crate::behind() { t("conta.session_web") } else { t("conta.session_here") };
    let keys: Vec<El> = arr(space, "keys").iter().filter(|k| get(k, "revoked").is_null()).map(|k| {
        let boards = match get(k, "boards").as_array() {
            Some(l) => tf("conta.boards_n", &[("n", &l.len())]),
            None => t("conta.boards_all"),
        };
        el("div.row").c(who(av(&s(k, "name"), "bot", ""), s(k, "name"), Some(tf("conta.key_line", &[("boards", &boards), ("ago", &ago(n(k, "last_used").unwrap_or(0.0)))])), ""))
            .c(btn("sm act", Some("bot"), t("conta.manage"), || open("agentes")))
    }).collect();
    let keys = if keys.is_empty() { vec![el("div.row").c(el("div").c(el("span.d").c(t("conta.no_agents")))).c(btn("sm act", Some("key"), t("conta.new_key"), || open("agentes")))] } else { keys };
    let apps: Vec<El> = arr(space, "apps").iter().map(|a| {
        let id = s(a, "id");
        el("div.row").c(who(av(&s(a, "name"), "bot", ""), s(a, "name"), Some(tf("conta.app_line", &[("since", &ago(n(a, "created").unwrap_or(0.0))), ("ago", &ago(n(a, "last_used").unwrap_or(0.0)))])), ""))
            .c(btn("sm bad", None, t("conta.revoke"), move || send(format!("apps/{id}/revoke"), json!({}))))
    }).collect();
    let msg = tf("conta.setup", &[("origin", &s(me, "origin"))]);
    let copy_msg = msg.clone();
    vec![
        el("div.row.top").c(head).c(web_sys::Element::from(input)),
        row(t("conta.email"), s(get(me, "user"), "email"), None),
        el("h2").c(t("conta.sign_in_h")),
        row(t("conta.code"), t("conta.code_sub"), None),
        row(t("conta.session"), session, Some(btn("sm act", Some("logout"), t("avatar.sign_out"), sign_out))),
        el("h2").c(t("conta.my_agents")),
        el("div").c(keys),
        el("div").c((!apps.is_empty()).then(|| el("h2").c(t("conta.apps")))).c(apps),
        el("h2").c(t("conta.claude")),
        el("p.lead").c(t("conta.claude_lead")),
        el("div.kbox.prose").c(el("span").c(&msg)).c(btn("sm pri", Some("copy"), t("welcome.copy"), move || {
            copy(&copy_msg);
            toast(&t("welcome.copied"));
        })),
    ]
}

/// Returns the Agents and keys screen, as the Cloud draws it: what a key is, the search that hides the agents whose name does not hold the text, Create key (see `new_key`), the table of the person's keys (agent with owner and last use, owner, what it may do at most, see `reach`, the key's prefix, last use, and Revoke, `POST keys/<id>/revoke`, or Revoked) or that there is none, and the rules of the space, shown but not yet adjustable.
fn agents(me: &Value, space: &Value, titles: &Value) -> Vec<El> {
    let m = member(me, space);
    let owner = name_of(&m);
    let rows: Vec<El> = arr(space, "keys").iter().map(|k| {
        let (_, top) = reach(space, get(k, "boards"));
        let used = ago(n(k, "last_used").unwrap_or(0.0));
        let id = s(k, "id");
        let end = if get(k, "revoked").is_null() {
            btn("sm bad", None, t("conta.revoke"), move || send(format!("keys/{id}/revoke"), json!({})))
        } else {
            el("span.tag.t-red").c(t("conta.revoked"))
        };
        el("tr").a("data-text", s(k, "name").to_lowercase())
            .c(el("td").c(who(av(&s(k, "name"), "bot", ""), s(k, "name"), Some(tf("conta.key_of", &[("name", &owner), ("ago", &used)])), "")))
            .c(el("td.hm").c(who(av(&owner, "s", &s(&m, "photo")), owner.clone(), None, "")))
            .c(el("td.hm").c(match top {
                Some(r) => el("span.tag.t-agent").c(t(&format!("conta.can_{r}"))),
                None => el("span.muted").c("—"),
            }))
            .c(el("td.hm").c(el("code.k").c(format!("{}…", s(k, "prefix")))))
            .c(el("td.hm.muted").c(used))
            .c(el("td.r").c(end))
    }).collect();
    let rows = if rows.is_empty() { vec![el("tr").c(el("td.muted").a("colspan", "6").c(t("conta.no_keys")))] } else { rows };
    let search = el("input").a("placeholder", t("conta.search")).a("aria-label", t("conta.search")).on("input", |e| {
        let q = target_value(&e).to_lowercase();
        for r in crate::dom::qsa(&doc().into(), "#conta tr[data-text]") {
            let _ = r.toggle_attribute_with_force("hidden", !r.get_attribute("data-text").unwrap_or_default().contains(&q));
        }
    });
    let (me, space, titles) = (me.clone(), space.clone(), titles.clone());
    let head: Vec<El> = ["conta.col_agent", "conta.col_owner", "conta.col_can", "conta.col_key", "conta.col_used"].iter().enumerate().map(|(i, k)| el(if i == 0 { "th" } else { "th.hm" }).c(t(k))).chain([el("th")]).collect();
    let fixed = |title: &str, sub: &str, value: &str, why: &str| row(t(title), t(sub), Some(el("select.r0").flag("disabled", true).a("title", t(why)).a("aria-label", t(title)).c(el("option").c(t(value)))));
    vec![
        el("p.lead").c(t("conta.agents_lead")),
        el("div.tool").c(el("label.in").c(icon("search")).c(search)).c(el("span.sp")).c(btn("pri", Some("key"), t("conta.new_key"), move || spawn(new_key(me.clone(), space.clone(), titles.clone()))).a("id", "new-key")),
        el("table").c(el("thead").c(el("tr").c(head))).c(el("tbody").c(rows)),
        el("h2").c(t("conta.rules")),
        fixed("conta.rule_who", "conta.rule_who_sub", "conta.rule_who_v", "conta.rule_who_why"),
        fixed("conta.rule_idle", "conta.rule_idle_sub", "conta.rule_idle_v", "conta.rule_idle_why"),
    ]
}

/// Returns a dialog of the window, as the Cloud draws it: the heading `title` with a close button, `body`, an error line (`p.err`, empty) and `foot` with the actions; `close` closes it.
fn dialog(title: &str, body: Vec<El>, foot: Vec<El>, close: crate::dom::Close) -> El {
    el("div.dlg").a("role", "dialog").a("aria-modal", "true").a("aria-label", title)
        .c(el("div.hd").c(el("h3").c(title)).c(el("button.ib").a("type", "button").a("aria-label", t("drawer.close")).on("click", move |_| close(Value::Null)).c(icon("x"))))
        .c(el("div.bd").c(body).c(el("p.err").a("role", "alert")))
        .c(el("div.ft").c(foot))
}

/// Asks for a new agent key in a dialog (the agent's name, letters, digits, `.`, `_` and `-` up to 20, and the boards it reaches: all of the person's or one of `titles`) and creates it with `POST keys` `{name, boards}`; an error stays in the dialog. Once made, the same window shows it once (see `made`) and reads the account again.
async fn new_key(me: Value, space: Value, titles: Value) {
    let boards: Vec<El> = std::iter::once(el("option").a("value", "*").c(t("conta.boards_all_opt")))
        .chain(arr(&space, "boards").iter().map(|b| {
            let id = s(b, "board");
            let title = Some(s(&titles, &id)).filter(|x| !x.is_empty()).unwrap_or_else(|| id.clone());
            el("option").a("value", &id).c(title)
        }))
        .collect();
    let out = modal(move |close| {
        let c2 = close.clone();
        let submit = move || {
            let Some(name) = by_id("key-name").map(|i| i.unchecked_into::<HtmlInputElement>()) else { return };
            if !name.report_validity() {
                return;
            }
            let pick = by_id("key-boards").map(|s| s.unchecked_into::<web_sys::HtmlSelectElement>().value()).unwrap_or_else(|| "*".into());
            let boards = if pick == "*" { json!("*") } else { json!([pick]) };
            let (name, close) = (name.value(), c2.clone());
            spawn(async move {
                match api::panel_post(&format!("{}keys", base()), &json!({"name": name, "boards": boards})).await {
                    Ok(v) => close(json!({"name": name, "boards": boards, "key": s(&v, "key")})),
                    Err(e) => {
                        if let Some(p) = crate::dom::qs("#veil .dlg .err") {
                            p.set_text_content(Some(&e.msg()));
                        }
                    }
                }
            });
        };
        let go = submit.clone();
        dialog(&t("conta.new_key"), vec![
            el("label.f").c(t("conta.key_name")).c(el("div.fi.foc").c(el("input#key-name").a("placeholder", "claude-notebook").flag("required", true).a("maxlength", "20").a("pattern", "[A-Za-z0-9][A-Za-z0-9._\\-]*").on("keydown", move |e| {
                if key(&e) == "Enter" {
                    e.prevent_default();
                    go();
                }
            }))),
            el("label.f").c(t("conta.key_boards")).c(el("div.fi").c(el("select#key-boards").c(boards))),
            el("div.note.blue").c(icon("info")).c(el("div").c(t("conta.key_note"))),
        ], vec![
            btn("", None, t("ui.cancel"), { let c = close.clone(); move || c(Value::Null) }),
            btn("pri", None, t("conta.new_key"), submit),
        ], close)
        .e()
    })
    .await;
    if !out.is_null() {
        load().await;
        made(&me, &space, &titles, &out).await;
    }
}

/// Shows key `d` (`{name, boards, key}`) just made, the only time it shows: the command that installs it in the agent with Copy command, sending it by e-mail, Copy only the key, that it shows only now, which boards of `space` it reaches and up to what (see `reach`), and its owner.
async fn made(me: &Value, space: &Value, titles: &Value, d: &Value) {
    let cmd = key_command(&s(me, "origin"), &s(d, "key"));
    let (ids, top) = reach(space, get(d, "boards"));
    let names: Vec<String> = ids.iter().map(|b| Some(s(titles, b)).filter(|x| !x.is_empty()).unwrap_or_else(|| b.clone())).collect();
    let list = match names.as_slice() {
        [] => t("conta.reach_none"),
        [one] => one.clone(),
        [rest @ .., last] => tf("conta.reach_and", &[("list", &rest.join(", ")), ("last", last)]),
    };
    let scope = match top {
        Some(r) => tf("conta.reach_up_to", &[("list", &list), ("role", &t(&format!("conta.can_long_{r}")))]),
        None => list,
    };
    let name = s(d, "name");
    let mail = format!("mailto:?subject={}&body={}", String::from(js_sys::encode_uri_component(&tf("conta.mail_subject", &[("name", &name)]))), String::from(js_sys::encode_uri_component(&tf("conta.mail_body", &[("name", &name), ("cmd", &cmd)]))));
    let (key_text, owner) = (s(d, "key"), name_of(&member(me, space)));
    modal(move |close| {
        let c = cmd.clone();
        dialog(&tf("conta.made", &[("name", &name)]), vec![
            el("p.kl").c(t("conta.made_lead")),
            el("div.kcmd").c(el("code").c(&cmd)).c(btn("pri", Some("copy"), t("conta.copy_cmd"), move || {
                copy(&c);
                toast(&t("welcome.copied"));
            })),
            el("div.kalt").c(el("a.btn.act").a("href", &mail).c(icon("mail")).c(t("conta.send_mail"))).c(btn("act", Some("key"), t("conta.copy_key"), move || {
                copy(&key_text);
                toast(&t("welcome.copied"));
            })),
            el("p.kwarn").c(icon("info")).c(t("conta.made_warn")),
            el("div.kscope").c(el("span").c(t("conta.reach"))).c(el("b").c(scope)).c(el("span.tag.t-yellow").c(tf("conta.owner", &[("name", &owner)]))),
        ], vec![
            el("span.l").c(icon("shield")).c(t("conta.made_foot")),
            btn("", None, t("conta.done"), { let c = close.clone(); move || c(Value::Null) }),
        ], close)
        .e()
    })
    .await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_reaches_the_boards_asked_never_above_editor_and_never_where_the_rule_is_none() {
        let space = json!({"boards": [
            {"board": "a", "role": "admin", "rule": null},
            {"board": "b", "role": "editor", "rule": "viewer"},
            {"board": "c", "role": "viewer", "rule": "none"},
        ]});
        assert_eq!(reach(&space, &json!("*")), (vec!["a".to_string(), "b".to_string()], Some("editor")));
        assert_eq!(reach(&space, &json!(["b"])), (vec!["b".to_string()], Some("viewer")));
        assert_eq!(reach(&space, &json!(["c"])), (vec![], None));
    }

    #[test]
    fn the_key_command_installs_the_mcp_of_the_cloud_signed_with_the_key() {
        assert_eq!(key_command("https://c.example.test", "ab_live_X"), "claude mcp add --scope user anyboard https://c.example.test/mcp --header \"Authorization: Bearer ab_live_X\"");
    }

    #[test]
    fn the_pending_invites_come_one_per_e_mail_with_every_board_and_the_latest_sender() {
        let space = json!({"boards": [
            {"board": "a", "invites": [{"email": "eva@x.test", "role": "viewer", "by": 1, "sent": 10.0}]},
            {"board": "b", "invites": [{"email": "eva@x.test", "role": "editor", "by": 2, "sent": 20.0}, {"email": "rui@x.test", "role": "viewer", "by": 1, "sent": 5.0}]},
        ]});
        let got = pending_guests(&space);
        assert_eq!(got.len(), 2);
        assert_eq!((got[0].email.as_str(), got[0].by, got[0].sent), ("eva@x.test", 2, 20.0));
        assert_eq!(got[0].boards, vec![("a".to_string(), "viewer".to_string()), ("b".to_string(), "editor".to_string())]);
        assert_eq!(got[1].email, "rui@x.test");
    }

    #[test]
    fn a_board_opens_for_its_people_its_teams_the_space_admins_and_with_space_access_every_member_but_guests() {
        let space = json!({
            "members": [{"id": 1, "role": "owner"}, {"id": 2, "role": "admin"}, {"id": 3, "role": "member"}, {"id": 4, "role": "guest"}, {"id": 5, "role": "member"}],
            "teams": [{"id": 7, "members": [3]}],
        });
        let invited = json!({"access": "invited", "grants": [{"kind": "team", "subject": 7}, {"kind": "user", "subject": 4}]});
        assert_eq!(opens(&space, &invited), vec![4, 3, 1, 2]);
        let all = json!({"access": "space", "grants": []});
        assert_eq!(opens(&space, &all), vec![1, 2, 3, 5]);
    }

    #[test]
    fn owners_and_admins_manage_people_and_teams_and_others_land_on_board_access() {
        assert_eq!(allowed("pessoas", "owner"), "pessoas");
        assert_eq!(allowed("time", "admin"), "time");
        assert_eq!(allowed("pessoas", "member"), "acesso");
        assert_eq!(allowed("times", "guest"), "acesso");
        assert_eq!(allowed("quadro", "member"), "quadro");
        assert_eq!(teams_screen("admin"), "times");
        assert_eq!(teams_screen("member"), "acesso");
    }

    #[test]
    fn board_tags_show_two_and_count_the_rest() {
        assert_eq!(tags_shown(&["a".into(), "b".into(), "c".into(), "d".into()]), (vec!["a".to_string(), "b".to_string()], 2));
        assert_eq!(tags_shown(&["a".into()]), (vec!["a".to_string()], 0));
    }

    #[test]
    fn a_person_without_a_name_shows_the_start_of_the_e_mail() {
        assert_eq!(name_of(&json!({"name": "Ana Souza", "email": "ana@x.test"})), "Ana Souza");
        assert_eq!(name_of(&json!({"name": "", "email": "ana@x.test"})), "ana");
        assert_eq!(name_of(&json!({})), "?");
    }
}
