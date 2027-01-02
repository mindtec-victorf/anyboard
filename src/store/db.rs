use crate::error::{BoardError, Result};
use crate::store::schema;
use crate::store::undo;
use rusqlite::{Connection, OpenFlags, TransactionBehavior};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// An open devboard database. `person` says the writes come from a person on the page rather than from an agent (CLI or MCP): a person's move into Final or Done with open checklist items passes and leaves a notice in `warnings` instead of failing. `only`, when set, names the boards a guest of AnyBoard Cloud may open: the automatic board (`user`) is then built from those boards alone.
pub struct Db {
    pub conn: Connection,
    pub home: PathBuf,
    pub shared: bool,
    pub person: bool,
    pub window: bool,
    pub warnings: Vec<String>,
    pub only: Option<Vec<String>>,
    batch: Option<Vec<Undo>>,
    token: String,
    clean: bool,
}

pub struct WriteCtx<'a> {
    pub tx: &'a Connection,
    pub person: bool,
    pub window: bool,
    pub warnings: Vec<String>,
    undo: Vec<Undo>,
    pub(crate) home: &'a Path,
    token: &'a str,
}

enum Undo {
    Text(PathBuf, Option<Vec<u8>>, Option<PathBuf>),
    Move(PathBuf, PathBuf),
}

/// Undoes changes to files, the last one first.
fn put_back(undo: Vec<Undo>) {
    for u in undo.into_iter().rev() {
        let (done, kept) = match u {
            Undo::Text(path, Some(bytes), kept) => (atomic_write(&path, &bytes), kept),
            Undo::Text(path, None, kept) => (std::fs::remove_file(&path).map_err(Into::into), kept),
            Undo::Move(now, was) => (std::fs::rename(now, was).map_err(Into::into), None),
        };
        if let Some(kept) = kept.filter(|_| done.is_ok()) {
            let _ = std::fs::remove_file(kept);
        }
    }
}

/// Removes what `undo` keeps on disk, once its transaction committed.
fn forget(undo: &[Undo]) {
    for u in undo {
        if let Undo::Text(_, _, Some(kept)) = u {
            let _ = std::fs::remove_file(kept);
        }
    }
}

/// Converts a SQLite error into `BoardError::Io` with its message; for a damaged database file, also what to do about it, and for one another program kept busy for longer than a connection waits, `board is busy` before it.
pub fn sql_err(e: rusqlite::Error) -> BoardError {
    match e.sqlite_error_code() {
        Some(rusqlite::ErrorCode::NotADatabase | rusqlite::ErrorCode::DatabaseCorrupt) => BoardError::Io(format!("the file devboard.db of the data folder is damaged ({e}); nothing was changed. Copy the whole data folder somewhere safe, then put back the devboard.db of a backup")),
        Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked) => BoardError::Io(format!("board is busy ({e})")),
        _ => BoardError::Io(e.to_string()),
    }
}

/// Returns the data root: `DEVBOARD_HOME` when set and non-empty (with `~` expanded), else `~/.devboard`.
pub fn home() -> PathBuf {
    match std::env::var("DEVBOARD_HOME").ok().filter(|h| !h.is_empty()) {
        Some(h) => crate::model::paths::expand_user(&h),
        None => crate::model::paths::home_dir().unwrap_or_default().join(".devboard"),
    }
}

/// Returns the database path inside a data root: `<home>/devboard.db`.
pub fn db_path(home: &Path) -> PathBuf {
    home.join("devboard.db")
}

const BUSY: Duration = Duration::from_secs(5);

/// Applies the connection settings every devboard connection uses: how long it waits for a busy database, foreign keys on, and WAL journaling.
fn configure(conn: &Connection, busy: Duration) -> Result<()> {
    conn.busy_timeout(busy).map_err(sql_err)?;
    conn.pragma_update(None, "foreign_keys", "ON").map_err(sql_err)?;
    Ok(())
}

/// Rebuilds table `meta` when it has two rows with the same key or its index does not list every row, which SQLite calls a malformed database and refuses to write; of repeated rows the last one written stays. Returns whether it rebuilt; `open_rw` goes on when it fails, and the first write that needs the table tells why. A healthy table is only read.
fn heal_meta(conn: &Connection) -> rusqlite::Result<bool> {
    let broken = |c: &Connection| c.query_row(
        "SELECT (SELECT COUNT(*) FROM meta NOT INDEXED) != (SELECT COUNT(*) FROM meta INDEXED BY sqlite_autoindex_meta_1) OR EXISTS (SELECT 1 FROM meta NOT INDEXED GROUP BY +key HAVING COUNT(*) > 1)",
        [],
        |r| r.get::<_, bool>(0),
    );
    if !broken(conn)? {
        return Ok(false);
    }
    let tx = rusqlite::Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    if broken(&tx)? {
        tx.execute_batch("CREATE TABLE meta_healed (key TEXT PRIMARY KEY, value TEXT); INSERT OR REPLACE INTO meta_healed SELECT key, value FROM meta NOT INDEXED ORDER BY rowid; DROP TABLE meta; ALTER TABLE meta_healed RENAME TO meta;")?;
    }
    tx.commit()?;
    Ok(true)
}

/// Adds the `session`, `host` and `list` columns to a `claims` table made before schema 4; does nothing when the table is missing or already has them.
fn add_claim_columns(conn: &Connection) -> Result<()> {
    let cols: Vec<String> = conn
        .prepare("SELECT name FROM pragma_table_info('claims')")
        .and_then(|mut st| st.query_map([], |r| r.get(0)).and_then(|rows| rows.collect()))
        .map_err(sql_err)?;
    if cols.is_empty() {
        return Ok(());
    }
    for c in ["session", "host", "list"] {
        if !cols.iter().any(|x| x == c) {
            conn.execute_batch(&format!("ALTER TABLE claims ADD COLUMN {c} TEXT")).map_err(sql_err)?;
        }
    }
    Ok(())
}

/// Returns the schema version of the database of `home` open on `conn`, 0 for a new one; fails when it is newer than `schema::VERSION`, since this program could write what the newer one no longer reads.
fn known(conn: &Connection, home: &Path) -> Result<i64> {
    let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).map_err(sql_err)?;
    if version > schema::VERSION {
        return Err(BoardError::Usage(format!("a newer devboard wrote the data in {} (format {version}; this one, {}, knows up to {}): update devboard to write here, reading still works", home.display(), env!("CARGO_PKG_VERSION"), schema::VERSION)));
    }
    Ok(version)
}

/// Creates the data folder `home` when it is missing, open only to its owner on Mac and Linux; a folder that exists keeps its permissions.
pub fn make_home(home: &Path) -> std::io::Result<()> {
    let mut dir = std::fs::DirBuilder::new();
    dir.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut dir, 0o700);
    dir.create(home)
}

impl Db {
    /// Opens the database of `home` for writing, creating the folder, the file and the schema when missing; the journal is WAL, or DELETE with the shared-home lock when the folder is on a shared filesystem (see `lock::detect_shared`) or the database is already in DELETE mode because another machine or system detected one (shared mode is sticky unless DEVBOARD_SHARED forces it). Fails, changing nothing in the database, when a newer program wrote it (see `known`).
    pub fn open_rw(home: &Path) -> Result<Db> {
        make_home(home)?;
        let conn = Connection::open(db_path(home)).map_err(sql_err)?;
        configure(&conn, BUSY)?;
        let version = known(&conn, home)?;
        let current: String = conn.query_row("PRAGMA journal_mode", [], |r| r.get(0)).map_err(sql_err)?;
        let was_shared = version > 0 && current.eq_ignore_ascii_case("delete");
        let shared = crate::store::lock::shared_env().unwrap_or_else(|| was_shared || crate::store::lock::detect_shared(home));
        let _guard = if shared { Some(crate::store::lock::HomeLock::acquire(home)?) } else { None };
        let mode = if shared { "PRAGMA journal_mode=DELETE" } else { "PRAGMA journal_mode=WAL" };
        conn.query_row(mode, [], |r| r.get::<_, String>(0)).map_err(sql_err)?;
        if version < schema::VERSION {
            add_claim_columns(&conn)?;
            conn.execute_batch(schema::SQL).map_err(sql_err)?;
            conn.pragma_update(None, "user_version", schema::VERSION).map_err(sql_err)?;
        }
        let _ = heal_meta(&conn);
        crate::store::claims::make_view(&conn)?;
        crate::store::owner::make_view(&conn)?;
        Ok(Db { conn, home: home.to_path_buf(), shared, person: false, window: false, warnings: Vec::new(), only: None, batch: None, token: String::new(), clean: true })
    }

    /// Returns an empty in-memory database for `home`, used to read a data root that has no database yet (rollout ledgers and an empty board list still work).
    pub fn empty(home: &Path) -> Result<Db> {
        let conn = Connection::open_in_memory().map_err(sql_err)?;
        conn.execute_batch(schema::SQL).map_err(sql_err)?;
        crate::store::claims::make_view(&conn)?;
        crate::store::owner::make_view(&conn)?;
        Ok(Db { conn, home: home.to_path_buf(), shared: false, person: false, window: false, warnings: Vec::new(), only: None, batch: None, token: String::new(), clean: true })
    }

    /// Opens the database of `home` read-only, waiting up to 5 s for a busy one; returns None when the database file does not exist yet.
    pub fn open_ro(home: &Path) -> Result<Option<Db>> {
        Self::open_within(home, BUSY)
    }

    /// Opens the database like `open_ro` for a hook, which must never hold a session up: every read, those of the opening included, waits at most 150 ms for a busy database.
    pub fn open_quick(home: &Path) -> Result<Option<Db>> {
        Self::open_within(home, Duration::from_millis(150))
    }

    /// Opens the database of `home` read-only with `busy` as the longest wait for a busy one; returns None when the database file does not exist yet.
    fn open_within(home: &Path, busy: Duration) -> Result<Option<Db>> {
        let path = db_path(home);
        if !path.exists() {
            return Ok(None);
        }
        let conn = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)
            .map_err(sql_err)?;
        configure(&conn, busy)?;
        crate::store::claims::make_view(&conn)?;
        crate::store::owner::make_view(&conn)?;
        Ok(Some(Db { conn, home: home.to_path_buf(), shared: false, person: false, window: false, warnings: Vec::new(), only: None, batch: None, token: String::new(), clean: true }))
    }

    /// Runs `f` inside one `BEGIN IMMEDIATE` transaction (holding the shared-home lock first in shared mode) and commits it, after finishing what a program that stopped in the middle of another transaction left (see `undo::settle`); when `f` or the commit fails, the transaction rolls back and every card text written through `WriteCtx::write_md` gets its previous bytes back (or is removed when it did not exist), as does every file `WriteCtx::moved` tells of. `f` sees `person` in the context, and the notices it adds to the context's `warnings` join `self.warnings` once the transaction commits. Inside `batch` it is a step of the batch's transaction instead: a failure undoes only the step.
    pub fn write<T>(&mut self, f: impl FnOnce(&mut WriteCtx) -> Result<T>) -> Result<T> {
        let step = self.batch.is_some();
        let _guard = if self.shared && !step { Some(crate::store::lock::HomeLock::acquire(&self.home)?) } else { None };
        self.conn.execute_batch(if step { "SAVEPOINT step" } else { "BEGIN IMMEDIATE" }).map_err(sql_err)?;
        if !step {
            self.begin();
        }
        let mut ctx = WriteCtx { tx: &self.conn, person: self.person, window: self.window, warnings: Vec::new(), undo: Vec::new(), home: &self.home, token: &self.token };
        let out = f(&mut ctx);
        let WriteCtx { undo, warnings, .. } = ctx;
        let result = out.and_then(|v| if step { self.conn.execute_batch("RELEASE step").map_err(sql_err) } else { self.commit(&undo) }.map(|_| v));
        if result.is_err() {
            put_back(undo);
            let _ = self.conn.execute_batch(if step { "ROLLBACK TO step; RELEASE step" } else { "ROLLBACK" });
            return result;
        }
        self.warnings.extend(warnings);
        if let Some(b) = self.batch.as_mut() {
            b.extend(undo);
        }
        result
    }

    /// Names the transaction just begun and finishes what another one left (see `undo::settle`).
    fn begin(&mut self) {
        self.token = undo::token();
        self.clean = undo::settle(&self.conn, &self.home).unwrap_or(false);
    }

    /// Commits the open transaction, whose changes to files are `undo`, and removes what was kept to undo them.
    fn commit(&self, undo: &[Undo]) -> Result<()> {
        if undo.iter().any(|u| matches!(u, Undo::Text(_, _, Some(_)))) {
            undo::stand(&self.conn, &self.token, self.clean)?;
        }
        self.conn.execute_batch("COMMIT").map_err(sql_err)?;
        forget(undo);
        Ok(())
    }

    /// Runs `f`, whose writes (see `write`) all go in one transaction: they are kept together, or, when `f` or the commit fails, all undone, texts and moved files included, with none of their notices. Inside another batch it is part of that one.
    pub fn batch<T>(&mut self, f: impl FnOnce(&mut Db) -> Result<T>) -> Result<T> {
        if self.batch.is_some() {
            return f(self);
        }
        let _guard = if self.shared { Some(crate::store::lock::HomeLock::acquire(&self.home)?) } else { None };
        self.conn.execute_batch("BEGIN IMMEDIATE").map_err(sql_err)?;
        self.begin();
        self.batch = Some(Vec::new());
        let told = self.warnings.len();
        let done = f(self);
        let undo = self.batch.take().unwrap_or_default();
        let result = done.and_then(|v| self.commit(&undo).map(|_| v));
        if result.is_err() {
            put_back(undo);
            let _ = self.conn.execute_batch("ROLLBACK");
            self.warnings.truncate(told);
        }
        result
    }
}

impl WriteCtx<'_> {
    /// Writes a card text file atomically and remembers its previous bytes, on disk too (see `undo::keep`), so a failed or interrupted transaction can put them back.
    pub fn write_md(&mut self, path: &Path, text: &str) -> Result<()> {
        let old = std::fs::read(path).ok();
        let kept = undo::keep(self.home, self.token, path, text.as_bytes())?;
        if let Err(e) = atomic_write(path, text.as_bytes()) {
            let _ = kept.map(std::fs::remove_file);
            return Err(e);
        }
        self.undo.push(Undo::Text(path.to_path_buf(), old, kept));
        Ok(())
    }

    /// Tells that a file moved from `was` to `now` in this transaction, so a failure puts it back.
    pub fn moved(&mut self, was: PathBuf, now: PathBuf) {
        self.undo.push(Undo::Move(now, was));
    }
}

/// Writes `bytes` to `path` through a temporary file in the same folder and a rename, creating the folder when missing, so readers never see a half-written file.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = dir.join(format!(".{name}.{}.tmp", std::process::id()));
    std::fs::write(&tmp, bytes)?;
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.into());
    }
    Ok(())
}

#[cfg(test)]
mod claim_columns_tests {
    use super::*;

    #[test]
    fn opening_a_schema_2_database_adds_session_and_host_to_claims() {
        let dir = tempfile::tempdir().unwrap();
        {
            let conn = Connection::open(db_path(dir.path())).unwrap();
            conn.execute_batch("CREATE TABLE claims (board TEXT NOT NULL, card TEXT NOT NULL, agent TEXT NOT NULL, since TEXT, until TEXT, until_ts REAL NOT NULL, note TEXT, PRIMARY KEY (board, card)); INSERT INTO claims VALUES ('b','1','codex',NULL,NULL,1.0,NULL); PRAGMA user_version = 2;").unwrap();
        }
        let db = Db::open_rw(dir.path()).unwrap();
        let cols: Vec<String> = db.conn.prepare("SELECT name FROM pragma_table_info('claims')").unwrap().query_map([], |r| r.get(0)).unwrap().flatten().collect();
        assert!(cols.contains(&"session".to_string()) && cols.contains(&"host".to_string()), "{cols:?}");
        let n: i64 = db.conn.query_row("SELECT count(*) FROM claims", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1, "old claims stay");
        drop(db);
        Db::open_rw(dir.path()).unwrap();
    }

    #[test]
    fn repeated_rows_of_meta_are_merged_when_the_database_opens() {
        for part in ["", " WHERE value != 'new'"] {
            let dir = tempfile::tempdir().unwrap();
            drop(Db::open_rw(dir.path()).unwrap());
            {
                let conn = Connection::open(db_path(dir.path())).unwrap();
                conn.execute_batch(&format!("DROP TABLE meta; CREATE TABLE meta (key TEXT, value TEXT); INSERT INTO meta VALUES ('a', 'old'), ('b', '1'), ('a', 'new'); CREATE INDEX x ON meta (key){part}; PRAGMA writable_schema = ON; UPDATE sqlite_schema SET sql = 'CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT)' WHERE name = 'meta'; UPDATE sqlite_schema SET name = 'sqlite_autoindex_meta_1', sql = NULL WHERE name = 'x';")).unwrap();
            }
            let bad = |c: &Connection| c.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0)).unwrap();
            assert_ne!(bad(&Connection::open(db_path(dir.path())).unwrap()), "ok");
            let mut db = Db::open_rw(dir.path()).unwrap();
            assert_eq!(bad(&db.conn), "ok");
            let rows: Vec<(String, String)> = db.conn.prepare("SELECT key, value FROM meta ORDER BY key").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().flatten().collect();
            assert_eq!(rows, [("a".into(), "new".into()), ("b".into(), "1".into())]);
            db.write(|ctx| ctx.tx.execute("INSERT OR REPLACE INTO meta VALUES ('a', 'x')", []).map(|_| ()).map_err(sql_err)).unwrap();
            assert!(!heal_meta(&db.conn).unwrap());
        }
    }
}

#[cfg(test)]
mod undo_tests {
    use super::*;

    /// Checks that the texts of a transaction whose program stopped before the commit go back at the next one, a new one leaving and one edited since staying, and that those of one that stopped right after the commit stand.
    #[test]
    fn texts_of_an_interrupted_transaction_go_back() {
        let t = tempfile::tempdir().unwrap();
        let cards = t.path().join("b").join("cards");
        let read = |c: &str| std::fs::read_to_string(cards.join(c)).ok();
        let left = || std::fs::read_dir(t.path().join("_undo")).unwrap().count();
        let mut db = Db::open_rw(t.path()).unwrap();
        db.write(|c| ["1.md", "2.md"].iter().try_for_each(|f| c.write_md(&cards.join(f), "old"))).unwrap();
        assert_eq!(left(), 0);
        let stop = |texts: &[(&str, &str)], commit: bool| {
            let conn = Connection::open(db_path(t.path())).unwrap();
            conn.execute_batch("BEGIN IMMEDIATE").unwrap();
            let token = undo::token();
            let mut c = WriteCtx { tx: &conn, person: false, window: false, warnings: Vec::new(), undo: Vec::new(), home: t.path(), token: &token };
            for (f, text) in texts {
                c.write_md(&cards.join(f), text).unwrap();
            }
            if commit {
                undo::stand(&conn, &token, true).unwrap();
                conn.execute_batch("COMMIT").unwrap();
            }
        };
        stop(&[("1.md", "half"), ("1.md", "whole"), ("2.md", "whole"), ("3.md", "whole")], false);
        std::fs::write(cards.join("2.md"), "by hand").unwrap();
        db.write(|_| Ok(())).unwrap();
        assert_eq!((read("1.md").as_deref(), read("2.md").as_deref(), read("3.md"), left()), (Some("old"), Some("by hand"), None, 0));
        stop(&[("1.md", "new")], true);
        assert_eq!(left(), 1);
        db.batch(|_| Ok(())).unwrap();
        assert_eq!((read("1.md").as_deref(), left()), (Some("new"), 0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_database_of_a_newer_format_is_read_and_never_written() {
        let t = tempfile::tempdir().unwrap();
        let version = |v: Option<i64>| {
            let c = Connection::open(db_path(t.path())).unwrap();
            if let Some(v) = v {
                c.pragma_update(None, "user_version", v).unwrap();
            }
            c.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).unwrap()
        };
        drop(Db::open_rw(t.path()).unwrap());
        assert!(version(None) == schema::VERSION && Db::open_rw(t.path()).is_ok());
        version(Some(schema::VERSION + 1));
        let refused = Db::open_rw(t.path()).err().unwrap().message();
        assert!(refused.contains("a newer devboard wrote the data") && refused.contains("update devboard"), "{refused}");
        assert!(version(None) == schema::VERSION + 1 && Db::open_ro(t.path()).unwrap().is_some());
        version(Some(schema::VERSION - 1));
        assert!(Db::open_rw(t.path()).is_ok() && version(None) == schema::VERSION);
    }
}
