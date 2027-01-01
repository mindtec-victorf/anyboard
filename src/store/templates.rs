use crate::error::{BoardError, Result};
use crate::model::text::quoted;
use serde_json::{Map, Value};

const BOARDS: [(&str, &str); 2] = [
    ("etapas", include_str!("../../skills/devboard/templates/boards/etapas.json")),
    ("stages", include_str!("../../skills/devboard/templates/boards/stages.json")),
];
const CARDS: [(&str, &str); 2] = [
    ("etapa.md", include_str!("../../skills/devboard/templates/cards/etapa.md")),
    ("stage.md", include_str!("../../skills/devboard/templates/cards/stage.md")),
];

/// Returns the default board template: `DEVBOARD_TEMPLATE` when set and non-empty, else `etapas` when `DEVBOARD_LANG` starts with `pt` (any case), else `stages`.
pub fn default_template() -> String {
    if let Some(t) = std::env::var("DEVBOARD_TEMPLATE").ok().filter(|t| !t.is_empty()) {
        return t;
    }
    let lang = std::env::var("DEVBOARD_LANG").unwrap_or_default().to_lowercase();
    if lang.starts_with("pt") { "etapas".into() } else { "stages".into() }
}

/// Returns the text a new card starts with, in each template.
pub fn card_texts() -> impl Iterator<Item = &'static str> {
    CARDS.iter().map(|(_, t)| *t)
}

/// Returns (columns, card text, its lines ending in `\n`) of a board template; fails with `unknown template <repr>; available: etapas, stages` for any other name.
pub fn board_template(name: &str) -> Result<(Map<String, Value>, String)> {
    let Some((_, text)) = BOARDS.iter().find(|(n, _)| *n == name) else {
        let names: Vec<&str> = BOARDS.iter().map(|(n, _)| *n).collect();
        return Err(BoardError::Usage(format!("unknown template {}; available: {}", quoted(name), names.join(", "))));
    };
    let spec: Value = serde_json::from_str(text).expect("template json");
    let columns = spec["columns"].as_object().cloned().unwrap_or_default();
    let md_name = spec["card_md"].as_str().unwrap_or("");
    let md = CARDS.iter().find(|(n, _)| *n == md_name).map(|(_, t)| t.replace("\r\n", "\n")).unwrap_or_default();
    Ok((columns, md))
}
