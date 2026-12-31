use crate::api;
use crate::dom::doc;
use serde_json::{Map, Value};
use std::cell::RefCell;
use std::fmt::Display;

thread_local! {
    static EN: RefCell<Map<String, Value>> = RefCell::new(Map::new());
    static CUR: RefCell<Map<String, Value>> = RefCell::new(Map::new());
}

/// Loads the English strings and the strings of `lang`; keys missing in `lang` fall back to English.
pub async fn load(lang: &str) {
    let en = api::get("/i18n/en.json").await.ok().and_then(|v| v.as_object().cloned()).unwrap_or_default();
    let cur = if lang == "en" { en.clone() } else { api::get(&format!("/i18n/{lang}.json")).await.ok().and_then(|v| v.as_object().cloned()).unwrap_or_default() };
    EN.with(|e| *e.borrow_mut() = en);
    CUR.with(|c| *c.borrow_mut() = cur);
    if let Some(root) = doc().document_element() {
        let _ = root.set_attribute("lang", lang);
    }
}

/// Returns whether the page has a text for `key`, in its language or in English.
pub fn known(key: &str) -> bool {
    CUR.with(|c| c.borrow().contains_key(key)) || EN.with(|e| e.borrow().contains_key(key))
}

/// Returns the text of `key` in the page language, else English, else the key itself.
pub fn t(key: &str) -> String {
    tf(key, &[])
}

/// Returns the text of `key` (see `t`) with each `{name}` placeholder filled from `vars`; placeholders without a value stay as they are.
pub fn tf(key: &str, vars: &[(&str, &dyn Display)]) -> String {
    let raw = CUR
        .with(|c| c.borrow().get(key).and_then(Value::as_str).map(String::from))
        .or_else(|| EN.with(|e| e.borrow().get(key).and_then(Value::as_str).map(String::from)))
        .unwrap_or_else(|| key.to_string());
    fill(&raw, vars)
}

/// Returns the text of `key` for `count` things: `<key>_one` for exactly one, else `key` with its `{n}`.
pub fn counted(key: &str, count: usize) -> String {
    if count == 1 { t(&format!("{key}_one")) } else { tf(key, &[("n", &count)]) }
}

/// Replaces each `{word}` in `s` whose word is a key of `vars` with its value.
fn fill(s: &str, vars: &[(&str, &dyn Display)]) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        let end = after.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'));
        match end {
            Some(j) if j > 0 && after[j..].starts_with('}') => {
                let name = &after[..j];
                match vars.iter().find(|(k, _)| *k == name) {
                    Some((_, v)) => out.push_str(&v.to_string()),
                    None => out.push_str(&rest[i..i + j + 2]),
                }
                rest = &after[j + 1..];
            }
            _ => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::fill;

    #[test]
    fn placeholders_fill_from_vars_and_keep_the_rest() {
        assert_eq!(fill("Moved to {col} {x} {}", &[("col", &"Done")]), "Moved to Done {x} {}");
        assert_eq!(fill("{n} of {n}", &[("n", &3)]), "3 of 3");
        assert_eq!(fill("a { b", &[]), "a { b");
    }
}
