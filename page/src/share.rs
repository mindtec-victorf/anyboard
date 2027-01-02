use crate::api;
use crate::compose::person;
use crate::dom::{by_id, copy, doc, el, enc, focus, icon, q, spawn, window, El};
use crate::i18n::{t, tf};
use crate::menu::{self, Item};
use crate::val::{arr, get, has, n, s};
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use wasm_bindgen::JsCast;
use web_sys::{Element, Event, HtmlInputElement};

type Done = Rc<dyn Fn(&Value) -> (String, Option<String>)>;

const ROLES: [&str; 4] = ["admin", "editor", "commenter", "viewer"];
const AGENT_RULES: [&str; 3] = ["editor", "commenter", "viewer"];

#[derive(Default)]
struct Pop {
    board: String,
    data: Value,
    msg: String,
    invite: Option<String>,
    ask: Option<(String, Value, Done)>,
}

enum Target {
    Email(String),
    Team(i64),
}

thread_local! {
    static CTX: RefCell<Value> = const { RefCell::new(Value::Null) };
    static ME: RefCell<Value> = const { RefCell::new(Value::Null) };
    static ME_ASKED: Cell<bool> = const { Cell::new(false) };
    static PEOPLE: RefCell<HashMap<String, Value>> = RefCell::default();
    static POP: RefCell<Pop> = RefCell::default();
}

/// Returns the pieces of the top bar that share board `board`, only behind AnyBoard Cloud (none on this computer, where no Cloud route is called): the avatars of who opens the board (`#share-ppl`, three, then "+N", each tooltip the name and the role; read once per board from `GET /cloud/api/boards/<b>/people` and kept for the next drawings) and the blue Share button (`#share-btn`); a click on either, or Enter or Space on the avatars, opens or closes the Share popover (see `toggle`).
pub fn top(board: &str) -> Vec<El> {
    if !crate::behind() {
        return Vec::new();
    }
    ask_me();
    let known = PEOPLE.with(|p| p.borrow().get(board).cloned());
    if known.is_none() {
        PEOPLE.with(|p| p.borrow_mut().insert(board.to_string(), Value::Null));
        let b = board.to_string();
        spawn(async move {
            match api::get(&format!("/cloud/api/boards/{}/people", enc(&b))).await {
                Ok(d) => place_stack(&b, d),
                Err(_) => {
                    PEOPLE.with(|p| p.borrow_mut().remove(&b));
                }
            }
        });
    }
    let open = {
        let b = board.to_string();
        move || {
            if let Some(btn) = by_id("share-btn") {
                toggle(btn.into(), b.clone());
            }
        }
    };
    let (o1, o2, o3) = (open.clone(), open.clone(), open);
    vec![
        el("span.pill#share-ppl")
            .a("role", "button")
            .a("tabindex", "0")
            .a("aria-label", t("share.label"))
            .data("board", board)
            .on("click", move |e| {
                e.stop_propagation();
                o1();
            })
            .on("keydown", move |e| {
                let k = crate::dom::key(&e);
                if k == "Enter" || k == " " {
                    e.prevent_default();
                    e.stop_propagation();
                    o2();
                }
            })
            .c(known.map(|d| stack(&d))),
        el("button.pill#share-btn")
            .a("type", "button")
            .a("aria-haspopup", "dialog")
            .a("aria-expanded", by_id("share").is_some().to_string())
            .a("aria-label", t("share.btn"))
            .a("title", t("share.btn"))
            .on("click", move |e| {
                e.stop_propagation();
                o3();
            })
            .c(icon("users"))
            .c(el("span.l").c(t("share.btn"))),
    ]
}

/// Returns the name shown for a person of the Cloud: the name, else the part of the e-mail before `@`, else "?".
fn name_of(m: &Value) -> String {
    let name = s(m, "name");
    if !name.is_empty() {
        return name;
    }
    s(m, "email").split('@').next().filter(|x| !x.is_empty()).unwrap_or("?").to_string()
}

/// Returns the label of board role `role` (Admin, Can edit, Can comment, Can view; `role` itself when unknown), or Owner for the board's owner.
fn role_label(role: &str, owner: bool) -> String {
    if owner {
        t("share.owner")
    } else if ROLES.contains(&role) {
        t(&format!("share.role.{role}"))
    } else {
        role.to_string()
    }
}

/// Returns the avatars of who opens a board, from answer `d` of `GET /cloud/api/boards/<b>/people`: the first three people, then "+N" whose tooltip lists the others; each tooltip says the name (the e-mail without one) and the role, Owner for the board's owner; nothing for an answer not read yet.
fn stack(d: &Value) -> Vec<El> {
    let people = arr(d, "people");
    let owner = n(d, "owner");
    let named = |m: &Value| {
        let who = Some(s(m, "name")).filter(|x| !x.is_empty()).unwrap_or_else(|| s(m, "email"));
        format!("{who} · {}", role_label(&s(m, "role"), owner.is_some() && n(m, "id") == owner))
    };
    let mut out: Vec<El> = people.iter().take(3).map(|m| person(&name_of(m)).a("title", named(m))).collect();
    if people.len() > 3 {
        out.push(el("span.av.more").a("title", people[3..].iter().map(&named).collect::<Vec<_>>().join("\n")).c(format!("+{}", people.len() - 3)));
    }
    out
}

/// Keeps answer `d` of `GET /cloud/api/boards/<b>/people` as who opens board `board` and redraws the avatars of the top bar when they belong to that board.
fn place_stack(board: &str, d: Value) {
    let kids = stack(&d);
    PEOPLE.with(|p| p.borrow_mut().insert(board.to_string(), d));
    if let Some(pill) = by_id("share-ppl").filter(|p| p.get_attribute("data-board").as_deref() == Some(board)) {
        pill.replace_children_with_node_0();
        crate::dom::add(&pill, kids.into());
    }
}

/// Opens the Share popover of board `board` under `anchor` (see `menu::popover`), or closes it when it is open, and reads who opens the board into it (see `load`). Escape or a click outside closes it; a click anywhere in it first closes the menu of a row or of Change that is open.
fn toggle(anchor: Element, board: String) {
    let Some((pop, _)) = menu::popover(&anchor, "share", &t("share.label")) else { return };
    let _ = pop.class_list().add_1("share");
    crate::dom::listen(&pop, "click", true, |_| menu::close());
    POP.with(|p| *p.borrow_mut() = Pop { board, ..Pop::default() });
    spawn(load());
}

/// Returns the answer of `GET /cloud/api/me`, read once per page and kept; Null while it has not come, an empty object when the read failed (it is not tried again); the home on screen is drawn again when it comes.
async fn me() -> Value {
    if !ME_ASKED.with(|a| a.replace(true)) {
        let m = api::get("/cloud/api/me").await.unwrap_or_else(|_| json!({}));
        ME.with(|c| *c.borrow_mut() = m);
        crate::home_again();
    }
    ME.with(|c| c.borrow().clone())
}

/// Reads the person in the background, once per page (see `me`).
fn ask_me() {
    if !ME_ASKED.with(Cell::get) {
        spawn(async {
            me().await;
        });
    }
}

/// Returns whether the person may create boards: anyone on this computer; behind AnyBoard Cloud, who is not a guest of the space, known once `GET /cloud/api/me` answered (until then no).
pub fn creates() -> bool {
    if !crate::behind() {
        return true;
    }
    ask_me();
    let m = ME.with(|c| c.borrow().clone());
    let role = arr(&m, "spaces").iter().find(|x| n(x, "id") == n(&m, "space")).map(|x| s(x, "role"));
    !m.is_null() && role.as_deref() != Some("guest")
}

/// Returns whether the person may archive board `board`: anyone on this computer; behind AnyBoard Cloud, who administers it, as `GET /cloud/api/boards/<b>/people` says (no while it has not answered).
pub fn admin(board: &str) -> bool {
    !crate::behind() || PEOPLE.with(|p| p.borrow().get(board).is_some_and(|d| s(d, "role") == "admin"))
}

/// Returns the first name of the person behind AnyBoard Cloud, for the greeting of the home: the first word of the name, else the first part of the handle up to a `.`, `_` or `-`, with its first letter in capitals. None on this computer (no Cloud route is called), while `GET /cloud/api/me` has not answered (it is read once per page, and the home is drawn again when it comes), when it failed, or when the person has neither a name nor a handle.
pub fn first_name() -> Option<String> {
    if !crate::behind() {
        return None;
    }
    ask_me();
    name_of_me(&ME.with(|c| c.borrow().clone()))
}

/// Returns the first name of the person in answer `m` of `GET /cloud/api/me` (see `first_name`), None without a name or a handle.
fn name_of_me(m: &Value) -> Option<String> {
    let u = get(m, "user");
    let (name, handle) = (s(&u, "name"), s(&u, "handle"));
    let word = if name.is_empty() { handle.split(['.', '_', '-']).next().unwrap_or("").to_string() } else { name.split_whitespace().next().unwrap_or("").to_string() };
    let mut c = word.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect())
}

/// Reads, once per page, the person (`GET /cloud/api/me`) and the space (`GET /cloud/api/space`: its name, members and teams), then who opens the board of the popover (`GET /cloud/api/boards/<b>/people`, which also redraws the avatars of the top bar), and draws the popover (see `paint`); a read of the board that fails says so in the status line.
async fn load() {
    if CTX.with(|c| c.borrow().is_null()) {
        let me = me().await;
        if let (true, Ok(space)) = (crate::val::has(&me, "user"), api::get("/cloud/api/space").await) {
            CTX.with(|c| *c.borrow_mut() = json!({"me": get(get(&me, "user"), "id"), "space": space}));
        }
    }
    let board = POP.with(|p| p.borrow().board.clone());
    match api::get(&format!("/cloud/api/boards/{}/people", enc(&board))).await {
        Ok(d) => {
            place_stack(&board, d.clone());
            POP.with(|p| p.borrow_mut().data = d);
        }
        Err(_) => POP.with(|p| p.borrow_mut().msg = t("share.read_fail")),
    }
    paint();
}

/// Sends `body` to the Cloud route `/cloud/api/<route>`, puts in the status line what `done` says of the answer (its text and, for a pending invite, the invite link to copy), or why it did not save (403: only the owner changes who gets in), and reads the list again (see `load`). When the Cloud asks for a code, as it does to make somebody an admin, one goes to the person's e-mail and the popover keeps the change to send it again with the code typed (see `paint`); any other change gives that up.
fn save(route: String, body: Value, done: impl Fn(&Value) -> (String, Option<String>) + 'static) {
    send(route, body, Rc::new(done));
}

/// Asks the Cloud for a code to the person's e-mail and returns what the status line says: where it went, or why it did not.
async fn send_code() -> String {
    let answer = api::cloud_post("me/code", &json!({})).await;
    let me = me().await;
    match answer {
        Ok(_) => tf("share.code_sent", &[("email", &s(get(&me, "user"), "email"))]),
        Err(e) if e.status == 429 => t("share.code_wait"),
        Err(e) => e.msg(),
    }
}

/// Does what `save` says, with `done` shared so the change can be sent again.
fn send(route: String, body: Value, done: Done) {
    spawn(async move {
        let answer = api::cloud_post(&route, &body).await;
        let code = answer.as_ref().err().map(|e| s(&e.body, "code")).unwrap_or_default();
        let ask = matches!(code.as_str(), "needs_code" | "wrong_code").then(|| (route, body, done.clone()));
        let (msg, invite) = match answer {
            Ok(v) => done(&v),
            Err(_) if code == "needs_code" => (send_code().await, None),
            Err(_) if code == "wrong_code" => (t("share.code_wrong"), None),
            Err(e) if e.status == 403 => (t("share.only_owner"), None),
            Err(_) => (t("share.save_fail"), None),
        };
        POP.with(|p| {
            let mut p = p.borrow_mut();
            p.msg = msg;
            p.invite = invite;
            p.ask = ask;
        });
        load().await;
    });
}

/// Gives `target` the role `role` on the board at `path` (`boards/<b>`), or takes its access away with None: a person or pending invite by e-mail through `POST <path>/people` (removing a pending invite cancels it), a team through `POST <path>/access`.
fn set_role(path: &str, target: &Target, role: Option<&str>) {
    let (route, body) = match target {
        Target::Email(e) => (format!("{path}/people"), json!({"email": e, "role": role})),
        Target::Team(id) => (format!("{path}/access"), json!({"kind": "team", "subject": id, "role": role})),
    };
    let done = match role {
        Some(r) => tf("share.role_done", &[("role", &role_label(r, false))]),
        None => t("share.removed"),
    };
    save(route, body, move |_| (done.clone(), None));
}

/// Tells whom the text typed in the search names, with what the status line calls it, case and surrounding spaces aside. A well-formed e-mail is matched only against the e-mail of the space's members and is otherwise someone outside the space (lowercased); any other text names the one member whose name or handle it is, else the one team with that name. Errors give the text key to show: `share.ambiguous` when more than one member, or more than one team, has that name, so the person writes the e-mail; `share.nobody` when nothing matches.
fn share_target(text: &str, space: &Value) -> Result<(Target, String), &'static str> {
    let q = text.trim().to_lowercase();
    let email = q.split_once('@').is_some_and(|(user, domain)| {
        !user.is_empty() && !domain.contains('@') && domain.char_indices().any(|(i, c)| c == '.' && i > 0 && i + 1 < domain.len())
    }) && !q.contains(char::is_whitespace);
    if email {
        let found = arr(space, "members").iter().find(|m| s(m, "email").to_lowercase() == q).map(|m| s(m, "email"));
        let address = found.unwrap_or(q);
        return Ok((Target::Email(address.clone()), address));
    }
    if q.is_empty() {
        return Err("share.nobody");
    }
    let members: Vec<&Value> = arr(space, "members").iter().filter(|m| s(m, "name").to_lowercase() == q || s(m, "handle").to_lowercase() == q).collect();
    match members.as_slice() {
        [m] => return Ok((Target::Email(s(m, "email")), s(m, "email"))),
        [_, _, ..] => return Err("share.ambiguous"),
        [] => {}
    }
    let teams: Vec<&Value> = arr(space, "teams").iter().filter(|x| s(x, "name").to_lowercase() == q).collect();
    match teams.as_slice() {
        [tm] => n(tm, "id").map(|id| (Target::Team(id as i64), s(tm, "name"))).ok_or("share.nobody"),
        [_, _, ..] => Err("share.ambiguous"),
        [] => Err("share.nobody"),
    }
}

/// Returns one entry of a menu of the popover: `label` with `help` under it and, when `on`, a check at the end (`menuitemradio`); a click closes the menu and runs `run`, and without `run` the entry is disabled and saves nothing.
fn radio(label: String, help: String, on: bool, run: Option<Rc<dyn Fn()>>) -> Item {
    let b = el("button.mi")
        .cls(if on { "cur" } else { "" })
        .a("type", "button")
        .a("role", "menuitemradio")
        .a("aria-checked", on.to_string())
        .c(el("span.mi-l").c(label).c((!help.is_empty()).then(|| el("small").c(help))))
        .c(on.then(|| el("span.mck").c(icon("check"))));
    Item::Raw(match run {
        Some(r) => b.on("click", move |_| {
            menu::close();
            r();
        }),
        None => b.flag("disabled", true),
    })
}

/// Returns the menu of a row: the four board roles with what each can do, the current one checked, and Remove from board at the end. For a person (`agents`: their id, first name and the rule of their agents, None when the agents follow the person) a section in between sets one rule for all their agents on the board through `POST <path>/agents`: Same as the person (saying what that is today), the fixed rules Can edit, Can comment and Can view (leaving out the one the agents already get from the person unless it is the rule chosen; those above the person's role are disabled), and No access; the removal then says it takes the person and their agents.
fn role_menu(path: &str, role: &str, target: Rc<Target>, agents: Option<(i64, String, Option<String>)>) -> Vec<Item> {
    let mut items: Vec<Item> = ROLES
        .iter()
        .map(|k| {
            let (path, target, k2) = (path.to_string(), target.clone(), *k);
            radio(t(&format!("share.role.{k}")), t(&format!("share.help.{k}")), *k == role, Some(Rc::new(move || set_role(&path, &target, Some(k2)))))
        })
        .collect();
    let mut remove_help = String::new();
    if let Some((pid, first, rule)) = agents {
        let own = if role == "admin" { "editor" } else { role };
        let rank = |r: &str| AGENT_RULES.iter().rev().position(|x| *x == r);
        let set = |value: Option<&'static str>| -> Option<Rc<dyn Fn()>> {
            let path = path.to_string();
            Some(Rc::new(move || {
                let done = match value {
                    Some("none") => t("share.rule_none_done"),
                    Some(r) => tf("share.rule_done", &[("role", &role_label(r, false))]),
                    None => t("share.rule_same_done"),
                };
                save(format!("{path}/agents"), json!({"person": pid, "rule": value}), move |_| (done.clone(), None));
            }))
        };
        items.push(Item::Sep);
        items.push(Item::Head(tf("share.agents_head", &[("name", &first)])));
        items.push(radio(t("share.rule_same"), tf("share.rule_same_help", &[("role", &role_label(own, false).to_lowercase())]), rule.is_none(), set(None)));
        items.push(Item::Sep);
        for r in AGENT_RULES {
            if r == own && rule.as_deref() != Some(r) {
                continue;
            }
            let above = rank(r) > rank(own);
            let help = if above { tf("share.rule_above", &[("name", &first)]) } else { t("share.rule_fixed") };
            items.push(radio(role_label(r, false), help, rule.as_deref() == Some(r), if above { None } else { set(Some(r)) }));
        }
        items.push(radio(t("share.rule_none"), t("share.rule_none_help"), rule.as_deref() == Some("none"), set(Some("none"))));
        remove_help = tf("share.remove_help", &[("name", &first)]);
    }
    let path = path.to_string();
    items.push(Item::Sep);
    items.push(Item::Raw(
        el("button.mi.bad")
            .a("type", "button")
            .a("role", "menuitem")
            .c(el("span.mi-l").c(t("share.remove")).c((!remove_help.is_empty()).then(|| el("small").c(remove_help))))
            .on("click", move |_| {
                menu::close();
                set_role(&path, &target, None);
            }),
    ));
    items
}

/// Returns a button that opens, under itself, the house menu (`#ctx-menu`) of the entries `items` builds, showing `label` with a chevron.
fn opener(label: String, items: impl Fn() -> Vec<Item> + 'static) -> El {
    el("button.sel").a("type", "button").a("aria-haspopup", "menu").a("aria-expanded", "false").c(label).c(icon("chev")).on("click", move |e| {
        let Some(b) = e.current_target().and_then(|x| x.dyn_into::<Element>().ok()) else { return };
        let _ = b.set_attribute("aria-expanded", "true");
        menu::open_under(&b, items());
        if let Some(m) = menu::current() {
            let _ = m.class_list().add_2("ddm", "share-m");
        }
    })
}

/// Returns the role of a row: Owner as text for the board's owner; the role with a chevron that opens the row's menu (see `role_menu`) when `edit`; else the role as text.
fn role_cell(path: &str, role: &str, edit: bool, owner: bool, target: Target, agents: Option<(i64, String, Option<String>)>) -> El {
    if owner {
        return el("span.own").c(t("share.owner"));
    }
    if !edit {
        return el("span").c(role_label(role, false));
    }
    let (path, role2, target) = (path.to_string(), role.to_string(), Rc::new(target));
    opener(role_label(role, false), move || role_menu(&path, &role2, target.clone(), agents.clone()))
}

/// Returns one row of the list: `avatar`, the name with `badges` after it, `sub` under it, and `cell` at the right end.
fn row(avatar: El, name: String, badges: Vec<El>, sub: String, cell: El) -> El {
    el("div.person").c(avatar).c(el("div.who").c(el("b").c(el("span.nm").c(name)).c(badges)).c(el("span").c(sub))).c(el("span.role").c(cell))
}

/// Asks the Cloud to let what `text` names (see `share_target`) open the board at `path` as Can view: a person by e-mail through `POST <path>/people` (someone outside the space gets a pending invite whose link the status line offers to copy, saying whether the e-mail went out) or a team through `POST <path>/access`; the status line names the e-mail or team it resolved, not the text typed. Text that names nobody, or more than one member or team, says so in the status line and sends nothing.
fn invite(path: &str, text: String, space: &Value) {
    let (target, shown) = match share_target(&text, space) {
        Ok(found) => found,
        Err(key) => {
            if let Some(m) = by_id("share").and_then(|p| q(&p, ".msg")) {
                m.set_text_content(Some(&t(key)));
            }
            return;
        }
    };
    let (route, body) = match &target {
        Target::Email(e) => (format!("{path}/people"), json!({"email": e, "role": "viewer"})),
        Target::Team(id) => (format!("{path}/access"), json!({"kind": "team", "subject": id, "role": "viewer"})),
    };
    save(route, body, move |r| {
        if has(r, "pending") {
            let sent = if has(r, "mailed") { t("share.mailed") } else { t("share.not_mailed") };
            (format!("{} {sent}", tf("share.invite_made", &[("email", &shown)])), Some(s(r, "url")))
        } else {
            (tf("share.opens", &[("who", &shown)]), None)
        }
    });
}

/// Returns the text in the field of the form that sent `e`.
fn typed(e: &Event) -> String {
    e.current_target().and_then(|f| f.dyn_into::<Element>().ok()).and_then(|f| q(&f, "input")).and_then(|i| i.dyn_into::<HtmlInputElement>().ok()).map(|i| i.value()).unwrap_or_default()
}

/// Draws the Share popover from the last read of the board: for the board's admins, the search "Person, team or e-mail" (members and teams of the space suggested) with Invite (see `invite`); while a change waits for the code of the e-mail (see `save`), its field with Confirm, which takes the focus, and Send the code again in the status line; then the people (the person on the page marked "(you)", a guest with the tag Guest, under the e-mail how many of their agents reach the board), the teams ("the agents follow each person") and the pending e-mail invites (tag Pending), each with its role (see `role_cell`; only the admins may change a role, never their own); the status line; the board's access, Only people invited or Whole space, with Change for the admins (its menu sets it through `POST boards/<b>`); and Copy link beside the reminder that each person's agents follow that person and never go past them. Before the board is read only the status line shows. The focus stays in the popover.
fn paint() {
    let Some(pop) = by_id("share") else { return };
    let (board, d, msg, invite_url, ask) = POP.with(|p| {
        let p = p.borrow();
        (p.board.clone(), p.data.clone(), p.msg.clone(), p.invite.clone(), p.ask.clone())
    });
    let ctx = CTX.with(|c| c.borrow().clone());
    let me = n(&ctx, "me");
    let space = get(&ctx, "space").clone();
    let status = el("div.msg").a("role", "status").c(msg).c(invite_url.map(|url| {
        el("button.btn.sm").a("type", "button").c(icon("copy")).c(el("span").c(t("share.copy_invite"))).on("click", move |e| {
            copy(&url);
            if let Some(last) = e.current_target().and_then(|x| x.dyn_into::<Element>().ok()).and_then(|b| b.last_element_child()) {
                last.set_text_content(Some(&t("share.copied")));
            }
        })
    })).c(ask.is_some().then(|| {
        el("button.btn.sm").a("type", "button").c(t("share.code_again")).on("click", |_| {
            spawn(async {
                let msg = send_code().await;
                POP.with(|p| p.borrow_mut().msg = msg);
                paint();
            });
        })
    }));
    pop.replace_children_with_node_0();
    if d.is_null() {
        crate::dom::add(&pop, status.into());
        return;
    }
    let edit = s(&d, "role") == "admin";
    let owner = n(&d, "owner");
    let path = format!("boards/{}", enc(&board));
    let mut rows: Vec<El> = Vec::new();
    for m in arr(&d, "people") {
        let id = n(m, "id");
        let agents = n(m, "agents").unwrap_or(0.0) as i64;
        let email = s(m, "email");
        let sub = match agents {
            0 => email.clone(),
            1 => format!("{email} · {}", tf("share.agent", &[("n", &1)])),
            k => format!("{email} · {}", tf("share.agents", &[("n", &k)])),
        };
        let first = name_of(m).split_whitespace().next().unwrap_or("").to_string();
        let rule = Some(s(m, "rule")).filter(|r| !r.is_empty());
        let mine = me.is_some() && id == me;
        let cell = role_cell(&path, &s(m, "role"), edit && !mine, owner.is_some() && id == owner, Target::Email(email), Some((id.unwrap_or(0.0) as i64, first, rule)));
        let badges = vec![mine.then(|| el("span.you").c(t("share.you"))), has(m, "guest").then(|| el("span.tag.guest").c(t("share.guest")))].into_iter().flatten().collect();
        rows.push(row(person(&name_of(m)), name_of(m), badges, sub, cell));
    }
    for tm in arr(&d, "teams") {
        let size = n(tm, "size").unwrap_or(0.0) as i64;
        let sub = if size == 1 { t("share.team_one") } else { tf("share.team", &[("n", &size)]) };
        let cell = role_cell(&path, &s(tm, "role"), edit, false, Target::Team(n(tm, "id").unwrap_or(0.0) as i64), None);
        rows.push(row(person(&s(tm, "name")).cls("team"), s(tm, "name"), Vec::new(), sub, cell));
    }
    for i in arr(&d, "invites") {
        let email = s(i, "email");
        let local = name_of(&json!({"email": email}));
        let cell = role_cell(&path, &s(i, "role"), edit, false, Target::Email(email.clone()), None);
        rows.push(row(person(&local), local, vec![el("span.tag.pend").c(t("share.pending"))], email, cell));
    }
    let add = edit.then(|| {
        let options: Vec<El> = arr(&space, "members")
            .iter()
            .map(|m| el("option").a("value", s(m, "email")).c(name_of(m)))
            .chain(arr(&space, "teams").iter().map(|tm| el("option").a("value", s(tm, "name"))))
            .collect();
        let (path, space) = (path.clone(), space.clone());
        el("form.add")
            .on("submit", move |e| {
                e.prevent_default();
                invite(&path, typed(&e), &space);
            })
            .c(el("label.in").c(icon("search")).c(el("input").a("name", "q").a("list", "share-list").a("placeholder", t("share.search")).a("aria-label", t("share.search")).a("autocomplete", "off")))
            .c(el("datalist#share-list").c(options))
            .c(el("button.btn").a("type", "submit").c(t("share.invite")))
    });
    let code = ask.map(|(route, body, done)| {
        el("form.add")
            .on("submit", move |e| {
                e.prevent_default();
                let mut body = body.clone();
                body["code"] = json!(typed(&e).split_whitespace().collect::<String>());
                send(route.clone(), body, done.clone());
            })
            .c(el("label.in").c(icon("padlock")).c(el("input").a("name", "code").a("inputmode", "numeric").a("autocomplete", "one-time-code").a("placeholder", t("share.code")).a("aria-label", t("share.code")).flag("required", true)))
            .c(el("button.btn").a("type", "submit").c(t("share.confirm")))
    });
    let invited = s(&d, "access") == "invited";
    let change = edit.then(|| {
        let (path, name) = (path.clone(), s(get(&space, "space"), "name"));
        opener(t("share.change"), move || {
            let set = |access: &'static str| -> Option<Rc<dyn Fn()>> {
                let path = path.clone();
                Some(Rc::new(move || {
                    let done = t(if access == "invited" { "share.now_invited" } else { "share.now_space" });
                    save(path.clone(), json!({"access": access}), move |_| (done.clone(), None));
                }))
            };
            vec![
                radio(t("share.invited"), t("share.invited_help"), invited, set("invited")),
                radio(t("share.space"), tf("share.space_help", &[("space", &name)]), !invited, set("space")),
            ]
        })
    });
    let gen = el("div.gen")
        .c(icon("padlock"))
        .c(el("div").c(el("b").c(t(if invited { "share.invited" } else { "share.space" }))).c(el("span").c(t(if invited { "share.invited_line" } else { "share.space_line" }))))
        .c(change);
    let link = format!("{}/boards#/b/{}", window().location().origin().unwrap_or_default(), enc(&board));
    let copied = el("button.btn.sm").a("type", "button").c(icon("link")).c(crate::ui::swap(&[t("share.copy"), t("share.copied")], 0)).on("click", move |e| {
        copy(&link);
        if let Some(b) = e.current_target().and_then(|x| x.dyn_into::<Element>().ok()) {
            for (i, sp) in crate::dom::qsa(b.as_ref(), ".swap > span").iter().enumerate() {
                let _ = sp.class_list().toggle_with_force("on", i == 1);
            }
        }
    });
    let foot = el("div.ft").c(icon("info")).c(el("span").c(t("share.foot"))).c(copied);
    crate::dom::add(&pop, vec![add, code, Some(el("div.pp").c(rows)), Some(status), Some(gen), Some(foot)].into());
    let inside = doc().active_element().is_some_and(|a| !pop.is_same_node(Some(a.as_ref())) && pop.contains(Some(a.as_ref())));
    if !inside {
        focus(&q(&pop, "input[name=code]").or_else(|| q(&pop, "form.add input")).unwrap_or(pop.into()));
    }
}
