use crate::error::{BoardError, Result};
use crate::store::admin::set_archived;
use crate::store::board::Board;
use crate::store::db::{sql_err, Db};
use crate::store::home::{archived, list_boards};
use crate::store::read::state_of;
use serde_json::{json, Map, Value};
use std::path::Path;

pub const BOARD: &str = "inbox";
const TITLE: usize = 160;

/// Returns the title of the inbox board: Portuguese when `DEVBOARD_LANG` starts with `pt`, else English.
fn title() -> &'static str {
    if std::env::var("DEVBOARD_LANG").is_ok_and(|l| l.to_lowercase().starts_with("pt")) { "Caixa de entrada" } else { "Inbox" }
}

/// Keeps `text` for the user as a card of the inbox board, creating the board when missing and bringing it back when archived, and returns the card's id and view. The card is for the user, signed by `by`, with the first line of `text` as the title, cut to `TITLE` characters, and the rest of `text` and `note` as its text. An open card with the same title is returned as it is, so saying it twice keeps one. Fails when `text` is blank.
pub fn keep(db: &mut Db, text: &str, note: Option<&str>, by: &str, cwd: &Path) -> Result<(String, Map<String, Value>)> {
    let text = text.trim();
    let first = text.lines().next().unwrap_or("").trim();
    if first.is_empty() {
        return Err(BoardError::Usage("say what it is: devboard todo \"<what it is>\"".into()));
    }
    let short = crate::cli::context::clip(first, TITLE);
    let board = if list_boards(Some(db))?.iter().any(|(b, _)| b == BOARD) { Board::open(&db.conn, &db.home, BOARD)? } else { Board::init(db, BOARD, title(), &[], None, cwd)? };
    if archived(Some(db))?.contains(BOARD) {
        set_archived(db, BOARD, false, by)?;
    }
    let ids: Vec<String> = {
        let mut st = db.conn.prepare("SELECT id FROM cards WHERE board = ?1").map_err(sql_err)?;
        let rows = st.query_map([BOARD], |r| r.get(0)).map_err(sql_err)?;
        rows.flatten().collect()
    };
    for id in &ids {
        let view = board.view(&db.conn, id)?;
        if view.get("title").and_then(Value::as_str) == Some(short.as_str()) && state_of(&view) != Some("done") && !crate::model::text::truthy(view.get("archived")) {
            return Ok((id.clone(), view));
        }
    }
    let id = (ids.iter().filter_map(|i| i.parse::<u64>().ok()).max().unwrap_or(0) + 1).to_string();
    let whole = if short == first { text[first.len()..].trim() } else { text };
    let body = [whole, note.unwrap_or("").trim()].into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join("\n\n");
    let fields = json!({"assignee": "user"}).as_object().cloned().unwrap_or_default();
    let view = board.add(db, &id, &short, fields, Some(format!("# {short}\n\n{body}\n")), by, None)?;
    Ok((id, view))
}
