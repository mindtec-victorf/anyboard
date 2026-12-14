use crate::error::{BoardError, Result};
use crate::model::ids::check_by;
use crate::model::text::pretty;
use crate::store::board::{append_board_event, Board};
use crate::store::db::{sql_err, Db};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

pub const PALETTE: [&str; 6] = ["#e0a526", "#d9534f", "#7b61ff", "#2f9e8f", "#3aa55d", "#8a8f98"];

/// Returns the automatic color of tag `tag`: one of the board colors (`PALETTE`, those of columns and cards on the page) picked by the FNV-1a hash of its UTF-8 bytes, the same on every machine and on the page.
pub fn auto_color(tag: &str) -> &'static str {
    let h = tag.bytes().fold(0x811c_9dc5u32, |h, b| (h ^ b as u32).wrapping_mul(0x0100_0193));
    PALETTE[(h % PALETTE.len() as u32) as usize]
}

/// Returns the tag colors chosen on a board (`tag_colors` of its metadata), tag → `#rrggbb`.
pub fn chosen(meta: &Map<String, Value>) -> Map<String, Value> {
    meta.get("tag_colors").and_then(Value::as_object).cloned().unwrap_or_default()
}

/// Sets (or, with None, clears back to the automatic one) the color of tag `tag` on board `bid`: writes `tag_colors` in the board metadata and logs a `tag_color` board event {tag, color} in one transaction, so the sync carries it like any board change. Fails on an empty tag, a color that is not `#rrggbb`, an unknown board and a blank writer. Returns the new metadata.
pub fn set_color(db: &mut Db, bid: &str, tag: &str, color: Option<&str>, by: &str) -> Result<Map<String, Value>> {
    let by = check_by(by)?;
    let tag = tag.trim();
    if tag.is_empty() {
        return Err(BoardError::Usage("tag must be a non-empty text".into()));
    }
    let color = color.map(str::trim).filter(|c| !c.is_empty()).map(|c| crate::model::card::check_color("tag color", c)).transpose()?;
    let b = Board::open(&db.conn, &db.home, bid)?;
    let mut meta = b.meta.clone();
    let mut map = chosen(&meta);
    match &color {
        Some(c) => map.insert(tag.into(), json!(c)),
        None => map.remove(tag),
    };
    if map.is_empty() {
        meta.remove("tag_colors");
    } else {
        meta.insert("tag_colors".into(), Value::Object(map));
    }
    let text = pretty(&Value::Object(meta.clone())) + "\n";
    db.write(|ctx| {
        ctx.tx.execute("UPDATE boards SET meta_json = ?1 WHERE id = ?2", rusqlite::params![text, bid]).map_err(sql_err)?;
        let mut payload = Map::new();
        payload.insert("tag".into(), json!(tag));
        payload.insert("color".into(), color.map(Value::String).unwrap_or(Value::Null));
        append_board_event(ctx, bid, "tag_color", payload, &by)?;
        Ok(())
    })?;
    Ok(meta)
}

/// Returns the tags of a board in name order, each as {tag, color, chosen, cards}: the tags its cards carry (archived ones included) plus those with a chosen color, the color being the chosen one or the automatic one.
pub fn list(meta: &Map<String, Value>, cards: &[Map<String, Value>]) -> Vec<Value> {
    let picked = chosen(meta);
    let mut count: BTreeMap<String, usize> = picked.keys().map(|k| (k.clone(), 0)).collect();
    for t in cards.iter().flat_map(|c| c.get("tags").and_then(Value::as_array).into_iter().flatten()).filter_map(Value::as_str) {
        *count.entry(t.to_string()).or_default() += 1;
    }
    count
        .into_iter()
        .map(|(tag, n)| {
            let pick = picked.get(&tag).and_then(Value::as_str);
            json!({"tag": tag, "color": pick.unwrap_or_else(|| auto_color(&tag)), "chosen": pick.is_some(), "cards": n})
        })
        .collect()
}

/// Returns the tags text, one line per tag: name, color, `auto` when it is the automatic one, and how many cards carry it.
pub fn text(rows: &[Value]) -> String {
    rows.iter()
        .map(|r| {
            let auto = if r["chosen"] == true { "" } else { " auto" };
            format!("{} {}{auto} ({} cards)\n", r["tag"].as_str().unwrap_or(""), r["color"].as_str().unwrap_or(""), r["cards"])
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_color_is_stable_and_from_the_palette() {
        assert_eq!([auto_color("bug"), auto_color("ux"), auto_color("vídeo"), auto_color("frontend")], ["#d9534f", "#3aa55d", "#8a8f98", "#2f9e8f"]);
    }

    #[test]
    fn list_counts_cards_and_keeps_chosen_tags_without_cards() {
        let meta = json!({"tag_colors": {"ux": "#7b61ff", "solta": "#d9534f"}}).as_object().cloned().unwrap();
        let cards: Vec<Map<String, Value>> = vec![json!({"tags": ["ux", "bug"]}), json!({"tags": ["ux"]})].into_iter().filter_map(|c| c.as_object().cloned()).collect();
        let rows = list(&meta, &cards);
        assert_eq!(rows.iter().map(|r| r["tag"].as_str().unwrap()).collect::<Vec<_>>(), ["bug", "solta", "ux"]);
        assert_eq!((rows[2]["color"].as_str(), rows[2]["cards"].as_u64(), rows[2]["chosen"].as_bool()), (Some("#7b61ff"), Some(2), Some(true)));
        assert_eq!((rows[0]["chosen"].as_bool(), rows[0]["color"].as_str(), rows[1]["cards"].as_u64()), (Some(false), Some("#d9534f"), Some(0)));
    }
}
