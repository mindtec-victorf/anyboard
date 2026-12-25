use crate::error::Result;
use crate::store::board::{raw_stamp, stamp_of, Board, OUTSIDE};
use crate::store::db::{sql_err, Db};
use rusqlite::params;
use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, SystemTime};

/// How long the pump and a command run in an agent session leave an edit alone before they record it as made outside: the hook of the tool call that made it (see `track::on_event`), which knows the session, comes right after.
pub const SETTLE: Duration = Duration::from_secs(5);

/// A card whose text file is no longer the one devboard last read or wrote, and when the file changed (nanoseconds since the epoch).
pub struct Edited {
    pub board: String,
    pub card: String,
    pub at: i64,
}

impl Edited {
    /// Returns whether the file changed `age` ago or before; always true for an `age` of zero, whatever the clock of the file says.
    pub fn older(&self, age: Duration) -> bool {
        let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as i64);
        age.is_zero() || now - self.at >= age.as_nanos() as i64
    }
}

/// Returns the stamp (see `stamp_of`) of every file of folder `dir` by name, empty when it cannot be read.
fn listing(dir: &Path) -> HashMap<String, (i64, i64)> {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    entries.filter_map(|e| Some((e.file_name().into_string().ok()?, stamp_of(&e.metadata().ok()?)?))).collect()
}

/// Returns the cards of board `only`, or of every board, whose text file has another time or size than the text devboard last knew, or whose text it does not know yet. Reads folders and the database, never a text.
pub fn edited(db: &Db, only: Option<&str>) -> Result<Vec<Edited>> {
    let mut st = db
        .conn
        .prepare("SELECT c.board, c.id, m.mtime_ns, m.size FROM cards c LEFT JOIN md_cache m ON m.board = c.board AND m.card = c.id WHERE ?1 IS NULL OR c.board = ?1")
        .map_err(sql_err)?;
    let rows = st.query_map(params![only], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<i64>>(2)?, r.get::<_, Option<i64>>(3)?))).map_err(sql_err)?;
    let mut folders: HashMap<String, HashMap<String, (i64, i64)>> = HashMap::new();
    let mut out = Vec::new();
    for row in rows {
        let (board, card, mtime, size) = row.map_err(sql_err)?;
        let known = mtime.zip(size);
        let dir = db.home.join(&board).join("cards");
        let name = format!("{card}.md");
        let listed = folders.entry(board.clone()).or_insert_with(|| listing(&dir)).get(&name).copied();
        if listed.is_none() || listed == known {
            continue;
        }
        if let Some(at) = raw_stamp(&dir.join(&name)).filter(|s| Some(*s) != known) {
            out.push(Edited { board, card, at: at.0 });
        }
    }
    Ok(out)
}

/// Records the edits the card texts of data root `home` got without devboard at least `age` ago, each as a `text` event by `OUTSIDE` with no session (see `Board::record_edit`), and returns how many. A text devboard did not know yet only becomes known. The database is opened for writing only when a file changed; without a database it does nothing.
pub fn record(home: &Path, age: Duration) -> Result<usize> {
    let Some(db) = Db::open_quick(home)? else { return Ok(0) };
    let found: Vec<Edited> = edited(&db, None)?.into_iter().filter(|e| e.older(age)).collect();
    drop(db);
    if found.is_empty() {
        return Ok(0);
    }
    record_all(&mut Db::open_rw(home)?, &found)
}

/// Records the edits of board `bid` like `record`, however recent.
pub fn record_board(db: &mut Db, bid: &str) -> Result<usize> {
    let found = edited(db, Some(bid))?;
    record_all(db, &found)
}

/// Records the edits `found` and returns how many were edits, not a first look at a text.
fn record_all(db: &mut Db, found: &[Edited]) -> Result<usize> {
    let mut n = 0;
    for e in found {
        n += usize::from(Board::open(&db.conn, &db.home, &e.board)?.record_edit(db, &e.card, OUTSIDE, None)?);
    }
    Ok(n)
}
