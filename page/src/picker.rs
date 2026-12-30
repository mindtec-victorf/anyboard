use crate::api::{get, ops, upload_background};
use crate::dom::{by_id, el, enc, focus, q, El};
use crate::i18n::{t, tf};
use crate::ui::toast;
use crate::val::s;
use serde_json::{json, Value};
use std::cell::RefCell;
use std::rc::Rc;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{HtmlImageElement, HtmlInputElement};

pub const GRADIENTS: [(&str, &str); 4] = [
    ("dusk", "linear-gradient(135deg,#1e3a5f,#6b4c7a 55%,#c97b63)"),
    ("sea", "linear-gradient(135deg,#0f4c5c,#2a7f8f 50%,#7fb7be)"),
    ("forest", "linear-gradient(135deg,#1f3b2c,#3f6b4a 55%,#9bb38a)"),
    ("slate", "linear-gradient(135deg,#232a33,#3d4a58 55%,#6d7f91)"),
];
const CERNE_GRADIENTS: [(&str, &str); 6] = [
    ("indigo", "linear-gradient(135deg,#2563eb,#7c3aed)"),
    ("oceano", "linear-gradient(135deg,#0ea5a4,#2563eb)"),
    ("poente", "linear-gradient(135deg,#f97316,#db2777)"),
    ("mata", "linear-gradient(135deg,#16a34a,#0e7490)"),
    ("ambar", "linear-gradient(135deg,#f59e0b,#ef4444)"),
    ("noite", "linear-gradient(135deg,#1e3a8a,#0f766e)"),
];
const CERNE_COLORS: [(&str, &str); 8] = [("mist", "#e8ecef"), ("sand", "#f4e4c9"), ("green", "#dcecd9"), ("blue", "#d9e6f5"), ("lilac", "#ece0f3"), ("rose", "#f3d9d9"), ("graphite", "#2f3b4a"), ("forest", "#1f6f5c")];
const CERNE_PHOTOS: [&str; 6] = ["lago", "floresta", "vale", "pinheiral", "serra", "neve"];
pub const HOME: &str = "home";
const HOME_BG: &str = "devboard.home.bg";
const ANY_IMAGE: &str = "image/\x2a";

thread_local! {
    static BUILTINS: RefCell<Option<Vec<Value>>> = const { RefCell::new(None) };
    static FRONT: RefCell<&'static str> = const { RefCell::new("wA") };
}

/// Returns the built-in backgrounds listed in `/backgrounds/credits.json` ({id, by, url} each), loading them once; an empty list when there are none.
pub async fn load_builtins() -> Vec<Value> {
    if let Some(b) = BUILTINS.with(|b| b.borrow().clone()) {
        return b;
    }
    let list = get("/backgrounds/credits.json").await.ok().and_then(|v| v.as_array().cloned()).unwrap_or_default();
    BUILTINS.with(|b| *b.borrow_mut() = Some(list.clone()));
    list
}

/// Returns the background chosen for the home (and My deadlines), kept in `localStorage`, as {kind, id}; null when none was chosen, which shows the automatic photo.
pub fn home_background() -> Value {
    crate::dom::local_get(HOME_BG).and_then(|v| serde_json::from_str(&v).ok()).unwrap_or(Value::Null)
}

/// Returns the sum of the UTF-16 code units of a board id, which picks its default gradient and photo.
fn code_sum(board: &str) -> usize {
    board.encode_utf16().map(usize::from).sum()
}

/// Returns the gradient a board shows when it has no image: its chosen gradient, else one picked from the board id.
fn gradient_of(bg: &Value, board: &str) -> &'static str {
    if s(bg, "kind") == "gradient" {
        if let Some((_, css)) = GRADIENTS.iter().chain(&CERNE_GRADIENTS).find(|(k, _)| *k == s(bg, "id")) {
            return css;
        }
    }
    GRADIENTS[code_sum(board) % GRADIENTS.len()].1
}

/// Returns the id of the built-in photo a board with no background shows, picked from the board id, or None while the built-in list is not loaded or empty.
pub fn auto_pick(board: &str) -> Option<String> {
    BUILTINS.with(|b| b.borrow().as_ref().filter(|l| !l.is_empty()).map(|l| s(&l[code_sum(board) % l.len()], "id")))
}

/// Returns the CSS `background-image` value of a board background `bg` (null for none): a built-in photo (downloaded and cached by the server on first use) or the board's uploaded image, each over the board's gradient so the gradient shows when the image is missing; a chosen gradient alone; or, with nothing chosen, a built-in photo picked from the board id. `width` 600 asks for the small built-in variant used by tiles and the picker.
pub fn background_css(bg: &Value, board: &str, width: Option<u32>) -> String {
    let under = gradient_of(bg, board);
    match s(bg, "kind").as_str() {
        "color" => {
            let id = s(bg, "id");
            let hex = id.strip_prefix('#').filter(|h| h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit())).map(|_| id.as_str());
            match CERNE_COLORS.iter().find(|(k, _)| *k == id).map(|(_, c)| *c).or(hex) {
                Some(c) => format!("linear-gradient({c},{c})"),
                None => under.to_string(),
            }
        }
        "builtin" if CERNE_PHOTOS.contains(&s(bg, "id").as_str()) => format!("url(\"/backgrounds/{}.webp\"), {under}", s(bg, "id")),
        "builtin" => format!("url(\"/backgrounds/{}{}.jpg\"), {under}", enc(&s(bg, "id")), if width.is_some_and(|w| w <= 600) { "-sm" } else { "" }),
        "upload" => format!("url(\"/api/b/{}/background?v={}\"), {under}", enc(board), enc(&s(bg, "id"))),
        "gradient" => under.to_string(),
        _ => {
            match auto_pick(board) {
                Some(id) => background_css(&json!({"kind": "builtin", "id": id}), board, width),
                None => under.to_string(),
            }
        }
    }
}

/// Shows `value` on the hidden wall (remembering `css` as what it shows) and fades it in over the shown one, with the photographer's credit `by` ({by, url}) for a built-in photo or a link to Pexels when the photographer is unknown.
fn show(value: &str, css: &str, by: Option<&Value>) {
    let front = FRONT.with(|f| *f.borrow());
    let back = if front == "wA" { "wB" } else { "wA" };
    if let Some(b) = by_id(back) {
        let st = b.style();
        let _ = st.set_property("background-image", value);
        let _ = b.set_attribute("data-css", css);
        let _ = st.set_property("opacity", "1");
    }
    if let Some(f) = by_id(front) {
        let _ = f.style().set_property("opacity", "0");
    }
    FRONT.with(|f| *f.borrow_mut() = back);
    let Some(credit) = by_id("credit") else { return };
    credit.replace_children_with_node_0();
    if let Some(by) = by {
        let link = el("a").a("href", s(by, "url")).a("target", "_blank").a("rel", "noopener").c("Pexels");
        let who = s(by, "by");
        let parts: Vec<crate::dom::Kid> = if who == "Pexels" { vec![t("bg.credit_site").into(), link.into()] } else { vec![tf("bg.credit", &[("by", &who)]).into(), " · ".into(), link.into()] };
        crate::dom::add(&credit, parts.into());
    }
}

/// Shows a board's background full screen, crossfading over 600 ms: an image once it has loaded (with its credit, see `show`), its gradient alone when the image cannot load, a gradient at once. Asking for the background already shown does nothing.
pub async fn apply_background(bg: &Value, board: &str) {
    let css = background_css(bg, board, None);
    let front = FRONT.with(|f| *f.borrow());
    if by_id(front).and_then(|f| f.get_attribute("data-css")).as_deref() == Some(css.as_str()) {
        return;
    }
    let url = css.strip_prefix("url(\"").and_then(|r| r.split('"').next()).map(String::from);
    let Some(url) = url else { return show(&css, &css, None) };
    let photo = url.strip_prefix("/backgrounds/").and_then(|r| r.strip_suffix(".jpg")).filter(|p| p.starts_with('p') && p.len() > 1 && p[1..].chars().all(|c| c.is_ascii_digit())).map(String::from);
    let info = match photo {
        Some(p) => load_builtins().await.into_iter().find(|x| s(x, "id") == p),
        None => None,
    };
    let Ok(img) = HtmlImageElement::new() else { return };
    let (c1, c2) = (css.clone(), css.clone());
    let ok = Closure::once_into_js(move || show(&c1, &c1, info.as_ref()));
    let fail = Closure::once_into_js(move || {
        let rest = c2.split_once("), ").map(|(_, r)| r.to_string()).unwrap_or_else(|| c2.clone());
        show(&rest, &c2, None)
    });
    img.set_onload(Some(ok.unchecked_ref()));
    img.set_onerror(Some(fail.unchecked_ref()));
    img.set_src(&url);
}

/// Opens, or closes when it is open, the background picker of a board (or of the home, when `board` is `HOME`: the choice is kept in this browser and there is no upload) as a popover under `anchor` (see `menu::popover`, so it closes on a click outside, on Esc and on a route change): built-in photos, gradients and "+ Upload"; a choice writes a `background` op (or uploads the image) and calls `done`.
pub async fn toggle_picker(anchor: web_sys::Element, board: String, current: Value, done: Rc<dyn Fn()>) {
    let Some((panel, _)) = crate::menu::popover(&anchor, "picker", &t("bg.title")) else { return };
    let _ = panel.class_list().add_1("picker");
    let pick = {
        let (board, done) = (board.clone(), done.clone());
        Rc::new(move |value: Value| {
            if board == HOME {
                crate::dom::local_set(HOME_BG, &value.to_string());
                return done();
            }
            let (board, done) = (board.clone(), done.clone());
            crate::dom::spawn(async move {
                match ops(&board, vec![json!({"op": "background", "value": value})]).await {
                    Ok(_) => done(),
                    Err(e) => toast(&tf("toast.fail", &[("err", &e.msg())])),
                }
            });
        })
    };
    let file: HtmlInputElement = el("input").a("type", "file").a("accept", ANY_IMAGE).flag("hidden", true).e().unchecked_into();
    let (f2, b2, d2) = (file.clone(), board.clone(), done.clone());
    crate::dom::listen(&file, "change", false, move |_| {
        let Some(f) = f2.files().and_then(|l| l.get(0)) else { return };
        let (b, d) = (b2.clone(), d2.clone());
        crate::dom::spawn(async move {
            match upload_background(&b, &f).await {
                Ok(_) => d(),
                Err(e) => toast(&tf("toast.fail", &[("err", &e.msg())])),
            }
        });
    });
    let on = |kind: &str, id: &str| s(&current, "kind") == kind && s(&current, "id") == id;
    let photos: Vec<El> = load_builtins()
        .await
        .iter()
        .map(|b| {
            let id = s(b, "id");
            let p = pick.clone();
            let v = json!({"kind": "builtin", "id": id});
            el("button").a("aria-label", tf("bg.photo_by", &[("by", &s(b, "by"))])).cls(if on("builtin", &id) { "on" } else { "" })
                .style(format!("background-image:{}", background_css(&v, &board, Some(600))))
                .on("click", move |_| p(v.clone()))
        })
        .collect();
    let grads: Vec<El> = GRADIENTS
        .iter()
        .map(|(id, css)| {
            let p = pick.clone();
            let v = json!({"kind": "gradient", "id": id});
            el("button").a("aria-label", tf("bg.gradient", &[("name", id)])).cls(if on("gradient", id) { "on" } else { "" }).style(format!("background-image:{css}")).on("click", move |_| p(v.clone()))
        })
        .collect();
    let f3 = file.clone();
    let sub = if photos.is_empty() { t("bg.sub_plain") } else { t("bg.sub") };
    panel.replace_children_with_node_0();
    let content = vec![
        el("h4").c(t("bg.title")),
        el("p").c(sub),
        el("div.pg").c(photos).c(grads).c((board != HOME).then(|| el("button.up").on("click", move |_| f3.click()).c(t("bg.upload")))).c(web_sys::Element::from(file)),
    ];
    crate::dom::add(&panel, content.into());
    let _ = panel.class_list().add_1("on");
    if let Some(b) = q(&panel, "button") {
        focus(&b);
    }
}

/// Closes the background picker popover when it is open.
pub fn close_picker() {
    crate::menu::close_id("picker");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backgrounds_layer_the_image_over_the_gradient() {
        assert_eq!(background_css(&json!({"kind": "gradient", "id": "sea"}), "x", None), GRADIENTS[1].1);
        assert_eq!(background_css(&json!({"kind": "gradient", "id": "mata"}), "x", None), CERNE_GRADIENTS[3].1);
        assert_eq!(background_css(&json!({"kind": "color", "id": "#1f6f5c"}), "x", None), "linear-gradient(#1f6f5c,#1f6f5c)");
        assert_eq!(background_css(&json!({"kind": "color", "id": "red;x"}), "x", None), gradient_of(&Value::Null, "x"));
        assert!(background_css(&json!({"kind": "builtin", "id": "lago"}), "x", Some(600)).starts_with("url(\"/backgrounds/lago.webp\")"));
        let b = background_css(&json!({"kind": "builtin", "id": "p1"}), "x", Some(600));
        assert!(b.starts_with("url(\"/backgrounds/p1-sm.jpg\"), linear-gradient"), "{b}");
        assert_eq!(background_css(&Value::Null, "x", None), GRADIENTS[code_sum("x") % 4].1);
    }
}
