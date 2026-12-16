use crate::card::avatar;
use crate::dom::{by_id, el, icon, key, listen, prop, El};
use crate::i18n::t;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use web_sys::{Element, HtmlTextAreaElement};

pub const EMOJI: [&str; 8] = ["👍", "❤️", "😄", "🎉", "🔥", "👀", "✅", "🙏"];

#[derive(Clone)]
pub struct Who {
    pub kind: &'static str,
    pub id: String,
    pub label: String,
}

/// Returns `text` with the UTF-16 range `a..b` replaced by `put`.
pub fn splice(text: &str, a: usize, b: usize, put: &str) -> String {
    let u: Vec<u16> = text.encode_utf16().collect();
    let (a, b) = (a.min(u.len()), b.min(u.len()).max(a.min(u.len())));
    String::from_utf16_lossy(&u[..a]) + put + &String::from_utf16_lossy(&u[b..])
}

/// Returns `text` with the UTF-16 range `a..b` wrapped in `l` and `r`, and the new selection: the wrapped text, or the caret between the marks when nothing was selected.
pub fn wrap(text: &str, a: usize, b: usize, l: &str, r: &str) -> (String, usize, usize) {
    let u: Vec<u16> = text.encode_utf16().collect();
    let (a, b) = (a.min(u.len()), b.min(u.len()).max(a.min(u.len())));
    let mid = String::from_utf16_lossy(&u[a..b]);
    let start = a + l.encode_utf16().count();
    (splice(text, a, b, &format!("{l}{mid}{r}")), start, start + (b - a))
}

/// Returns `text` with `mark` put before every line the UTF-16 range `a..b` touches, and the range that now covers those lines.
pub fn prefix(text: &str, a: usize, b: usize, mark: &str) -> (String, usize, usize) {
    let u: Vec<u16> = text.encode_utf16().collect();
    let (a, b) = (a.min(u.len()), b.min(u.len()).max(a.min(u.len())));
    let nl = '\n' as u16;
    let from = u[..a].iter().rposition(|c| *c == nl).map_or(0, |i| i + 1);
    let to = u[b..].iter().position(|c| *c == nl).map_or(u.len(), |i| b + i);
    let lines: Vec<String> = String::from_utf16_lossy(&u[from..to]).split('\n').map(|l| format!("{mark}{l}")).collect();
    let block = lines.join("\n");
    let end = from + block.encode_utf16().count();
    (splice(text, from, to, &block), from, end)
}

/// Returns the mention being typed right before UTF-16 position `caret` of `text`: the UTF-16 position of its `@` (at the start or after whitespace) and the up to 30 characters after it, which hold no whitespace, `[` or `@`; None when the caret is not in one.
pub fn mention_at(text: &str, caret: usize) -> Option<(usize, String)> {
    let u: Vec<u16> = text.encode_utf16().collect();
    let before = String::from_utf16_lossy(&u[..caret.min(u.len())]);
    let at = before.rfind('@')?;
    let q = &before[at + 1..];
    if q.chars().count() > 30 || q.chars().any(|c| c.is_whitespace() || c == '[' || c == '@') || before[..at].chars().last().is_some_and(|c| !c.is_whitespace()) {
        return None;
    }
    Some((before[..at].encode_utf16().count(), q.to_string()))
}

/// Returns the mention markdown of `w`: `@[label](kind:id)` with the label's brackets and line breaks left out.
pub fn mention_md(w: &Who) -> String {
    let label: String = w.label.chars().filter(|c| !matches!(c, '[' | ']' | '\n' | '\r')).collect();
    format!("@[{}]({}:{})", label.trim(), w.kind, w.id)
}

/// Returns the candidates of `all` whose label or id contains `q` (any case), people first, then agents, then boards, at most eight; with `only` set, just that kind.
pub fn matches(all: &[Who], q: &str, only: Option<&str>) -> Vec<Who> {
    let q = q.to_lowercase();
    let mut out: Vec<Who> = all
        .iter()
        .filter(|w| only.is_none_or(|k| k == w.kind) && (w.label.to_lowercase().contains(&q) || w.id.to_lowercase().contains(&q)))
        .cloned()
        .collect();
    out.sort_by_key(|w| ["user", "agent", "board"].iter().position(|k| *k == w.kind));
    out.truncate(8);
    out
}

/// Returns the selection of text area `a` as UTF-16 positions (start, end).
fn sel(a: &HtmlTextAreaElement) -> (usize, usize) {
    let s = a.selection_start().ok().flatten().unwrap_or(0) as usize;
    (s, a.selection_end().ok().flatten().map_or(s, |e| e as usize))
}

/// Puts `value` in text area `a` with the selection `s..e`, focuses it and tells its listeners (an `input` event).
fn set(a: &HtmlTextAreaElement, value: &str, s: usize, e: usize) {
    a.set_value(value);
    let _ = a.focus();
    let _ = a.set_selection_range(s as u32, e as u32);
    if let Ok(ev) = web_sys::Event::new("input") {
        let _ = a.dispatch_event(&ev);
    }
}

/// Puts `text` at the caret of text area `a` (over the selection), leaving the caret after it.
pub fn insert(a: &HtmlTextAreaElement, text: &str) {
    let (s, e) = sel(a);
    let at = s + text.encode_utf16().count();
    set(a, &splice(&a.value(), s, e, text), at, at);
}

/// Opens a row of the `EMOJI` under element `at` (see `menu::open_at`); a choice runs `pick` with it.
pub fn emoji_menu(at: &Element, pick: Rc<dyn Fn(&'static str)>) {
    let r = at.get_bounding_client_rect();
    let items = EMOJI.iter().map(|e| {
        let pick = pick.clone();
        crate::menu::act(*e, move || pick(e))
    }).collect();
    crate::menu::open_at(r.left() as i32, r.bottom() as i32 + 4, items);
    if let Some(m) = by_id("ctx-menu") {
        let _ = m.class_list().add_1("emo");
    }
}

/// Returns the formatting bar of text area `a`, whose buttons write markdown around the selection: bold, italic, strike, code; bullet and numbered list; link; image (runs `image`); mention a person or agent, mention a board (both open the mention list, see `wire_mentions`); emoji. The buttons keep the focus in the text area.
pub fn toolbar(a: &HtmlTextAreaElement, image: Rc<dyn Fn()>) -> El {
    let b = |name: &'static str, label: String, run: Rc<dyn Fn()>| {
        el("button.tbb").a("type", "button").a("aria-label", &label).a("title", &label)
            .on("mousedown", |e| e.prevent_default())
            .on("click", move |_| run())
            .c(icon(name))
    };
    let wrap_in = |l: &'static str, r: &'static str| -> Rc<dyn Fn()> {
        let a = a.clone();
        Rc::new(move || {
            let (s, e) = sel(&a);
            let (v, s, e) = wrap(&a.value(), s, e, l, r);
            set(&a, &v, s, e);
        })
    };
    let lines = |mark: &'static str| -> Rc<dyn Fn()> {
        let a = a.clone();
        Rc::new(move || {
            let (s, e) = sel(&a);
            let (v, s, e) = prefix(&a.value(), s, e, mark);
            set(&a, &v, s, e);
        })
    };
    let mention = |only: Option<&'static str>| -> Rc<dyn Fn()> {
        let a = a.clone();
        Rc::new(move || {
            match only {
                Some(k) => a.dataset().set("only", k).unwrap_or_default(),
                None => a.dataset().delete("only"),
            }
            let (s, _) = sel(&a);
            let lead = if s == 0 || a.value().encode_utf16().nth(s - 1).is_some_and(|c| c == ' ' as u16 || c == '\n' as u16) { "@" } else { " @" };
            insert(&a, lead);
        })
    };
    let a2 = a.clone();
    let emoji: Rc<dyn Fn()> = Rc::new(move || {
        let a = a2.clone();
        let (s, e) = sel(&a);
        let Some(btn) = by_id("tb-emoji") else { return };
        emoji_menu(&btn, Rc::new(move |em| {
            let at = s + em.encode_utf16().count();
            set(&a, &splice(&a.value(), s, e, em), at, at);
        }));
    });
    el("div.tb").a("role", "toolbar").a("aria-label", t("rich.bar"))
        .c(b("bold", t("rich.bold"), wrap_in("**", "**")))
        .c(b("italic", t("rich.italic"), wrap_in("_", "_")))
        .c(b("strike", t("rich.strike"), wrap_in("~~", "~~")))
        .c(b("code", t("rich.code"), wrap_in("`", "`")))
        .c(el("i"))
        .c(b("list", t("rich.list"), lines("- ")))
        .c(b("ol", t("rich.ol"), lines("1. ")))
        .c(el("i"))
        .c(b("link", t("rich.link"), wrap_in("[", "](https://)")))
        .c(b("img", t("rich.image"), image))
        .c(el("i"))
        .c(b("at", t("rich.mention"), mention(None)).data("k", "at").a("aria-pressed", "false"))
        .c(b("board", t("rich.board"), mention(Some("board"))).data("k", "board").a("aria-pressed", "false"))
        .c(b("smile", t("rich.emoji"), emoji).a("id", "tb-emoji"))
}

/// Marks as pressed the mention button `k` (`at` or `board`) of the formatting bar next to text area `a`, and the other one as not; None marks neither.
fn mark(a: &HtmlTextAreaElement, k: Option<&str>) {
    let Some(p) = a.parent_element() else { return };
    for b in crate::dom::qsa(&p, ".tb [data-k]") {
        let on = b.get_attribute("data-k").as_deref() == k;
        let _ = b.class_list().toggle_with_force("on", on);
        let _ = b.set_attribute("aria-pressed", if on { "true" } else { "false" });
    }
}

/// Returns the avatar of a named person: the first letter of `name` in capitals over a colour picked from the name, with the name as its tooltip and label.
pub fn person(name: &str) -> El {
    let hue = name.encode_utf16().fold(7u32, |n, ch| (n * 31 + ch as u32) % 360);
    let first: String = name.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
    el("span.av.pp").style(format!("background:hsl({hue} 55% 52%)")).a("title", name).a("aria-label", name).a("role", "img").c(el("b").c(first))
}

/// Opens a mention list over text area `a` while an `@` is being typed (see `mention_at`): the matches among `all()` (see `matches`, limited to the kind in the area's `data-only` when the bar's board button opened it), each with its face or glyph and its kind, while the bar's mention button that fits stays pressed (see `mark`). Arrow keys move, Enter or Tab or a click puts the mention (`mention_md`) in place of what was typed, Escape or leaving the area closes it. The list hangs from the area's parent, anchored to the area, with no overlay.
pub fn wire_mentions(a: &HtmlTextAreaElement, all: Rc<dyn Fn() -> Vec<Who>>) {
    let found: Rc<RefCell<Vec<Who>>> = Rc::default();
    let cur = Rc::new(Cell::new(0usize));
    let list: Rc<RefCell<Option<Element>>> = Rc::default();
    let close: Rc<dyn Fn()> = {
        let (list, a) = (list.clone(), a.clone());
        Rc::new(move || {
            if let Some(l) = list.borrow_mut().take() {
                l.remove();
            }
            a.dataset().delete("only");
            mark(&a, None);
        })
    };
    let pick: Rc<dyn Fn(usize)> = {
        let (found, a, close) = (found.clone(), a.clone(), close.clone());
        Rc::new(move |i| {
            let Some(w) = found.borrow().get(i).cloned() else { return };
            let (s, _) = sel(&a);
            let Some((at, _)) = mention_at(&a.value(), s) else { return close() };
            let md = format!("{} ", mention_md(&w));
            let end = at + md.encode_utf16().count();
            close();
            a.set_value(&splice(&a.value(), at, s, &md));
            let _ = a.focus();
            let _ = a.set_selection_range(end as u32, end as u32);
        })
    };
    let draw: Rc<dyn Fn()> = {
        let (found, cur, list, a, pick, close) = (found.clone(), cur.clone(), list.clone(), a.clone(), pick.clone(), close.clone());
        Rc::new(move || {
            let (s, _) = sel(&a);
            let only = a.dataset().get("only");
            let hits = mention_at(&a.value(), s).map(|(_, q)| matches(&all(), &q, only.as_deref())).unwrap_or_default();
            if hits.is_empty() {
                return close();
            }
            if cur.get() >= hits.len() {
                cur.set(0);
            }
            let rows: Vec<El> = hits.iter().enumerate().map(|(i, w)| {
                let face: Element = match w.kind {
                    "user" => person(&w.label).e(),
                    "agent" => avatar(Some(&w.id), None).e(),
                    _ => el("span.mi-i").c(icon("board")).e(),
                };
                let pick = pick.clone();
                el("button.mi").cls(if i == cur.get() { "on" } else { "" }).a("role", "option").a("aria-selected", if i == cur.get() { "true" } else { "false" })
                    .on("mousedown", move |e| {
                        e.prevent_default();
                        pick(i);
                    })
                    .c(face).c(el("span.mi-l").c(&w.label)).c(el("small").c(t(&format!("mention.{}", w.kind))))
            }).collect();
            *found.borrow_mut() = hits;
            let box_ = el("div.menu.ac#mention-list").a("role", "listbox").a("aria-label", t("mention.title")).c(el("div.mh").c(t("mention.title"))).c(rows).e();
            if let Some(old) = list.borrow_mut().replace(box_.clone()) {
                old.remove();
            }
            if let Some(p) = a.parent_element() {
                let _ = p.append_child(&box_);
            }
            mark(&a, Some(if only.as_deref() == Some("board") { "board" } else { "at" }));
        })
    };
    let d2 = draw.clone();
    listen(a, "input", false, move |_| d2());
    let (found2, cur2, list2, draw2, pick2, close2) = (found.clone(), cur.clone(), list.clone(), draw.clone(), pick.clone(), close.clone());
    listen(a, "keydown", false, move |e| {
        if list2.borrow().is_none() {
            return;
        }
        let n = found2.borrow().len().max(1);
        match key(&e).as_str() {
            "ArrowDown" => cur2.set((cur2.get() + 1) % n),
            "ArrowUp" => cur2.set((cur2.get() + n - 1) % n),
            "Enter" | "Tab" => {
                e.prevent_default();
                e.stop_propagation();
                return pick2(cur2.get());
            }
            "Escape" => {
                e.stop_propagation();
                return close2();
            }
            _ => return,
        }
        e.prevent_default();
        draw2();
    });
    listen(a, "blur", false, move |_| close());
}

/// Makes Enter in text area `a` send (`send`), and Shift+Enter break the line as usual. It does nothing while the mention list picked the key (see `wire_mentions`, which must run first) or while an input method is composing.
pub fn enter_sends(a: &HtmlTextAreaElement, send: Rc<dyn Fn()>) {
    listen(a, "keydown", false, move |e| {
        let flag = |k: &str| prop(&e, k).as_bool().unwrap_or(false);
        if key(&e) != "Enter" || e.default_prevented() || flag("shiftKey") || flag("isComposing") {
            return;
        }
        e.prevent_default();
        send();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn who(kind: &'static str, id: &str, label: &str) -> Who {
        Who { kind, id: id.into(), label: label.into() }
    }

    #[test]
    fn marks_wrap_the_selection_and_lines_get_a_prefix() {
        assert_eq!(wrap("olá mundo", 4, 9, "**", "**"), ("olá **mundo**".into(), 6, 11));
        assert_eq!(wrap("🔥x", 2, 2, "_", "_"), ("🔥__x".into(), 3, 3));
        assert_eq!(prefix("a\nb\nc", 2, 3, "- "), ("a\n- b\nc".into(), 2, 5));
        assert_eq!(prefix("a\nb", 0, 3, "1. "), ("1. a\n1. b".into(), 0, 9));
        assert_eq!(splice("ab", 1, 1, "@"), "a@b");
    }

    #[test]
    fn the_mention_being_typed_is_found_and_written() {
        assert_eq!(mention_at("oi @cla", 7), Some((3, "cla".into())));
        assert_eq!(mention_at("@", 1), Some((0, String::new())));
        assert_eq!(mention_at("a@b", 3), None);
        assert_eq!(mention_at("@a b", 4), None);
        assert_eq!(mention_md(&who("board", "natal", "Campanha [de] Natal")), "@[Campanha de Natal](board:natal)");
        let all = [who("board", "ana-b", "Quadro da Ana"), who("agent", "claude-ana", "claude-ana"), who("user", "ana", "Ana"), who("user", "bruno", "Bruno")];
        let kinds: Vec<&str> = matches(&all, "ANA", None).iter().map(|w| w.kind).collect();
        assert_eq!(kinds, ["user", "agent", "board"]);
        assert_eq!(matches(&all, "", Some("board")).len(), 1);
    }
}
