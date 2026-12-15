use crate::card::hours;
use crate::dom::{el, key, El};
use crate::i18n::{t, tf};
use crate::val::{arr, has, s, state_of};
use serde_json::Value;
use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;
use web_sys::Element;

const DAYS: i64 = 21;

thread_local! {
    static SHIFT: Cell<i64> = const { Cell::new(0) };
}

/// Returns the day number (days since 1970-01-01) of a civil date.
fn day_num(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468
}

/// Returns the `YYYY-MM-DD` date of a day number.
fn date_of(n: i64) -> String {
    let z = n + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    format!("{:04}-{m:02}-{d:02}", era * 400 + yoe + if m <= 2 { 1 } else { 0 })
}

/// Returns the day number of a `YYYY-MM-DD` date, or None when it is not one.
pub fn day_of(date: &str) -> Option<i64> {
    let mut p = date.get(..10)?.split('-').map(|x| x.parse::<i64>().ok());
    let (y, m, d) = (p.next()??, p.next()??, p.next()??);
    ((1..=12).contains(&m) && (1..=31).contains(&d)).then(|| day_num(y, m, d))
}

/// Returns the first and last day of a card's bar: it ends on the due date and starts at (due − estimate), the due date counting to its end and the estimate in working days of 8 h (`hours`), rounded up; a card without an estimate gets one day. None without a valid due date.
pub fn span(due: &str, estimate: &str) -> Option<(i64, i64)> {
    let end = day_of(due)?;
    let days = hours(estimate).map(|h| (h / 8.0).ceil() as i64).unwrap_or(1).max(1);
    Some((end - days + 1, end))
}

/// Returns today's local day number.
fn today() -> i64 {
    let d = js_sys::Date::new_0();
    day_num(d.get_full_year() as i64, d.get_month() as i64 + 1, d.get_date() as i64)
}

pub struct TimelineOpts {
    pub only: Option<HashSet<String>>,
    pub selected: Option<String>,
    pub open: Rc<dyn Fn(String)>,
    pub redraw: Rc<dyn Fn()>,
}

/// Renders the timeline view: 21 days from five days before today (‹ and › move it a week), one row per card with a due date whose bar falls in them, by due date, its bar colored by state from (due − estimate) to the due date. A row click or Enter opens the card.
pub fn render_timeline(data: &Value, o: TimelineOpts) -> Element {
    let first = today() - 5 + SHIFT.with(Cell::get) * 7;
    let last = first + DAYS - 1;
    let mut rows: Vec<(i64, i64, &Value)> = arr(data, "cards")
        .iter()
        .filter(|c| o.only.as_ref().is_none_or(|x| x.contains(&s(c, "id"))))
        .filter_map(|c| span(&s(c, "due"), &s(c, "estimate")).map(|(a, b)| (a, b, c)))
        .filter(|(a, b, _)| *b >= first && *a <= last)
        .collect();
    rows.sort_by_key(|r| r.1);
    let nav = |label: String, txt: &'static str, d: i64| {
        let redraw = o.redraw.clone();
        el("button").a("aria-label", &label).a("title", label).on("click", move |_| {
            SHIFT.with(|x| x.set(x.get() + d));
            redraw();
        }).c(txt)
    };
    let mut head = vec![el("div.t").c(t("timeline.card")).c(nav(t("timeline.prev"), "‹", -1)).c(nav(t("timeline.next"), "›", 1))];
    let now = today();
    for n in first..=last {
        let date = date_of(n);
        head.push(el("div").cls(if n == now { "td" } else { "" }).a("title", &date).c(date[8..].trim_start_matches('0').to_string()));
    }
    let body: Vec<El> = rows
        .iter()
        .map(|(a, b, c)| {
            let id = s(c, "id");
            let (o1, o2, i1, i2) = (o.open.clone(), o.open.clone(), id.clone(), id.clone());
            let tip = tf("timeline.bar", &[("start", &date_of(*a)), ("due", &date_of(*b)), ("est", &if has(c, "estimate") { s(c, "estimate") } else { "—".into() })]);
            el("div.ln.r").data("id", &id).cls(if o.selected.as_deref() == Some(id.as_str()) { "sel" } else { "" }).a("tabindex", "0")
                .on("click", move |_| o1(i1.clone()))
                .on("keydown", move |e| {
                    if key(&e) == "Enter" {
                        o2(i2.clone());
                    }
                })
                .c(el("div.t").a("title", s(c, "title")).c(el("span.num").c(format!("#{}", if has(c, "source_id") { s(c, "source_id") } else { id.clone() }))).c(" ").c(s(c, "title")))
                .c(el("div.b").cls(state_of(c)).a("title", &tip).style(format!("grid-column:{}/{}", (*a).max(first) - first + 2, (*b).min(last) - first + 3)))
        })
        .collect();
    let empty = body.is_empty().then(|| el("div.empty").c(t("timeline.empty")));
    el("div.tablewrap.tl#timeline").c(el("div.hd").c(head)).c(body).c(empty).e()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_round_trip() {
        assert_eq!(day_of("1970-01-01"), Some(0));
        for d in ["2024-02-29", "2026-12-14", "2027-01-01", "1999-12-31"] {
            assert_eq!(date_of(day_of(d).unwrap()), d);
        }
        assert_eq!(day_of(""), None);
        assert_eq!(day_of("2026-13-01"), None);
    }

    #[test]
    fn bar_starts_at_due_minus_estimate() {
        let due = day_of("2026-12-14").unwrap();
        assert_eq!(span("2026-12-14", "2d"), Some((day_of("2026-12-13").unwrap(), due)));
        assert_eq!(span("2026-12-14", "6h"), Some((due, due)));
        assert_eq!(span("2026-12-14", "20h"), Some((day_of("2026-12-12").unwrap(), due)));
        assert_eq!(span("2026-12-14", ""), Some((due, due)));
        assert_eq!(span("2027-01-02", "5d"), Some((day_of("2026-12-29").unwrap(), day_of("2027-01-02").unwrap())));
        assert_eq!(span("", "2d"), None);
    }
}
