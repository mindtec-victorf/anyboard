use crate::error::Result;
use crate::store::db::sql_err;
use rusqlite::{params, Connection, OptionalExtension};
use sha1::{Digest, Sha1};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const MISSING: &str = "new";
static NEXT: AtomicU64 = AtomicU64::new(0);

/// Returns the folder of data root `home` that keeps the previous card texts of the transaction being written: `<home>/_undo`.
fn folder(home: &Path) -> PathBuf {
    home.join("_undo")
}

/// Returns the first 16 hex digits of the SHA-1 of `bytes`.
fn sum(bytes: &[u8]) -> String {
    Sha1::digest(bytes).iter().take(8).map(|b| format!("{b:02x}")).collect()
}

/// Returns a name for one transaction, unlike that of any other of this computer.
pub fn token() -> String {
    let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    format!("{at:x}-{:x}-{:x}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed))
}

/// Keeps the text file `path` (`<home>/<board>/cards/<card>.md`) as it is before transaction `token` replaces it by `text`, as `_undo/<token>!<number>!<board>!<card>.md!<sum of text>[!new]`: a second name of the same file, or a copy where the disk has none, and an empty file with `new` for a text that does not exist yet. Returns that file; None when `path` is not a card text.
pub fn keep(home: &Path, token: &str, path: &Path, text: &[u8]) -> Result<Option<PathBuf>> {
    let Ok(rel) = path.strip_prefix(home) else { return Ok(None) };
    let parts: Vec<String> = rel.iter().map(|p| p.to_string_lossy().into_owned()).collect();
    let [board, cards, card] = parts.as_slice() else { return Ok(None) };
    if cards != "cards" {
        return Ok(None);
    }
    let dir = folder(home);
    std::fs::create_dir_all(&dir)?;
    let name = format!("{token}!{:012}!{board}!{card}!{}", NEXT.fetch_add(1, Ordering::Relaxed), sum(text));
    let to = dir.join(&name);
    if !path.exists() {
        let to = dir.join(format!("{name}!{MISSING}"));
        std::fs::write(&to, "")?;
        return Ok(Some(to));
    }
    if std::fs::hard_link(path, &to).is_err() {
        std::fs::copy(path, &to)?;
    }
    Ok(Some(to))
}

/// Records in the open transaction `token` that its texts stand once it commits, and forgets the earlier ones when `settle` found nothing left of them (`clean`).
pub fn stand(conn: &Connection, token: &str, clean: bool) -> Result<()> {
    if clean {
        conn.execute("DELETE FROM meta WHERE key >= 'undo.' AND key < 'undo/'", []).map_err(sql_err)?;
    }
    conn.execute("INSERT OR REPLACE INTO meta (key, value) VALUES (?1, '1')", [format!("undo.{token}")]).map(|_| ()).map_err(sql_err)
}

/// Finishes, at the start of a transaction, what a program that stopped in the middle of another left in `_undo`: the texts of one that did commit (see `stand`) are forgotten, and each text of one that did not goes back to what it was, the last one first, unless the file has changed again since. Returns whether nothing is left there.
pub fn settle(conn: &Connection, home: &Path) -> Result<bool> {
    let Ok(list) = std::fs::read_dir(folder(home)) else { return Ok(true) };
    let mut names: Vec<String> = list.flatten().filter_map(|e| e.file_name().into_string().ok()).collect();
    names.sort_by(|a, b| b.cmp(a));
    let mut clean = true;
    for name in names {
        let kept = folder(home).join(&name);
        let parts: Vec<&str> = name.split('!').collect();
        if let [token, _, board, card, sum_of, rest @ ..] = parts.as_slice() {
            let stands = conn.query_row("SELECT 1 FROM meta WHERE key = ?1", params![format!("undo.{token}")], |_| Ok(())).optional().map_err(sql_err)?.is_some();
            let path = home.join(board).join("cards").join(card);
            if !stands && std::fs::read(&path).is_ok_and(|now| sum(&now) == *sum_of) {
                let back = if rest.first() == Some(&MISSING) { std::fs::remove_file(&path) } else { std::fs::rename(&kept, &path) };
                if back.is_err() {
                    clean = false;
                    continue;
                }
            }
        }
        clean &= std::fs::remove_file(&kept).is_ok() || !kept.exists();
    }
    Ok(clean)
}
