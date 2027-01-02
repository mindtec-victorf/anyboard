use crate::compose::enter_sends;
use crate::datefield::{date_field, page_iso};
use crate::deadlines::open;
use crate::dom::{by_id, el, enc, focus, icon, listen, now, session_get, session_set, spawn, target_value, today_iso, El, Kid};
use crate::i18n::{counted, t, tf};
use crate::router::go;
use crate::today::{board_cell, filters, gobs, head, plain};
use crate::ui::toast;
use crate::val::{arr, get, has, n, s};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use wasm_bindgen::JsCast;
use web_sys::{Element, HtmlTextAreaElement};

const DAY: f64 = 86_400_000.0;
const DRAFTS_AT: &str = "devboard.drafts";
const SHOWN: usize = 3;
const GROUPS: [&str; 3] = ["answer", "test", "do"];
const OLD_GROUPS: [&str; 3] = ["solved", "idle", "open"];

thread_local! {
    static MINE: RefCell<Value> = const { RefCell::new(Value::Null) };
    static CLEAN: RefCell<Value> = const { RefCell::new(Value::Null) };
    static MADE: RefCell<(String, Value)> = const { RefCell::new((String::new(), Value::Null)) };
    static HIDDEN: RefCell<HashSet<String>> = RefCell::default();
    static WHOLE: RefCell<HashSet<&'static str>> = RefCell::default();
    static DRAFTS: RefCell<HashMap<String, String>> = RefCell::new(session_get(DRAFTS_AT).and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default());
    static PICKED: RefCell<HashMap<String, bool>> = RefCell::default();
    static ARCHIVED: RefCell<Vec<(String, String)>> = const { RefCell::new(Vec::new()) };
}

/// Keeps what waits for the person as the server just told it (`mine` of `/api/today`), which ends every guess about the rows that left the screen on a click.
pub fn keep(day: &Value) {
    MINE.with(|x| x.replace(get(day, "mine").clone()));
    HIDDEN.with(|h| h.borrow_mut().clear());
}

/// Loads the cards that wait for too long (`/api/cleanup`) and keeps them, unless a write of the person was going on meanwhile; a failed request keeps the last ones. Returns whether they changed.
pub async fn load_cleanup() -> bool {
    let mark = crate::guess::mark();
    match crate::api::get("/api/cleanup").await {
        Ok(v) if crate::guess::fresh(mark) || !cleanup_loaded() => CLEAN.with(|x| x.replace(v.clone()) != v),
        _ => false,
    }
}

/// Returns whether the cards that wait for too long were loaded since the page opened.
pub fn cleanup_loaded() -> bool {
    CLEAN.with(|x| !x.borrow().is_null())
}

/// Splits the key of a decision, `<board>:<card>#<n>`, into its three parts.
fn parts(key: &str) -> Option<(&str, &str, &str)> {
    let (b, rest) = key.split_once(':')?;
    let (c, n) = rest.rsplit_once('#')?;
    Some((b, c, n))
}

/// Loads decision `key` (`<board>:<card>#<n>`) and keeps it, unless a write of the person was going on meanwhile. Returns whether it changed; fails when the question does not exist.
pub async fn load_decision(key: &str) -> Result<bool, crate::api::ApiErr> {
    let (b, c, n) = parts(key).unwrap_or_default();
    let mark = crate::guess::mark();
    let v = crate::api::get(&format!("/api/b/{}/cards/{}/decision/{}", enc(b), enc(c), enc(n))).await?;
    if !crate::guess::fresh(mark) && decision_loaded(key) {
        return Ok(false);
    }
    let new = (key.to_string(), v);
    Ok(MADE.with(|x| x.replace(new.clone()) != new))
}

/// Returns whether decision `key` is the one loaded.
pub fn decision_loaded(key: &str) -> bool {
    MADE.with(|x| x.borrow().0 == key)
}

/// Returns the key that names row `r` of group `g` while it is on screen: its question for an answer, else its card.
fn key_of(g: &str, r: &Value) -> String {
    let card = format!("{}:{}", s(r, "board"), s(r, "id"));
    if g == "answer" { format!("{card}#{}", s(r, "n")) } else { card }
}

/// Returns whether the row named `key` left the screen on a click the server has not confirmed yet.
fn hidden(key: &str) -> bool {
    HIDDEN.with(|h| h.borrow().contains(key))
}

/// Returns the rows of group `g` of `data` still on screen.
fn rows(data: &Value, g: &str) -> Vec<Value> {
    arr(data, g).iter().filter(|r| !hidden(&key_of(g, r))).cloned().collect()
}

/// Returns how many rows Para você has: what the Today button, its home tile and the filter count.
pub fn waiting() -> usize {
    MINE.with(|m| GROUPS.iter().map(|g| rows(&m.borrow(), g).len()).sum())
}

/// Returns how many cards wait for too long: the loaded ones on screen, else as Today counted them.
pub fn old() -> usize {
    if cleanup_loaded() {
        return CLEAN.with(|c| OLD_GROUPS.iter().map(|g| rows(&c.borrow(), g).len()).sum());
    }
    MINE.with(|m| n(&m.borrow(), "old")).unwrap_or(0.0) as usize
}

/// Takes the rows named `keys` off the screen, runs `act` and, when it returns false, puts them back; the text the person wrote in them is dropped only when it worked.
fn act_on(keys: Vec<String>, act: impl std::future::Future<Output = bool> + 'static) {
    HIDDEN.with(|h| h.borrow_mut().extend(keys.iter().cloned()));
    crate::draw(false);
    spawn(async move {
        if act.await {
            return drafts(|d| d.retain(|k, _| !keys.contains(k)));
        }
        HIDDEN.with(|h| h.borrow_mut().retain(|k| !keys.contains(k)));
        crate::draw(false);
    });
}

/// Returns the day and time of `ts` as people say it: "today, 08:10", else day/month.
fn when(ts: &str) -> String {
    if ts.get(..10) == Some(today_iso().as_str()) {
        return tf("mine.today_at", &[("t", &ts.get(11..16).unwrap_or(""))]);
    }
    crate::table::day_month(ts)
}

/// Returns how many whole days ago `ts` was, at least 1.
fn days(ts: &str) -> i64 {
    ((now() - crate::dom::parse_date(ts)) / DAY).floor().max(1.0) as i64
}

/// Returns a small button with `label`, `main` for the one the row suggests, that runs `run`.
fn button(label: String, main: bool, run: impl Fn() + 'static) -> El {
    el("button.mb").a("type", "button").cls(if main { "p" } else { "" }).on("click", move |_| run()).c(label)
}

/// Returns the choices of question `q`: what holds meanwhile, and a button per option that sends its text through `send`, the suggested one marked, with the button `other` after them; None when it has none of them.
pub fn choices(q: &Value, send: Rc<dyn Fn(String)>, other: Option<El>) -> Option<El> {
    let options = arr(q, "options");
    let held = has(q, "meanwhile").then(|| el("div.n").c(el("i").c(t("mine.meanwhile"))).c(" ").c(s(q, "meanwhile")));
    if options.is_empty() && held.is_none() && other.is_none() {
        return None;
    }
    let best = n(q, "suggest").unwrap_or(0.0) as usize;
    let mut list: Vec<El> = options.iter().enumerate().map(|(i, o)| {
        let (text, send) = (crate::val::text(o), send.clone());
        let label = text.clone();
        button(label, i + 1 == best, move || send(text.clone())).c((i + 1 == best).then(|| el("small").c(t("mine.suggested"))))
    }).collect();
    list.extend(other);
    Some(el("div.dvc").c(held).c((!list.is_empty()).then(|| el("div.dvo").c(list))))
}

/// Returns the text kept as draft `key` (see `keep_draft`), None when there is none.
pub fn draft(key: &str) -> Option<String> {
    DRAFTS.with(|d| d.borrow().get(key).cloned())
}

/// Changes the drafts with `f` and saves them in `sessionStorage`, so they outlive a reload of the page but not its tab.
fn drafts<R>(f: impl FnOnce(&mut HashMap<String, String>) -> R) -> R {
    DRAFTS.with(|d| {
        let r = f(&mut d.borrow_mut());
        session_set(DRAFTS_AT, &json!(*d.borrow()).to_string());
        r
    })
}

/// Keeps `text` as draft `key` until the tab closes, or drops the draft with None or an empty text.
pub fn keep_draft(key: &str, text: Option<String>) {
    drafts(|d| match text.filter(|x| !x.is_empty()) {
        Some(x) => d.insert(key.to_string(), x),
        None => d.remove(key),
    });
}

/// Drops every draft, as when the person signs out: the next one to use this tab does not find them.
pub fn forget_drafts() {
    drafts(|d| d.clear());
}

/// Opens or closes the text box of row `key`, focused when it opens.
fn toggle_box(key: &str) {
    let opened = drafts(|d| {
        if d.remove(key).is_some() {
            return false;
        }
        d.insert(key.to_string(), String::new());
        true
    });
    crate::draw(false);
    if let Some(e) = by_id(&format!("w-{key}")).filter(|_| opened) {
        focus(&e);
    }
}

/// Returns the open text box of row `key`, with what the person wrote in it so far, None while it is closed: Enter or the button `label` sends the text through `send`, and an empty one only shows a notice.
fn writer(key: &str, hint: String, label: String, send: Rc<dyn Fn(String)>) -> Option<El> {
    let draft = DRAFTS.with(|d| d.borrow().get(key).cloned())?;
    let area: HtmlTextAreaElement = el("textarea").a("id", format!("w-{key}")).a("rows", "2").a("aria-label", &hint).a("placeholder", &hint).e().unchecked_into();
    area.set_value(&draft);
    let k = key.to_string();
    listen(&area, "input", false, move |e| {
        drafts(|d| d.insert(k.clone(), target_value(&e)));
    });
    let a = area.clone();
    let go: Rc<dyn Fn()> = Rc::new(move || {
        let text = a.value().trim().to_string();
        if text.is_empty() { toast(&t("mine.empty")) } else { send(text) }
    });
    enter_sends(&area, go.clone());
    let k = key.to_string();
    let acts = el("div.dvo").c(button(label, true, move || go())).c(button(t("ui.cancel"), false, move || toggle_box(&k)));
    Some(el("div.dvw").c(Element::from(area)).c(acts))
}

/// Returns the title of a row, `text` in plain words, which opens card `to` on its own board, with an Open button per web address it had.
fn title(text: &str, to: &str) -> Vec<El> {
    let mut urls = Vec::new();
    let shown = plain(text, &mut urls);
    let to = to.to_string();
    let name = el("button.t").a("type", "button").a("title", &shown).on("click", move |_| open(&to)).c(&shown);
    std::iter::once(name).chain(gobs(&urls)).collect()
}

/// Returns the frame of a row for card `to`: its title, the small `facts` under it after the board, and the buttons `acts` at its end.
fn frame(r: &Value, text: &str, facts: Vec<Kid>, acts: Vec<El>) -> El {
    let to = format!("{}:{}", s(r, "board"), s(r, "id"));
    let facts: Vec<El> = facts.into_iter().filter(|k| !matches!(k, Kid::Skip)).map(|k| el("span").c(k)).collect();
    el("div.dv").data("id", &to)
        .c(el("div.dv-t").c(title(text, &to)).c(el("div.s").c(board_cell(&s(r, "board"), s(r, "board_title"))).c(facts)))
        .c((!acts.is_empty()).then(|| el("div.dva").c(acts)))
}

/// Sends `text` as the person's answer to question `r`, whose row leaves the screen at once.
fn answer(r: &Value, text: String) {
    let (board, op) = (s(r, "board"), json!({"op": "reply", "card": s(r, "id"), "n": get(r, "n"), "text": text}));
    act_on(vec![key_of("answer", r)], async move { crate::write_now(board, vec![op], t("toast.answered")).await });
}

/// Returns the row of open question `r`: the question, its card, who asked and whether they stopped, what holds meanwhile, its options and the box for an answer in words.
fn ask_row(r: &Value) -> El {
    let key = key_of("answer", r);
    let send: Rc<dyn Fn(String)> = {
        let r = r.clone();
        Rc::new(move |text| answer(&r, text))
    };
    let stopped = has(r, "stopped");
    let state = el("span.wt").cls(if stopped { "off" } else { "" }).c(t(if stopped { "mine.stopped" } else { "mine.goes_on" }));
    let who = tf("mine.asked", &[("who", &s(r, "by")), ("when", &crate::ui::ago(&s(r, "ts")))]);
    let (k, hint) = (key.clone(), t("req.placeholder"));
    let box_ = writer(&key, hint, t("req.send"), send.clone());
    let words = box_.is_none().then(|| button(t("mine.in_words"), arr(r, "options").is_empty(), move || toggle_box(&k)));
    frame(r, &s(r, "text"), vec![s(r, "title").into(), who.into(), state.into()], Vec::new()).c(choices(r, send, words)).c(box_)
}

/// Moves card `r` to Done, its row leaving the screen at once; it comes back when the person says no to delivering a card an agent holds, or when the server refuses it.
fn finish(r: &Value) {
    let (board, card) = (s(r, "board"), s(r, "id"));
    act_on(vec![key_of("do", r)], async move {
        match crate::actions::move_card(&board, &card, "done", None).await {
            Ok(Some(_)) => {
                toast(&t("mine.finished"));
                true
            }
            Ok(None) => false,
            Err(e) => {
                toast(&tf("toast.fail", &[("err", &e.msg())]));
                false
            }
        }
    });
}

/// Gives card `r` back to its agent with what is wrong with it, `text`, as a message, and moves it to In progress.
fn give_back(r: &Value, text: String) {
    let (board, card, to) = (s(r, "board"), s(r, "id"), s(r, "back"));
    let done = tf("mine.gave_back", &[("who", &to.strip_prefix("agent:").unwrap_or(&to))]);
    let list = vec![
        json!({"op": "message", "card": card, "text": text}),
        json!({"op": "set", "card": card, "changes": {"assignee": to}}),
        json!({"op": "move", "card": card, "status": "doing"}),
    ];
    act_on(vec![key_of("test", r)], async move { crate::write_now(board, list, done).await });
}

/// Returns the row of card `r`, ready to be tested: what to test, since when, what is left, and the buttons to give it back, open it and approve it.
fn test_row(r: &Value) -> El {
    let key = key_of("test", r);
    let left = n(r, "left").unwrap_or(0.0) as usize;
    let since = s(r, "since");
    let ready = if since.get(..10) == Some(today_iso().as_str()) { tf("mine.ready_since", &[("when", &when(&since))]) } else { counted("mine.ready_days", days(&since) as usize) };
    let todo = if left == 0 { t("mine.only_ok") } else { counted("mine.left", left) };
    let next = has(r, "next").then(|| el("div.n").c(plain(&s(r, "next"), &mut Vec::new())));
    let (k, to, r1, r2) = (key.clone(), key.clone(), r.clone(), r.clone());
    let acts = vec![
        button(t("mine.give_back"), false, move || toggle_box(&k)),
        button(t("today.open"), false, move || open(&to)),
        button(t("mine.approve"), true, move || finish(&r1)),
    ];
    let hint = tf("mine.what_wrong", &[("who", &s(r, "back").trim_start_matches("agent:"))]);
    frame(r, &s(r, "title"), vec![ready.into(), todo.into()], acts).c(next).c(writer(&key, hint, t("mine.give_back"), Rc::new(move |x| give_back(&r2, x))))
}

/// Puts card `r` off to `day` (`YYYY-MM-DD`), its due date from now on: it leaves Para você until then.
fn put_off(r: &Value, day: String) {
    let (board, card) = (s(r, "board"), s(r, "id"));
    let done = tf("mine.put_off_to", &[("day", &crate::table::day_month(&day))]);
    act_on(vec![key_of("do", r)], async move { crate::write_now(board, vec![json!({"op": "set", "card": card, "changes": {"due": day}})], done).await });
}

/// Returns the day `ahead` days from today as `YYYY-MM-DD`.
fn day_ahead(ahead: u32) -> String {
    let d = js_sys::Date::new_0();
    d.set_date(d.get_date() + ahead);
    format!("{:04}-{:02}-{:02}", d.get_full_year(), d.get_month() + 1, d.get_date())
}

/// Opens under `at` the menu of when to come back to card `r`: tomorrow, next Monday or a day the person types.
fn when_menu(at: &Element, r: &Value) {
    let monday = (8 - js_sys::Date::new_0().get_day()) % 7;
    let monday = if monday == 0 { 7 } else { monday };
    let item = |label: String, ahead: u32| {
        let r = r.clone();
        crate::menu::icon_act("cal", label, move || put_off(&r, day_ahead(ahead)))
    };
    let r2 = r.clone();
    let field = date_field("", &t("mine.pick_day")).on("keydown", move |e| {
        e.stop_propagation();
        if crate::dom::key(&e) != "Enter" {
            return;
        }
        match page_iso(&target_value(&e)).filter(|d| *d > today_iso()) {
            Some(d) => {
                crate::menu::close();
                put_off(&r2, d);
            }
            None => toast(&t("mine.bad_day")),
        }
    });
    let items = vec![item(t("mine.tomorrow"), 1), item(t("mine.next_week"), monday), crate::menu::Item::Raw(el("label.mw-day").c(el("span").c(t("mine.pick_day"))).c(field))];
    crate::menu::open_under_end(at, items);
}

/// Returns the row of card `r`, for the person to do: what to do, the card, who left it and when, and the buttons to put it off and to finish it.
fn do_row(r: &Value) -> El {
    let what = [s(r, "next"), s(r, "title")].into_iter().find(|x| !x.is_empty()).unwrap_or_default();
    let card: Kid = if has(r, "next") { s(r, "title").into() } else if has(r, "parent") { s(r, "parent").into() } else { Kid::Skip };
    let by = s(r, "by");
    let noted = if by.is_empty() || crate::ui::is_person(&by, &[]) { when(&s(r, "since")) } else { tf("mine.noted", &[("who", &by), ("when", &when(&s(r, "since")))]) };
    let (r1, r2) = (r.clone(), r.clone());
    let later = el("button.mb").a("type", "button").a("aria-haspopup", "menu").on("click", move |e| {
        e.stop_propagation();
        if let Some(b) = e.current_target().and_then(|x| x.dyn_into::<Element>().ok()) {
            when_menu(&b, &r1);
        }
    }).c(t("mine.put_off"));
    frame(r, &what, vec![card, noted.into()], vec![later, button(t("mine.done"), true, move || finish(&r2))])
}

/// Returns the heading of group `g`, whose texts are `mine.<g>`, over `count` rows.
fn heading(g: &str, count: usize) -> El {
    el("div.pz-g").cls(g).c(el("span").c(t(&format!("mine.{g}")))).c(el("small").c(count))
}

/// Returns the button that shows the `left` rows of group `g` that are folded; None without any.
fn more(g: &'static str, left: usize) -> Option<El> {
    (left > 0).then(|| {
        el("button.td-m").a("type", "button").on("click", move |_| {
            WHOLE.with(|w| w.borrow_mut().insert(g));
            crate::draw(false);
        }).c(tf("today.show_more", &[("n", &left)]))
    })
}

/// Returns `body` as the page `id` of Today, with its title, the line `sub` and the filters with `on` pressed.
fn page(id: &str, name: String, sub: String, on: &str, body: Vec<Kid>) -> Element {
    el("section.home").a("id", id).c(head(name.clone(), sub, Vec::new())).c(filters(on)).c(el("div.pz-wrap").a("role", "region").a("aria-label", name).c(body)).e()
}

/// Returns the groups of what waits for the person (see `render`), each a heading and its rows with their buttons; empty when nothing waits.
pub fn groups() -> Vec<Kid> {
    let data = MINE.with(|m| m.borrow().clone());
    let mut body: Vec<Kid> = Vec::new();
    for g in GROUPS {
        let all = rows(&data, g);
        if all.is_empty() {
            continue;
        }
        let shown = if WHOLE.with(|w| w.borrow().contains(g)) { all.len() } else { SHOWN };
        let row = match g { "answer" => ask_row, "test" => test_row, _ => do_row };
        body.push(heading(g, all.len()).into());
        body.push(el("div.pz-l").c(all.iter().take(shown).map(row).collect::<Vec<_>>()).c(more(g, all.len().saturating_sub(shown))).into());
    }
    body
}

/// Renders Para você as a list: how many agents stopped to wait for the person, then the questions to answer, the cards to test and the things to do, each group with its first `SHOWN` rows until the person asks for the rest; or a text when nothing waits. The board, the table and the timeline of the same place are drawn by `today::over`.
pub fn render() -> Element {
    let mut body = groups();
    let stopped: HashSet<String> = MINE.with(|m| rows(&m.borrow(), "answer").iter().filter(|r| has(r, "stopped")).map(|r| s(r, "by")).collect());
    let count = waiting();
    let sub = if count == 0 { t("today.sub_none") } else if stopped.is_empty() { counted("today.sub", count) } else { counted("mine.agents_stopped", stopped.len()) };
    if body.is_empty() {
        body.push(el("p.pz-e").c(t("today.sub_none")).into());
    }
    page("para-voce", t("today.mine"), sub, "#/for-you", body)
}

/// Returns why row `r` of group `g` of the cleanup is there, in words, from its `why`.
fn reason(r: &Value) -> String {
    let count = n(r, "n").unwrap_or(0.0) as usize;
    match s(r, "why").as_str() {
        "parent" => tf("clean.parent", &[("title", &s(r, "up"))]),
        "ticked" => counted("clean.ticked", count),
        "released" => tf("clean.released", &[("version", &s(r, "version")), ("latest", &s(r, "latest"))]),
        "blank" => t("clean.blank"),
        "asks" => counted("clean.asks", count),
        "test" => t("clean.test"),
        "next" => tf("clean.next", &[("text", &plain(&s(r, "next"), &mut Vec::new()))]),
        _ => t("clean.silent"),
    }
}

/// Returns whether row `key` of group `g` is marked: as the person left it, else only with a reason the history proves.
fn marked(g: &str, key: &str) -> bool {
    PICKED.with(|p| p.borrow().get(key).copied()).unwrap_or(g != "open")
}

/// Returns the row of card `r` in group `g` of the cleanup: its mark, its title and reason, its board and since when it waits.
fn old_row(g: &'static str, r: &Value) -> El {
    let key = key_of(g, r);
    let on = marked(g, &key);
    let (k, to, name) = (key.clone(), key.clone(), s(r, "title"));
    let since = s(r, "since");
    el("div.ck").data("id", &key)
        .c(el("button.x").a("type", "button").a("id", format!("x-{key}")).cls(if on { "on" } else { "" }).a("role", "checkbox").a("aria-checked", if on { "true" } else { "false" }).a("aria-label", &name).on("click", move |_| {
            PICKED.with(|p| p.borrow_mut().insert(k.clone(), !on));
            crate::draw(false);
        }))
        .c(el("div.ck-t").c(el("button.t").a("type", "button").on("click", move |_| open(&to)).c(name)).c(el("small").c(reason(r))))
        .c(board_cell(&s(r, "board"), s(r, "board_title")))
        .c(el("em").a("title", when(&since)).c(counted("clean.days", days(&since) as usize)))
}

/// Archives or brings back (`on` false) the cards `list`, each as (board, card), one batch per board; returns the ones that were written, a notice telling when some were not.
async fn archive(list: Vec<(String, String)>, on: bool) -> Vec<(String, String)> {
    let mut boards: Vec<String> = list.iter().map(|x| x.0.clone()).collect();
    boards.sort();
    boards.dedup();
    let (mut done, mut fail) = (Vec::new(), None);
    for b in boards {
        let mine: Vec<(String, String)> = list.iter().filter(|x| x.0 == b).cloned().collect();
        let ops = mine.iter().map(|x| json!({"op": "set", "card": x.1, "changes": {"archived": on}})).collect();
        match crate::api::ops(&b, ops).await {
            Ok(_) => done.extend(mine),
            Err(e) => fail = Some(e.msg()),
        }
    }
    if let Some(err) = fail {
        toast(&tf("clean.partial", &[("n", &(list.len() - done.len())), ("err", &err)]));
    }
    done
}

/// Archives the cards `list`, their rows leaving the screen at once, and offers to undo it; the ones the server refuses come back.
fn archive_marked(list: Vec<(String, String)>) {
    let key = |x: &(String, String)| format!("{}:{}", x.0, x.1);
    HIDDEN.with(|h| h.borrow_mut().extend(list.iter().map(key)));
    ARCHIVED.with(|a| a.replace(list.clone()));
    crate::draw(false);
    spawn(async move {
        let done = archive(list.clone(), true).await;
        if done.len() < list.len() {
            let refused: HashSet<String> = list.iter().filter(|x| !done.contains(x)).map(key).collect();
            HIDDEN.with(|h| h.borrow_mut().retain(|k| !refused.contains(k)));
            ARCHIVED.with(|a| a.replace(done));
            crate::draw(false);
        }
    });
}

/// Brings back the cards archived last, their rows on screen at once; the ones the server refuses leave again and can still be undone.
fn undo() {
    let list = ARCHIVED.with(|a| a.take());
    let keys: HashSet<String> = list.iter().map(|x| format!("{}:{}", x.0, x.1)).collect();
    HIDDEN.with(|h| h.borrow_mut().retain(|k| !keys.contains(k)));
    crate::draw(false);
    spawn(async move {
        let done = archive(list.clone(), false).await;
        if done.len() < list.len() {
            let refused: Vec<(String, String)> = list.into_iter().filter(|x| !done.contains(x)).collect();
            HIDDEN.with(|h| h.borrow_mut().extend(refused.iter().map(|x| format!("{}:{}", x.0, x.1))));
            ARCHIVED.with(|a| a.replace(refused));
        } else {
            toast(&t("clean.undone"));
        }
        crate::draw(false);
    });
}

/// Renders the cleanup: the cards that wait for the person for more than 7 days, in groups by the reason the history proves, those with one already marked, with a button that archives the marked ones at once and, after it, one that undoes it.
pub fn cleanup() -> Element {
    let data = CLEAN.with(|c| c.borrow().clone());
    let groups: Vec<(&'static str, Vec<Value>)> = OLD_GROUPS.iter().map(|g| (*g, rows(&data, g))).filter(|x| !x.1.is_empty()).collect();
    let total: usize = groups.iter().map(|x| x.1.len()).sum();
    let picked: Vec<(String, String)> = groups.iter().flat_map(|(g, l)| l.iter().filter(|r| marked(g, &key_of(g, r))).map(|r| (s(r, "board"), s(r, "id")))).collect();
    let mut body: Vec<Kid> = Vec::new();
    let last = ARCHIVED.with(|a| a.borrow().len());
    if last > 0 {
        body.push(el("div.dvl.undo").a("role", "status").c(el("span").c(counted("clean.archived", last))).c(button(t("clean.undo"), false, undo)).into());
    }
    if total > 0 {
        let count = picked.len();
        let press = el("button.mb.p").a("type", "button").a("id", "clean-go").flag("disabled", count == 0).on("click", move |_| archive_marked(picked.clone())).c(counted("clean.go", count));
        body.push(el("div.dvl").c(el("span").c(counted("clean.bar", total))).c(press).into());
    } else {
        body.push(el("p.pz-e").c(t("clean.none")).into());
    }
    for (g, list) in groups {
        body.push(heading(g, list.len()).into());
        body.push(el("div.pz-l").c(list.iter().map(|r| old_row(g, r)).collect::<Vec<_>>()).into());
    }
    body.push(el("div.pz-foot").c(icon("archive")).c(t("clean.foot")).into());
    page("limpeza", t("clean.title"), t("clean.sub"), "#/limpeza", body)
}

/// Returns decision `d` as it looks once the person answers `text` now: the answer that held goes to the replaced ones.
fn decided(d: &Value, text: &str, ts: &str) -> Value {
    let mut d = d.clone();
    let before = get(&d, "now").clone();
    if before.is_object() {
        let mut old = vec![json!({"text": s(&before, "text"), "ts": s(&before, "ts"), "until": ts})];
        old.extend(arr(&d, "old").iter().cloned());
        d["old"] = json!(old);
        d["cites"] = arr(&d, "cites").iter().cloned().map(|mut c| {
            c["old"] = json!(true);
            c
        }).collect();
    }
    d["now"] = json!({"text": text, "ts": ts});
    d
}

/// Sends `text` as the person's new answer to the decision on screen, shown at once as the one that holds; a refused one gives the last back.
fn decide(text: String) {
    let (key, before) = MADE.with(|m| m.borrow().clone());
    let ts = format!("{}T{}", today_iso(), js_sys::Date::new_0().to_time_string().as_string().unwrap_or_default().get(..8).unwrap_or("00:00:00"));
    MADE.with(|m| m.borrow_mut().1 = decided(&before, &text, &ts));
    let draft = drafts(|d| d.remove(&key));
    let going = crate::guess::begin();
    crate::draw(false);
    spawn(async move {
        let op = json!({"op": "reply", "card": s(&before, "id"), "n": get(&before, "n"), "text": text});
        let ok = crate::write_now(s(&before, "board"), vec![op], t("dec.changed")).await;
        drop(going);
        if ok {
            return crate::refresh_own();
        }
        MADE.with(|m| {
            if m.borrow().0 == key {
                m.borrow_mut().1 = before;
            }
        });
        drafts(|d| draft.map(|x| d.insert(key, x)));
        crate::draw(false);
    });
}

/// Returns the row of citation `c` of the decision: the item or section of the card that names it, and what it says.
fn cite_row(c: &Value) -> El {
    let to = format!("{}:{}", s(c, "board"), s(c, "id"));
    let card = s(c, "title");
    let place = if has(c, "item") {
        tf("dec.item", &[("n", &s(c, "item")), ("card", &card)])
    } else if s(c, "section").is_empty() {
        tf("dec.text", &[("card", &card)])
    } else {
        tf("dec.section", &[("card", &card), ("section", &s(c, "section"))])
    };
    let lines = n(c, "lines").unwrap_or(1.0) as usize;
    let says = tf("dec.says", &[("text", &s(c, "text"))]);
    let says = if lines > 1 { format!("{says} {}", tf("dec.lines", &[("n", &lines)])) } else { says };
    let k = to.clone();
    frame(c, &place, vec![says.into()], vec![button(t("today.open"), false, move || open(&k))]).data("id", to)
}

/// Renders the decision on screen: the question, the answer that holds with the person's words and how to change it, where the replaced answer is still cited, where the current one is, and the answers it replaced.
pub fn decision() -> Element {
    let (key, d) = MADE.with(|m| m.borrow().clone());
    let mut body: Vec<Kid> = Vec::new();
    let held = get(&d, "now").clone();
    let asked = tf("dec.asked", &[("who", &s(&d, "by")), ("when", &when(&s(&d, "ts")))]);
    let said: Kid = if held.is_object() { tf("dec.decided", &[("when", &when(&s(&held, "ts")))]).into() } else { t("dec.open").into() };
    let has_box = DRAFTS.with(|x| x.borrow().contains_key(&key));
    let k = key.clone();
    let change = (!has_box).then(|| button(t(if held.is_object() { "dec.change" } else { "req.send" }), !held.is_object(), move || toggle_box(&k)));
    let mut row = frame(&d, &s(&d, "text"), vec![s(&d, "title").into(), asked.into(), said], change.into_iter().collect());
    if held.is_object() {
        row = row.c(el("div.n").c(el("i").c(t("dec.words"))).c(" ").c(el("b").c(s(&held, "text"))));
    }
    if has_box {
        row = row.c(choices(&d, Rc::new(decide), None)).c(writer(&key, t("dec.new"), t("dec.save"), Rc::new(decide)));
    }
    body.push(el("div.pz-g.holds").c(el("span").c(t(if held.is_object() { "dec.holds" } else { "mine.answer" }))).into());
    body.push(el("div.pz-l").c(row).into());
    let old = arr(&d, "old");
    let (behind, current): (Vec<&Value>, Vec<&Value>) = arr(&d, "cites").iter().partition(|c| has(c, "old") && !old.is_empty());
    for (g, list) in [("behind", behind), ("cites", current)] {
        if !list.is_empty() {
            body.push(el("div.pz-g").cls(g).c(el("span").c(t(&format!("dec.{g}")))).c(el("small").c(list.len())).into());
            body.push(el("div.pz-l").c(list.into_iter().map(cite_row).collect::<Vec<_>>()).into());
        }
    }
    if !old.is_empty() {
        let list: Vec<El> = old.iter().map(|o| {
            let (from, to) = (crate::table::day_month(&s(o, "ts")), crate::table::day_month(&s(o, "until")));
            let span = if from == to { tf("dec.held_on", &[("day", &from)]) } else { tf("dec.held", &[("from", &from), ("to", &to)]) };
            el("div.dv.old").c(el("div.dv-t").c(el("b.t").c(s(o, "text"))).c(el("div.s").c(el("span").c(span))))
        }).collect();
        body.push(el("div.pz-g.replaced").c(el("span").c(t("dec.replaced"))).c(el("small").c(old.len())).into());
        body.push(el("div.pz-l").c(list).into());
    }
    page("decisao", t("dec.title"), t("dec.sub"), "", body)
}

/// Returns the link of question `n` of card `card` on `board` to the page of its decision.
pub fn decision_link(board: &str, card: &str, n: &str) -> El {
    let to = format!("#/for-you/d/{}/{}/{}", enc(board), enc(card), enc(n));
    el("button.dlink").a("type", "button").on("click", move |_| go(&to)).c(t("dec.see"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_decision_key_keeps_the_card_whole() {
        assert_eq!(parts("casa:fase-2#13"), Some(("casa", "fase-2", "13")));
        assert_eq!(parts("casa"), None);
    }

    #[test]
    fn a_new_answer_replaces_the_one_that_held() {
        let d = json!({"now": {"text": "Sim", "ts": "a"}, "old": [{"text": "Talvez"}], "cites": [{"id": "1", "old": false}]});
        let got = decided(&d, "Não", "b");
        assert_eq!(got["now"], json!({"text": "Não", "ts": "b"}));
        assert_eq!(got["old"][0], json!({"text": "Sim", "ts": "a", "until": "b"}));
        assert_eq!((got["old"][1]["text"].as_str(), got["cites"][0]["old"].as_bool()), (Some("Talvez"), Some(true)));
        assert_eq!(decided(&json!({"now": null, "old": []}), "Sim", "b")["old"], json!([]));
    }

    #[test]
    fn a_row_left_on_a_click_is_not_counted() {
        let day = json!({"mine": {"answer": [{"board": "p", "id": "1", "n": 2}, {"board": "p", "id": "1", "n": 3}], "test": [], "do": [{"board": "p", "id": "4"}], "old": 7}});
        keep(&day);
        assert_eq!((waiting(), old()), (3, 7));
        HIDDEN.with(|h| h.borrow_mut().insert("p:1#2".into()));
        assert_eq!(waiting(), 2);
        keep(&day);
        assert_eq!(waiting(), 3);
    }

    #[test]
    fn only_a_proven_reason_comes_marked() {
        assert!(marked("solved", "p:9") && marked("idle", "p:9") && !marked("open", "p:9"));
        PICKED.with(|p| p.borrow_mut().insert("p:9".into(), false));
        assert!(!marked("solved", "p:9"));
    }
}
