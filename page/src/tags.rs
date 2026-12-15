use crate::board::SWATCHES;
use crate::dom::{by_id, el, focus, key, qs, set_timeout, target_value, El};
use crate::i18n::{t, tf};
use crate::val::{arr, get, text};
use serde_json::Value;
use std::cell::RefCell;
use std::rc::Rc;

type Toggle = Rc<dyn Fn(String)>;
type Paint = Rc<dyn Fn(String, Option<String>)>;

#[derive(Clone)]
struct Ctx {
    on: Vec<String>,
    toggle: Toggle,
    paint: Paint,
}

thread_local! {
    static QUERY: RefCell<String> = const { RefCell::new(String::new()) };
    static PAL: RefCell<Option<String>> = const { RefCell::new(None) };
    static CTX: RefCell<Option<Ctx>> = const { RefCell::new(None) };
}

/// Returns the automatic color of tag `tag`: a board swatch picked by the FNV-1a hash of its UTF-8 bytes, the same one the CLI shows (`devboard tags`).
pub fn auto(tag: &str) -> &'static str {
    let h = tag.bytes().fold(0x811c_9dc5u32, |h, b| (h ^ b as u32).wrapping_mul(0x0100_0193));
    SWATCHES[(h % SWATCHES.len() as u32) as usize]
}

/// Returns the text color for a pill of background `hex` (`#rrggbb`): black or white, whichever has the higher WCAG contrast against it by relative luminance.
pub fn ink(hex: &str) -> &'static str {
    let ch = |i: usize| {
        let v = hex.get(i..i + 2).and_then(|x| u8::from_str_radix(x, 16).ok()).unwrap_or(0) as f64 / 255.0;
        if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    let l = 0.2126 * ch(1) + 0.7152 * ch(3) + 0.0722 * ch(5);
    if 1.05 / (l + 0.05) > (l + 0.05) / 0.05 { "#fff" } else { "#000" }
}

/// Returns the tag colors chosen on the board shown (`board.tag_colors`), an empty object when there are none.
fn chosen() -> Value {
    crate::data().map(|d| get(get(&d, "board"), "tag_colors").clone()).filter(Value::is_object).unwrap_or(Value::Null)
}

/// Returns the color of tag `tag` on the board shown: the chosen one, else the automatic one.
pub fn color(tag: &str) -> String {
    chosen().get(tag).and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| auto(tag).to_string())
}

/// Returns the inline style of a pill of tag `tag`: its color as background and the readable text color on it.
pub fn style(tag: &str) -> String {
    let c = color(tag);
    format!("background:{c};color:{};border-color:{c}", ink(&c))
}

/// Returns a tag as a pill in its color (`span.fv.lbl`).
pub fn pill(tag: &str) -> El {
    el("span.fv.lbl").a("title", tag).style(style(tag)).c(tag)
}

/// Returns the tags of the board shown, in name order without repeats: those its cards carry and those with a chosen color.
fn known() -> Vec<String> {
    let mut all: Vec<String> = crate::data().map(|d| arr(&d, "cards").iter().flat_map(|c| arr(c, "tags").iter().map(text).collect::<Vec<_>>()).collect()).unwrap_or_default();
    all.extend(chosen().as_object().into_iter().flat_map(|m| m.keys().cloned()));
    all.sort_by_key(|t| t.to_lowercase());
    all.dedup();
    all
}

/// Returns the tag field of the drawer: a text input with a dropdown anchored under it that lists the board's tags matching what is typed, each with its color mark and its pill, those on the card (`on`) checked, plus "Create" for a typed tag the board lacks. A pill puts its tag on the card or takes it off through `toggle`, Enter puts the typed tag on (when the card lacks it), and both empty the input; the color mark opens the palette of that tag, anchored under its row, whose swatches (and "automatic") recolor it through `paint`. Escape, or focus leaving the field, calls `close`. The typed text and the open palette survive a redraw of the drawer, and the input takes the focus back after one.
pub fn editor(on: &[String], toggle: Toggle, paint: Paint, close: Rc<dyn Fn()>) -> El {
    CTX.with(|c| *c.borrow_mut() = Some(Ctx { on: on.to_vec(), toggle, paint }));
    let query = QUERY.with(|q| q.borrow().clone());
    let c2 = close.clone();
    let input = el("input")
        .a("name", "tags")
        .a("value", &query)
        .a("aria-label", t("f.tags"))
        .a("role", "combobox")
        .a("aria-controls", "tag-dd")
        .a("aria-expanded", "true")
        .a("autocomplete", "off")
        .on("input", |e| {
            QUERY.with(|q| *q.borrow_mut() = target_value(&e));
            PAL.with(|p| *p.borrow_mut() = None);
            redraw();
        })
        .on("keydown", move |e| match key(&e).as_str() {
            "Enter" => {
                let tag = target_value(&e).trim().to_string();
                if !tag.is_empty() && !CTX.with(|c| c.borrow().as_ref().is_some_and(|x| x.on.contains(&tag))) {
                    pick(tag);
                }
            }
            "Escape" => {
                e.stop_propagation();
                done();
                c2();
            }
            _ => {}
        });
    set_timeout(0, || {
        if let Some(i) = qs("#drawer .tagbox input") {
            focus(&i);
        }
    });
    let dd = el("div.menu.tagdd#tag-dd").a("role", "listbox").on("mousedown", |e| e.prevent_default()).c(rows());
    el("span.chip.edit.tagbox")
        .on("focusout", move |_| {
            let close = close.clone();
            set_timeout(150, move || {
                if qs("#drawer .tagbox:focus-within").is_none() && qs("#drawer .tagbox").is_some() {
                    done();
                    close();
                }
            });
        })
        .c(el("span").c(t("f.tags")))
        .c(input)
        .c(dd)
}

/// Forgets the typed text and the open palette.
fn done() {
    QUERY.with(|q| q.borrow_mut().clear());
    PAL.with(|p| *p.borrow_mut() = None);
}

/// Puts tag `tag` on the card or takes it off, and empties the input.
fn pick(tag: String) {
    let Some(cx) = CTX.with(|c| c.borrow().clone()) else { return };
    done();
    (cx.toggle)(tag);
}

/// Refills the open dropdown after the typed text or the open palette changed.
fn redraw() {
    if let Some(dd) = by_id("tag-dd") {
        dd.replace_children_with_node_0();
        crate::dom::add(&dd, rows().into());
    }
}

/// Returns the rows of the dropdown; see `editor`.
fn rows() -> Vec<El> {
    let Some(cx) = CTX.with(|c| c.borrow().clone()) else { return Vec::new() };
    let query = QUERY.with(|q| q.borrow().trim().to_string());
    let open = PAL.with(|p| p.borrow().clone());
    let all = known();
    let low = query.to_lowercase();
    let mut out: Vec<El> = all
        .iter()
        .filter(|tag| tag.to_lowercase().contains(&low))
        .map(|tag| {
            let (t1, t2) = (tag.clone(), tag.clone());
            let on = open.as_deref() == Some(tag.as_str());
            let mark = el("button.tsw")
                .a("type", "button")
                .a("aria-label", tf("tags.color", &[("tag", tag)]))
                .a("title", tf("tags.color", &[("tag", tag)]))
                .a("aria-expanded", if on { "true" } else { "false" })
                .style(format!("background:{}", color(tag)))
                .on("click", move |_| {
                    PAL.with(|p| {
                        let mut p = p.borrow_mut();
                        *p = if p.as_deref() == Some(t1.as_str()) { None } else { Some(t1.clone()) };
                    });
                    redraw();
                });
            let has = cx.on.contains(tag);
            let name = el("button.topt").a("type", "button").a("role", "option").a("aria-selected", if has { "true" } else { "false" }).on("click", move |_| pick(t2.clone())).c(pill(tag)).c(has.then(|| el("span.tick").c("✓")));
            el("div.tagrow").c(mark).c(name).c(on.then(|| palette(tag, &cx.paint)))
        })
        .collect();
    if !query.is_empty() && !all.contains(&query) && !cx.on.contains(&query) {
        let q = query.clone();
        out.push(el("button.topt.new").a("type", "button").a("role", "option").on("click", move |_| pick(q.clone())).c(tf("tags.create", &[("tag", &query)])));
    }
    if out.is_empty() {
        out.push(el("div.tagnone").c(t("tags.none")));
    }
    out
}

/// Returns the palette of tag `tag`, anchored under its row: the six board swatches (the chosen one ringed) and "automatic", each recoloring the tag through `paint` and closing the palette.
fn palette(tag: &str, paint: &Paint) -> El {
    let cur = chosen().get(tag).and_then(Value::as_str).map(str::to_string);
    let mut sws: Vec<El> = SWATCHES
        .iter()
        .map(|c| {
            let (paint, tag, c2) = (paint.clone(), tag.to_string(), c.to_string());
            let on = cur.as_deref().is_some_and(|x| x.eq_ignore_ascii_case(c));
            el("button.sw").cls(if on { "on" } else { "" }).a("type", "button").a("aria-label", *c).a("aria-pressed", if on { "true" } else { "false" }).style(format!("background:{c}")).on("click", move |_| {
                PAL.with(|p| *p.borrow_mut() = None);
                paint(tag.clone(), Some(c2.clone()));
            })
        })
        .collect();
    let (paint, tag2) = (paint.clone(), tag.to_string());
    sws.push(el("button.sw.none").cls(if cur.is_none() { "on" } else { "" }).a("type", "button").a("aria-label", t("tags.auto")).a("title", t("tags.auto")).style(format!("background:{}", auto(tag))).on("click", move |_| {
        PAL.with(|p| *p.borrow_mut() = None);
        paint(tag2.clone(), None);
    }).c("A"));
    el("div.tagpal").a("role", "group").a("aria-label", tf("tags.color", &[("tag", &tag)])).c(sws)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_matches_the_cli_colors() {
        assert_eq!([auto("bug"), auto("ux"), auto("vídeo"), auto("frontend")], ["#d9534f", "#3aa55d", "#8a8f98", "#2f9e8f"]);
    }

    #[test]
    fn ink_picks_the_readable_text_color() {
        assert_eq!([ink("#ffffff"), ink("#000000"), ink("#e0a526"), ink("#1e3a8a"), ink("#7b61ff")], ["#000", "#fff", "#000", "#fff", "#000"]);
    }
}
