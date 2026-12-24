use crate::deadlines::{board_dot, open, with};
use crate::dom::{by_id, el, icon, key, now, parse_date, set_timeout, spawn, El, Kid};
use crate::i18n::{t, tf};
use crate::md::{inline_tokens, Tok};
use crate::router::go;
use crate::card::robot;
use crate::val::{arr, get, has, n, num_text, s};
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};

const DAY: f64 = 86_400_000.0;
const SHOWN: usize = 3;
const GROUPS: [(&str, &str); 4] = [("waiting", "#7c3aed"), ("doing", "#2563eb"), ("behind", "#e0a526"), ("finished", "#16a34a")];

thread_local! {
    static DAY_DATA: RefCell<Value> = const { RefCell::new(Value::Null) };
    static AT: Cell<f64> = const { Cell::new(0.0) };
    static WAITS: Cell<bool> = const { Cell::new(false) };
    static WHOLE: RefCell<[bool; 4]> = const { RefCell::new([false; 4]) };
}

/// Loads Today (`/api/today`) and keeps it; a failed request keeps the last one. Returns whether it changed.
pub async fn load() -> bool {
    let got = crate::api::get("/api/today").await;
    AT.with(|a| a.set(now()));
    match got {
        Ok(day) => DAY_DATA.with(|x| x.replace(day.clone()) != day),
        Err(_) => false,
    }
}

/// Returns whether Today was loaded since the page opened.
pub fn loaded() -> bool {
    DAY_DATA.with(|x| !x.borrow().is_null())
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

/// Returns the number under `key` of the last loaded Today, 0 when it has none.
pub fn number(key: &str) -> usize {
    DAY_DATA.with(|x| n(&x.borrow(), key)).unwrap_or(0.0) as usize
}

/// Returns how many rows wait for the person.
pub fn waiting() -> usize {
    DAY_DATA.with(|x| arr(&x.borrow(), GROUPS[0].0).len())
}

/// Returns the number of rows waiting for the person as the badge of the top button shows it, empty when none does.
pub fn badge() -> String {
    let count = waiting();
    if count == 0 { String::new() } else { count.to_string() }
}

/// Brings the badge of the top button up to date on a page that does not show Today: loads Today in the background, at most once every 30 seconds however often it is called, and rewrites the badge alone.
pub fn soon() {
    if WAITS.with(|w| w.replace(true)) {
        return;
    }
    let ms = (AT.with(|a| a.get()) + 30_000.0 - now()).clamp(0.0, 30_000.0) as i32;
    set_timeout(ms, || {
        spawn(async {
            load().await;
            WAITS.with(|w| w.set(false));
            if let Some(b) = by_id("tb-waiting") {
                b.set_text_content(Some(&badge()));
            }
        })
    });
}

/// Returns the home tile of Today, the only one above the boards: what waits for the person as its badge and, under the title, how many are in progress, fell behind and are past their due date (a short text when none is); a click opens `#/hoje`.
pub fn tile() -> El {
    let count = DAY_DATA.with(|x| counts(&x.borrow()));
    let late = crate::deadlines::late();
    let mut parts: Vec<String> = (1..3).filter(|i| count[*i] > 0).map(|i| count_text(i, count[i])).collect();
    if late > 0 {
        parts.push(counted("today.n_late", late));
    }
    el("button.tile.td").data("route", "#/hoje").on("click", |_| go("#/hoje"))
        .c((count[0] > 0).then(|| el("span.tag").c(count_text(0, count[0]))))
        .c(el("div.in").c(el("b").c(t("today.title"))).c(el("small").c(if parts.is_empty() { t("today.quiet") } else { parts.join(" · ") })))
}

/// Returns the filters of Today with filter `on` pressed: everything (`#/hoje`), for you (`#/for-you`, with how many rows wait for the person) and deadlines (`#/prazos`, with how many cards have a due date). Each is a place of its own, so the browser's back button goes through them.
pub fn filters(on: &str) -> El {
    let all = [("#/hoje", "today.all", 0), ("#/for-you", "today.mine", waiting()), ("#/prazos", "today.deadlines", crate::deadlines::total())];
    el("div.flt").a("role", "group").a("aria-label", t("today.title")).c(all.into_iter().map(|(to, key, count)| {
        el("button").a("type", "button").cls(if to == on { "on" } else { "" }).a("aria-pressed", if to == on { "true" } else { "false" }).data("route", to).on("click", move |_| go(to))
            .c(t(key)).c((count > 0).then(|| el("b").c(count)))
    }).collect::<Vec<_>>())
}

/// Returns the head of Today: its title, the line `sub` under it and the counts `sum` at its end.
pub fn head(sub: String, sum: Vec<El>) -> El {
    el("div.pg-h").c(el("div.hero").c(el("h2").c(t("today.title"))).c(el("p").c(sub))).c(el("div.sum").c(sum))
}

/// Returns `text` in plain words, its web addresses taken out and added to `urls`, each once: a bare address leaves nothing behind, a `[label](address)` its label, and the other marks around an address their text. A text without an address comes back as it is.
fn plain(text: &str, urls: &mut Vec<String>) -> String {
    if !text.contains("://") {
        return text.to_string();
    }
    let mut out = String::new();
    let mut keep = |u: &str| {
        if !urls.iter().any(|x| x == u) {
            urls.push(u.to_string());
        }
    };
    let mut inner: Vec<(usize, String)> = Vec::new();
    for tok in inline_tokens(text) {
        match tok {
            Tok::Link(label, u) => {
                keep(&u);
                inner.push((out.len(), label));
            }
            Tok::Url(u) => {
                let bare = u.trim_end_matches(['.', ',', ';', ':', '!', '?', '"', '\'', ']', '>']);
                keep(bare);
                out.push_str(&u[bare.len()..]);
            }
            Tok::Bold(x) | Tok::Code(x) | Tok::Italic(x) | Tok::Strike(x) => inner.push((out.len(), x)),
            Tok::Mention(_, _, label) => out.push_str(&label),
            Tok::Image(alt, _) => out.push_str(&alt),
            Tok::Text(x) => out.push_str(&x),
        }
    }
    for (at, x) in inner.into_iter().rev() {
        out.insert_str(at, &plain(&x, urls));
    }
    let mut line = out.split_whitespace().collect::<Vec<_>>().join(" ");
    for (from, to) in [("()", ""), ("[]", ""), ("<>", ""), (" ,", ","), (" .", "."), (" ;", ";"), ("  ", " ")] {
        line = line.replace(from, to);
    }
    line.trim().trim_end_matches([':', '-', '—']).trim_end().to_string()
}

/// Returns a row of a list of Today for card `to` (`<board>:<card>`), holding its first cell: the texts of `main` (the first that has words, else the card id), an Open button per web address found in it or in `small` (see `plain`), the mark `mark`, and the texts of `small` in one line. A click, Enter or space opens the card on its own board; an Open button opens its address in another tab (the browser, in the desktop app) and nothing else, naming its site on hover. The row itself is the button, or the main text when the row holds Open buttons, so no button sits inside another.
pub fn line(to: &str, main: &[String], mark: Option<El>, small: &[String]) -> El {
    let mut urls = Vec::new();
    let texts: Vec<String> = main.iter().map(|x| plain(x, &mut urls)).collect();
    let main = texts.into_iter().find(|x| !x.is_empty()).unwrap_or_else(|| format!("#{}", to.split_once(':').map_or(to, |p| p.1)));
    let small: Vec<String> = small.iter().map(|x| plain(x, &mut urls)).filter(|x| !x.is_empty()).collect();
    let press = |e: El| e.a("role", "button").a("tabindex", "0");
    let (id, by_click, by_key) = (to.to_string(), to.to_string(), to.to_string());
    let row = el("div.pz-r.td-r").data("id", &id).on("click", move |_| open(&by_click)).on("keydown", move |e| {
        if matches!(key(&e).as_str(), "Enter" | " ") {
            e.prevent_default();
            e.stop_propagation();
            open(&by_key);
        }
    });
    let title = el("b").c(main);
    let (row, title) = if urls.is_empty() { (press(row), title) } else { (row, press(title)) };
    let links: Vec<El> = urls.iter().map(|u| {
        el("a.gob").a("href", u).a("target", "_blank").a("rel", "noopener noreferrer").a("title", crate::sites::host(u))
            .on("click", |e| e.stop_propagation()).on("keydown", |e| e.stop_propagation()).c(t("today.open"))
    }).collect();
    let links = (!links.is_empty()).then(|| el("span.gobs").c(links));
    row.c(el("span.pz-t").c(title).c(links).c(mark).c(el("small").c(small.join(" · "))))
}

/// Returns who works on row `r`: "With you" when it waits for the person (`mine`); every agent of its `agents` else, by name when it is one, or, when there are several, the bot avatars of the first two, a third one with `+<how many more>` when there are others, and how many they are, with all the names on hover and for screen readers; "Nobody now" without any.
fn people(r: &Value, mine: bool) -> Kid {
    if mine {
        return with(&json!({"assignee": "user"}));
    }
    let names: Vec<String> = arr(r, "agents").iter().map(crate::val::text).collect();
    match names.len() {
        0 => el("span.wh").c(t("today.nobody")).into(),
        1 => with(&json!({"assignee": names[0]})),
        count => {
            let (label, all) = (tf("today.agents", &[("n", &count)]), names.join(", "));
            let mut icons: Vec<El> = names.iter().take(2).map(|a| robot(a)).collect();
            if count > 2 {
                icons.push(el("span.av.plus").a("title", names[2..].join(", ")).c(format!("+{}", count - 2)));
            }
            el("span.wh").a("role", "img").a("aria-label", format!("{label}: {all}")).a("title", all).c(el("span.avs").c(icons)).c(el("b").c(label)).into()
        }
    }
}

/// Returns one row of group `i` (see `line`): what to do or the card's title, why it is behind, and in small text the card it is about, its next action or when it was finished, with how many other cards the row stands for; then the board with its color dot, who works on it (see `people`) and its progress.
fn row(r: &Value, i: usize) -> El {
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
    let main: Vec<String> = action.into_iter().chain([title]).collect();
    let progress = n(r, "progress").map(num_text).map(|p| el("span.td-p").c(el("span.bar").c(el("b").style(format!("width:{p}%")))).c(format!("{p}%")));
    line(&format!("{}:{}", s(r, "board"), s(r, "id")), &main, (i == 2).then(|| stale_mark(r, "stale.long")).flatten(), &small)
        .c(board_cell(&s(r, "board"), s(r, "board_title")))
        .c(people(r, i == 0))
        .c(progress.unwrap_or_else(|| el("span")))
}

/// Returns the cell of a row that names board `id`: its color dot and its title.
pub fn board_cell(id: &str, title: String) -> El {
    el("span.bd").c(el("i").style(format!("background:{}", board_dot(id)))).c(el("span").c(title))
}

/// Returns the heading of group `i` of `count` rows.
fn heading(i: usize, count: usize) -> El {
    el("div.pz-g").cls(GROUPS[i].0).c(el("span").c(t(&format!("today.{}", GROUPS[i].0)))).c(el("small").c(count))
}

/// Returns the line under the title: how many things wait for the person.
fn waiting_text(count: usize) -> String {
    if count == 0 { t("today.sub_none") } else { counted("today.sub", count) }
}

/// Renders Today filtered on what is for the person, as a list: the title, the filters and every row waiting for them, newest first; or a text when none does. The board, the table and the timeline of the same place are drawn by `over`.
pub fn mine() -> web_sys::Element {
    let day = DAY_DATA.with(|x| x.borrow().clone());
    let rows: Vec<El> = arr(&day, "waiting").iter().map(|r| row(r, 0)).collect();
    let count = rows.len();
    let body: Vec<Kid> = if count == 0 { vec![el("p.pz-e").c(t("today.sub_none")).into()] } else { vec![heading(0, count).into(), el("div.pz-l").c(rows).into()] };
    el("section.home#para-voce").c(head(waiting_text(count), Vec::new())).c(filters("#/for-you")).c(el("div.pz-wrap").a("role", "region").a("aria-label", t("today.mine")).c(body)).e()
}

/// Returns `view`, the board, the table or the timeline of For you, under the filters of Today.
pub fn over(view: web_sys::Element) -> web_sys::Element {
    el("div.td-v").c(filters("#/for-you")).c(el("div.td-in").c(view)).e()
}

/// Renders Today unfiltered: the title, how many things wait for the person and the count of each group; the filters; then the groups waiting for you, in progress, behind and finished today, each with its count and its newest rows, `SHOWN` of them until the person asks for the rest (empty groups are left out, and a text takes their place when all are empty); and a last discreet line with how many cards are blocked by others.
pub fn render() -> web_sys::Element {
    let day = DAY_DATA.with(|x| x.borrow().clone());
    let count = counts(&day);
    let whole = WHOLE.with(|w| *w.borrow());
    let sum: Vec<El> = (0..4).filter(|i| count[*i] > 0).map(|i| el("span").c(el("i").style(format!("background:{}", GROUPS[i].1))).c(count_text(i, count[i]))).collect();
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
        body.push(heading(i, count[i]).into());
        body.push(el("div.pz-l").c(rows).c(more).into());
    }
    if body.is_empty() {
        body.push(el("p.pz-e").c(t("today.empty")).into());
    }
    let blocked = n(&day, "blocked").unwrap_or(0.0) as usize;
    if blocked > 0 {
        body.push(el("div.pz-foot").c(icon("flag")).c(counted("today.blocked", blocked)).into());
    }
    el("section.home#hoje").c(head(waiting_text(count[0]), sum)).c(filters("#/hoje")).c(el("div.pz-wrap").a("role", "region").a("aria-label", t("today.title")).c(body)).e()
}

#[cfg(test)]
mod tests {
    use super::plain;

    #[test]
    fn addresses_leave_the_text_and_are_kept_once() {
        let of = |text: &str| {
            let mut urls = Vec::new();
            let line = plain(text, &mut urls);
            (line, urls.join(" "))
        };
        assert_eq!(of("Abrir http://localhost:3207 e seguir a lista"), ("Abrir e seguir a lista".into(), "http://localhost:3207".into()));
        assert_eq!(of("Ver [o roteiro](https://a.b/c), depois https://a.b/c."), ("Ver o roteiro, depois.".into(), "https://a.b/c".into()));
        assert_eq!(of("Testar: `http://localhost:1/x`"), ("Testar".into(), "http://localhost:1/x".into()));
        assert_eq!(of("https://a.b"), (String::new(), "https://a.b".into()));
        assert_eq!(of("manter a_b_c e *isto*"), ("manter a_b_c e *isto*".into(), String::new()));
    }
}
