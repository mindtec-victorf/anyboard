use crate::dom::{el, enc, icon, parse_date, El};
use crate::i18n::{t, tf};
use crate::router::go;
use crate::val::{arr, has, s};
use serde_json::Value;

const DAY: f64 = 86_400_000.0;
const GROUPS: [&str; 4] = ["late", "today", "week", "later"];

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

/// Returns a due date `YYYY-MM-DD` as day and month in the page language ("16/12", "12/16").
fn short(due: &str) -> String {
    let lang = crate::dom::doc().document_element().and_then(|e| e.get_attribute("lang")).unwrap_or_default();
    let opts = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&opts, &"day".into(), &"2-digit".into());
    let _ = js_sys::Reflect::set(&opts, &"month".into(), &"2-digit".into());
    let f = js_sys::Intl::DateTimeFormat::new(&js_sys::Array::of1(&lang.into()), &opts).format();
    let d = js_sys::Date::new(&format!("{due}T00:00:00").into());
    f.call1(&wasm_bindgen::JsValue::NULL, &d).ok().and_then(|v| v.as_string()).unwrap_or_else(|| due.to_string())
}

/// Returns the dot color of board `id`: one of six fixed colors picked by the sum of its characters, so a board keeps its color on every row.
fn board_dot(id: &str) -> &'static str {
    ["#2f9e8f", "#2563eb", "#7b61ff", "#c8612b", "#0891b2", "#d9534f"][id.bytes().map(usize::from).sum::<usize>() % 6]
}

/// Returns one row: the due date, the title, the source board with its color dot and the For you column; a click opens the card on its own board.
fn row(c: &Value, g: &str) -> El {
    let to = format!("#/b/{}/c/{}", enc(&s(c, "source_board")), enc(&s(c, "source_id")));
    let col = s(c, "column");
    el("button.dl-r").a("type", "button").data("id", s(c, "id")).on("click", move |_| go(&to))
        .c(el("span.dl-d").cls(g).c(icon("cal")).c(short(&s(c, "due"))))
        .c(el("span.dl-t").c(s(c, "title")))
        .c(el("span.dl-s").c(el("i.dl-dot").style(format!("background:{}", board_dot(&s(c, "source_board"))))).c(s(c, "source_title")))
        .c(el("span.dl-c").cls(&col).c(t(&format!("col.{col}"))))
}

/// Renders My deadlines from the For you payload `d` (the cards that are for the person, see `userboard::cards`): the cards with a due date in four groups (late, today, this week up to Sunday, later), soonest first, each group with its count; empty groups are left out.
pub fn render(d: &Value) -> web_sys::Element {
    let now = js_sys::Date::new_0();
    let today = js_sys::Date::new_with_year_month_day(now.get_full_year(), now.get_month() as i32, now.get_date() as i32).get_time();
    let mut cards: Vec<(f64, &Value)> = arr(d, "cards").iter().filter(|c| has(c, "due")).map(|c| (parse_date(&format!("{}T00:00:00", s(c, "due"))), c)).filter(|(ms, _)| ms.is_finite()).collect();
    cards.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut parts: Vec<El> = vec![el("div.dl-h").c(el("span.dl-b").c(icon("cal"))).c(el("h2").c(t("deadlines.title"))).c(el("small").c(t("deadlines.sub")))];
    for (i, g) in GROUPS.iter().enumerate() {
        let rows: Vec<El> = cards.iter().filter(|(ms, _)| group(((ms - today) / DAY).round() as i64, now.get_day()) == i).map(|(_, c)| row(c, g)).collect();
        if !rows.is_empty() {
            parts.push(el("div.dl-g").cls(*g).c(tf(&format!("deadlines.{g}"), &[("n", &rows.len())])));
            parts.extend(rows);
        }
    }
    if cards.is_empty() {
        parts.push(el("p.dl-e").c(t("deadlines.empty")));
    }
    el("section.home#home").c(el("div.dl").a("role", "region").a("aria-label", t("deadlines.title")).c(parts)).e()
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
