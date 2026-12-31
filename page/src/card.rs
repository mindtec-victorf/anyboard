use crate::dom::{due_end, due_time, el, brand_icon, icon, now, parse_date, El};
use crate::i18n::{t, tf};
use crate::ui::{agent_brand, prio_label, status_of};
use crate::val::{arr, get, has, hex, n, s, text};
use serde_json::{json, Value};
use wasm_bindgen::JsCast;
use web_sys::Element;

const DAY: f64 = 86_400_000.0;

#[derive(Default)]
pub struct CardOpts {
    pub request: Option<(String, String)>,
    pub draggable: bool,
    pub selected: bool,
}

/// Returns the board element of a divider card (its title in its color, default violet, followed by a line across the column) or of a link card (a link glyph, its title over the address's host, and an arrow out; the address in `data-url`), or None for a regular card. Both stay draggable and open the right-click menu like any card.
fn kind_card(c: &Value, o: &CardOpts) -> Option<Element> {
    let (id, title, url) = (s(c, "id"), s(c, "title"), s(c, "url"));
    let b = match s(c, "kind").as_str() {
        "divider" => el("button.c.cdiv").c(el("span.dvt").c(&title)),
        "link" => el("button.c.clink").data("url", &url).c(icon("chain")).c(el("span.lkt").c(&title).c(el("small").c(host(&url)))).c(el("span.go").c(icon("out"))),
        _ => return None,
    };
    let b = b.data("id", &id).a("title", if url.is_empty() { title.clone() } else { format!("{title} · {url}") }).a("aria-label", format!("#{id} {title}"));
    let b = match hex(c, "color") {
        Some(color) => b.style(format!("--ct:{color}")),
        None => b,
    };
    let b = if o.draggable { b.a("draggable", "true") } else { b };
    Some(if o.selected { b.cls("sel") } else { b }.e())
}

/// Returns the host of a web address (`https://drive.google.com/x` gives `drive.google.com`), or the address itself when it has no scheme (a `#/b/...` page address).
pub fn host(url: &str) -> String {
    url.split_once("://").map(|(_, r)| r.split(['/', '?', '#']).next().unwrap_or(r).to_string()).unwrap_or_else(|| url.to_string())
}

/// Renders a board card in two parts, under its cover picture when it has one (see `cover`), with a straight stripe of the card's color on its left edge when it has one. The task part on top: `#id` with the message/file/checklist/subtask counters and three signal dots on its right (priority, due date, state; see `dots`), the title (clamped at three lines, whole in the tooltip), the source board's title in small muted text under it when the card comes from another board, the parent card of a subtask, and one row with the status pill followed by the tag pills, each in its color (see `tags::pill`). The responsibility part below a thin rule: the avatars of who is on the card on the left (see `people`) followed by who has it (see `holder`), the time to the due date on the right (see `due_in`), the agent's question as a chat bubble when there is one, then, without an estimate and checklist, a thin progress bar between 1 and 99 %, and at the bottom the time spent (see `spent::line`). A card waiting for the person or held by an agent has no pill (its state dot says it; a card waiting for the person is also tinted violet with a violet border), so its row holds only the tags, and there is no row without tags.
pub fn render_card(c: &Value, o: &CardOpts) -> Element {
    if let Some(k) = kind_card(c, o) {
        return k;
    }
    let (cls, st_text) = status_of(c);
    let tags: Vec<El> = arr(c, "tags").iter().map(|tag| crate::tags::pill(&text(tag))).collect();
    let mut counters: Vec<El> = Vec::new();
    let msgs = n(c, "messages_open").unwrap_or(0.0) + n(c, "requests_open").unwrap_or(0.0);
    if msgs != 0.0 {
        counters.push(el("span").a("title", t("chip.messages")).c(icon("msg")).c(crate::val::num_text(msgs)));
    }
    if has(c, "files_count") {
        counters.push(el("span").a("title", t("chip.files")).c(icon("clip")).c(s(c, "files_count")));
    }
    let pair = |k: &str| {
        let a = arr(c, k);
        let at = |i: usize| a.get(i).map(text).unwrap_or_else(|| "undefined".into());
        (at(1), at(0))
    };
    if has(c, "checklist") {
        let (done, total) = pair("checklist");
        counters.push(el("span").a("title", t("f.checklist")).c(icon("list")).c(format!("{done}/{total}")));
    }
    if has(c, "children") {
        let (done, total) = pair("children");
        counters.push(el("span.subs").a("title", t("f.subtasks")).c("↳").c(format!("{done}/{total}")));
    }
    let ask = o.request.as_ref().map(|(by, txt)| {
        el("div.ask").c(avatar(Some(by), None))
            .c(el("div.bub").c(el("div.ah").c(el("b").c(by)).c(" ").c(t("card.asks_short"))).c(el("div.bt").c(txt)))
    });
    let progress = n(c, "progress").unwrap_or(0.0);
    let bar = if !has(c, "estimate") && !has(c, "checklist") && progress > 0.0 && progress < 100.0 {
        Some(el("div.bar").c(el("b").style(format!("width:{}%", crate::val::num_text(progress)))))
    } else {
        None
    };
    let pill = cls != "you" && cls != "work";
    let row = if !pill && tags.is_empty() {
        None
    } else {
        Some(el("div.row").c(pill.then(|| el("span.st").cls(cls).c(&st_text))).c(tags))
    };
    let id = s(c, "id");
    let shown_id = if has(c, "source_id") { s(c, "source_id") } else { id.clone() };
    let mut classes = Vec::new();
    if o.selected {
        classes.push("sel");
    }
    let color = hex(c, "color");
    if color.is_some() {
        classes.push("tint");
    }
    if cls == "you" {
        classes.push("you");
    }
    let mut b = el("button.c").data("id", &id);
    if !classes.is_empty() {
        b = b.cls(classes.join(" "));
    }
    if o.draggable {
        b = b.a("draggable", "true");
    }
    let asker = o.request.as_ref().map(|(by, _)| by.as_str());
    if let Some(color) = color {
        b = b.style(format!("--ct:{color}"));
    }
    b.a("title", s(c, "title")).a("aria-label", format!("#{id} {} · {st_text}", s(c, "title")))
        .c(cover(c))
        .c(el("div.chd").c(el("span.num").c(format!("#{shown_id}"))).c((!counters.is_empty()).then(|| el("span.sq").c(counters))).c(dots(c, cls, &st_text)))
        .c(el("div.tt").c(s(c, "title")))
        .c(has(c, "source_title").then(|| el("div.src").c(s(c, "source_title"))))
        .c(has(c, "parent").then(|| el("div.src.par").c(format!("↳ {}", tf("drawer.subtask_of", &[("id", &s(c, "parent"))])))))
        .c(row)
        .c(el("div.resp").c(el("div.rrow").c(people(c, asker)).c(holder(c)).c(due_in(c))).c(ask).c(bar).c(crate::spent::line(c)))
        .e()
}

/// Returns the cover picture on top of a board card that has a `cover`: the attachment of that name on the card's source board (a linked card) or on the board shown.
fn cover(c: &Value) -> Option<El> {
    let name = s(c, "cover");
    if name.is_empty() {
        return None;
    }
    let (b, id) = if has(c, "source_board") { (s(c, "source_board"), s(c, "source_id")) } else { (crate::data().map(|d| s(get(&d, "board"), "id")).unwrap_or_default(), s(c, "id")) };
    Some(el("div.cover").a("aria-hidden", "true").style(format!("background-image:url(\"{}\")", file_url(&b, &id, &name))))
}

/// Returns the address of attachment `name` of card `card` on board `board`.
pub fn file_url(board: &str, card: &str, name: &str) -> String {
    format!("/api/b/{}/cards/{}/files/{}", crate::dom::enc(board), crate::dom::enc(card), crate::dom::enc(name))
}

/// Returns who has a card, in one muted line that ellipsizes: the agent holding it ("claude-main · working") or how many are on it ("3 agents working", with their open questions to the person), what it is blocked by or waits on, the agent or "any agent" it is for, "With you" when it waits for the person, else "No owner".
fn holder(c: &Value) -> El {
    let a = s(c, "assignee");
    let crew = crate::crew::agents(c).len();
    let asks = n(c, "requests_open").unwrap_or(0.0) as usize;
    let txt = if crew > 1 && asks > 0 {
        tf(if asks == 1 { "resp.crew_ask" } else { "resp.crew_asks" }, &[("n", &crew), ("asks", &asks)])
    } else if crew > 1 {
        tf("resp.crew", &[("n", &crew)])
    } else if has(c, "claimed_by") {
        tf("resp.working", &[("agent", &s(get(c, "claimed_by"), "agent"))])
    } else if has(c, "blocked") {
        tf("card.blocked_by", &[("text", &s(c, "blocked"))])
    } else if has(c, "waiting") {
        tf("card.waiting_on", &[("text", &s(c, "waiting"))])
    } else if let Some(x) = a.strip_prefix("agent:") {
        x.to_string()
    } else if a == "agent" {
        t("for.agent")
    } else if status_of(c).0 == "you" {
        t("resp.you")
    } else if has(c, "for_person") {
        tf("resp.person", &[("name", &s(c, "for_person"))])
    } else {
        t("resp.none")
    };
    el("span.rwho").a("title", &txt).c(txt)
}

/// Returns the start of today (local midnight) in milliseconds.
fn today() -> f64 {
    let d = js_sys::Date::new_0();
    d.set_hours(0);
    d.set_minutes(0);
    d.set_seconds(0);
    d.set_milliseconds(0);
    d.get_time()
}

/// Returns the time left to a card's due date as short text on the right of its responsibility row ("in 3 days", "due today", "3 days late"; with a time, "by 18:00" on its day, "was due at 10:00" once that time passed, and " · 18:00" after the other texts), red once the due moment has passed (see `dom::due_end`), amber within three days, with the date as tooltip, or None when the card has no due date.
fn due_in(c: &Value) -> Option<El> {
    if !has(c, "due") {
        return None;
    }
    let due = s(c, "due");
    let days = ((parse_date(&format!("{}T00:00:00", due.get(..10).unwrap_or(&due))) - today()) / DAY).round() as i64;
    let late = due_end(&due) < now();
    let txt = match (days, due_time(&due)) {
        (0, Some(hm)) if late => tf("deadlines.was", &[("t", &hm)]),
        (0, Some(hm)) => tf("deadlines.until", &[("t", &hm)]),
        (d, hm) => {
            let base = if d < 0 { tf("due.late", &[("n", &-d)]) } else if d == 0 { t("due.today") } else { tf("due.in", &[("n", &d)]) };
            hm.map(|x| format!("{base} · {x}")).unwrap_or(base)
        }
    };
    let lvl = if late { "r" } else if days < 3 { "y" } else { "" };
    let tip = tf("dot.due_g", &[("d", &due)]).split(" · ").next().unwrap_or("").to_string();
    Some(el("span.rdue").cls(lvl).a("title", tip).c(icon("cal")).c(txt))
}

/// Returns the background style of agent `name`: a gradient on a hue taken from its name, the same everywhere.
fn hue_of(name: &str) -> String {
    let hue = name.encode_utf16().fold(7u32, |n, ch| (n * 31 + ch as u32) % 360);
    format!("background:linear-gradient(135deg,hsl({hue} 70% 58%),hsl({} 70% 46%))", (hue + 40) % 360)
}

/// Returns the round avatar of any agent as a bot in white on the hue of its name (see `hue_of`), whatever its brand; the tooltip and accessible name are its name.
pub fn robot(name: &str) -> El {
    el("span.av.bot").style(hue_of(name)).a("title", name).a("aria-label", name).a("role", "img").c(icon("bot"))
}

/// Returns a round avatar: a known agent is its logo in white on its brand colour, an unknown agent a bot in white on a hue taken from its name, and None the board's owner as a person in white on a warm gradient ("You"); the tooltip and accessible name are `tip`, by default the agent's name or "You".
pub fn avatar(agent: Option<&str>, tip: Option<&str>) -> El {
    let label = tip.map(String::from).or_else(|| agent.map(String::from)).unwrap_or_else(|| t("for.you"));
    let known = agent.and_then(agent_brand);
    let mut glyph = icon(if agent.is_some() { "bot" } else { "user" });
    let mut bg = String::new();
    if let Some((_, hex, path)) = &known {
        glyph = brand_icon(path, None);
        bg = format!("background:#{hex}");
    } else if let Some(a) = agent {
        bg = hue_of(a);
    }
    let kind = if known.is_some() { "brand" } else if agent.is_some() { "bot" } else { "me" };
    el("span.av").cls(kind).style(bg).a("title", &label).a("aria-label", &label).a("role", "img").c(glyph)
}

/// Gives `e` a tooltip that `install_tips` shows over the page, in place of the browser's own: one line per row, each with the parts it has: `who` (an agent, as its avatar), `key` (a swatch of the time bar: `me` measured, `ty` typed), `b` in bold, `t`, and `s` small under them.
pub fn tipped(e: El, rows: Vec<Value>) -> El {
    e.a("title", "").data("tip", &Value::Array(rows).to_string())
}

/// Returns the overlapping avatars of everyone on a card, each once and each drawn over the next, three at most: the agents on it (green dot and a turning ring; when the claim leads back to its session, class `back` and the claim as JSON in `data-claim`, so a click on it opens that menu), the agent it is for, the agent asking the person a question, a bot for "any agent", and last the person when the card is for them or an agent is asking them; none on a card nobody has. When they do not fit, `+X` stands for the ones left out, always before the person. Each has its own tooltip (see `tipped`); that of `+X` lists who it stands for.
fn people(c: &Value, asker: Option<&str>) -> El {
    let crew = crate::crew::agents(c);
    let on = |name: &str| crew.iter().any(|a| s(a, "agent") == name);
    let mut list: Vec<(El, Value)> = Vec::new();
    for claim in &crew {
        let held = s(claim, "agent");
        let tip = crate::crew::tip(claim);
        let label = format!("{} · {}", crate::crew::called(claim, "agent"), t("st.working"));
        let mut span = el("span.held");
        if crate::session::ways(claim).is_some() {
            span = span.cls("back").data("claim", &claim.to_string());
        }
        list.push((tipped(span.c(avatar(Some(&held), Some(&label)).a("title", "")), vec![tip.clone()]), tip));
    }
    let plain = |name: &str, label: String| {
        let tip = json!({"b": label});
        (tipped(avatar(Some(name), Some(&label)), vec![tip.clone()]), tip)
    };
    let a = s(c, "assignee");
    let named = a.strip_prefix("agent:").unwrap_or("").to_string();
    if !named.is_empty() && !on(&named) {
        list.push(plain(&named, named.clone()));
    }
    if let Some(q) = asker.filter(|q| !q.is_empty() && !on(q) && *q != named) {
        list.push(plain(q, q.to_string()));
    }
    if a == "agent" {
        list.push(plain("agent", t("for.agent")));
    }
    let asking = asker.is_some_and(|q| !q.is_empty());
    let you = (asking || status_of(c).0 == "you" || (a == "user" && !has(c, "for_person")) || a.starts_with("user:")).then(|| {
        let mut tip = json!({"b": t("for.you")});
        if asking {
            tip["t"] = json!(t("crew.you_asked"));
        }
        tipped(avatar(None, None), vec![tip])
    });
    let room = if you.is_some() { 2 } else { 3 };
    let more = (list.len() > room).then(|| {
        let rest: Vec<Value> = list.split_off(room - 1).into_iter().map(|(_, mut tip)| {
            tip["who"] = tip["b"].clone();
            tip
        }).collect();
        el("span.av.pl").a("role", "img").a("aria-label", tf("crew.more", &[("n", &rest.len())])).c(format!("+{}", rest.len())).data("tip", &Value::Array(rest).to_string()).a("title", "")
    });
    let all: Vec<El> = list.into_iter().map(|x| x.0).chain(more).chain(you).collect();
    let total = all.len();
    for (i, e) in all.iter().enumerate() {
        let st = crate::dom::prop(&e.0, "style");
        let _ = js_sys::Reflect::set(&st, &"zIndex".into(), &(total - i).to_string().into());
    }
    el("span.avs").c(all)
}

/// Reads a duration such as `~40h`, `12h37`, `12h 37min`, `2d` (8 h a day), `90min` or a bare number of hours, adding up every part; a number without a unit right after an `h` part counts as minutes, any other number without a unit as hours. Returns hours, or None when there is no number.
pub fn hours(txt: &str) -> Option<f64> {
    let s: Vec<char> = txt.to_lowercase().chars().collect();
    let mut total = 0.0;
    let mut found = false;
    let mut i = 0;
    while i < s.len() {
        if !s[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let start = i;
        while i < s.len() && s[i].is_ascii_digit() {
            i += 1;
        }
        if i + 1 < s.len() && (s[i] == '.' || s[i] == ',') && s[i + 1].is_ascii_digit() {
            i += 1;
            while i < s.len() && s[i].is_ascii_digit() {
                i += 1;
            }
        }
        let num: f64 = s[start..i].iter().collect::<String>().replace(',', ".").parse().unwrap_or(0.0);
        while i < s.len() && s[i].is_whitespace() {
            i += 1;
        }
        let rest: String = s[i..].iter().collect();
        let unit = if rest.starts_with('d') {
            i += 1;
            "d"
        } else if rest.starts_with('h') {
            i += 1;
            "h"
        } else if rest.starts_with("min") {
            i += 3;
            "min"
        } else if rest.starts_with('m') {
            i += 1;
            "min"
        } else {
            let before: String = s[..start].iter().collect();
            if found && before.trim_end().ends_with('h') { "min" } else { "h" }
        };
        total += match unit {
            "d" => num * 8.0,
            "h" => num,
            _ => num / 60.0,
        };
        found = true;
    }
    found.then_some(total)
}

/// Shows, while the pointer is over a signal dot of a card (see `dots`) or over anything with a tooltip of its own (see `tipped`), a small panel under it, or above it when there is no room below. The panel floats over the page: it takes no room and moves nothing. A dot gives one line: that dot and what it means. It hides when the pointer leaves, presses or the page scrolls.
pub fn install_tips() {
    let doc = crate::dom::doc();
    let tip = el("div.tip").a("role", "tooltip").flag("hidden", true).e();
    if let Some(b) = doc.body() {
        let _ = b.append_child(&tip);
    }
    let shown = tip.clone();
    crate::dom::listen(&doc, "pointerover", true, move |e| {
        let over = e.target().and_then(|x| x.dyn_into::<Element>().ok()).and_then(|x| x.closest("span.dots i, [data-tip]").ok().flatten());
        let Some(over) = over else {
            let _ = shown.set_attribute("hidden", "");
            return;
        };
        let rows = over.get_attribute("data-tip").and_then(|j| serde_json::from_str::<Value>(&j).ok());
        let lines: Vec<El> = match &rows {
            Some(rows) => rows.as_array().into_iter().flatten().map(tip_row).collect(),
            None => vec![el("div").c(el("span.dots").c(el("i").cls(&over.class_name().replace("live", "")))).c(over.get_attribute("aria-label").unwrap_or_default())],
        };
        shown.replace_children_with_node_1(&el("div").c(lines).e());
        let _ = shown.remove_attribute("hidden");
        let _ = shown.remove_attribute("style");
        let (r, m) = (over.get_bounding_client_rect(), shown.get_bounding_client_rect());
        let size = |v: Result<wasm_bindgen::JsValue, wasm_bindgen::JsValue>| v.ok().and_then(|x| x.as_f64()).unwrap_or(f64::MAX);
        let (w, h) = (size(crate::dom::window().inner_width()), size(crate::dom::window().inner_height()));
        let left = if rows.is_some() { r.left().min(w - m.width() - 8.0) } else { r.right() - m.width() };
        let top = if r.bottom() + 8.0 + m.height() > h { r.top() - m.height() - 8.0 } else { r.bottom() + 8.0 };
        let _ = shown.set_attribute("style", &format!("left:{}px;top:{}px", left.max(8.0), top.max(8.0)));
    });
    for ev in ["pointerdown", "scroll"] {
        let tip = tip.clone();
        crate::dom::listen(&doc, ev, true, move |_| {
            let _ = tip.set_attribute("hidden", "");
        });
    }
}

/// Returns one row of a tooltip (see `tipped`).
fn tip_row(r: &Value) -> El {
    let part = |k: &str| Some(s(r, k)).filter(|x| !x.is_empty());
    let main = el("span").c(part("b").map(|b| el("b").c(b))).c(part("b").and(part("t")).map(|_| " ")).c(part("t")).c(part("s").map(|x| el("small").c(x)));
    el("div").c(part("who").map(|w| avatar(Some(&w), None))).c(part("key").map(|k| el("i.key").cls(k))).c(main)
}

/// Returns the three signal dots of a card, each with its meaning as accessible name, which `install_tips` shows on hover (the third is also amber, saying why, on a card that is behind; see `today::stale_text`): priority (high red, medium amber, low green), due date (overdue red, due within three days amber, later green) and state (blocked red, also when the card waits for the person; waiting on someone amber, held by an agent green, breathing while the agent works); a dot without a value is a hollow grey ring.
fn dots(c: &Value, cls: &str, st_text: &str) -> El {
    let dot = |lvl: &str, tip: String| el("i").cls(lvl).a("aria-label", &tip).a("role", "img");
    let prio = n(c, "priority").filter(|p| *p != 0.0);
    let p = match prio {
        Some(1.0) => "p1",
        Some(2.0) => "p2",
        Some(_) => "p3",
        None => "",
    };
    let mut d = "";
    if has(c, "due") {
        let left = (due_end(&s(c, "due")) - now()) / DAY;
        d = if left < 0.0 { "r" } else if left < 3.0 { "y" } else { "g" };
    }
    let blocked = has(c, "blocked");
    let stale = crate::today::stale_text(c, "stale.long");
    let st = if blocked || cls == "block" { "r" } else if stale.is_some() || cls == "wait" || cls == "you" { "y" } else if cls == "work" { "g" } else { "" };
    el("span.dots")
        .c(dot(p, match prio { Some(x) => tf("dot.priority", &[("v", &prio_label(x))]), None => t("dot.no_priority") }))
        .c(dot(d, if has(c, "due") { tf(&format!("dot.due_{d}"), &[("d", &s(c, "due"))]) } else { t("dot.no_due") }))
        .c(dot(
            if st == "g" { "g live" } else { st },
            match stale {
                Some(why) if st == "y" && !matches!(cls, "wait" | "you") => why,
                why => {
                    let state = if st.is_empty() { t("dot.no_state") } else { tf("dot.state", &[("v", &if blocked && cls != "block" { t("st.blocked") } else { st_text.to_string() })]) };
                    why.map_or(state.clone(), |w| format!("{state} · {w}"))
                }
            },
        ))
}

#[cfg(test)]
mod tests {
    use super::hours;

    #[test]
    fn durations_add_up_their_parts() {
        let got: Vec<f64> = ["12h37", "~40h", "2d", "90min", "1,5", "12h 37min", "5m"].iter().map(|s| hours(s).unwrap()).collect();
        assert_eq!(got, [12.0 + 37.0 / 60.0, 40.0, 16.0, 1.5, 1.5, 12.0 + 37.0 / 60.0, 5.0 / 60.0]);
        assert_eq!(hours("soon"), None);
    }
}
