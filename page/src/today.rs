use crate::deadlines::{board_dot, open, with};
use crate::dom::{el, icon, key, now, parse_date, El, Kid};
use crate::i18n::{t, tf};
use crate::router::go;
use crate::val::{arr, get, has, n, num_text, s};
use serde_json::{json, Value};
use std::cell::RefCell;

const DAY: f64 = 86_400_000.0;
const SHOWN: usize = 3;
const GROUPS: [(&str, &str); 4] = [("waiting", "#7c3aed"), ("doing", "#2563eb"), ("behind", "#e0a526"), ("finished", "#16a34a")];

thread_local! {
    static DAY_DATA: RefCell<Value> = const { RefCell::new(Value::Null) };
    static WHOLE: RefCell<[bool; 4]> = const { RefCell::new([false; 4]) };
}

/// Loads Today (`/api/today`) and keeps it; a failed request keeps the last one.
pub async fn load() {
    if let Ok(day) = crate::api::get("/api/today").await {
        DAY_DATA.with(|x| *x.borrow_mut() = day);
    }
}

/// Returns the text of `key` for `count` things: `<key>_one` for exactly one, else `key` with its `{n}`.
fn counted(key: &str, count: usize) -> String {
    if count == 1 { t(&format!("{key}_one")) } else { tf(key, &[("n", &count)]) }
}

/// Returns how many rows each group of Today has, in the order of `GROUPS`.
fn counts(day: &Value) -> [usize; 4] {
    GROUPS.map(|(g, _)| arr(day, g).len())
}

/// Returns the short text of group `i` with its count ("70 with you", "6 in progress", "117 behind", "2 finished today").
fn count_text(i: usize, count: usize) -> String {
    counted(&format!("today.n_{}", GROUPS[i].0), count)
}

/// Returns why a card is behind, from its `stale` field: the commits made since its last note, or how many whole days it has had no news; `key` picks the wording, `stale.long` for the Today row and the card panel or `stale.short` for the board card. None when the card is current.
pub fn stale_text(c: &Value, key: &str) -> Option<String> {
    let st = get(c, "stale");
    if !st.is_object() {
        return None;
    }
    let (why, count) = if s(st, "why") == "commits" {
        ("commits", n(st, "commits").unwrap_or(0.0))
    } else {
        ("silent", ((now() - parse_date(&s(st, "since"))) / DAY).floor())
    };
    let count = if count.is_finite() { count.max(1.0) as usize } else { 1 };
    Some(counted(&format!("{key}_{why}"), count))
}

/// Returns the amber mark of a card that is behind, a clock and the text of `stale_text`; None when the card is current.
pub fn stale_mark(c: &Value, key: &str) -> Option<El> {
    stale_text(c, key).map(|x| el("span.stale").c(icon("lock")).c(x))
}

/// Returns the home tile of Today, the first one: what waits for the person as its badge and, under the title, the counts of the other groups (a short text when they are all empty); a click opens `#/hoje`.
pub fn tile() -> El {
    let count = DAY_DATA.with(|x| counts(&x.borrow()));
    let parts: Vec<String> = (1..4).filter(|i| count[*i] > 0).map(|i| count_text(i, count[i])).collect();
    el("button.tile.td").data("route", "#/hoje").on("click", |_| go("#/hoje"))
        .c((count[0] > 0).then(|| el("span.tag").c(count_text(0, count[0]))))
        .c(el("div.in").c(el("b").c(t("today.title"))).c(el("small").c(if parts.is_empty() { t("today.quiet") } else { parts.join(" · ") })))
}

/// Returns one row of group `i`: what to do or the card's title, why it is behind, and in small text the card it is about, its next action or when it was finished, with how many other cards the row stands for; then the board with its color dot, who the card is with and its progress. A click, Enter or space opens the card on its own board.
fn row(r: &Value, i: usize) -> El {
    let to = format!("{}:{}", s(r, "board"), s(r, "id"));
    let title = s(r, "title");
    let action = [s(r, "ask"), s(r, "next")].into_iter().find(|x| i == 0 && !x.is_empty());
    let mut small: Vec<String> = Vec::new();
    if has(r, "parent") {
        small.push(s(get(r, "parent"), "title"));
    }
    if action.is_some() {
        small.push(title.clone());
    }
    if (i == 1 || i == 2) && has(r, "next") {
        small.push(tf("today.next", &[("text", &s(r, "next"))]));
    }
    if i == 3 {
        small.push(tf("today.finished_at", &[("t", &s(r, "finished").chars().skip(11).take(5).collect::<String>())]));
    }
    if has(r, "more") {
        small.push(tf("today.under", &[("n", &s(r, "more"))]));
    }
    let who: Kid = match with(&json!({"assignee": if i == 0 { "user".to_string() } else { s(r, "who") }})) {
        Kid::Skip => el("span.wh").c(t("today.nobody")).into(),
        k => k,
    };
    let progress = n(r, "progress").map(num_text).map(|p| el("span.td-p").c(el("span.bar").c(el("b").style(format!("width:{p}%")))).c(format!("{p}%")));
    let (id, to2) = (to.clone(), to.clone());
    el("div.pz-r.td-r").a("role", "button").a("tabindex", "0").data("id", &id).on("click", move |_| open(&to))
        .on("keydown", move |e| {
            if matches!(key(&e).as_str(), "Enter" | " ") {
                e.prevent_default();
                open(&to2);
            }
        })
        .c(el("span.pz-t").c(el("b").c(action.unwrap_or(title))).c((i == 2).then(|| stale_mark(r, "stale.long"))).c(el("small").c(small.join(" · "))))
        .c(el("span.bd").c(el("i").style(format!("background:{}", board_dot(&s(r, "board"))))).c(el("span").c(s(r, "board_title"))))
        .c(who)
        .c(progress.unwrap_or_else(|| el("span")))
}

/// Renders Today: the title, how many things wait for the person and the count of each group; then the groups waiting for you, in progress, behind and finished today, each with its count and its newest rows, `SHOWN` of them until the person asks for the rest (empty groups are left out, and a text takes their place when all are empty); and a last discreet line with how many cards are blocked by others.
pub fn render() -> web_sys::Element {
    let day = DAY_DATA.with(|x| x.borrow().clone());
    let count = counts(&day);
    let whole = WHOLE.with(|w| *w.borrow());
    let sub = if count[0] == 0 { t("today.sub_none") } else { counted("today.sub", count[0]) };
    let sum: Vec<El> = (0..4).filter(|i| count[*i] > 0).map(|i| el("span").c(el("i").style(format!("background:{}", GROUPS[i].1))).c(count_text(i, count[i]))).collect();
    let head = el("div.pg-h").c(el("div.hero").c(el("h2").c(t("today.title"))).c(el("p").c(sub))).c(el("div.sum").c(sum));
    let mut body: Vec<Kid> = Vec::new();
    for (i, (g, _)) in GROUPS.iter().enumerate().filter(|(i, _)| count[*i] > 0) {
        let shown = if whole[i] { count[i] } else { SHOWN };
        let rows: Vec<El> = arr(&day, g).iter().take(shown).map(|r| row(r, i)).collect();
        let more = (count[i] > shown).then(|| {
            el("button.td-m").a("type", "button").on("click", move |_| {
                WHOLE.with(|w| w.borrow_mut()[i] = true);
                crate::draw(false);
            }).c(tf("today.show_more", &[("n", &(count[i] - shown))]))
        });
        body.push(el("div.pz-g").cls(g).c(el("span").c(t(&format!("today.{g}")))).c(el("small").c(count[i])).into());
        body.push(el("div.pz-l").c(rows).c(more).into());
    }
    if body.is_empty() {
        body.push(el("p.pz-e").c(t("today.empty")).into());
    }
    let blocked = n(&day, "blocked").unwrap_or(0.0) as usize;
    if blocked > 0 {
        body.push(el("div.pz-foot").c(icon("flag")).c(counted("today.blocked", blocked)).into());
    }
    el("section.home#hoje").c(head).c(el("div.pz-wrap").a("role", "region").a("aria-label", t("today.title")).c(body)).e()
}
