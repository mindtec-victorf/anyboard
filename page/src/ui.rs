use crate::dom::{brand_icon, by_id, clear_timeout, el, icon, El, modal, now, parse_date, set_timeout};
use crate::i18n::{t, tf};
use crate::val::{self, has, s};
use serde_json::Value;
use std::cell::Cell;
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
    let _ = e.class_list().add_1("on");
    TOAST_TIMER.with(|t| clear_timeout(t.get()));
    let id = set_timeout(3500, move || {
        let _ = e.class_list().remove_1("on");
    });
    TOAST_TIMER.with(|t| t.set(id));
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
    if val::n(c, "requests_open").unwrap_or(0.0) > 0.0 || a == "user" || a.starts_with("user:") {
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

/// Returns who a card is for, in words: you, any agent, an agent's name without `agent:`, or "" for nobody.
pub fn for_label(a: &str) -> String {
    if a.is_empty() {
        return String::new();
    }
    if a == "user" || a.starts_with("user:") {
        return t("for.you");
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
        assert!(super::is_person("user:ana", &[]));
        assert!(!super::is_person("claude-code", &[]));
        assert!(!super::is_person("vitu.nff.claude", &ids));
    }
}
