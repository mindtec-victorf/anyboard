use crate::dom::{brand_icon, by_id, clear_timeout, el, icon, El, modal, now, parse_date, set_timeout};
use crate::i18n::{t, tf};
use crate::val::{self, has, s};
use serde_json::Value;
use std::cell::Cell;
use std::rc::Rc;
use wasm_bindgen::JsCast;
use web_sys::Element;

thread_local! {
    static TOAST_TIMER: Cell<i32> = const { Cell::new(0) };
}

/// Returns the brand entry of an agent from its name's first word (as `claude-main` → Claude) in `page/agent-icons.json`, built into the page: (title, hex colour without `#`, 24×24 SVG path), or None for an unknown agent or a kind with no icon.
pub fn agent_brand(agent: &str) -> Option<(String, String, String)> {
    thread_local!(static ICONS: serde_json::Value = serde_json::from_str(include_str!("../agent-icons.json")).unwrap_or_default());
    let first = agent.split(['-', '_', ':', '@']).next().unwrap_or("").to_lowercase();
    ICONS.with(|icons| {
        let e = crate::val::get(icons, &first);
        let (hex, path) = (crate::val::s(e, "hex"), crate::val::s(e, "path"));
        (!path.is_empty()).then(|| (crate::val::s(e, "title"), hex, path))
    })
}

/// Returns whether a brand colour (6 hex digits) is light enough to show on the page (luminance above 60 of 255).
pub fn bright(hex: &str) -> bool {
    let c = |i: usize| u8::from_str_radix(hex.get(i..i + 2).unwrap_or("00"), 16).unwrap_or(0) as f64;
    0.2126 * c(0) + 0.7152 * c(2) + 0.0722 * c(4) > 60.0
}

/// Returns the brand icon of an agent in its brand colour, or in the text colour when the brand colour is near black (see `bright`), or a generic bot icon for an unknown agent.
pub fn agent_icon(agent: &str) -> Element {
    let Some((_, hex, path)) = agent_brand(agent) else { return icon("bot") };
    let s = brand_icon(&path, bright(&hex).then(|| format!("#{hex}")).as_deref());
    let _ = s.set_attribute("class", "ai");
    s
}

/// Returns the label of a button whose text changes (as "Manage" and "Done"): every variant is stacked in one grid cell and only variant `on` is visible, so the button is as wide as its longest variant and never moves its neighbours when the text swaps (the `swap` class in `page.css`).
pub fn swap(variants: &[String], on: usize) -> El {
    variants.iter().enumerate().fold(el("span.swap"), |e, (i, v)| e.c(el("span").cls(if i == on { "on" } else { "" }).c(v)))
}

/// Shows a short message at the bottom of the screen for 3.5 s.
pub fn toast(text: &str) {
    let Some(e) = by_id("toast") else { return };
    e.set_text_content(Some(text));
    hide_toast(e, 3500);
}

/// Shows the message on `e` and hides it, with what it holds, after `ms`, or later while the focus or the pointer is on it.
fn hide_toast(e: web_sys::HtmlElement, ms: i32) {
    let _ = e.class_list().add_1("on");
    TOAST_TIMER.with(|t| clear_timeout(t.get()));
    let id = set_timeout(ms, move || {
        if e.matches(":hover,:focus-within").unwrap_or(false) {
            return hide_toast(e.clone(), 3500);
        }
        let _ = e.class_list().remove_1("on");
        if let Some(b) = e.query_selector("button").ok().flatten() {
            b.remove();
        }
    });
    TOAST_TIMER.with(|t| t.set(id));
}

/// Shows `text` like `toast`, for 10 s, with the button Undo, which hides it and runs `back`.
pub fn toast_undo(text: &str, back: impl Fn() + 'static) {
    toast_action(text, &t("clean.undo"), back);
}

/// Shows `text` like `toast`, for 10 s, with the button `label`, which hides it and runs `back`.
pub fn toast_action(text: &str, label: &str, back: impl Fn() + 'static) {
    let Some(e) = by_id("toast") else { return };
    e.set_text_content(Some(text));
    let e2 = e.clone();
    crate::dom::add(&e, el("button").a("type", "button").on("click", move |_| {
        let _ = e2.class_list().remove_1("on");
        e2.set_text_content(None);
        back();
    }).c(label).into());
    hide_toast(e, 10_000);
}

/// Asks a yes/no question in a dialog; true only for the confirming button labelled `yes`.
pub async fn confirm_dialog(title: &str, body: &str, yes: &str) -> bool {
    let (title, body, yes) = (title.to_string(), body.to_string(), yes.to_string());
    let v = modal(move |close| {
        let (c1, c2) = (close.clone(), close);
        el("div.dialog").a("role", "dialog").a("aria-modal", "true").a("aria-label", &title)
            .c(el("h3").c(&title)).c(el("div").c(&body))
            .c(el("div.acts")
                .c(el("button.btn.g").on("click", move |_| c1(Value::Bool(false))).c(t("ui.cancel")))
                .c(el("button.btn").on("click", move |_| c2(Value::Bool(true))).c(&yes)))
            .e()
    })
    .await;
    v == Value::Bool(true)
}

/// Returns the status pill of a card as (class, text), the most urgent first: held by an agent → Working; an open request or for the person → Waiting for you; waiting → Waiting; blocked → Blocked; final touches → its %; started → Started; done → Done; else To do. The state is the status the card's column stands for (see `val::state_of`).
pub fn status_of(c: &Value) -> (&'static str, String) {
    let a = s(c, "assignee");
    if has(c, "claimed_by") {
        return ("work", t("st.working"));
    }
    if val::n(c, "requests_open").unwrap_or(0.0) > 0.0 || a == "user" {
        return ("you", t("st.for_you"));
    }
    if has(c, "waiting") {
        return ("wait", t("st.waiting"));
    }
    if has(c, "blocked") {
        return ("block", t("st.blocked"));
    }
    let col = val::state_of(c);
    if col == "final" {
        let p = val::n(c, "progress").map(val::num_text).unwrap_or_else(|| "90".into());
        return ("final", format!("{p}%"));
    }
    if col == "done" {
        return ("done", t("st.done"));
    }
    if has(c, "started") || col == "doing" {
        return ("todo", t("st.started"));
    }
    ("todo", t("st.todo"))
}

/// Returns the label of a numeric priority: 1 High, 2 Medium, 3 and above Low.
pub fn prio_label(p: f64) -> String {
    if p == 1.0 {
        t("prio.high")
    } else if p == 2.0 {
        t("prio.medium")
    } else {
        t("prio.low")
    }
}

/// Returns the priority tag for priority `p` (the card's number as text: "1" high, "2" medium, "3" or more low): a dot and the name in the colours of the priority (`--prio-high`, `--prio-medium` and `--prio-low` in the page CSS), soft tone. This is the only place that draws a priority as text; any other text (including none) gives the "None" tag.
pub fn priority_tag(p: &str) -> El {
    let (cls, label) = match p.parse::<f64>() {
        Ok(v) if v == 1.0 => ("high", t("prio.high")),
        Ok(v) if v == 2.0 => ("medium", t("prio.medium")),
        Ok(v) if v >= 3.0 => ("low", t("prio.low")),
        _ => ("none", t("prio.none")),
    };
    el("span.pr").cls(cls).c(el("i")).c(el("span.cv").c(label))
}

/// Returns the face of a dropdown entry for `text`: the text alone.
fn plain_face(_value: &str, text: &str) -> El {
    el("span").c(text)
}

/// Returns the face of a priority entry: its tag, or `text` alone for "no priority".
fn priority_face(value: &str, text: &str) -> El {
    if value.is_empty() { el("span").c(text) } else { priority_tag(value) }
}

/// Builds the trigger button of a dropdown and opens its menu under it on a click. The button (`button.chip.pv-dd`) carries the picked value in its `value` and shows the face of that entry (or `label` when `label_when_empty` and the value is empty); the menu (`#ctx-menu`, see `menu::open_under`) lists one entry per `options` (value, text) in the same face, marks the current one, puts a divider before an empty-valued entry that is not the first, and on a pick closes, updates the button and runs `pick` with the value.
fn dropdown_of(label: &str, current: &str, options: Vec<(String, String)>, face: fn(&str, &str) -> El, label_when_empty: bool, pick: impl Fn(String) + 'static) -> El {
    let (label, options, pick) = (label.to_string(), Rc::new(options), Rc::new(pick));
    let shown: Rc<dyn Fn(&str) -> Element> = {
        let (label, options) = (label.clone(), options.clone());
        Rc::new(move |v| {
            if label_when_empty && v.is_empty() {
                return el("span").c(label.clone()).e();
            }
            let text = options.iter().find(|(k, _)| k == v).map(|(_, l)| l.clone()).unwrap_or_else(|| label.clone());
            face(v, &text).e()
        })
    };
    let cv = el("span.cv").c(shown(current)).e();
    el("button.chip.pv-dd")
        .a("type", "button")
        .a("title", &label)
        .a("aria-haspopup", "menu")
        .a("aria-expanded", "false")
        .a("value", current)
        .c(cv.clone())
        .c(el("span.chv").c(icon("chev")))
        .on("click", move |e| {
            let Some(btn) = e.current_target().and_then(|t| t.dyn_into::<Element>().ok()) else { return };
            let now = btn.get_attribute("value").unwrap_or_default();
            let mut items = Vec::new();
            for (i, (v, text)) in options.iter().enumerate() {
                if v.is_empty() && i > 0 {
                    items.push(crate::menu::Item::Sep);
                }
                let on = *v == now;
                let (v, text, btn, cv, pick, shown) = (v.clone(), text.clone(), btn.clone(), cv.clone(), pick.clone(), shown.clone());
                items.push(crate::menu::Item::Raw(
                    el("button.mi")
                        .cls(if on { "cur" } else { "" })
                        .a("type", "button")
                        .a("role", "menuitemradio")
                        .a("aria-checked", on.to_string())
                        .c(el("span.mi-l").c(face(&v, &text)))
                        .c(on.then(|| el("span.mck").c(icon("check"))))
                        .on("click", move |_| {
                            crate::menu::close();
                            let _ = btn.set_attribute("value", &v);
                            cv.set_text_content(None);
                            let _ = cv.append_child(&shown(&v));
                            crate::dom::focus(&btn);
                            pick(v.clone());
                        }),
                ));
            }
            let _ = btn.set_attribute("aria-expanded", "true");
            crate::menu::open_under(&btn, items);
            if let Some(m) = crate::menu::current() {
                let _ = m.class_list().add_1("ddm");
            }
        })
}

/// Returns the dropdown used everywhere a value is picked from a short list: a chip button with the text of the entry whose value is `current` (`label` when none matches) and a chevron, that opens the page menu (`#ctx-menu`) of `options` (value, text) with the current one checked. A pick closes the menu, puts the entry on the button (its `value` too) and runs `pick` with the value. An entry with an empty value after the first is set apart by a divider.
pub fn dropdown(label: &str, current: &str, options: Vec<(String, String)>, pick: impl Fn(String) + 'static) -> El {
    dropdown_of(label, current, options, plain_face, false, pick)
}

/// Returns the priority dropdown (see `dropdown`): entries High, Medium, Low (values "1", "2", "3") and None (""), each as its priority tag (see `priority_tag`); the button shows `label` while the value is empty and the tag otherwise.
pub fn priority_dropdown(label: &str, current: &str, pick: impl Fn(String) + 'static) -> El {
    let opts = vec![("1", "prio.high"), ("2", "prio.medium"), ("3", "prio.low"), ("", "prio.none")].into_iter().map(|(v, k)| (v.to_string(), t(k))).collect();
    dropdown_of(label, current, opts, priority_face, true, pick)
}

/// Returns who a card is for, in words: you, another person's name (`user:<name>`), any agent, an agent's name without `agent:`, or "" for nobody.
pub fn for_label(a: &str) -> String {
    if a.is_empty() {
        return String::new();
    }
    if a == "user" {
        return t("for.you");
    }
    if let Some(name) = a.strip_prefix("user:") {
        return name.to_string();
    }
    if a == "agent" {
        return t("for.agent");
    }
    a.strip_prefix("agent:").unwrap_or(a).to_string()
}

/// Returns a short relative time such as "3 min ago" for an ISO time, or "" when it cannot be read.
pub fn ago(ts: &str) -> String {
    let s = (now() - parse_date(ts)) / 1000.0;
    if !s.is_finite() {
        return String::new();
    }
    let n = |d: f64| (s / d).floor() as i64;
    if s < 60.0 {
        t("time.just_now")
    } else if s < 3600.0 {
        tf("time.min", &[("n", &n(60.0))])
    } else if s < 86400.0 {
        tf("time.hours", &[("n", &n(3600.0))])
    } else if s < 172800.0 {
        t("time.yesterday")
    } else {
        tf("time.days", &[("n", &n(86400.0))])
    }
}

/// Returns whether the person who owns `v`, an event, a message or an answer, wrote it with their own hands: it is signed with the name of its `owner`, letter case aside.
pub fn is_self(v: &serde_json::Value) -> bool {
    let field = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or_default().to_lowercase();
    !field("by").is_empty() && field("by") == field("owner")
}

/// Returns whether `by` is a person rather than an agent: `human`, `user`, `user:<name>`, or exactly one of `people` (the handles of the space's members, which AnyBoard Cloud writes as the author); an agent key such as `<handle>.<key>` is not a person.
pub fn is_person(by: &str, people: &[String]) -> bool {
    by == "human" || by == "user" || by.starts_with("user:") || people.iter().any(|p| p == by)
}

#[cfg(test)]
mod tests {
    #[test]
    fn near_black_brands_use_the_text_colour() {
        assert!(!super::bright("000000"));
        assert!(!super::bright("181717"));
        assert!(super::bright("D97757"));
    }

    #[test]
    fn a_person_of_the_space_is_not_an_agent() {
        let ids = ["vitu.nff".to_string()];
        assert!(super::is_person("vitu.nff", &ids));
        assert!(super::is_person("human", &[]));
        assert!(super::is_self(&serde_json::json!({"by": "ana", "owner": "Ana"})));
        assert!(!super::is_self(&serde_json::json!({"by": "ana.claude", "owner": "Ana"})) && !super::is_self(&serde_json::json!({})));
        assert!(super::is_person("user:ana", &[]));
        assert!(!super::is_person("claude-code", &[]));
        assert!(!super::is_person("vitu.nff.claude", &ids));
    }
}
