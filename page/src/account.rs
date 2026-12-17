use crate::api::{self, ApiErr};
use crate::dom::{by_id, clear_timeout, copy, doc, el, enc, focus, icon, key, listen, modal, set_timeout, spawn, target_value, window, El};
use crate::i18n::{t, tf};
use crate::menu::{self, Item};
use crate::ui::toast;
use crate::val::{arr, get, has, n, s};
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use wasm_bindgen::{JsCast, JsValue};
use web_sys::{Element, HtmlInputElement};

const COLORS: [&str; 8] = ["#9065b0", "#337ea9", "#d44c47", "#448361", "#d9730d", "#2d7d8a", "#c14c8a", "#787774"];
const TAGS: [&str; 8] = ["t-purple", "t-blue", "t-red", "t-orange", "t-green", "t-pink", "t-yellow", "t-gray"];
const LEVEL: [&str; 4] = ["viewer", "commenter", "editor", "admin"];
const MANAGED: [&str; 4] = ["pessoas", "convidados", "times", "time"];

#[derive(Clone)]
enum View {
    Loading,
    Out { again: bool },
    Failed(String),
    Ready { me: Value, space: Value, titles: Value },
}

thread_local! {
    static SCREEN: RefCell<&'static str> = const { RefCell::new("conta") };
    static ARG: RefCell<String> = const { RefCell::new(String::new()) };
    static LINK: RefCell<Option<String>> = const { RefCell::new(None) };
    static VIEW: RefCell<View> = const { RefCell::new(View::Loading) };
    static ESC: RefCell<Option<JsValue>> = const { RefCell::new(None) };
    static PREV: RefCell<Option<web_sys::Element>> = const { RefCell::new(None) };
}

/// Opens the account window over the page on screen `screen` with no argument (see `show`).
pub(crate) fn open(screen: &'static str) {
    show(screen, String::new());
}

/// Opens the account window over the page on screen `screen`, the same window the AnyBoard Cloud shows over its boards: the side menu on the left, the screen on the right. Screens: `conta` My account, `agentes` Agents and keys, `pessoas` People (members), `convidados` People (guests), `times` Teams, `time` one team (`arg` its id), `acesso` Board access, `quadro` who opens one board (`arg` its id), `novo` New space. Owners and admins of the space see every screen; anyone else asking for People or Teams gets Board access (see `allowed`). Showing a screen forgets the invite link made on the last one. It reads the account again each time the window opens (see `load`); while open, Escape that no dialog stopped, the close button or a click on the dimmed page around it closes it (see `close`), and the focus goes back where it was.
fn show(screen: &'static str, arg: String) {
    SCREEN.with(|s| *s.borrow_mut() = screen);
    ARG.with(|a| *a.borrow_mut() = arg);
    LINK.with(|l| *l.borrow_mut() = None);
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
    send_all(vec![(route, body)], None);
}

/// Sends each `(route, body)` of `list` to the panel of the Cloud in order (see `base`), stopping at the first that fails with a toast saying why; when all went through and `next` names a screen, the window moves to it. Then it reads the account again, which redraws the window (a 401 shows the invitation to connect).
fn send_all(list: Vec<(String, Value)>, next: Option<&'static str>) {
    spawn(async move {
        let mut ok = true;
        for (route, body) in list {
            if let Err(e) = api::panel_post(&format!("{}{route}", base()), &body).await {
                toast(&tf("toast.fail", &[("err", &e.msg())]));
                ok = false;
                break;
            }
        }
        if let Some(screen) = next.filter(|_| ok) {
            SCREEN.with(|s| *s.borrow_mut() = screen);
            ARG.with(|a| a.borrow_mut().clear());
        }
        load().await;
    });
}

/// Draws the open window: the close button, the side menu (see `side`) and the screen chosen (see `show`; with the account read, the one the person's role allows, see `allowed`), under its title.
fn paint() {
    let Some(w) = by_id("conta") else { return };
    let asked = SCREEN.with(|s| *s.borrow());
    let arg = ARG.with(|a| a.borrow().clone());
    let view = VIEW.with(|v| v.borrow().clone());
    let screen = match &view {
        View::Ready { space, .. } => allowed(asked, &s(space, "role")),
        _ => asked,
    };
    let title = t(match screen {
        "agentes" => "conta.agents",
        "pessoas" | "convidados" => "conta.people",
        "times" | "time" => "conta.teams",
        "acesso" | "quadro" => "conta.access",
        "novo" => "conta.new_space",
        _ => "conta.title",
    });
    let body: Vec<El> = match &view {
        View::Loading => vec![el("p.muted").c(t("conta.loading"))],
        View::Out { again } => vec![invite(*again)],
        View::Failed(m) => vec![el("p.err").a("role", "alert").c(m)],
        View::Ready { me, space, titles } => match screen {
            "agentes" => agents(me, space, titles),
            "pessoas" => people(me, space),
            "convidados" => guests(me, space, titles),
            "times" => teams(space),
            "time" => team(space, titles, &arg),
            "acesso" => access(space, titles),
            "quadro" => board_access(space, titles, &arg),
            "novo" => new_space(),
            _ => account(me, space),
        },
    };
    w.replace_children_with_node_0();
    crate::dom::add(&w, el("div.nm")
        .c(el("button.ib.shut").a("aria-label", t("drawer.close")).a("title", t("drawer.close")).on("click", |_| close()).c(icon("x")))
        .c(side(&view, screen))
        .c(el("section").c(el("h1").c(title)).c(body))
        .into());
}

/// Returns the side menu of the window, as the Cloud draws it: with the account read, the head with the person's avatar, name and e-mail and the link My account; under the space's name, People and Teams (owners and admins only), Board access and Agents and keys; Switch space with each other space of the person (a click moves the account there, `POST spaces/<id>/use`); at the bottom New space and Sign out. The link of the screen open is highlighted (People also for its guests, Teams for one team, Board access for one board). Signed out or still loading, only My account and Agents and keys.
fn side(view: &View, screen: &'static str) -> El {
    let on = match screen {
        "convidados" => "pessoas",
        "time" => "times",
        "quadro" => "acesso",
        x => x,
    };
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
    let manage = ready.is_some_and(|(_, v)| manages(&s(v, "role")));
    let others: Vec<El> = ready.map(|(me, _)| arr(me, "spaces").iter().filter(|x| get(x, "id") != get(me, "space")).map(|x| {
        let id = s(x, "id");
        el("a").a("href", "#").on("click", move |e| {
            e.prevent_default();
            send(format!("spaces/{id}/use"), json!({}));
        }).c(sq(&s(x, "name")).cls("xs")).c(s(x, "name"))
    }).collect()).unwrap_or_default();
    el("aside")
        .c(el("div.sec").c(t("conta.account")))
        .c(head)
        .c(link("conta", "user", t("conta.title")))
        .c(el("div.sec").c(space_name))
        .c(manage.then(|| link("pessoas", "users", t("conta.people"))))
        .c(manage.then(|| link("times", "teams", t("conta.teams"))))
        .c(ready.map(|_| link("acesso", "padlock", t("conta.access"))))
        .c(link("agentes", "bot", t("conta.agents")))
        .c((!others.is_empty()).then(|| el("div.sec").c(t("conta.switch"))))
        .c(others)
        .c(el("span.sp"))
        .c(ready.map(|_| link("novo", "plus", t("conta.new_space"))))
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
    let (me, space, titles) = (me.clone(), space.clone(), titles.clone());
    let head: Vec<El> = ["conta.col_agent", "conta.col_owner", "conta.col_can", "conta.col_key", "conta.col_used"].iter().enumerate().map(|(i, k)| el(if i == 0 { "th" } else { "th.hm" }).c(t(k))).chain([el("th")]).collect();
    let fixed = |title: &str, sub: &str, value: &str, why: &str| row(t(title), t(sub), Some(el("select.r0").flag("disabled", true).a("title", t(why)).a("aria-label", t(title)).c(el("option").c(t(value)))));
    vec![
        el("p.lead").c(t("conta.agents_lead")),
        el("div.tool").c(search(t("conta.search"))).c(el("span.sp")).c(btn("pri", Some("key"), t("conta.new_key"), move || spawn(new_key(me.clone(), space.clone(), titles.clone()))).a("id", "new-key")),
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

/// Returns whether role `role` in the space manages it: `owner` or `admin`.
fn manages(role: &str) -> bool {
    role == "owner" || role == "admin"
}

/// Returns the screen a person with role `role` in the space sees when asking for `screen`: People (members and guests) and Teams (the list and one team) only for owners and admins, Board access in their place for anyone else; every other screen as asked.
fn allowed(screen: &'static str, role: &str) -> &'static str {
    if MANAGED.contains(&screen) && !manages(role) { "acesso" } else { screen }
}

/// Returns the screen that Spaces and teams of the avatar menu opens for role `role` in the space: Teams for owners and admins, else Board access.
pub(crate) fn teams_screen(role: &str) -> &'static str {
    if manages(role) { "times" } else { "acesso" }
}

/// Returns text `key` for count `n`: `<key>_one` for one, else `key` with `{n}`.
fn plural(key: &str, n: usize) -> String {
    if n == 1 { t(&format!("{key}_one")) } else { tf(key, &[("n", &n)]) }
}

/// Returns the title of board `b` in `titles` (as the core lists it in `/api/boards`), else its id.
fn title_of(titles: &Value, b: &str) -> String {
    Some(s(titles, b)).filter(|x| !x.is_empty()).unwrap_or_else(|| b.to_string())
}

/// Returns the first letter of `name` in upper case, "" for an empty name.
fn letter(name: &str) -> String {
    name.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default()
}

/// Returns the square logo `.sq` of team or space `name`: its first letter on its colour (see `pick`).
fn sq(name: &str) -> El {
    el("span.sq").style(format!("background:{}", pick(name))).c(letter(name))
}

/// Returns the square icon `.bi` of board `b`: the first letter of its title (see `title_of`) on the colour of its id (see `pick`).
fn bi(titles: &Value, b: &str) -> El {
    el("span.bi").style(format!("background:{}", pick(b))).c(letter(&title_of(titles, b)))
}

/// Returns tag `.tag` showing `text` in the colour class of `TAGS` picked from `key`, the same for the same key.
fn tag(text: String, key: &str) -> El {
    el("span.tag").cls(TAGS[key.chars().map(|c| c as usize).sum::<usize>() % TAGS.len()]).c(text)
}

/// Returns the boards of `list` a row shows as tags, the first two, and how many more there are.
fn tags_shown(list: &[String]) -> (Vec<String>, usize) {
    (list.iter().take(2).cloned().collect(), list.len().saturating_sub(2))
}

/// Returns the tags of boards `list` (see `tags_shown`), each with the board's title (see `title_of`), and a `+N` tag for the rest.
fn board_tags(titles: &Value, list: &[String]) -> El {
    let (shown, more) = tags_shown(list);
    el("span.tags").c(shown.iter().map(|b| tag(title_of(titles, b), b)).collect::<Vec<_>>()).c((more > 0).then(|| el("span.tag.more").c(format!("+{more}"))))
}

/// Returns the overlapping small avatars of `people`, three at most and an avatar `+N` for the rest, or a muted dash with none.
fn stack(people: &[&Value]) -> El {
    if people.is_empty() {
        return el("span.muted").c("—");
    }
    let more = people.len().saturating_sub(3);
    el("span.stack").c(people.iter().take(3).map(|m| av(&name_of(m), "s", &s(m, "photo"))).collect::<Vec<_>>()).c((more > 0).then(|| el("span.av.s.more").c(format!("+{more}"))))
}

/// Returns the lockup of person `m`: avatar, name with `badge` after it, and e-mail under it.
fn person(m: &Value, badge: Option<El>) -> El {
    let name = name_of(m);
    el("div.who").c(av(&name, "", &s(m, "photo"))).c(el("div").c(el("b").c(name).c(badge)).c(el("span").c(s(m, "email"))))
}

/// Returns the member of answer `space` whose id is `id`.
fn member_of<'a>(space: &'a Value, id: &Value) -> Option<&'a Value> {
    arr(space, "members").iter().find(|m| get(m, "id") == id)
}

/// Returns the teams of answer `space` that person `id` is in.
fn teams_of<'a>(space: &'a Value, id: &Value) -> Vec<&'a Value> {
    arr(space, "teams").iter().filter(|t| arr(t, "members").contains(id)).collect()
}

/// Returns the boards of answer `space` that team `id` opens, each with the team's grant on it.
fn boards_of_team<'a>(space: &'a Value, id: &Value) -> Vec<(&'a Value, &'a Value)> {
    arr(space, "boards").iter().filter_map(|b| arr(b, "grants").iter().find(|g| s(g, "kind") == "team" && get(g, "subject") == id).map(|g| (b, g))).collect()
}

/// Returns the ids of the people of answer `space` who open board `b`, each once, in this order: the people it was given to, the people of the teams it was given to, then the owner and admins of the space and, when the whole space opens it (`access` `space`), every member who is not a guest.
fn opens(space: &Value, b: &Value) -> Vec<i64> {
    let mut ids: Vec<i64> = Vec::new();
    let mut put = |id: Option<f64>| {
        if let Some(id) = id.map(|x| x as i64).filter(|x| !ids.contains(x)) {
            ids.push(id);
        }
    };
    let grants = arr(b, "grants");
    grants.iter().filter(|g| s(g, "kind") == "user").for_each(|g| put(n(g, "subject")));
    for g in grants.iter().filter(|g| s(g, "kind") == "team") {
        if let Some(tm) = arr(space, "teams").iter().find(|x| get(x, "id") == get(g, "subject")) {
            arr(tm, "members").iter().for_each(|m| put(m.as_f64()));
        }
    }
    let whole = s(b, "access") == "space";
    arr(space, "members").iter().filter(|m| manages(&s(m, "role")) || (whole && s(m, "role") != "guest")).for_each(|m| put(n(m, "id")));
    ids
}

#[derive(Clone, Debug, PartialEq)]
struct Pending {
    email: String,
    by: i64,
    sent: f64,
    boards: Vec<(String, String)>,
}

/// Returns the pending e-mail invites of the boards of answer `space` the person administers, one `Pending` per e-mail in the order they first appear: the e-mail, every board it is invited to with the role on it, and who sent its latest invite and when (epoch milliseconds).
fn pending_guests(space: &Value) -> Vec<Pending> {
    let mut out: Vec<Pending> = Vec::new();
    for b in arr(space, "boards") {
        for i in arr(b, "invites") {
            let (email, sent, by) = (s(i, "email"), n(i, "sent").unwrap_or(0.0), n(i, "by").unwrap_or(0.0) as i64);
            let at = match out.iter().position(|p| p.email == email) {
                Some(k) => k,
                None => {
                    out.push(Pending { email, by, sent, boards: vec![] });
                    out.len() - 1
                }
            };
            let p = &mut out[at];
            p.boards.push((s(b, "board"), s(i, "role")));
            if sent > p.sent {
                (p.by, p.sent) = (by, sent);
            }
        }
    }
    out
}

/// Returns the value of form field `e` (an input, select or textarea).
fn value(e: &Element) -> String {
    crate::dom::prop(e.as_ref(), "value").as_string().unwrap_or_default()
}

/// Shows `msg` in the error line of the dialog open over the page.
fn dlg_err(msg: &str) {
    if let Some(p) = crate::dom::qs("#veil .dlg .err") {
        p.set_text_content(Some(msg));
    }
}

/// Returns the search box of a screen, labelled and hinted `ph`: typing hides every row or card of the window whose `data-text` does not hold the text, case aside.
fn search(ph: String) -> El {
    let input = el("input").a("placeholder", &ph).a("aria-label", &ph).on("input", |e| {
        let q = target_value(&e).to_lowercase();
        for r in crate::dom::qsa(&doc().into(), "#conta [data-text]") {
            let _ = r.toggle_attribute_with_force("hidden", !r.get_attribute("data-text").unwrap_or_default().contains(&q));
        }
    });
    el("label.in").c(icon("search")).c(input)
}

/// Returns a button of kind `kind` that asks to be held, as the Cloud's: `label` over a bar that fills while the pointer, Enter or Space stays pressed on it; after 1.6 s pressed it runs `run`, and letting go earlier (or the pointer leaving it) runs nothing. A plain click runs nothing.
fn hold(kind: &str, label: String, run: impl Fn() + 'static) -> El {
    let timer: Rc<Cell<i32>> = Rc::default();
    let run: Rc<dyn Fn()> = Rc::new(run);
    let start = {
        let timer = timer.clone();
        move || {
            clear_timeout(timer.get());
            let r = run.clone();
            timer.set(set_timeout(1600, move || r()));
        }
    };
    let stop = move || clear_timeout(timer.get());
    let (start2, stop2, stop3) = (start.clone(), stop.clone(), stop.clone());
    el("button.btn.hold").cls(kind).a("type", "button")
        .on("pointerdown", move |_| start())
        .on("keydown", move |e| {
            let k = key(&e);
            if (k == "Enter" || k == " ") && !e.dyn_ref::<web_sys::KeyboardEvent>().is_some_and(|x| x.repeat()) {
                e.prevent_default();
                start2();
            }
        })
        .on("pointerup", move |_| stop())
        .on("pointerleave", move |_| stop2())
        .on("keyup", move |_| stop3())
        .c(el("i")).c(el("span").c(label))
}

/// Returns the board-role picker of the panel, labelled `label`: View only, Can edit and Admin, `cur` chosen, and with `none` also Remove access (value ""); a change runs `pick` with the value chosen.
fn role_select(cur: &str, none: bool, label: String, pick: impl Fn(String) + 'static) -> El {
    let opts: Vec<El> = ["viewer", "editor", "admin"].iter().map(|r| el("option").a("value", *r).flag("selected", *r == cur).c(t(&format!("conta.brole_{r}")))).collect();
    el("select.r0").a("aria-label", label).c(opts).c(none.then(|| el("option").a("value", "").c(t("conta.remove_access")))).on("change", move |e| pick(target_value(&e)))
}

/// Returns a link of the window that shows screen `screen` with argument `arg` (see `show`), with `kids` inside.
fn to(screen: &'static str, arg: String, kids: impl Into<crate::dom::Kid>) -> El {
    el("a").a("href", "#").on("click", move |e| {
        e.prevent_default();
        show(screen, arg.clone());
    }).c(kids)
}

/// Returns the two tabs of People: Members with how many members are not guests, and Guests with how many guests and pending invites there are (see `pending_guests`); `guests` marks Guests as the one open.
fn people_tabs(space: &Value, guests: bool) -> El {
    let ms = arr(space, "members");
    let members = ms.iter().filter(|m| s(m, "role") != "guest").count();
    let others = ms.len() - members + pending_guests(space).len();
    let tab = |id: &'static str, label: &str, count: usize, on: bool| to(id, String::new(), vec![el("span").c(t(label)), el("span.n").c(count)]).cls(if on { "on" } else { "" });
    el("div.tabs").c(tab("pessoas", "conta.members", members, !guests)).c(tab("convidados", "conta.guests", others, guests))
}

/// Returns the People screen, as the Cloud draws it: the tabs (see `people_tabs`), the search by name or e-mail, Add members (see `add_members`) and the table of the members who are not guests: each with their teams as tags, the person's own active agent keys, and the role in the space, the owner's as text and anyone else's as a picker that opens the role menu (see `role_menu`).
fn people(me: &Value, space: &Value) -> Vec<El> {
    let my_id = get(get(me, "user"), "id");
    let rows: Vec<El> = arr(space, "members").iter().filter(|m| s(m, "role") != "guest").map(|m| {
        let ts: Vec<El> = teams_of(space, get(m, "id")).iter().map(|x| tag(s(x, "name"), &s(x, "name"))).collect();
        let keys: Vec<El> = if get(m, "id") == my_id { arr(space, "keys").iter().filter(|k| get(k, "revoked").is_null()).map(|k| av(&s(k, "name"), "bot", "")).collect() } else { vec![] };
        let role = s(m, "role");
        let cell = if role == "owner" {
            el("span.sel").c(t("conta.role_owner"))
        } else {
            let (m2, sp) = (m.clone(), space.clone());
            crate::share::opener(t(&format!("conta.role_{role}")), move || role_menu(&m2, &sp))
        };
        el("tr").a("data-text", format!("{} {}", name_of(m), s(m, "email")).to_lowercase())
            .c(el("td").c(person(m, None)))
            .c(el("td.hm").c(if ts.is_empty() { el("span.muted").c("—") } else { el("span.tags").c(ts) }))
            .c(el("td.hm").c(if keys.is_empty() { el("span.muted").c("—") } else { el("span.stack").c(keys) }))
            .c(el("td").c(cell))
    }).collect();
    let head: Vec<El> = vec![el("th").c(t("conta.col_user")), el("th.hm").c(t("conta.col_teams")), el("th.hm").c(t("conta.col_agents")), el("th").c(t("conta.col_role"))];
    vec![
        people_tabs(space, false),
        el("div.tool").c(search(t("conta.search_people"))).c(el("span.sp")).c(btn("pri", Some("plus"), t("conta.add_members"), || spawn(add_members())).a("id", "add")),
        el("table").c(el("thead").c(el("tr").c(head))).c(el("tbody").c(rows)),
    ]
}

/// Returns the role menu of member `m` of answer `space`: Admin, Member and Guest with what each can do, the current one checked (a choice sends `POST members/<id>` `{role}`), then Remove from space, which asks first (see `remove_member`).
fn role_menu(m: &Value, space: &Value) -> Vec<Item> {
    let (id, role) = (s(m, "id"), s(m, "role"));
    let mut items: Vec<Item> = ["admin", "member", "guest"].iter().map(|r| {
        let (id, r2) = (id.clone(), *r);
        crate::share::radio(t(&format!("conta.role_{r}")), t(&format!("conta.help_{r}")), role == *r, Some(Rc::new(move || send(format!("members/{id}"), json!({"role": r2})))))
    }).collect();
    let (m2, sp) = (m.clone(), space.clone());
    items.push(Item::Sep);
    items.push(Item::Raw(el("button.mi.bad").a("type", "button").a("role", "menuitem")
        .c(el("span.mi-l").c(t("conta.remove_space")).c(el("small").c(t("conta.remove_space_help"))))
        .on("click", move |_| {
            menu::close();
            spawn(remove_member(m2.clone(), sp.clone()));
        })));
    items
}

/// Asks in a dialog whether to remove member `m` from the space (the person with their e-mail and teams of answer `space`, that they lose the boards and leave the teams while cards and comments stay, and that their agents' keys stop): Cancel, or the button held for 1.6 s (see `hold`), which sends `POST members/<id>` `{remove: true}`.
async fn remove_member(m: Value, space: Value) {
    let name = name_of(&m);
    let line = std::iter::once(s(&m, "email")).chain(teams_of(&space, get(&m, "id")).iter().map(|x| s(x, "name"))).collect::<Vec<_>>().join(" · ");
    let shown = json!({"name": name, "email": line, "photo": get(&m, "photo")});
    let out = modal(move |close| {
        let c2 = close.clone();
        dialog(&tf("conta.remove_title", &[("name", &name)]), vec![
            person(&shown, None),
            el("p").c(t("conta.remove_text")),
            el("div.note.warn").c(icon("info")).c(el("div").c(t("conta.remove_keys"))),
        ], vec![
            btn("", None, t("ui.cancel"), { let c = close.clone(); move || c(Value::Null) }),
            hold("badf", t("conta.hold_remove"), move || c2(json!(true))),
        ], close)
        .e()
    })
    .await;
    if out == json!(true) {
        send(format!("members/{}", s(&m, "id")), json!({"remove": true}));
    }
}

/// Asks in a dialog for people to add to the space: e-mails, several at once separated by commas, semicolons, spaces or lines, and the role they join as (Member, the default, Guest or Admin, each with what it can do). Add sends `POST members` `{email, role}` for each e-mail in order; an error stays in the dialog and stops there. Once all went in, it closes and reads the account again.
async fn add_members() {
    let done = modal(move |close| {
        let c2 = close.clone();
        let submit = move || {
            let Some(area) = by_id("add-emails") else { return };
            let emails: Vec<String> = value(&area).split(|c: char| c.is_whitespace() || c == ',' || c == ';').filter(|x| !x.is_empty()).map(str::to_string).collect();
            if emails.is_empty() {
                crate::dom::call(area.as_ref(), "reportValidity", &[]);
                return;
            }
            let role = crate::dom::qs("#veil input[name=add-role]:checked").map(|r| value(&r)).unwrap_or_else(|| "member".into());
            let close = c2.clone();
            spawn(async move {
                for email in emails {
                    if let Err(e) = api::panel_post(&format!("{}members", base()), &json!({"email": email, "role": role})).await {
                        return dlg_err(&e.msg());
                    }
                }
                close(json!(true));
            });
        };
        let opts: Vec<El> = ["member", "guest", "admin"].iter().map(|r| {
            el("label.opt").c(el("input").a("type", "radio").a("name", "add-role").a("value", *r).flag("checked", *r == "member"))
                .c(el("div").c(el("b").c(t(&format!("conta.role_{r}")))).c(el("span").c(t(&format!("conta.help_{r}")))))
        }).collect();
        dialog(&t("conta.add_members"), vec![
            el("label.f").c(t("conta.emails")).c(el("div.fi.foc").c(el("textarea#add-emails").a("rows", "2").a("placeholder", t("conta.emails_ph")).flag("required", true))),
            el("div.f").c(t("conta.join_as")).c(el("div.opts").a("role", "radiogroup").a("aria-label", t("conta.join_as")).c(opts)),
        ], vec![
            btn("", None, t("ui.cancel"), { let c = close.clone(); move || c(Value::Null) }),
            btn("pri", None, t("conta.add"), submit),
        ], close)
        .e()
    })
    .await;
    if !done.is_null() {
        load().await;
    }
}

/// Returns the Guests tab of People, as the Cloud draws it: what a guest sees; Copy board link, which copies the Cloud address of the board open behind the window (`<origin>/boards#/b/<id>`, `origin` of `me`), off with a hint when no board is open; and the table of the guests (the boards each reaches as tags, when they joined, Make member, `POST members/<id>` `{role: "member"}`, and Remove, see `remove_member`) and of the pending e-mail invites (see `pending_guests`: who sent the latest and when, the boards, Pending, Resend, see `resend`, and Cancel, which sends `POST boards/<b>/people` `{email, role: null}` for each of its boards), or that there is none.
fn guests(me: &Value, space: &Value, titles: &Value) -> Vec<El> {
    let board = crate::board();
    let copy_link = if board.is_empty() || board == "user" {
        el("button.btn").a("type", "button").flag("disabled", true).a("title", t("conta.copy_link_off")).c(icon("link")).c(t("conta.copy_link"))
    } else {
        let link = format!("{}/boards#/b/{}", s(me, "origin"), enc(&board));
        btn("", Some("link"), t("conta.copy_link"), move || {
            copy(&link);
            toast(&t("welcome.copied"));
        })
    };
    let mut rows: Vec<El> = arr(space, "members").iter().filter(|m| s(m, "role") == "guest").map(|m| {
        let boards: Vec<String> = arr(m, "boards").iter().filter_map(|b| b.as_str().map(str::to_string)).collect();
        let (id, m2, sp) = (s(m, "id"), m.clone(), space.clone());
        el("tr")
            .c(el("td").c(person(m, None)))
            .c(el("td").c(if boards.is_empty() { el("span.muted").c("—") } else { board_tags(titles, &boards) }))
            .c(el("td.muted.nw").c(n(m, "joined").map(|j| tf("conta.joined", &[("ago", &ago(j))])).unwrap_or_else(|| "—".into())))
            .c(el("td.r").c(el("span.acts")
                .c(btn("sm", None, t("conta.make_member"), move || send(format!("members/{id}"), json!({"role": "member"}))))
                .c(btn("sm bad", Some("trash"), t("conta.remove"), move || spawn(remove_member(m2.clone(), sp.clone()))))))
    }).collect();
    rows.extend(pending_guests(space).into_iter().map(|p| {
        let by = member_of(space, &json!(p.by)).map(name_of).unwrap_or_else(|| "?".into());
        let boards: Vec<String> = p.boards.iter().map(|b| b.0.clone()).collect();
        let (again, gone) = (p.clone(), p.clone());
        el("tr")
            .c(el("td").c(who(av(&p.email, "", ""), p.email.clone(), Some(tf("conta.invited_by", &[("ago", &ago(p.sent)), ("name", &by)])), "")))
            .c(el("td").c(board_tags(titles, &boards)))
            .c(el("td").c(el("span.tag.t-yellow").c(t("conta.pending"))))
            .c(el("td.r").c(el("span.acts")
                .c(btn("sm", Some("mail"), t("conta.resend"), move || resend(again.clone())).a("title", t("conta.resend_why")))
                .c(btn("sm bad", Some("x"), t("ui.cancel"), move || send_all(gone.boards.iter().map(|(b, _)| (format!("boards/{}/people", enc(b)), json!({"email": gone.email, "role": null}))).collect(), None)))))
    }));
    if rows.is_empty() {
        rows.push(el("tr").c(el("td.muted").a("colspan", "4").c(t("conta.no_guests"))));
    }
    let head: Vec<El> = ["conta.col_guest", "conta.col_boards", "conta.col_status"].iter().map(|k| el("th").c(t(k))).chain([el("th")]).collect();
    vec![
        people_tabs(space, true),
        el("p.lead").c(t("conta.guests_lead")),
        el("div.line.end").c(copy_link),
        el("table").c(el("thead").c(el("tr").c(head))).c(el("tbody").c(rows)),
    ]
}

/// Sends invite `p` again: `POST boards/<b>/people` `{email, role}` for each of its boards, which makes a new 7-day link and mails it; copies the last link and says Invite resent, or, when the Cloud's sending limits held the e-mail back, that the link is new but the e-mail did not go out. A failure shows a toast and stops. Then it reads the account again.
fn resend(p: Pending) {
    spawn(async move {
        let (mut url, mut mailed) = (String::new(), true);
        for (b, role) in &p.boards {
            match api::panel_post(&format!("{}boards/{}/people", base(), enc(b)), &json!({"email": p.email, "role": role})).await {
                Ok(v) => {
                    url = s(&v, "url");
                    mailed &= has(&v, "mailed");
                }
                Err(e) => {
                    toast(&tf("toast.fail", &[("err", &e.msg())]));
                    url.clear();
                    break;
                }
            }
        }
        if !url.is_empty() {
            copy(&url);
            toast(&t(if mailed { "conta.resent" } else { "conta.resent_unmailed" }));
        }
        load().await;
    });
}

/// Returns the Teams screen, as the Cloud draws it: what a team carries, the search by name, Create team (see `new_team`) and one card per team (a strip in the team's colour, the name, its people's avatars, how many people and boards; a click opens the team, see `team`), or that there is none.
fn teams(space: &Value) -> Vec<El> {
    let cards: Vec<El> = arr(space, "teams").iter().map(|tm| {
        let name = s(tm, "name");
        let people: Vec<&Value> = arr(tm, "members").iter().filter_map(|id| member_of(space, id)).collect();
        let boards = boards_of_team(space, get(tm, "id")).len();
        to("time", s(tm, "id"), vec![
            el("div.h").c(el("b").c(&name)).c(stack(&people)),
            el("div.s").c(el("span").c(plural("conta.n_people", people.len()))).c(el("span").c(plural("conta.n_boards", boards))),
        ]).cls("team").a("data-text", name.to_lowercase()).style(format!("--c:{}", pick(&name)))
    }).collect();
    let space2 = space.clone();
    vec![
        el("p.lead").c(t("conta.teams_lead")),
        el("div.tool").c(search(t("conta.search_team"))).c(el("span.sp")).c(btn("pri", Some("plus"), t("conta.new_team"), move || spawn(new_team(space2.clone()))).a("id", "new-team")),
        if cards.is_empty() { el("p.muted").c(t("conta.no_teams")) } else { el("div.teams").c(cards) },
    ]
}

/// Asks in a dialog for a new team: its name (80 characters at most) and its first people, from the members of answer `space`. Create team sends `POST teams` `{name}`, then `POST teams/<id>` `{add}` for each person picked; an error stays in the dialog. Once made, it closes and reads the account again.
async fn new_team(space: Value) {
    let done = modal(move |close| {
        let c2 = close.clone();
        let submit = move || {
            let Some(name) = by_id("team-name").map(|i| i.unchecked_into::<HtmlInputElement>()) else { return };
            if !name.report_validity() {
                return;
            }
            let ids: Vec<i64> = crate::dom::qsa(&doc().into(), "#veil input[name=team-ids]:checked").iter().filter_map(|c| value(c).parse().ok()).collect();
            let (name, close) = (name.value().trim().to_string(), c2.clone());
            spawn(async move {
                let made = match api::panel_post(&format!("{}teams", base()), &json!({"name": name})).await {
                    Ok(v) => s(&v, "id"),
                    Err(e) => return dlg_err(&e.msg()),
                };
                for add in ids {
                    if let Err(e) = api::panel_post(&format!("{}teams/{made}", base()), &json!({"add": add})).await {
                        return dlg_err(&e.msg());
                    }
                }
                close(json!(true));
            });
        };
        let people: Vec<El> = arr(&space, "members").iter().map(|m| el("label.opt").c(el("input").a("type", "checkbox").a("name", "team-ids").a("value", s(m, "id"))).c(person(m, None))).collect();
        dialog(&t("conta.new_team"), vec![
            el("label.f").c(t("conta.team_name")).c(el("div.fi.foc").c(el("input#team-name").a("placeholder", t("conta.team_ph")).flag("required", true).a("maxlength", "80"))),
            el("div.f").c(t("conta.people")).c(el("div.opts.scroll").c(people)),
        ], vec![
            btn("", None, t("ui.cancel"), { let c = close.clone(); move || c(Value::Null) }),
            btn("pri", None, t("conta.new_team"), submit),
        ], close)
        .e()
    })
    .await;
    if !done.is_null() {
        load().await;
    }
}

/// Returns the screen of team `id` of answer `space`, as the Cloud draws it: its logo, name and how many people, with Hold to delete (see `hold`; `POST teams/<id>` `{drop: true}`, then Teams); its people, each with the role in the space and Take out of the team (`{remove: <person>}`), and a picker of the other members with Add person (`{add: <person>}`); the boards it opens, each with its role on it, changed or removed in place (`POST boards/<b>/access` `{kind: "team", subject, role}`, null to remove), and a picker of the other boards the person administers with a role and Give access to another board. A team that is gone says so.
fn team(space: &Value, titles: &Value, id: &str) -> Vec<El> {
    let Some(tm) = arr(space, "teams").iter().find(|x| s(x, "id") == id) else { return vec![el("p.muted").c(t("conta.team_missing"))] };
    let (name, tid) = (s(tm, "name"), get(tm, "id").clone());
    let ids = arr(tm, "members");
    let bs = boards_of_team(space, &tid);
    let route = format!("teams/{id}");
    let r0 = route.clone();
    let head = el("div.row.top").c(who(sq(&name), name.clone(), Some(plural("conta.n_people", ids.len())), "head"))
        .c(hold("sm bad", t("conta.hold_delete"), move || send_all(vec![(r0.clone(), json!({"drop": true}))], Some("times"))));
    let people: Vec<El> = ids.iter().filter_map(|mid| member_of(space, mid)).map(|m| {
        let (r, mid) = (route.clone(), get(m, "id").clone());
        el("tr").c(el("td").c(person(m, None))).c(el("td.muted").c(t(&format!("conta.role_{}", s(m, "role")))))
            .c(el("td.r").c(btn("sm ghost", None, t("conta.take_out"), move || send(r.clone(), json!({"remove": mid.clone()})))))
    }).collect();
    let out: Vec<El> = arr(space, "members").iter().filter(|m| !ids.contains(get(m, "id"))).map(|m| el("option").a("value", s(m, "id")).c(format!("{} · {}", name_of(m), s(m, "email")))).collect();
    let add = (!out.is_empty()).then(|| {
        let pick = el("select").a("aria-label", t("conta.person_to_add")).c(out).e();
        let (p2, r) = (pick.clone(), route.clone());
        el("div.line").c(pick).c(btn("sm ghost", Some("plus"), t("conta.add_person"), move || {
            if let Ok(who) = value(&p2).parse::<i64>() {
                send(r.clone(), json!({"add": who}));
            }
        }))
    });
    let boards: Vec<El> = bs.iter().map(|(b, g)| {
        let (board, tid) = (s(b, "board"), tid.clone());
        el("tr").c(el("td").c(who(bi(titles, &board), title_of(titles, &board), None, "")))
            .c(el("td.r").c(role_select(&s(g, "role"), true, t("conta.col_role"), move |r| send(format!("boards/{}/access", enc(&board)), json!({"kind": "team", "subject": tid, "role": if r.is_empty() { Value::Null } else { json!(r) }})))))
    }).collect();
    let boards = if boards.is_empty() { vec![el("tr").c(el("td.muted").c(t("conta.no_team_boards")))] } else { boards };
    let free: Vec<El> = arr(space, "boards").iter().filter(|b| s(b, "role") == "admin" && !bs.iter().any(|(x, _)| get(x, "board") == get(b, "board"))).map(|b| el("option").a("value", s(b, "board")).c(title_of(titles, &s(b, "board")))).collect();
    let give = (!free.is_empty()).then(|| {
        let pick = el("select").a("aria-label", t("conta.board_to_open")).c(free).e();
        let role = role_select("editor", false, t("conta.col_role"), |_| {}).e();
        let (p2, r2) = (pick.clone(), role.clone());
        el("div.line").c(pick).c(role).c(btn("sm ghost", Some("plus"), t("conta.give_other"), move || {
            send(format!("boards/{}/access", enc(&value(&p2))), json!({"kind": "team", "subject": tid, "role": value(&r2)}));
        }))
    });
    vec![
        head,
        el("h2").c(tf("conta.people_h", &[("n", &ids.len())])),
        el("table").c(el("tbody").c(people)),
        el("div").c(add),
        el("h2").c(tf("conta.boards_h", &[("n", &bs.len())])),
        el("table").c(el("tbody").c(boards)),
        el("div").c(give),
    ]
}

/// Returns the Board access screen, as the Cloud draws it: who opens each board; the space's two settings, Who can create boards (members and admins, or admins only) and Default access of a new board (only those invited, or the whole space), each a picker for owners and admins (a change sends `POST space` `{<setting>: <value>}`) and text for anyone else; and the boards the person opens, each with how many people and teams open it, a tag of who opens it (the person's role when not a board admin, else the whole space, Teams or Private), the people who open it (see `opens`), how many agents with an active key, and Manage for board admins (see `board_access`), or that there is none.
fn access(space: &Value, titles: &Value) -> Vec<El> {
    let manage = manages(&s(space, "role"));
    let setting = |key: &'static str, label: &str, opts: [(&'static str, &'static str); 2]| -> El {
        let cur = s(get(space, "space"), key);
        if manage {
            el("select.r0").a("aria-label", t(label)).c(opts.iter().map(|(v, l)| el("option").a("value", *v).flag("selected", *v == cur).c(t(l))).collect::<Vec<_>>())
                .on("change", move |e| send("space".into(), json!({key: target_value(&e)})))
        } else {
            el("span.sel").c(opts.iter().find(|(v, _)| *v == cur).map(|(_, l)| t(l)).unwrap_or(cur))
        }
    };
    let boards = arr(space, "boards");
    let rows: Vec<El> = boards.iter().map(|b| {
        let id = s(b, "board");
        let admin = s(b, "role") == "admin";
        let people: Vec<&Value> = opens(space, b).iter().filter_map(|x| member_of(space, &json!(x))).collect();
        let teams = arr(b, "grants").iter().filter(|g| s(g, "kind") == "team").count();
        let role = t(&format!("conta.brole_{}", s(b, "role")));
        let sub = if !admin {
            role.clone()
        } else if teams > 0 {
            format!("{} · {}", plural("conta.n_people", people.len()), plural("conta.n_teams", teams))
        } else {
            plural("conta.n_people", people.len())
        };
        let open = if !admin {
            el("span.tag.t-blue").c(tf("conta.your_role", &[("role", &role)]))
        } else if s(b, "access") == "space" {
            el("span.tag.t-green").c(t("conta.access_space"))
        } else if teams > 0 {
            el("span.tag.t-purple").c(t("conta.teams"))
        } else {
            el("span.tag.t-gray").c(icon("padlock")).c(t("conta.private"))
        };
        let agents = n(b, "agents").filter(|x| *x > 0.0).map(|x| (x as i64).to_string()).unwrap_or_else(|| "—".into());
        el("tr")
            .c(el("td").c(who(bi(titles, &id), title_of(titles, &id), Some(sub), "")))
            .c(el("td.hm").c(open))
            .c(el("td.hm").c(if admin { stack(&people) } else { el("span.muted").c("—") }))
            .c(el("td.hm").c(agents))
            .c(el("td.r").c(admin.then(|| btn("sm act", Some("sliders"), t("conta.manage"), move || show("quadro", id.clone())))))
    }).collect();
    let rows = if rows.is_empty() { vec![el("tr").c(el("td.muted").a("colspan", "5").c(t("conta.no_boards")))] } else { rows };
    let head: Vec<El> = vec![el("th").c(t("conta.col_board")), el("th.hm").c(t("conta.col_opens")), el("th.hm").c(t("conta.col_people")), el("th.hm").c(t("conta.col_agents")), el("th")];
    vec![
        el("p.lead").c(t("conta.access_lead")),
        row(t("conta.creators"), t("conta.creators_sub"), Some(setting("creators", "conta.creators", [("members", "conta.creators_members"), ("admins", "conta.creators_admins")]))).cls("top"),
        row(t("conta.default_access"), t("conta.default_access_sub"), Some(setting("board_access", "conta.default_access", [("invited", "conta.access_invited"), ("space", "conta.access_space")]))),
        el("h2").c(tf("conta.boards_h", &[("n", &boards.len())])),
        el("table").c(el("thead").c(el("tr").c(head))).c(el("tbody").c(rows)),
    ]
}

/// Returns the screen of who opens board `id` of answer `space`, as the Cloud draws it, for an admin of the board (anyone else reads that only board admins manage it): the board's icon and title with how many have access and how many agents have an active key, and Open the board, which closes the window and shows the board; who opens it, each person (Guest tagged) or team with its role, changed or removed in place (`POST boards/<b>/access` `{kind, subject, role}`, null to remove); a picker of the members and teams with a role and Give access; inviting someone from outside, a role and Generate link (`POST boards/<b>/invites` `{role}`), whose link shows with Copy until another screen opens; and that an agent never goes beyond its owner's access.
fn board_access(space: &Value, titles: &Value, id: &str) -> Vec<El> {
    let Some(b) = arr(space, "boards").iter().find(|x| s(x, "board") == id && s(x, "role") == "admin") else { return vec![el("p.muted").c(t("conta.only_admins"))] };
    let route = format!("boards/{}/access", enc(id));
    let grants = arr(b, "grants");
    let agents = n(b, "agents").unwrap_or(0.0) as usize;
    let board = id.to_string();
    let head = el("div.row.top")
        .c(who(bi(titles, id), title_of(titles, id), Some(tf("conta.board_sub", &[("n", &grants.len()), ("agents", &plural("conta.n_agents_key", agents))])), "head"))
        .c(btn("sm", Some("board"), t("conta.open_board"), move || {
            close();
            let _ = window().location().set_hash(&format!("/b/{}", enc(&board)));
        }));
    let rows: Vec<El> = grants.iter().map(|g| {
        let kind = s(g, "kind");
        let name = if kind == "team" {
            match arr(space, "teams").iter().find(|x| get(x, "id") == get(g, "subject")) {
                Some(tm) => who(sq(&s(tm, "name")), tf("conta.team_named", &[("name", &s(tm, "name"))]), Some(plural("conta.n_people", arr(tm, "members").len())), ""),
                None => who(sq("T"), t("conta.team_gone"), None, ""),
            }
        } else {
            let m = member_of(space, get(g, "subject")).cloned().unwrap_or(Value::Null);
            person(&m, (s(&m, "role") == "guest").then(|| el("span.tag.t-orange").c(t("conta.role_guest"))))
        };
        let (r, subject) = (route.clone(), get(g, "subject").clone());
        el("tr").c(el("td").c(name)).c(el("td.r").c(role_select(&s(g, "role"), true, t("conta.col_role"), move |role| {
            send(r.clone(), json!({"kind": kind, "subject": subject, "role": if role.is_empty() { Value::Null } else { json!(role) }}));
        })))
    }).collect();
    let options: Vec<El> = arr(space, "members").iter().map(|m| el("option").a("value", format!("user:{}", s(m, "id"))).c(format!("{} · {}", name_of(m), s(m, "email"))))
        .chain(arr(space, "teams").iter().map(|tm| el("option").a("value", format!("team:{}", s(tm, "id"))).c(tf("conta.team_named", &[("name", &s(tm, "name"))]))))
        .collect();
    let pick = el("select").a("aria-label", t("conta.who_gets")).c(options).e();
    let role = role_select("editor", false, t("conta.col_role"), |_| {}).e();
    let (p2, r2, give_route) = (pick.clone(), role.clone(), route.clone());
    let give = el("div.line").c(pick).c(role).c(btn("pri", None, t("conta.give"), move || {
        let v = value(&p2);
        if let Some((kind, subject)) = v.split_once(':').and_then(|(k, x)| x.parse::<i64>().ok().map(|x| (k.to_string(), x))) {
            send(give_route.clone(), json!({"kind": kind, "subject": subject, "role": value(&r2)}));
        }
    }));
    let invite_role = role_select("viewer", false, t("conta.invite_role"), |_| {}).e();
    let (ir, invites) = (invite_role.clone(), format!("{}boards/{}/invites", base(), enc(id)));
    let make = btn("", Some("link"), t("conta.make_link"), move || {
        let (path, role) = (invites.clone(), value(&ir));
        spawn(async move {
            match api::panel_post(&path, &json!({"role": role})).await {
                Ok(v) => LINK.with(|l| *l.borrow_mut() = Some(s(&v, "url"))),
                Err(e) => toast(&tf("toast.fail", &[("err", &e.msg())])),
            }
            load().await;
        });
    });
    let link = LINK.with(|l| l.borrow().clone()).map(|u| {
        let c = u.clone();
        el("div.kbox").c(el("span").c(u)).c(btn("sm", Some("copy"), t("welcome.copy"), move || {
            copy(&c);
            toast(&t("welcome.copied"));
        }))
    });
    vec![
        head,
        el("h2").c(t("conta.col_opens")),
        el("table").c(el("tbody").c(rows)),
        give,
        el("h2").c(t("conta.invite_h")),
        el("p.lead.near").c(t("conta.invite_lead")),
        el("div.line").c(invite_role).c(make),
        el("div").c(link),
        el("div.note").c(icon("info")).c(el("div").c(t("conta.agent_note"))),
    ]
}

/// Returns the New space screen, as the Cloud draws it: what a space keeps, the name (80 characters at most) and Create space, which sends `POST spaces` `{name}` (the account moves to the new space) and then shows Board access.
fn new_space() -> Vec<El> {
    let name = el("input.in#space-name").a("placeholder", t("conta.space_name")).a("aria-label", t("conta.space_name")).flag("required", true).a("maxlength", "80").e();
    let n2: HtmlInputElement = name.clone().unchecked_into();
    vec![
        el("p.lead").c(t("conta.new_space_lead")),
        el("div.line").c(name).c(btn("pri", None, t("conta.create_space"), move || {
            if n2.report_validity() {
                send_all(vec![("spaces".into(), json!({"name": n2.value().trim()}))], Some("acesso"));
            }
        })),
    ]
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
