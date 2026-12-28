//! `Of`: what the open form of the time panel changes: a new typed entry, the typed entry of an id, the undated time of the `spent` field, a measured line (source, id), or the estimate.
//!
//! `Form`: the form open in the time panel, with what was typed so far; `day` is an ISO date.

use super::*;
use crate::crew;
use crate::spent::{short, Spent};

#[derive(Clone, PartialEq)]
pub(super) enum Of {
    New,
    Typed(String),
    Loose,
    Fix(String, String),
    Estimate,
}

#[derive(Clone)]
pub(super) struct Form {
    of: Of,
    day: String,
    len: String,
    note: String,
}

/// Opens panel `k` (`crew` or `time`) under its chip, closes it when it was open, and leaves no form open.
fn toggle(k: &'static str) {
    upd(|s| {
        s.pop = (s.pop != Some(k)).then_some(k);
        s.form = None;
    });
    render();
    focus_pop();
}

/// Opens the time panel with the form that changes `of`, filled with its current value.
pub(super) fn open_form(of: Of) {
    let d = st().d.clone();
    let row = |source: &str, id: &str| arr(&d, "times").iter().find(|r| s(r, "source") == source && s(r, "id") == id).cloned().unwrap_or(Value::Null);
    let r = match &of {
        Of::Typed(id) => row("typed", id),
        Of::Fix(source, id) => row(source, id),
        _ => Value::Null,
    };
    let len = match &of {
        Of::New => String::new(),
        Of::Loose => s(&d, "spent"),
        Of::Estimate => s(&d, "estimate"),
        _ => short(n(&r, "seconds").unwrap_or(0.0)),
    };
    let day = if of == Of::New { crate::dom::today_iso() } else { s(&r, "day") };
    upd(|s| {
        s.pop = Some("time");
        s.form = Some(Form { of, day, len, note: self::s(&r, "note") });
    });
    render();
    focus_pop();
}

/// Returns field `k` of `v` as text (see `val::s`).
fn s(v: &Value, k: &str) -> String {
    crate::val::s(v, k)
}

/// Closes the form of the time panel, keeping the panel open.
fn close_form() {
    upd(|s| s.form = None);
    render();
    focus_pop();
}

/// Moves the focus into the open panel: its first field, else the panel itself, so Escape reaches it.
fn focus_pop() {
    if let Some(e) = crate::dom::qs("#drawer .pop input").or_else(|| crate::dom::qs("#drawer .pop")) {
        focus(&e);
    }
}

/// Returns a mark of where the focus is inside the open panel, before the drawer is drawn again: the name of the field, "" for anywhere else in the panel, None outside it.
pub(super) fn held_focus() -> Option<String> {
    let a = crate::dom::doc().active_element()?;
    a.closest("#drawer .pop").ok().flatten()?;
    Some(a.get_attribute("name").unwrap_or_default())
}

/// Puts the focus back where `held_focus` found it and keeps the open panel inside the drawer.
pub(super) fn settle(was: Option<String>) {
    let Some(p) = crate::dom::qs("#drawer .pop") else { return };
    if let (Some(d), Some(w)) = (by_id("drawer"), p.parent_element()) {
        let (d, w, m) = (d.get_bounding_client_rect(), w.get_bounding_client_rect(), p.get_bounding_client_rect());
        let left = w.left().min(d.right() - m.width() - 12.0).max(d.left() + 12.0) - w.left();
        let _ = p.set_attribute("style", &format!("left:{left}px;max-height:{}px", (d.bottom() - w.bottom() - 18.0).max(160.0)));
    }
    if let Some(name) = was {
        let field = (!name.is_empty()).then(|| crate::dom::qs(&format!("#drawer .pop [name=\"{name}\"]"))).flatten();
        focus(&field.unwrap_or(p));
    }
}

/// Closes the open panel, without drawing the drawer again, on a press outside it; a press on its chip or on a menu it opened leaves it open. Called once, when the page starts.
pub fn install_pop() {
    listen(&crate::dom::doc(), "pointerdown", true, |e| {
        let Some(p) = crate::dom::qs("#drawer .pop") else { return };
        let inside = e.target().and_then(|t| t.dyn_into::<Element>().ok()).is_some_and(|t| t.closest("#drawer .popw, #ctx-menu").ok().flatten().is_some());
        if !inside {
            shut(&p);
        }
    });
}

/// Takes panel `p` off the page and forgets it.
fn shut(p: &Element) {
    upd(|s| {
        s.pop = None;
        s.form = None;
    });
    if let Some(b) = p.parent_element().and_then(|w| q(&w, "button.chip")) {
        let _ = b.set_attribute("aria-expanded", "false");
        focus(&b);
    }
    p.remove();
}

/// Returns chip `face` with panel `k` under it when open; a click opens and closes the panel, which floats over the drawer, and Escape closes the open form first, then the panel.
fn chip(k: &'static str, face: Kid, body: impl FnOnce() -> El) -> El {
    let on = st().pop == Some(k);
    let panel = on.then(|| {
        el("div.menu.pop").cls(k).a("role", "dialog").a("aria-label", t(if k == "crew" { "crew.title" } else { "f.spent" })).a("tabindex", "-1").on("keydown", |e| {
            if key(&e) == "Escape" {
                e.stop_propagation();
                match crate::dom::qs("#drawer .pop") {
                    _ if st().form.is_some() => close_form(),
                    Some(p) => shut(&p),
                    None => {}
                }
            }
        }).c(body())
    });
    el("span.popw").c(el("button.chip").a("type", "button").a("aria-haspopup", "dialog").a("aria-expanded", if on { "true" } else { "false" }).on("click", move |_| toggle(k)).c(face).c(crate::dom::icon("chev"))).c(panel)
}

/// Returns an icon button whose tooltip and accessible name are `label`.
fn act(icon: &str, label: &str, run: impl Fn(&Element) + 'static) -> El {
    let b = el("button").a("type", "button").a("aria-label", label).on("click", move |e| {
        e.stop_propagation();
        if let Some(b) = e.current_target().and_then(|t| t.dyn_into::<Element>().ok()) {
            run(&b);
        }
    });
    crate::card::tipped(b.c(crate::dom::icon(icon)), vec![json!({"t": label})])
}

/// Returns buttons joined in one group, or None when there are none.
fn group(list: Vec<El>) -> Option<El> {
    (!list.is_empty()).then(|| el("span.bg").c(list))
}

/// Returns the chip of the agents on card `d` (the avatar, name and end of the claim of a single one, else up to three avatars and "3 agents"), which opens the list of them: what each holds and until when, the way back to its session and, unless `ro`, the button that releases it. None when nobody is on it.
pub(super) fn crew_chip(d: &Value, ro: bool) -> Option<El> {
    let all = crew::agents(d);
    let face: Kid = match &all[..] {
        [] => return None,
        [a] => Kid::List(vec![avatar(Some(&s(a, "agent")), None).into(), crew::called(a, "agent").into(), Some(crew::until(a)).filter(|u| !u.is_empty()).map(|u| format!(" · {u}")).into()]),
        l => Kid::List(vec![el("span.avs").c(l.iter().take(3).map(|a| avatar(Some(&s(a, "agent")), None)).collect::<Vec<_>>()).into(), tf("crew.n", &[("n", &l.len())]).into()]),
    };
    Some(chip("crew", face, move || {
        el("ul.agl").c(all.iter().map(|a| {
            let (claim, name) = (a.clone(), s(a, "agent"));
            let mut acts = Vec::new();
            if crate::session::ways(a).is_some() {
                acts.push(act("ext", &t("back.title"), move |b| crate::session::open_menu(b, &claim)));
            }
            if !ro {
                let who = name.clone();
                acts.push(act("x", &t("crew.free"), move |_| write_later(vec![json!({"op": "free", "agent": who})])));
            }
            el("li").c(avatar(Some(&name), None)).c(el("span.w").c(el("b").c(crew::called(a, "agent"))).c(el("small").c(crew::what(a)))).c(el("small").c(crew::until(a))).c(group(acts))
        }).collect::<Vec<_>>())
    }))
}

/// Returns the time chip of card `d` ("Spent: 6h40 of 10h"), which opens the time panel; None while the card has no time, no estimate and the panel is closed.
pub(super) fn time_chip(d: &Value, ro: bool) -> Option<El> {
    let (sp, est) = (Spent::of(d), s(d, "estimate"));
    if est.is_empty() && !has(d, "spent") && sp.total() < 60.0 && st().pop != Some("time") {
        return None;
    }
    let of = (!est.is_empty()).then(|| format!(" {}", tf("time.of", &[("est", &est)])));
    let face = Kid::List(vec![crate::dom::icon("play").into(), el("span.cv").c(format!("{}: ", t("f.spent"))).c(el("b").c(short(sp.total()))).c(of).into()]);
    let d = d.clone();
    Some(chip("time", face, move || panel(&d, sp, ro)))
}

/// Returns the time panel: the total against the estimate, the bar with its legend, one line per time entry (see `line`), the undated time of the `spent` field, and the buttons that add time and change the estimate, each with the form it opens.
fn panel(d: &Value, sp: Spent, ro: bool) -> El {
    let est = s(d, "estimate");
    let form = st().form.filter(|_| !ro);
    let head = if est.is_empty() { t("time.no_est") } else { tf("time.of_est", &[("est", &est), ("pct", &sp.pct())]) };
    let times = arr(d, "times");
    let mut rows: Vec<El> = Vec::new();
    for r in times {
        let of = if s(r, "how") == "typed" { Of::Typed(s(r, "id")) } else { Of::Fix(s(r, "source"), s(r, "id")) };
        let open = form.as_ref().is_some_and(|f| f.of == of);
        rows.push(line(r, times, &of, open, ro));
        rows.extend(form.as_ref().filter(|_| open).map(|f| fields(f, d)));
    }
    if has(d, "spent") {
        let open = form.as_ref().is_some_and(|f| f.of == Of::Loose);
        rows.push(row("—", t("time.loose"), t("time.loose_sub"), "typed", s(d, "spent").into(), if ro { vec![] } else { vec![pen(&Of::Loose, open, "time.edit")] }));
        rows.extend(form.as_ref().filter(|_| open).map(|f| fields(f, d)));
    }
    let own = form.as_ref().filter(|f| matches!(f.of, Of::New | Of::Estimate));
    el("div.tm")
        .c(el("div.tmh").c(el("b").c(short(sp.total()))).c(el("span").c(head)))
        .c(sp.est.map(|_| el("div.tline").cls(sp.level()).c(sp.bar())))
        .c(el("div.tms").c(el("span").c(el("i.key.me")).c(format!("{} {}", short(sp.measured), t("time.measured")))).c(el("span").c(el("i.key.ty")).c(format!("{} {}", short(sp.typed), t("time.typed")))))
        .c(rows)
        .c(own.map(|f| fields(f, d)))
        .c((!ro).then(|| {
            let estimate = if est.is_empty() { t("time.no_est") } else { format!("{}: {est}", t("f.estimate")) };
            el("div.tmf").c(group(vec![act("plus", &t("time.add"), |_| open_form(Of::New))])).c(el("span").c(estimate).c(group(vec![act("pen", &t("time.change_est"), |_| open_form(Of::Estimate))])))
        }))
}

/// Returns the button that opens the form of `of`, named `label`, or the one that cancels it when it is open.
fn pen(of: &Of, open: bool, label: &str) -> El {
    let of = of.clone();
    if open { act("x", &t("drawer.cancel"), |_| close_form()) } else { act("pen", &t(label), move |_| open_form(of.clone())) }
}

/// Returns a line of the time panel: day, name over a small explanation, how the time is known, value and buttons.
fn row(day: &str, name: String, sub: String, how: &str, value: Kid, acts: Vec<El>) -> El {
    let icon = crate::dom::icon(if how == "measured" { "lock" } else { "pen" });
    el("div.tr").c(el("span.dy").c(day)).c(el("span.nm").c(name).c(el("small").c(sub))).c(el("span.k").cls(if how == "measured" { "me" } else { "ty" }).c(icon).c(t(&format!("time.how.{how}")))).c(el("span.vl").c(value)).c(group(acts))
}

/// Returns the name of a source of time: "Agents on the card" for the claims, else the name the program gave.
fn source_name(source: &str) -> String {
    if source == "agents" { t("time.agents") } else { source.to_string() }
}

/// Returns the line of time entry `r` among the entries `all` of the card. A measure that does not count is struck out and says which source measured that day, with a button to use it instead; a corrected one keeps its original crossed out, says why, and can be undone.
fn line(r: &Value, all: &[Value], of: &Of, open: bool, ro: bool) -> El {
    let (how, source, day, note) = (s(r, "how"), s(r, "source"), s(r, "day"), s(r, "note"));
    let agents: Vec<String> = arr(r, "agents").iter().map(text).collect();
    let hm = |k: &str| s(r, k).chars().skip(11).take(5).collect::<String>();
    let by = s(r, "by");
    let (name, sub) = if how == "typed" {
        (if note.is_empty() { t("time.typed_row") } else { note }, if is_me(&by) { t("time.typed_you") } else { tf("time.typed_by", &[("who", &who(&by))]) })
    } else {
        let sub = if has(r, "off") {
            let on = all.iter().find(|x| s(x, "day") == day && s(x, "how") != "typed" && !has(x, "off")).map(|x| s(x, "source")).unwrap_or_default();
            tf("time.off", &[("source", &source_name(&on))])
        } else if how == "corrected" {
            if note.is_empty() { t("time.fixed") } else { tf("time.fixed_why", &[("why", &note)]) }
        } else if agents.len() > 1 {
            tf("time.together", &[("n", &agents.len()), ("each", &short(n(r, "each").unwrap_or(0.0)))])
        } else if let Some(a) = agents.first() {
            tf("time.alone", &[("agent", a), ("from", &hm("from")), ("to", &hm("to"))])
        } else {
            t("time.sent")
        };
        (source_name(&source), sub)
    };
    let mut acts = Vec::new();
    if !ro {
        if has(r, "off") {
            let (d2, s2) = (day.clone(), source.clone());
            acts.push(act("check", &t("time.use"), move |_| write_later(vec![json!({"op": "use_time", "day": d2, "source": s2})])));
        }
        acts.push(pen(of, open, if how == "typed" { "time.edit" } else { "time.fix" }));
        if how == "corrected" && !open {
            let (s2, id) = (source.clone(), s(r, "id"));
            acts.push(act("back", &t("time.undo"), move |_| write_later(vec![json!({"op": "fix_time", "source": s2, "id": id, "seconds": null})])));
        }
    }
    let was = n(r, "was").map(|w| el("s").c(short(w)));
    row(&crate::table::day_month(&day), name, sub, &how, Kid::List(vec![was.into(), short(n(r, "seconds").unwrap_or(0.0)).into()]), acts).cls(if has(r, "off") { "off" } else { "" })
}

/// Returns the seconds a length typed in the form says (see `card::hours`), when it is one day at most.
fn seconds(len: &str) -> Option<i64> {
    crate::card::hours(len).map(|h| (h * 3600.0).round() as i64).filter(|x| (0..=86_400).contains(x))
}

/// Returns what correcting a measured line of card `d` to the length typed in `f` does: the measure that is kept, and the total before and after once the length can be read.
fn effect(f: &Form, d: &Value) -> String {
    let Of::Fix(source, id) = &f.of else { return String::new() };
    let Some(r) = arr(d, "times").iter().find(|r| s(r, "source") == *source && s(r, "id") == *id) else { return String::new() };
    let now = n(r, "seconds").unwrap_or(0.0);
    let kept = tf("time.kept", &[("was", &short(n(r, "was").unwrap_or(now)))]);
    let total = Spent::of(d).total();
    match seconds(&f.len) {
        Some(x) if !has(r, "off") => format!("{kept} {}", tf("time.effect", &[("from", &short(total)), ("to", &short(total - now + x as f64))])),
        _ => kept,
    }
}

/// Returns the form `f` of the time panel: the day of typed time, the length, the reason or description, and Save (also on Enter), with what it changes under it.
fn fields(f: &Form, d: &Value) -> El {
    let input = |name: &str, label: String, value: &str, set: fn(&mut Form, String)| {
        let d = d.clone();
        el("input").a("name", name).a("type", "text").a("autocomplete", "off").a("aria-label", &label).a("placeholder", &label).a("value", value).on("input", move |e| {
            let v = target_value(&e);
            upd(|s| {
                if let Some(f) = s.form.as_mut() {
                    set(f, v)
                }
            });
            if let (Some(h), Some(f)) = (crate::dom::qs("#drawer .pop .fxh"), st().form) {
                if matches!(f.of, Of::Fix(..)) {
                    h.set_text_content(Some(&effect(&f, &d)));
                }
            }
        })
    };
    let day = matches!(f.of, Of::New | Of::Typed(_)).then(|| {
        crate::datefield::date_field(&f.day, &t("time.day")).a("name", "day").on("input", |e| {
            let v = crate::datefield::page_iso(&target_value(&e)).unwrap_or_default();
            upd(|s| {
                if let Some(f) = s.form.as_mut() {
                    f.day = v
                }
            });
        })
    });
    let note = (!matches!(f.of, Of::Loose | Of::Estimate)).then(|| input("note", t(if matches!(f.of, Of::Fix(..)) { "time.why" } else { "time.what" }), &f.note, |f, v| f.note = v).cls("why"));
    let hint = match f.of {
        Of::Fix(..) => effect(f, d),
        Of::Typed(_) => t("time.zero"),
        _ => String::new(),
    };
    el("div.fx").on("keydown", |e| {
        if key(&e) == "Enter" {
            e.prevent_default();
            save_form();
        }
    })
        .c(day)
        .c(input(if f.of == Of::Estimate { "estimate" } else { "length" }, t(if f.of == Of::Estimate { "f.estimate" } else { "time.length" }), &f.len, |f, v| f.len = v).cls("len"))
        .c(note)
        .c(el("button.btn").a("type", "button").on("click", |_| save_form()).c(t("drawer.save")))
        .c(el("small.fxh").a("aria-live", "polite").c(hint))
}

/// Saves the open form: the line changes at once and the form closes; when the server refuses, the form opens again with what was typed. A length or day that cannot be read says so and keeps the form.
fn save_form() {
    let x = st();
    let Some(f) = x.form.clone() else { return };
    let (len, note) = (f.len.trim().to_string(), f.note.trim().to_string());
    let text_op = |k: &str| {
        let v = if len.is_empty() { Value::Null } else { json!(len) };
        json!({"op": "set", "changes": {k: v}, "etag": s(&x.d, "etag")})
    };
    let op = match (&f.of, seconds(&len)) {
        (Of::Loose, _) => text_op("spent"),
        (Of::Estimate, _) => text_op("estimate"),
        (Of::New, Some(n)) if n > 0 && !f.day.is_empty() => json!({"op": "type_time", "day": f.day, "seconds": n, "note": note}),
        (Of::Typed(id), Some(n)) if !f.day.is_empty() => json!({"op": "type_time", "id": id, "day": f.day, "seconds": n, "note": note}),
        (Of::Fix(source, id), Some(n)) => json!({"op": "fix_time", "source": source, "id": id, "seconds": n, "note": note}),
        _ => return toast(&t("time.bad")),
    };
    upd(|s| s.form = None);
    spawn(async move {
        if !write(vec![op]).await && STATE.with(|s| s.borrow().as_ref().is_some_and(|y| y.card == x.card && y.board == x.board)) {
            upd(|s| {
                s.pop = Some("time");
                s.form = Some(f);
            });
            render();
        }
    });
    focus_pop();
}
