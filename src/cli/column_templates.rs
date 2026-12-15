use crate::cli::apply::{self, OpSet};
use crate::error::{BoardError, Result};
use crate::model::lanes::{self, Change};
use crate::model::text::{pretty, quoted};
use crate::special::AnyBoard;
use crate::store::board::{append_board_event, Board};
use crate::store::db::{sql_err, Db};
use rusqlite::params;
use serde_json::{json, Map, Value};

const KEY: &str = "column_templates";

/// Returns the column templates a board keeps in its metadata.
fn kept(meta: &Map<String, Value>) -> Vec<Value> {
    meta.get(KEY).and_then(Value::as_array).cloned().unwrap_or_default()
}

/// Returns the column templates of every board `sees` keeps, ordered by board id then as saved: {board, name, status?, color?, content, cards: [{title, md?, card?, files?}]}. A template is saved on one board and offered on all of them.
pub fn list(db: &Db, sees: &dyn Fn(&str) -> bool) -> Result<Vec<Value>> {
    let mut st = db.conn.prepare("SELECT id, meta_json FROM boards ORDER BY id").map_err(sql_err)?;
    let rows: Vec<(String, String)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).map_err(sql_err)?.filter_map(|r| r.ok()).collect();
    let mut out = Vec::new();
    for (id, meta) in rows.into_iter().filter(|(id, _)| sees(id)) {
        let meta: Map<String, Value> = serde_json::from_str(&meta).unwrap_or_default();
        for mut t in kept(&meta) {
            t["board"] = json!(id);
            out.push(t);
        }
    }
    Ok(out)
}

/// Saves column `key` of board `b` as template `name` (trimmed, at most 80 characters), replacing a template of that name on the same board: the column's status and color, and its cards that are not archived in board order, each with its title, and with `content` also its text and the names of its attachments (copied again from the card when the template is used). Stores the list under `column_templates` in the board metadata and logs a `columns` board event {key, template}, so it syncs like any column change. Returns the template. Fails with `unknown column ...`, `template needs a name` or `template name is too long (80 characters at most)`.
pub fn save(db: &mut Db, b: &AnyBoard, key: &str, name: &str, content: bool, by: &str) -> Result<Value> {
    let tb = b.writable()?.clone();
    let lane = lanes::find(&tb.lanes(), key)?.clone();
    let name = name.trim();
    if name.is_empty() {
        return Err(BoardError::Usage("template needs a name".into()));
    }
    if name.chars().count() > 80 {
        return Err(BoardError::Usage("template name is too long (80 characters at most)".into()));
    }
    let all = tb.all_cards(&db.conn, false)?;
    let mut cs: Vec<(f64, &Map<String, Value>)> = all
        .iter()
        .enumerate()
        .filter(|(_, c)| c.get("column").and_then(Value::as_str) == Some(key) && c.get("archived").is_none())
        .map(|(i, c)| (c.get("rank").and_then(Value::as_f64).unwrap_or(1e6 + i as f64), c))
        .collect();
    cs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut cards = Vec::new();
    for (_, c) in cs {
        let id = c.get("id").and_then(Value::as_str).unwrap_or_default();
        let mut card = json!({"title": c.get("title").cloned().unwrap_or(json!(""))});
        if content {
            card["md"] = json!(tb.read_card(&db.conn, id)?.1);
            let files: Vec<Value> = tb.files(&db.conn, id)?.iter().filter_map(|f| f.get("name").cloned()).collect();
            if !files.is_empty() {
                card["card"] = json!(id);
                card["files"] = Value::Array(files);
            }
        }
        cards.push(card);
    }
    let mut t = json!({"name": name, "content": content, "cards": cards});
    if let Some(s) = &lane.status {
        t["status"] = json!(s);
    }
    if let Some(c) = &lane.color {
        t["color"] = json!(c);
    }
    let mut list: Vec<Value> = kept(&tb.meta).into_iter().filter(|x| x.get("name").and_then(Value::as_str) != Some(name)).collect();
    list.push(t.clone());
    let mut meta = tb.meta.clone();
    meta.insert(KEY.into(), Value::Array(list));
    let text = pretty(&Value::Object(meta)) + "\n";
    let by = crate::model::ids::check_by(by)?;
    db.write(|ctx| {
        ctx.tx.execute("UPDATE boards SET meta_json = ?1 WHERE id = ?2", params![text, tb.id]).map_err(sql_err)?;
        let mut payload = Map::new();
        payload.insert("key".into(), json!(key));
        payload.insert("template".into(), json!(name));
        append_board_event(ctx, &tb.id, "columns", payload, &by)?;
        Ok(())
    })?;
    Ok(t)
}

/// Returns template `name` saved on board `board`; fails with `no template <name> on board <board>`.
pub fn find(db: &Db, board: &str, name: &str) -> Result<Value> {
    let tb = Board::open(&db.conn, &db.home, board)?;
    kept(&tb.meta)
        .into_iter()
        .find(|t| t.get("name").and_then(Value::as_str) == Some(name))
        .ok_or_else(|| BoardError::Usage(format!("no template {} on board {}", quoted(name), quoted(board))))
}

/// Adds a column at the end of board `b` and returns (its key, cards created, attachments copied). With `from` (board, template name) the column takes the template's status and color and gets one new card per template card (next free numeric ids, in the template's order), with the card's text and its attachments when the template kept them (an attachment its card no longer has is left out); `title` names the column, else the template's name. Without `from` it is an empty free column named `title`. The key comes from the title (`-2`, `-3`… when taken). The column is written like any column (a `columns` event) and the cards like any new cards, so existing cards stay where they are. Fails with `new column needs a title` or like `find` and `import`.
pub fn add_column(db: &mut Db, b: &AnyBoard, title: Option<&str>, from: Option<(&str, &str)>, by: &str) -> Result<(String, usize, usize)> {
    let mut tb = b.writable()?.clone();
    let t = from.map(|(fb, name)| find(db, fb, name)).transpose()?.unwrap_or(Value::Null);
    let title = title.map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).or_else(|| t.get("name").and_then(Value::as_str).map(str::to_string));
    let title = title.ok_or_else(|| BoardError::Usage("new column needs a title".into()))?;
    let ls = tb.lanes();
    let stem: String = crate::cli::import::slug(&title).chars().take(36).collect::<String>().trim_matches('-').to_string();
    let key = (1..).map(|i| if i == 1 { stem.clone() } else { format!("{stem}-{i}") }).find(|k| !ls.iter().any(|l| &l.key == k)).unwrap_or(stem);
    let text = |k: &str| t.get(k).and_then(Value::as_str).map(str::to_string);
    let change = Change { title: Some(Some(title)), status: Some(text("status")), default: None, next: None, when: None, after: None, color: Some(text("color")), archived: None, remove: false };
    lanes::apply(ls, &key, change.clone(), 0)?;
    let mut next = tb.card_ids(&db.conn)?.iter().filter_map(|i| i.parse::<i64>().ok()).max().unwrap_or(0).max(0) + 1;
    let mut ops = Vec::new();
    let mut copies = Vec::new();
    for c in t.get("cards").and_then(Value::as_array).into_iter().flatten() {
        let id = next.to_string();
        next += 1;
        ops.push(json!({"op": "add", "card": id, "title": c.get("title").cloned().unwrap_or(Value::Null), "fields": {"status": key}, "md": c.get("md").cloned().unwrap_or(Value::Null)}));
        if let (Some(src), Some(files)) = (c.get("card").and_then(Value::as_str), c.get("files").and_then(Value::as_array)) {
            copies.extend(files.iter().filter_map(Value::as_str).map(|f| (id.clone(), src.to_string(), f.to_string())));
        }
    }
    let planned = apply::plan(db, b, &ops, OpSet::Apply07)?;
    tb.set_lane(db, &key, change, by)?;
    let b = crate::store::home::open_any(db, &b.id())?;
    apply::run(db, &b, planned, Some("template"), by)?;
    let mut copied = 0;
    if let Some((fb, _)) = from {
        let src = Board::open(&db.conn, &db.home, fb)?;
        let tb = b.writable()?.clone();
        for (cid, from_card, name) in copies {
            let Ok(path) = src.file_path(&db.conn, &from_card, &name) else { continue };
            let Ok(mut f) = std::fs::File::open(&path) else { continue };
            let len = f.metadata().map(|m| m.len()).unwrap_or(0);
            tb.attach_stream(db, &cid, &name, &mut f, len, by, Some("template"))?;
            copied += 1;
        }
    }
    Ok((key, ops.len(), copied))
}

/// Returns the board that keeps template `name` for a use on board `here`, among the boards `sees` keeps: `here` when it has one, else the only board that has it. Fails with `no template <name>; devboard templates lists them` or `template <name> is on boards <ids>; pass --from`, naming only boards `sees` keeps.
pub fn owner(db: &Db, here: &str, name: &str, sees: &dyn Fn(&str) -> bool) -> Result<String> {
    let on: Vec<String> = list(db, sees)?.iter().filter(|t| t["name"] == name).filter_map(|t| t["board"].as_str().map(str::to_string)).collect();
    if on.iter().any(|b| b == here) {
        return Ok(here.into());
    }
    match on.as_slice() {
        [one] => Ok(one.clone()),
        [] => Err(BoardError::Usage(format!("no template {}; devboard templates lists them", quoted(name)))),
        many => Err(BoardError::Usage(format!("template {} is on boards {}; pass --from", quoted(name), many.join(", ")))),
    }
}

/// Returns the text of `templates`: per template, its name with the board, card count and whether it keeps content, then its card titles.
pub fn text(list: &[Value]) -> String {
    if list.is_empty() {
        return "no column templates yet (devboard template <name> --save <column>)\n".into();
    }
    let mut out = String::new();
    for t in list {
        let cards = t["cards"].as_array().cloned().unwrap_or_default();
        let with = if t["content"] == true { ", with content" } else { "" };
        out.push_str(&format!("{}  (board {}, {} card(s){with})\n", t["name"].as_str().unwrap_or(""), t["board"].as_str().unwrap_or(""), cards.len()));
        let titles: Vec<&str> = cards.iter().filter_map(|c| c["title"].as_str()).collect();
        if !titles.is_empty() {
            out.push_str(&format!("  {}\n", titles.join(" · ")));
        }
    }
    out
}
