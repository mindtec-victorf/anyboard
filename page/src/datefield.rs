use crate::dom::{doc, el, prop, target_value, El};
use wasm_bindgen::JsCast;

/// Returns the order of the day (`d`), month (`m`) and year (`y`) in a date written in language `lang`: year first for Japanese and Chinese, month first for English, day first for every other language.
fn order(lang: &str) -> [char; 3] {
    match lang.split('-').next().unwrap_or("") {
        "en" => ['m', 'd', 'y'],
        "ja" | "zh" => ['y', 'm', 'd'],
        _ => ['d', 'm', 'y'],
    }
}

/// Returns the pattern shown in an empty date field in language `lang`, such as `dd/mm/aaaa` in Portuguese and `mm/dd/yyyy` in English.
fn pattern(lang: &str) -> String {
    let year = if lang.starts_with("pt") { "aaaa" } else { "yyyy" };
    order(lang).iter().map(|f| match f { 'd' => "dd", 'm' => "mm", _ => year }).collect::<Vec<_>>().join("/")
}

/// Returns the language of the page (the `lang` of the document).
fn page_lang() -> String {
    doc().document_element().and_then(|e| e.get_attribute("lang")).unwrap_or_default()
}

/// Returns the text a person reads and types for the ISO date `iso` (`YYYY-MM-DD`) in language `lang` (`dd/mm/yyyy` in pt-BR, `mm/dd/yyyy` in en); empty when `iso` is empty or not a date.
pub fn shown(iso: &str, lang: &str) -> String {
    let p: Vec<&str> = iso.split('-').collect();
    let [y, m, d] = p[..] else { return String::new() };
    if y.len() != 4 || m.len() != 2 || d.len() != 2 {
        return String::new();
    }
    order(lang).iter().map(|f| match f { 'd' => d, 'm' => m, _ => y }).collect::<Vec<_>>().join("/")
}

/// Returns the ISO date (`YYYY-MM-DD`) of the text `text` typed in the order of language `lang` (parts split by `/`, `.` or `-`, the year with four digits); None when it is incomplete or not a real calendar day (month 1 to 12, day within the month, leap years counted).
pub fn parse(text: &str, lang: &str) -> Option<String> {
    let p: Vec<&str> = text.trim().split(['/', '.', '-']).collect();
    let o = order(lang);
    if p.len() != 3 || p.iter().zip(o).any(|(x, f)| x.len() != if f == 'y' { 4 } else { 2 } || !x.chars().all(|c| c.is_ascii_digit())) {
        return None;
    }
    let part = |c: char| o.iter().position(|f| *f == c).and_then(|i| p[i].parse::<u32>().ok()).unwrap_or(0);
    let (d, m, y) = (part('d'), part('m'), part('y'));
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let last = match m {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    ((1..=12).contains(&m) && (1..=last).contains(&d)).then(|| format!("{y:04}-{m:02}-{d:02}"))
}

/// Returns `raw` cut to its first eight digits and laid out in the order of language `lang` with `/` between the parts, a slash appearing only once a digit follows it (so Backspace can take it off).
fn mask(raw: &str, lang: &str) -> String {
    let digits: Vec<char> = raw.chars().filter(char::is_ascii_digit).take(8).collect();
    let mut out = String::new();
    let mut at = 0;
    for f in order(lang) {
        if at >= digits.len() {
            break;
        }
        if at > 0 {
            out.push('/');
        }
        let w = if f == 'y' { 4 } else { 2 };
        out.extend(&digits[at..(at + w).min(digits.len())]);
        at += w;
    }
    out
}

/// Returns the one date field of the page: a text input (class `df`, accessible name `label`) written in the order of the page language (`dd/mm/aaaa` in Portuguese, `mm/dd/yyyy` in English; the browser's own region no longer matters), filled from the ISO date `value` (empty for none). Typing keeps only digits and puts the slashes in by itself; read the date back with `page_iso` on the input's value, which is None until the date is complete and real.
pub fn date_field(value: &str, label: &str) -> El {
    let lang = page_lang();
    el("input.df")
        .a("type", "text")
        .a("inputmode", "numeric")
        .a("autocomplete", "off")
        .a("maxlength", "10")
        .a("placeholder", pattern(&lang))
        .a("aria-label", label)
        .a("value", shown(value, &lang))
        .on("input", |e| {
            if let Some(i) = e.target().and_then(|t| t.dyn_into::<web_sys::HtmlInputElement>().ok()) {
                let m = mask(&target_value(&e), &page_lang());
                if prop(&i, "value").as_string().as_deref() != Some(m.as_str()) {
                    i.set_value(&m);
                }
            }
        })
}

/// Returns the ISO date of the text `text` typed in a `date_field`, in the language of the page; None when it is incomplete or not a real day.
pub fn page_iso(text: &str) -> Option<String> {
    parse(text, &page_lang())
}

#[cfg(test)]
mod tests {
    use super::{mask, parse, shown};

    #[test]
    fn the_date_follows_the_language() {
        assert_eq!(shown("2026-12-16", "pt-BR"), "16/12/2026");
        assert_eq!(shown("2026-12-16", "en"), "12/16/2026");
        assert_eq!(shown("", "pt-BR"), "");
        assert_eq!(parse("16/12/2026", "pt-BR"), Some("2026-12-16".into()));
        assert_eq!(parse("31/02/2026", "pt-BR"), None);
    }

    #[test]
    fn typing_lays_out_the_slashes_and_leap_days_are_real() {
        assert_eq!(mask("16122026", "pt-BR"), "16/12/2026");
        assert_eq!(mask("1612", "pt-BR"), "16/12");
        assert_eq!(mask("16/", "pt-BR"), "16");
        assert_eq!(mask("12162026", "en"), "12/16/2026");
        assert_eq!(parse("29/02/2024", "pt-BR"), Some("2024-02-29".into()));
        assert_eq!(parse("29/02/2026", "pt-BR"), None);
        assert_eq!(parse("16/12/26", "pt-BR"), None);
    }
}
