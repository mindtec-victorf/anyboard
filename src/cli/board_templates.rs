use crate::cli::apply::{self, OpSet};
use crate::error::{BoardError, Result};
use crate::model::text::{pretty, quoted};
use crate::special::AnyBoard;
use crate::store::board::Board;
use crate::store::db::{atomic_write, sql_err, Db};
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Map, Value};

const KEY: &str = "board_templates";
const DIR: &str = "_board_templates";
const KEEP: [&str; 3] = ["columns", "lanes", "tag_colors"];
const BG_EXTS: [&str; 6] = ["png", "jpg", "jpeg", "webp", "gif", "avif"];

/// Returns the board templates saved on this machine (the `board_templates` entry of the home's `meta` table, never synced), in the order they were saved: {name, board, keep: none|titles|full, columns: [{key, title, status?, color?}], cards: [{title, column, md?, card?, files?}], meta: {columns, lanes?, tag_colors?, background?}, card_md, bg_file?}.
pub fn list(db: &Db) -> Result<Vec<Value>> {
    let raw: Option<String> = db.conn.query_row("SELECT value FROM meta WHERE key = ?1", [KEY], |r| r.get(0)).optional().map_err(sql_err)?;
    Ok(raw.and_then(|r| serde_json::from_str::<Vec<Value>>(&r).ok()).unwrap_or_default())
}

/// Returns the file name a template named `name` keeps its uploaded background under: the first 12 hex digits of the sha1 of the name, `_bg.` and `ext` (one of the image extensions), so nothing taken from the board or the name reaches the path.
fn bg_name(name: &str, ext: &str) -> String {
    use sha1::{Digest, Sha1};
    let h: String = Sha1::digest(name.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    format!("{}_bg.{ext}", &h[..12])
}

/// Returns the extension of `file` when it is a background file name a template may name: one plain path component (not empty, no `/`, `\` or `..`) ending in an image extension (png, jpg, jpeg, webp, gif, avif); None otherwise.
fn bg_ext(file: &str) -> Option<&str> {
    if file.is_empty() || file.contains(['/', '\\']) || file.contains("..") {
        return None;
    }
    file.rsplit_once('.').map(|(_, e)| e).filter(|e| BG_EXTS.contains(e))
}

/// Saves board `b` as the personal board template `name` (trimmed, at most 80 characters) on this machine, replacing a template of that name (behind AnyBoard Cloud, refused when that one came from a board the writer cannot open): its columns in order (name, color, status and so the glyph, automation) and tag colors always; per `keep` no card (`none`), every card that is not archived and sits in a column that is not archived with its title and column (`titles`, the cards then get the board's default text, which the template keeps), or also its text and the names of its attachments (`full`, copied again from the card when the template is used); with `background` the board background, an uploaded one copied under `<home>/_board_templates/`, or, when the board has none, the built-in photo `auto` (the one the page shows for it), when given. Returns the template. Fails with `template needs a name`, `template name is too long (80 characters at most)`, `cards must be none, titles or full` or the read-only error.
pub fn save(db: &mut Db, b: &AnyBoard, name: &str, keep: &str, background: bool, auto: Option<&str>) -> Result<Value> {
    let tb = b.writable()?.clone();
    let name = name.trim();
    if name.is_empty() {
        return Err(BoardError::Usage("template needs a name".into()));
    }
    if name.chars().count() > 80 {
        return Err(BoardError::Usage("template name is too long (80 characters at most)".into()));
    }
    let held = list(db)?.into_iter().find(|t| t.get("name").and_then(Value::as_str) == Some(name));
    if let (Some(only), Some(held)) = (&db.only, held) {
        if !held.get("board").and_then(Value::as_str).is_some_and(|b| only.iter().any(|o| o == b)) {
            return Err(BoardError::Usage(format!("there is already a template named {}: use another name", quoted(name))));
        }
    }
    if !["none", "titles", "full"].contains(&keep) {
        return Err(BoardError::Usage("cards must be none, titles or full".into()));
    }
    let lanes: Vec<_> = tb.lanes().into_iter().filter(|l| !l.archived).collect();
    let all = if keep == "none" { Vec::new() } else { tb.all_cards(&db.conn, false)? };
    let mut cards = Vec::new();
    let mut columns = Vec::new();
    for l in &lanes {
        let title = l.title.clone().or_else(|| tb.meta.get("columns").and_then(|c| c.get(&l.key)).and_then(Value::as_str).map(str::to_string)).unwrap_or_else(|| l.key.clone());
        let mut col = json!({"key": l.key, "title": title});
        if let Some(s) = &l.status {
            col["status"] = json!(s);
        }
        if let Some(c) = &l.color {
            col["color"] = json!(c);
        }
        columns.push(col);
        let mut cs: Vec<(f64, &Map<String, Value>)> = all
            .iter()
            .enumerate()
            .filter(|(_, c)| c.get("column").and_then(Value::as_str) == Some(l.key.as_str()) && c.get("archived").is_none())
            .map(|(i, c)| (c.get("rank").and_then(Value::as_f64).unwrap_or(1e6 + i as f64), c))
            .collect();
        cs.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, c) in cs {
            let id = c.get("id").and_then(Value::as_str).unwrap_or_default();
            let mut card = json!({"title": c.get("title").cloned().unwrap_or(json!("")), "column": l.key});
            if keep == "full" {
                card["md"] = json!(tb.read_card(&db.conn, id)?.1);
                let files: Vec<Value> = tb.files(&db.conn, id)?.iter().filter_map(|f| f.get("name").cloned()).collect();
                if !files.is_empty() {
                    card["card"] = json!(id);
                    card["files"] = Value::Array(files);
                }
            }
            cards.push(card);
        }
    }
    let mut meta = Map::new();
    for k in KEEP {
        if let Some(v) = tb.meta.get(k) {
            meta.insert(k.into(), v.clone());
        }
    }
    let card_md = std::fs::read_to_string(tb.dir.join("card.md.tmpl")).unwrap_or_default();
    let mut t = json!({"name": name, "board": tb.id, "keep": keep, "columns": columns, "cards": cards, "card_md": card_md});
    if let Some(bg) = tb.meta.get("background").filter(|_| background) {
        if bg.get("kind").and_then(Value::as_str) == Some("upload") {
            if let Some(ext) = BG_EXTS.iter().find(|e| tb.dir.join(format!("_bg.{e}")).is_file()) {
                let file = bg_name(name, ext);
                std::fs::create_dir_all(db.home.join(DIR))?;
                std::fs::copy(tb.dir.join(format!("_bg.{ext}")), db.home.join(DIR).join(&file))?;
                t["bg_file"] = json!(file);
                meta.insert("background".into(), bg.clone());
            }
        } else {
            meta.insert("background".into(), bg.clone());
        }
    }
    if let Some(id) = auto.filter(|id| background && tb.meta.get("background").is_none_or(Value::is_null) && crate::model::ids::is_id(id)) {
        meta.insert("background".into(), json!({"kind": "builtin", "id": id}));
    }
    t["meta"] = Value::Object(meta);
    let mut kept: Vec<Value> = list(db)?.into_iter().filter(|x| x.get("name").and_then(Value::as_str) != Some(name)).collect();
    kept.push(t.clone());
    let text = Value::Array(kept).to_string();
    db.write(|ctx| {
        ctx.tx.execute("INSERT OR REPLACE INTO meta (key, value) VALUES (?1, ?2)", params![KEY, text]).map_err(sql_err)?;
        Ok(())
    })?;
    Ok(t)
}

/// Creates board `id` titled `title` from the board template `name` saved on this machine: the new board (see `Board::init`) takes the template's columns, tag colors, default card text and, when kept, background, then gets one new card per template card (ids 1, 2… in the template's order, each in its column), with its text and attachments when the template kept them (an attachment its card no longer has is left out). Returns the board. Fails with `no board template <name>` before creating anything, or like `Board::init` and `import`.
pub fn create(db: &mut Db, id: &str, title: &str, name: &str, by: &str) -> Result<Board> {
    let t = list(db)?.into_iter().find(|t| t.get("name").and_then(Value::as_str) == Some(name)).ok_or_else(|| BoardError::Usage(format!("no board template {}", quoted(name))))?;
    let home = db.home.clone();
    let tb = Board::init(db, id, title, &[], None, &home)?;
    let mut meta = tb.meta.clone();
    for (k, v) in t.get("meta").and_then(Value::as_object).into_iter().flatten() {
        meta.insert(k.clone(), v.clone());
    }
    if let Some(f) = t.get("bg_file").and_then(Value::as_str) {
        let copied = bg_ext(f).is_some_and(|ext| std::fs::copy(home.join(DIR).join(f), tb.dir.join(format!("_bg.{ext}"))).is_ok());
        if !copied {
            meta.remove("background");
        }
    }
    if let Some(md) = t.get("card_md").and_then(Value::as_str).filter(|m| !m.is_empty()) {
        atomic_write(&tb.dir.join("card.md.tmpl"), md.as_bytes())?;
    }
    let text = pretty(&Value::Object(meta)) + "\n";
    db.write(|ctx| {
        ctx.tx.execute("UPDATE boards SET meta_json = ?1 WHERE id = ?2", params![text, id]).map_err(sql_err)?;
        Ok(())
    })?;
    let mut ops = Vec::new();
    let mut copies = Vec::new();
    for (i, c) in t.get("cards").and_then(Value::as_array).into_iter().flatten().enumerate() {
        let cid = (i + 1).to_string();
        ops.push(json!({"op": "add", "card": cid, "title": c.get("title").cloned().unwrap_or(Value::Null), "fields": {"status": c.get("column").cloned().unwrap_or(json!("todo"))}, "md": c.get("md").cloned().unwrap_or(Value::Null)}));
        if let (Some(src), Some(files)) = (c.get("card").and_then(Value::as_str), c.get("files").and_then(Value::as_array)) {
            copies.extend(files.iter().filter_map(Value::as_str).map(|f| (cid.clone(), src.to_string(), f.to_string())));
        }
    }
    let b = crate::store::home::open_any(db, id)?;
    if !ops.is_empty() {
        let planned = apply::plan(db, &b, &ops, OpSet::Apply07)?;
        apply::run(db, &b, planned, Some("template"), by)?;
    }
    if let Some(src) = t.get("board").and_then(Value::as_str).and_then(|s| Board::open(&db.conn, &home, s).ok()) {
        let nb = b.writable()?.clone();
        for (cid, from_card, name) in copies {
            let Ok(path) = src.file_path(&db.conn, &from_card, &name) else { continue };
            let Ok(mut f) = std::fs::File::open(&path) else { continue };
            let len = f.metadata().map(|m| m.len()).unwrap_or(0);
            nb.attach_stream(db, &cid, &name, &mut f, len, by, Some("template"))?;
        }
    }
    Board::open(&db.conn, &home, id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn background_file_names_stay_inside_the_templates_folder() {
        for bad in ["../../etc", "../x.png", "a/b.png", "a\\b.png", "", "x.exe", ".."] {
            assert_eq!(bg_ext(bad), None, "{bad}");
        }
        assert_eq!(bg_ext("0a1b2c3d4e5f_bg.jpg"), Some("jpg"));
        let n = bg_name("../x", "png");
        assert!(bg_ext(&n) == Some("png") && n.len() == 19, "{n}");
    }
}
