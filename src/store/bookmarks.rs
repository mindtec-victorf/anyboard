use crate::error::{BoardError, Result};
use crate::model::ids::check_by;
use crate::model::text::{pretty, quoted};
use crate::store::board::{append_board_event, Board};
use crate::store::db::{sql_err, Db};
use serde_json::{json, Map, Value};

#[path = "../../page/src/sites.rs"]
mod sites;
pub use sites::{host, icon_for, ICONS};

const MAX_URL: usize = 2048;
const MAX_NAME: usize = 120;

/// Returns a board's links (`bookmarks` in its metadata: {url, name, icon, pinned} each, in the order they were added), leaving out any whose url is not http or https.
pub fn list(meta: &Map<String, Value>) -> Vec<Value> {
    let ok = |b: &&Value| b.get("url").and_then(Value::as_str).is_some_and(|u| check_url(u).is_ok());
    meta.get("bookmarks").and_then(Value::as_array).map(|a| a.iter().filter(ok).cloned().collect()).unwrap_or_default()
}

/// Returns `url` trimmed when it is an `http://` or `https://` address with a site, at most 2048 characters and without spaces or control characters; fails with `link must be an http:// or https:// address`.
pub fn check_url(url: &str) -> Result<String> {
    let u = url.trim();
    let scheme = u.split_once("://").map(|(s, _)| s.to_ascii_lowercase());
    let ok = matches!(scheme.as_deref(), Some("http" | "https")) && !host(u).is_empty() && u.len() <= MAX_URL && !u.chars().any(|c| c.is_whitespace() || c.is_control());
    if !ok {
        return Err(BoardError::Usage(format!("link {} must be an http:// or https:// address", quoted(u))));
    }
    Ok(u.to_string())
}

/// Checks a link's name (at most 120 characters once trimmed) and icon (one of `ICONS` when given); returns them, the blank name as None.
pub fn check(name: Option<&str>, icon: Option<&str>) -> Result<(Option<String>, Option<&'static str>)> {
    let name = name.map(str::trim).filter(|n| !n.is_empty());
    if name.is_some_and(|n| n.chars().count() > MAX_NAME) {
        return Err(BoardError::Usage(format!("link name is longer than {MAX_NAME} characters")));
    }
    let icon = match icon.map(str::trim).filter(|i| !i.is_empty()) {
        None => None,
        Some(i) => Some(*ICONS.iter().find(|k| **k == i).ok_or_else(|| BoardError::Usage(format!("icon {} is not one of {}", quoted(i), ICONS.join(", "))))?),
    };
    Ok((name.map(str::to_string), icon))
}

/// Writes a board's new link list in its metadata (removing the key when empty) and the board event `kind` with `payload`, in one transaction.
fn save(db: &mut Db, b: &Board, links: &[Value], kind: &str, payload: Value, by: &str) -> Result<Vec<Value>> {
    let mut meta = b.meta.clone();
    if links.is_empty() {
        meta.remove("bookmarks");
    } else {
        meta.insert("bookmarks".into(), json!(links));
    }
    let text = pretty(&Value::Object(meta)) + "\n";
    db.write(|ctx| {
        ctx.tx.execute("UPDATE boards SET meta_json = ?1 WHERE id = ?2", rusqlite::params![text, b.id]).map_err(sql_err)?;
        append_board_event(ctx, &b.id, kind, payload.as_object().cloned().unwrap_or_default(), by)?;
        Ok(())
    })?;
    Ok(links.to_vec())
}

/// Adds link `url` to board `bid`, or changes it when the board has it already: `name` (blank keeps the current name, else the site), `icon` (None keeps the current one, else the one the site suggests, see `icon_for`) and `pinned`, a favorite shown on top of the board (None keeps it, else false). Logs a `bookmark` board event with the link; fails on an address that is not http or https, a long name, an unknown icon or board, and a blank writer. Returns the board's links.
pub fn put(db: &mut Db, bid: &str, url: &str, name: Option<&str>, icon: Option<&str>, pinned: Option<bool>, by: &str) -> Result<Vec<Value>> {
    let by = check_by(by)?;
    let url = check_url(url)?;
    let (name, icon): (Option<String>, Option<&str>) = check(name, icon)?;
    let b = Board::open(&db.conn, &db.home, bid)?;
    let mut links = list(&b.meta);
    let old = links.iter().position(|l| l["url"] == url.as_str());
    let cur = old.map(|i| links[i].clone()).unwrap_or(Value::Null);
    let link = json!({
        "url": url,
        "name": name.or_else(|| cur["name"].as_str().map(str::to_string)).unwrap_or_else(|| host(&url)),
        "icon": icon.or_else(|| cur["icon"].as_str()).unwrap_or_else(|| icon_for(&url)),
        "pinned": pinned.or_else(|| cur["pinned"].as_bool()).unwrap_or(false),
    });
    match old {
        Some(i) => links[i] = link.clone(),
        None => links.push(link.clone()),
    }
    save(db, &b, &links, "bookmark", link, &by)
}

/// Removes link `url` from board `bid` and logs an `unbookmark` board event; fails with `link <repr> is not on board <repr>`. Returns the links left.
pub fn remove(db: &mut Db, bid: &str, url: &str, by: &str) -> Result<Vec<Value>> {
    let by = check_by(by)?;
    let b = Board::open(&db.conn, &db.home, bid)?;
    let url = url.trim();
    let mut links = list(&b.meta);
    let n = links.len();
    links.retain(|l| l["url"] != url);
    if links.len() == n {
        return Err(BoardError::NotFound(format!("link {} is not on board {}", quoted(url), quoted(bid))));
    }
    save(db, &b, &links, "unbookmark", json!({"url": url}), &by)
}
