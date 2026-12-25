use crate::dom::{due_end, due_key, due_time, el, enc, icon, now, parse_date, El, Kid};
use crate::i18n::{t, tf};
use crate::router::go;
use crate::val::{get, s};
use serde_json::{json, Value};
use std::cell::RefCell;

const DAY: f64 = 86_400_000.0;
const GROUPS: [&str; 4] = ["late", "today", "week", "later"];

thread_local! {
    static CARDS: RefCell<Option<Vec<Value>>> = const { RefCell::new(None) };
}

/// Returns the group of a due date `days` away from today when today is weekday `dow` (0 = Sunday): 0 late, 1 today, 2 this week (up to Sunday), 3 later.
fn group(days: i64, dow: u32) -> usize {
    let left = (7 - i64::from(dow)) % 7;
    if days < 0 {
        0
    } else if days == 0 {
        1
    } else if days <= left {
        2
    } else {
        3
    }
}

/// Returns how many whole days from today the due date `due` (`YYYY-MM-DD`, or a time that starts with one) is, negative when it is past; None when it is not a date.
fn days(due: &str) -> Option<i64> {
    let now = js_sys::Date::new_0();
    let today = js_sys::Date::new_with_year_month_day(now.get_full_year(), now.get_month() as i32, now.get_date() as i32).get_time();
    let ms = parse_date(&format!("{}T00:00:00", due.get(..10).unwrap_or(due)));
    ms.is_finite().then(|| ((ms - today) / DAY).round() as i64)
}

/// Returns the group index of a card (see `group`): late as soon as its due moment has passed (see `dom::due_end`), so a deadline of today whose time is past is late; 3 (later) when its due date is not a date.
fn group_of(c: &Value) -> usize {
    let due = s(c, "due");
    if due_end(&due) < now() {
        return 0;
    }
    days(&due).map(|d| group(d, js_sys::Date::new_0().get_day())).unwrap_or(3)
}

/// Returns how long is left until the due date `due` in the page language: "4 d late", "today" (or "by 18:00" when it has a time, "was due at 10:00" once that time has passed) or "in 2 d"; empty when it is not a date.
pub fn left(due: &str) -> String {
    match (days(due), due_time(due)) {
        (Some(d), _) if d < 0 => tf("deadlines.ago", &[("n", &-d)]),
        (Some(0), Some(hm)) if due_end(due) < now() => tf("deadlines.was", &[("t", &hm)]),
        (Some(0), Some(hm)) => tf("deadlines.until", &[("t", &hm)]),
        (Some(0), None) => t("deadlines.due_today"),
        (Some(d), _) => tf("deadlines.in", &[("n", &d)]),
        (None, _) => String::new(),
    }
}

/// Returns a due date `YYYY-MM-DD` as the short weekday and day/month in the page language ("sex 11/12", "Fri 12/11").
fn short(due: &str) -> String {
    let lang = crate::dom::doc().document_element().and_then(|e| e.get_attribute("lang")).unwrap_or_default();
    let d = js_sys::Date::new(&format!("{}T00:00:00", due.get(..10).unwrap_or(due)).into());
    let fmt = |kv: &[(&str, &str)]| {
        let opts = js_sys::Object::new();
        for (k, v) in kv {
            let _ = js_sys::Reflect::set(&opts, &(*k).into(), &(*v).into());
        }
        let f = js_sys::Intl::DateTimeFormat::new(&js_sys::Array::of1(&lang.as_str().into()), &opts).format();
        f.call1(&wasm_bindgen::JsValue::NULL, &d).ok().and_then(|v| v.as_string()).unwrap_or_default()
    };
    format!("{} {}", fmt(&[("weekday", "short")]).trim_end_matches('.'), fmt(&[("day", "2-digit"), ("month", "2-digit")]))
}

/// Returns the dot color of board `id`: one of six fixed colors picked by the sum of its characters, so a board keeps its color on every row.
pub fn board_dot(id: &str) -> &'static str {
    ["#2f9e8f", "#2563eb", "#7b61ff", "#c8612b", "#0891b2", "#d9534f"][id.bytes().map(usize::from).sum::<usize>() % 6]
}

/// Loads every open card with a due date from the boards of this machine (the search `has:due -is:done`, archived boards left out); a failed request returns None.
pub async fn fetch() -> Option<Vec<Value>> {
    crate::api::search("has:due -is:done").await.ok()
}

/// Keeps the cards with a due date `found` by `fetch`, each with id `<board>:<card>`, source_board, source_id, source_title (the board title from the last `/api/boards` answer) and its status as `column`, soonest first (a date alone after the times of its day); a failed search keeps the last ones. Returns whether they changed.
pub fn keep(found: Vec<Value>) -> bool {
    let rows = crate::rows();
    let title = |b: &str| rows.iter().find(|r| s(r, "id") == b).map(|r| s(r, "title")).filter(|x| !x.is_empty()).unwrap_or_else(|| b.to_string());
    let mut cards: Vec<Value> = found
        .iter()
        .map(|f| {
            let (b, mut c) = (s(f, "board"), get(f, "card").clone());
            let id = s(&c, "id");
            let col = if s(&c, "state").is_empty() { s(&c, "column") } else { s(&c, "state") };
            if let Some(o) = c.as_object_mut() {
                o.insert("id".into(), json!(format!("{b}:{id}")));
                o.insert("source_board".into(), json!(b));
                o.insert("source_id".into(), json!(id));
                o.insert("source_title".into(), json!(title(&b)));
                o.insert("column".into(), json!(col));
            }
            c
        })
        .collect();
    cards.sort_by_key(|c| due_key(&s(c, "due")));
    CARDS.with(|x| x.replace(Some(cards.clone())) != Some(cards))
}

/// Returns the loaded cards as a table payload: kind `deadlines` and the cards (see `keep`).
pub fn payload() -> Value {
    json!({"kind": "deadlines", "cards": cards()})
}

/// Returns the cards kept by `keep`, none before it ran.
fn cards() -> Vec<Value> {
    CARDS.with(|x| x.borrow().clone()).unwrap_or_default()
}

/// Returns whether the cards with a due date were loaded since the page opened.
pub fn loaded() -> bool {
    CARDS.with(|x| x.borrow().is_some())
}

/// Returns how many loaded cards fall in each group: late, today, this week, later.
fn counts() -> [usize; 4] {
    let mut n = [0; 4];
    cards().iter().for_each(|c| n[group_of(c)] += 1);
    n
}

/// Returns how many cards are late: of the loaded ones, else as Today counted them.
pub fn late() -> usize {
    if loaded() { counts()[0] } else { crate::today::number("late") }
}

/// Returns how many cards have a due date: the loaded ones, else as Today counted them.
pub fn total() -> usize {
    if loaded() { cards().len() } else { crate::today::number("due") }
}

/// Returns the text of `n` late cards ("2 late"), or None when there are none.
pub fn late_text() -> Option<String> {
    let n = late();
    (n > 0).then(|| if n == 1 { t("deadlines.n_late_one") } else { tf("deadlines.n_late", &[("n", &n)]) })
}

/// Opens card `<board>:<card>` on its own board.
pub fn open(id: &str) {
    let (b, c) = id.split_once(':').unwrap_or((id, ""));
    go(&format!("#/b/{}/c/{}", enc(b), enc(c)));
}

/// Returns the pill of a due date, `text`, in the color of its group `g`.
fn pill(text: String, g: &str) -> El {
    el("span.due").cls(g).c(icon("cal")).c(text)
}

/// Returns who a card is with: `user` when it is for the person, else the name of the agent it is for (`agent:<name>@<repo>` gives `<name>`) or, for nobody, of the agent holding it; empty when it is with no one.
pub fn who(c: &Value) -> String {
    let a = match s(c, "assignee") {
        a if a.is_empty() => s(get(c, "claimed_by"), "agent"),
        a => a,
    };
    a.strip_prefix("agent:").unwrap_or(&a).split('@').next().unwrap_or_default().to_string()
}

/// Returns who a card is with (see `who`): "With you" for the person, else the agent's name, capitalized, with its bot avatar (see `card::robot`); nothing when it is with no one. The list and the table both show it.
pub fn with(c: &Value) -> Kid {
    let name = who(c);
    if name == "user" {
        return el("span.wh").c(el("span.av.me").c(icon("user"))).c(el("b").c(t("deadlines.with_you"))).into();
    }
    if name.is_empty() {
        return Kid::Skip;
    }
    let shown: String = name.chars().take(1).flat_map(char::to_uppercase).chain(name.chars().skip(1)).collect();
    el("span.wh").c(crate::card::robot(&name)).c(el("span").c(t("deadlines.with")).c(" ").c(el("b").c(shown))).into()
}

/// Returns one row of the list (see `today::line`): the title, with the column and, for a card late or due today, its date in small text; the source board with its color dot; who the card is with; and in the color of its group `g` how long is left (late and today) or the date.
fn row(c: &Value, g: &str) -> El {
    let (due, col) = (s(c, "due"), crate::board::col_name(&s(c, "column")));
    let near = g == "late" || g == "today";
    let small = if near { vec![col, short(&due)] } else { vec![col] };
    let who: Kid = match with(c) {
        Kid::Skip => el("span.wh").c(t("today.nobody")).into(),
        k => k,
    };
    crate::today::line(&s(c, "id"), &[s(c, "title")], None, &small)
        .c(crate::today::board_cell(&s(c, "source_board"), s(c, "source_title")))
        .c(who)
        .c(pill(if near { left(&due) } else { short(&due) }, g))
}

/// Renders Today filtered on the cards with a due date: the title, how many are late and are due today (or how many there are); the filters; then `table` when given, else the cards of every board with a due date in four groups (late, today, this week up to Sunday, later), soonest first, each with its count (empty groups are left out); and a last line saying that the AnyBoard Cloud also brings the deadlines the team gave in other boards, with a link to the Cloud settings.
pub fn render(table: Option<web_sys::Element>) -> web_sys::Element {
    let cards = cards();
    let n = counts();
    let total = cards.len();
    let today = (n[1] > 0).then(|| if n[1] == 1 { t("today.n_due_one") } else { tf("today.n_due", &[("n", &n[1])]) });
    let sub = match (late_text(), today) {
        (Some(late), Some(today)) => tf("today.due_both", &[("late", &late), ("today", &today)]),
        (Some(one), None) | (None, Some(one)) => format!("{one}."),
        (None, None) if total == 0 => t("deadlines.empty"),
        (None, None) if total == 1 => t("deadlines.sub_one"),
        (None, None) => tf("deadlines.sub", &[("n", &total)]),
    };
    let foot = el("div.pz-foot").c(icon("cloud")).c(t("deadlines.cloud")).c(el("a").a("href", "#").on("click", |e| {
        e.prevent_default();
        crate::cloud::open_settings("cloud");
    }).c(t("deadlines.cloud_link")));
    let mut body: Vec<Kid> = Vec::new();
    match table {
        Some(tb) => {
            let _ = tb.class_list().add_1("pz-tbl");
            body.push(tb.into());
        }
        None => {
            crate::board::lanes_of(&Value::Null);
            for (i, g) in GROUPS.iter().enumerate() {
                let rows: Vec<El> = cards.iter().filter(|c| group_of(c) == i).map(|c| row(c, g)).collect();
                if !rows.is_empty() {
                    body.push(el("div.pz-g").cls(*g).c(el("span").c(t(&format!("deadlines.{g}")))).c(el("small").c(rows.len().to_string())).into());
                    body.push(el("div.pz-l").c(rows).into());
                }
            }
            if total == 0 {
                body.push(el("p.pz-e").c(t("deadlines.empty")).into());
            }
        }
    }
    body.push(foot.into());
    el("section.home#prazos").c(crate::today::head(t("today.title"), sub, Vec::new())).c(crate::today::filters("#/prazos")).c(el("div.pz-wrap").a("role", "region").a("aria-label", t("deadlines.title")).c(body)).e()
}

#[cfg(test)]
mod tests {
    use super::group;

    #[test]
    fn due_dates_fall_in_late_today_this_week_or_later() {
        assert_eq!(group(-1, 3), 0);
        assert_eq!(group(0, 3), 1);
        assert_eq!(group(1, 3), 2);
        assert_eq!(group(4, 3), 2);
        assert_eq!(group(5, 3), 3);
        assert_eq!(group(1, 6), 2);
        assert_eq!(group(2, 6), 3);
        assert_eq!(group(1, 0), 3);
    }
}
