use crate::dom::{by_id, el, focus, icon, listen, target_value, window, El};
use crate::i18n::{t, tf};
use crate::val::{arr, s, text};
use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use wasm_bindgen::JsCast;
use web_sys::Element;

thread_local! {
    static OPEN: Cell<bool> = const { Cell::new(false) };
    static WIRED: Cell<bool> = const { Cell::new(false) };
    static QUERY: RefCell<String> = const { RefCell::new(String::new()) };
    static EXTRA: RefCell<String> = const { RefCell::new(String::new()) };
}

/// Returns the query as last set, which may be newer than the one the panel was drawn with.
fn current() -> String {
    QUERY.with(|q| q.borrow().clone())
}

const TAG_COLORS: [&str; 8] = ["#2f9e8f", "#16a34a", "#db2777", "#d9534f", "#2563eb", "#7b61ff", "#e0a526", "#0891b2"];

struct Opt {
    label: String,
    color: &'static str,
    words: Vec<String>,
}

struct Group {
    label: String,
    icon: &'static str,
    color: &'static str,
    opts: Vec<Opt>,
}

/// Returns an option whose query words are `words`.
fn opt(label: impl Into<String>, color: &'static str, words: &[&str]) -> Opt {
    Opt { label: label.into(), color, words: words.iter().map(|w| w.to_string()).collect() }
}

/// Splits a query into words on whitespace, keeping `"..."` together with its quotes (the page side of the query language's split).
fn words(q: &str) -> Vec<String> {
    let (mut out, mut cur, mut quoted) = (Vec::new(), String::new(), false);
    for ch in q.chars() {
        if ch == '"' {
            quoted = !quoted;
        }
        if ch.is_whitespace() && !quoted {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
        } else {
            cur.push(ch);
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Returns `key:value`, quoting the value when it holds a space.
fn kv(key: &str, v: &str) -> String {
    if v.contains(char::is_whitespace) { format!("{key}:\"{v}\"") } else { format!("{key}:{v}") }
}

/// Returns a local date as `YYYY-MM-DD`; `day` may run past the month (JS dates roll over).
fn ymd(y: u32, m: i32, day: i32) -> String {
    let d = js_sys::Date::new_with_year_month_day(y, m, day);
    format!("{:04}-{:02}-{:02}", d.get_full_year(), d.get_month() + 1, d.get_date())
}

/// Returns the flat filters for the cards of `data`: due (from today), assignee (the named agents found on the cards), tag (the tags found) and priority; groups with no option are left out. Each option holds the query-language words it adds.
fn groups(data: &Value) -> Vec<Group> {
    let now = js_sys::Date::new_0();
    let (y, m, d) = (now.get_full_year(), now.get_month() as i32, now.get_date() as i32);
    let (today, week, month) = (ymd(y, m, d), ymd(y, m, d + 6), ymd(y, m + 1, 0));
    let (ge, le_w, le_m) = (format!("due:>={today}"), format!("due:<={week}"), format!("due:<={month}"));
    let cards = arr(data, "cards");
    let mut agents: Vec<String> = cards.iter().filter_map(|c| s(c, "assignee").strip_prefix("agent:").map(String::from)).collect();
    let mut tags: Vec<String> = cards.iter().flat_map(|c| arr(c, "tags").iter().map(text).collect::<Vec<_>>()).collect();
    for v in [&mut agents, &mut tags] {
        v.sort_by_key(|x| x.to_lowercase());
        v.dedup_by_key(|x| x.to_lowercase());
    }
    let mut who = vec![opt(t("filter.me"), "#c8612b", &["for:me"])];
    who.extend(agents.iter().map(|a| Opt { label: a.clone(), color: "#7b61ff", words: vec![kv("for", &format!("agent:{a}"))] }));
    who.push(opt(t("filter.agent"), "#7b61ff", &["for:agent"]));
    who.push(opt(t("filter.nobody"), "#94a3b8", &["for:\"\""]));
    let all = vec![
        Group {
            label: t("f.due"),
            icon: "cal",
            color: "#d9534f",
            opts: vec![
                opt(t("filter.late"), "#d9534f", &["is:late"]),
                opt(t("filter.today"), "#e0a526", &[&format!("due:{today}")]),
                opt(t("filter.week"), "#2563eb", &[&ge, &le_w]),
                opt(t("filter.month"), "#0891b2", &[&ge, &le_m]),
                opt(t("dot.no_due"), "#94a3b8", &["-has:due"]),
            ],
        },
        Group { label: t("filter.who"), icon: "user", color: "#c8612b", opts: who },
        Group {
            label: t("filter.tag"),
            icon: "tag",
            color: "#2f9e8f",
            opts: tags.iter().enumerate().map(|(i, g)| Opt { label: g.clone(), color: TAG_COLORS[i % TAG_COLORS.len()], words: vec![kv("tag", g)] }).collect(),
        },
        Group {
            label: t("f.priority"),
            icon: "flag",
            color: "#e0a526",
            opts: vec![opt(t("prio.high"), "#d9534f", &["p:high"]), opt(t("prio.medium"), "#e0a526", &["p:medium"]), opt(t("prio.low"), "#64748b", &["p:low"])],
        },
    ];
    all.into_iter().filter(|g| !g.opts.is_empty()).collect()
}

/// Returns whether every word of `o` is in `ws`.
fn on(o: &Opt, ws: &[String]) -> bool {
    o.words.iter().all(|w| ws.contains(w))
}

/// Returns `q` with option `pick` of group `g` turned on (dropping the group's other options) or, when it was on, off.
fn toggle(q: &str, g: &Group, pick: usize) -> String {
    let ws = words(q);
    let was = on(&g.opts[pick], &ws);
    let mut out: Vec<String> = ws.into_iter().filter(|w| !g.opts.iter().any(|o| o.words.contains(w))).collect();
    if !was {
        out.extend(g.opts[pick].words.iter().cloned());
    }
    out.join(" ")
}

/// Returns the pattern of the `re:` word of `q`, unquoted, with `\x22` read back as `"`.
fn regex_of(q: &str) -> String {
    words(q).iter().find_map(|w| w.strip_prefix("re:").map(|p| p.trim_matches('"').replace("\\x22", "\""))).unwrap_or_default()
}

/// Returns `q` with its `re:` word replaced by pattern `p` (quoted, `"` written as `\x22`), or dropped when `p` is empty.
fn with_regex(q: &str, p: &str) -> String {
    let mut ws: Vec<String> = words(q).into_iter().filter(|w| !w.starts_with("re:")).collect();
    if !p.is_empty() {
        ws.push(format!("re:\"{}\"", p.replace('"', "\\x22")));
    }
    ws.join(" ")
}

/// Returns how many filters `q` holds: one per group with an option on, one for the regex and one per other word.
fn count(q: &str, gs: &[Group]) -> usize {
    let mut ws = words(q);
    let mut n = 0;
    for g in gs {
        if let Some(o) = g.opts.iter().find(|o| on(o, &ws)) {
            n += 1;
            ws.retain(|w| !o.words.contains(w));
        }
    }
    n + ws.len()
}

/// Returns the words of `q` that no chip of `gs` and no regex produced: the advanced terms a person types in the footer field.
fn typed(q: &str, gs: &[Group]) -> String {
    words(q).into_iter().filter(|w| !w.starts_with("re:") && !gs.iter().any(|g| g.opts.iter().any(|o| o.words.contains(w)))).collect::<Vec<_>>().join(" ")
}

/// Returns `q` with the words of `old` (the advanced text typed before) swapped for `new`, so the chips and the regex stay and only the typed terms change.
fn retype(q: &str, old: &str, new: &str) -> String {
    let mut gone = words(old);
    let mut out: Vec<String> = words(q).into_iter().filter(|w| match gone.iter().position(|g| g == w) {
        Some(i) => { gone.remove(i); false }
        None => true,
    }).collect();
    out.extend(words(new));
    out.join(" ")
}

/// Shows or hides the panel without a redraw.
fn set_open(open: bool) {
    OPEN.with(|o| o.set(open));
    if let Some(p) = by_id("fpanel") {
        let _ = if open { p.remove_attribute("hidden") } else { p.set_attribute("hidden", "") };
    }
    if let Some(b) = by_id("fbtn") {
        let _ = b.set_attribute("aria-expanded", if open { "true" } else { "false" });
    }
}

/// Closes the filter panel.
pub fn close() {
    set_open(false);
}

/// Opens the filter panel and puts the caret in its query field.
pub fn open_query() {
    set_open(true);
    if let Some(f) = by_id("filter") {
        focus(&f);
    }
}

/// Closes the panel on a click outside the filter bar (installed once).
fn wire() {
    if WIRED.with(|w| w.replace(true)) {
        return;
    }
    listen(&window(), "click", false, |e| {
        let inside = e.target().and_then(|t| t.dyn_into::<Element>().ok()).is_some_and(|t| t.closest(".filter").ok().flatten().is_some());
        if !inside && OPEN.with(Cell::get) {
            close();
        }
    });
}

/// Renders the filter bar of a board or table: a "Filters" button with how many are on, the error of the last query, and its panel anchored below it (no overlay). The panel holds flat options with a coloured dot (due, assignee, tag, priority; see `groups`), one on per group, a regex field with how many cards matched (`found`), a footer field (`#filter`) for advanced query-language terms, showing the hint of the other filters as its placeholder; it holds only what was typed, and the chips and the regex stay in the query beside it (clear by turning the chips off). Every option only rewrites query `q` and hands it to `set`, so the board's one filter does the work. The panel stays open across redraws until Esc or a click outside.
pub fn bar(data: &Value, q: &str, err: &str, found: Option<usize>, set: Rc<dyn Fn(String)>) -> El {
    wire();
    QUERY.with(|c| *c.borrow_mut() = q.to_string());
    let set: Rc<dyn Fn(String)> = Rc::new(move |nq: String| {
        QUERY.with(|c| *c.borrow_mut() = nq.clone());
        set(nq)
    });
    let gs = Rc::new(groups(data));
    let ws = words(q);
    if !words(&EXTRA.with(|e| e.borrow().clone())).iter().all(|w| ws.contains(w)) {
        EXTRA.with(|e| *e.borrow_mut() = typed(q, &gs));
    }
    let n = count(q, &gs);
    let open = OPEN.with(Cell::get);
    let label = match n {
        0 => t("filter.button"),
        1 => t("filter.active_one"),
        n => tf("filter.active", &[("n", &n)]),
    };
    let btn = el("button.fbtn#fbtn").a("aria-haspopup", "true").a("aria-expanded", if open { "true" } else { "false" }).a("aria-controls", "fpanel")
        .a("title", &label).on("click", |_| set_open(!OPEN.with(Cell::get)))
        .c(icon("filter")).c(el("span").c(label)).c((n > 0).then(|| el("span.cnt").c(n)));
    let rows: Vec<El> = gs.iter().enumerate().map(|(gi, g)| {
        let ops: Vec<El> = g.opts.iter().enumerate().map(|(oi, o)| {
            let lit = on(o, &ws);
            let (gs, set) = (gs.clone(), set.clone());
            el("button.fo").a("id", format!("fo{gi}-{oi}")).a("aria-pressed", if lit { "true" } else { "false" }).cls(if lit { "on" } else { "" })
                .style(if lit { format!("background:{}", o.color) } else { String::new() })
                .on("click", move |_| set(toggle(&current(), &gs[gi], oi)))
                .c(el("i").style(format!("background:{}", if lit { "#fff" } else { o.color }))).c(&o.label)
        }).collect();
        el("div.fg").a("role", "group").a("aria-label", &g.label)
            .c(el("div.gh").c(el("span.gi").style(format!("color:{}", g.color)).c(icon(g.icon))).c(&g.label))
            .c(el("div.ops").c(ops))
    }).collect();
    let rx = regex_of(q);
    let rx_row = {
        let set = set.clone();
        let input = el("input#fre").a("type", "text").a("value", &rx).a("placeholder", "/natal|panet(one)?/i").a("aria-label", t("filter.regex")).a("spellcheck", "false").a("maxlength", "200")
            .on("input", move |e| set(with_regex(&current(), &target_value(&e))));
        let hits = found.filter(|_| !rx.is_empty()).map(|k| el("small").c(if k == 1 { t("filter.one_card") } else { tf("home.n_cards", &[("n", &k)]) }));
        el("div.fg").c(el("div.gh").c(el("span.gi").style("color:#475569").c(icon("regex"))).c(t("filter.regex"))).c(el("div.rx").c(input).c(hits))
    };
    let extra = EXTRA.with(|e| e.borrow().clone());
    let query = el("input#filter").a("type", "search").a("value", &extra).a("placeholder", t("filter.more")).a("aria-label", t("filter.label")).a("spellcheck", "false")
        .on("input", move |e| {
            let v = target_value(&e);
            let old = EXTRA.with(|x| x.replace(v.clone()));
            set(retype(&current(), &old, &v))
        });
    let err = (!err.is_empty()).then(|| el("span.err").a("role", "alert").c(err));
    let panel = el("div.fpanel#fpanel").a("role", "group").a("aria-label", t("filter.label")).flag("hidden", !open)
        .c(rows).c(rx_row).c(el("div.fq").c(query)).c(err);
    el("div.filter").c(btn).c(panel)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn g() -> Group {
        Group { label: "due".into(), icon: "cal", color: "", opts: vec![opt("late", "", &["due:<2026-12-14"]), opt("week", "", &["due:>=2026-12-14", "due:<=2026-12-20"])] }
    }

    #[test]
    fn toggling_keeps_one_option_per_group_and_the_other_words() {
        let q = toggle("tag:x", &g(), 1);
        assert_eq!(q, "tag:x due:>=2026-12-14 due:<=2026-12-20");
        let q = toggle(&q, &g(), 0);
        assert_eq!(q, "tag:x due:<2026-12-14");
        assert_eq!(toggle(&q, &g(), 0), "tag:x");
        assert_eq!(count("tag:x due:>=2026-12-14 due:<=2026-12-20 re:\"a b\"", &[g()]), 3);
    }

    #[test]
    fn typed_terms_are_swapped_without_touching_chips() {
        let gs = [g()];
        assert_eq!(typed("due:<2026-12-14 foo re:\"x\" bar", &gs), "foo bar");
        assert_eq!(retype("due:<2026-12-14 foo bar", "foo bar", "baz"), "due:<2026-12-14 baz");
    }

    #[test]
    fn the_regex_word_round_trips_quotes_and_spaces() {
        let q = with_regex("for:me re:old", "say \"hi\" now");
        assert_eq!(q, "for:me re:\"say \\x22hi\\x22 now\"");
        assert_eq!(words(&q).len(), 2);
        assert_eq!(regex_of(&q), "say \"hi\" now");
        assert_eq!(with_regex(&q, ""), "for:me");
        assert_eq!(kv("tag", "fase 0"), "tag:\"fase 0\"");
    }
}
