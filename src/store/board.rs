use crate::error::{BoardError, Result};
use crate::model::card::{canonical, validate_changes};
use crate::model::derive::{self, COLUMNS};
use crate::model::ids::{check_by, check_id};
use crate::model::lanes::{self, Lane};
use crate::model::paths::resolve_path;
use crate::model::text::quoted;
use crate::model::text::{decode, json_text, pretty};
use crate::model::time::now;
use crate::store::db::{sql_err, Db, WriteCtx};
use crate::store::templates::{board_template, default_template};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

pub const ROLLOUT_PREFIX: &str = "rollout-";
pub const USER_BOARD: &str = "user";

pub const OUTSIDE: &str = "outside";

#[derive(Debug, Clone)]
pub struct Board {
    pub id: String,
    pub meta: Map<String, Value>,
    pub dir: PathBuf,
}

/// Returns whether two JSON values are equal: numbers by value (so 2 equals 2.0), everything else structurally.
pub fn same_value(a: Option<&Value>, b: Option<&Value>) -> bool {
    match (a, b) {
        (Some(Value::Number(x)), Some(Value::Number(y))) => x.as_f64() == y.as_f64(),
        (None, Some(Value::Null)) | (Some(Value::Null), None) => true,
        (x, y) => x == y,
    }
}

/// Returns whether a value counts as "nothing" for a change: missing, null or an empty list.
fn is_nothing(v: Option<&Value>) -> bool {
    matches!(v, None | Some(Value::Null)) || v.and_then(Value::as_array).is_some_and(|a| a.is_empty())
}

impl Board {
    /// Opens a regular board stored in the database; fails with `invalid board id ...` for a bad id and `board <repr> not found (devboard boards lists them)` when it does not exist.
    pub fn open(conn: &Connection, home: &Path, id: &str) -> Result<Board> {
        check_id("board", id)?;
        let meta: Option<String> = conn
            .query_row("SELECT meta_json FROM boards WHERE id = ?1", [id], |r| r.get(0))
            .optional()
            .map_err(sql_err)?;
        let Some(meta) = meta else {
            return Err(BoardError::NotFound(format!("board {} not found (devboard boards lists them)", quoted(id))));
        };
        let meta: Value = serde_json::from_str(&meta).map_err(|e| BoardError::Io(format!("ValueError: {e}")))?;
        Ok(Board { id: id.to_string(), meta: meta.as_object().cloned().unwrap_or_default(), dir: home.join(id) })
    }

    /// Creates a board: rejects ids starting with `rollout-`, the reserved id `user`, existing ids and unknown templates; stores {id, title (stripped, else the id), repos (each resolved against `cwd`), columns, template, created}; writes the template's card text to `<home>/<id>/card.md.tmpl` and creates `<home>/<id>/cards/`.
    pub fn init(db: &mut Db, id: &str, title: &str, repos: &[String], template: Option<&str>, cwd: &Path) -> Result<Board> {
        check_id("board", id)?;
        if id.starts_with(ROLLOUT_PREFIX) {
            return Err(BoardError::Usage(format!("board ids starting with {} are reserved for rollouts", quoted(ROLLOUT_PREFIX))));
        }
        if id == USER_BOARD {
            return Err(BoardError::Usage(format!(
                "board id {} is reserved for the automatic board of what is assigned to you",
                quoted(USER_BOARD)
            )));
        }
        let home = db.home.clone();
        let exists: bool = db
            .conn
            .query_row("SELECT 1 FROM boards WHERE id = ?1", [id], |_| Ok(true))
            .optional()
            .map_err(sql_err)?
            .unwrap_or(false);
        if exists {
            return Err(BoardError::Usage(format!("board {} already exists", quoted(id))));
        }
        let template = template.filter(|t| !t.is_empty()).map(str::to_string).unwrap_or_else(default_template);
        let (columns, card_md) = board_template(&template)?;
        let title = title.trim();
        let repos: Vec<Value> =
            repos.iter().map(|r| Value::String(resolve_path(r, cwd).to_string_lossy().into_owned())).collect();
        let mut meta = Map::new();
        meta.insert("id".into(), json!(id));
        meta.insert("title".into(), json!(if title.is_empty() { id } else { title }));
        meta.insert("repos".into(), Value::Array(repos));
        meta.insert("columns".into(), Value::Object(columns));
        meta.insert("template".into(), json!(template));
        meta.insert("created".into(), json!(now()));
        let dir = home.join(id);
        crate::store::db::atomic_write(&dir.join("card.md.tmpl"), card_md.as_bytes())?;
        std::fs::create_dir_all(dir.join("cards"))?;
        let text = pretty(&Value::Object(meta.clone())) + "\n";
        db.write(|ctx| {
            ctx.tx.execute("INSERT INTO boards (id, meta_json) VALUES (?1, ?2)", params![id, text]).map_err(sql_err)?;
            Ok(())
        })?;
        Ok(Board { id: id.to_string(), meta, dir })
    }

    /// Returns the board metadata (id, title, repos, columns, template, created, and links when present).
    pub fn meta(&self) -> &Map<String, Value> {
        &self.meta
    }

    /// Returns the board's columns in order (see `lanes::lanes`).
    pub fn lanes(&self) -> Vec<Lane> {
        lanes::lanes(&self.meta)
    }

    /// Fails with `status must be one of <column keys> (or null for automatic)` when `status` is text that is neither a base status nor a column of the board.
    pub fn check_status(&self, status: Option<&Value>) -> Result<()> {
        let Some(s) = status.and_then(Value::as_str) else { return Ok(()) };
        let ls = self.lanes();
        if COLUMNS.contains(&s) || ls.iter().any(|l| l.key == s) {
            return Ok(());
        }
        let keys: Vec<&str> = ls.iter().map(|l| l.key.as_str()).collect();
        Err(BoardError::Usage(format!("status must be one of {} (or null for automatic)", keys.join(", "))))
    }

    /// Restores, in a write of its own that logs the usual `columns` event by `by`, the archived column a card that is not archived itself sits in, when the card has just entered it (its column is not `was`; `None` always counts), so a new card, a status change, a move or a request to the user never disappears with the column; restoring the column does not bring back cards archived one by one. Does nothing when the card sits in a column that is not archived.
    pub fn reopen_column_of(&self, db: &mut Db, cid: &str, was: Option<&str>, by: &str) -> Result<()> {
        let (card, _, _) = self.read_card(&db.conn, cid)?;
        let col = self.view(&db.conn, cid)?.get("column").and_then(Value::as_str).unwrap_or("").to_string();
        if card.get("archived") == Some(&Value::Bool(true)) || was == Some(col.as_str()) || !self.lanes().iter().any(|l| l.archived && l.key == col) {
            return Ok(());
        }
        let change = lanes::Change { title: None, status: None, default: None, next: None, when: None, after: None, color: None, archived: Some(false), remove: false };
        self.clone().set_lane(db, &col, change, by)?;
        Ok(())
    }

    /// Creates, changes or removes column `key` (see `lanes::apply`, which counts the cards sitting in it), stores the columns as `lanes` in the board metadata and logs a `columns` board event with the key and the new columns, in one transaction. A change that takes the cards of the column into Final or Done checks each one like a move (see `require_proof`), and one that fails keeps the columns as they were. Returns the new columns.
    pub fn set_lane(&mut self, db: &mut Db, key: &str, change: lanes::Change, by: &str) -> Result<Vec<Lane>> {
        let by = check_by(by)?;
        let (cards, turns, gone) = (self.all_cards(&db.conn, false)?, change.status.is_some(), change.remove);
        let inside: Vec<&str> = cards.iter().filter(|c| c.get("column").and_then(Value::as_str) == Some(key)).filter_map(|c| c.get("id")?.as_str()).collect();
        let (meta, ls) = db.write(|ctx| {
            if gone && !self.by_hand(ctx)? && super::approvals::gates(ctx.tx, self)?.iter().any(|k| k == key) {
                return Err(super::approvals::only_by_hand());
            }
            let was = if turns { inside.iter().map(|c| self.state(&ctx.tx, c)).collect::<Result<Vec<_>>>()? } else { Vec::new() };
            let (meta, ls) = edit_meta(ctx, &self.id, |meta| {
                let now = Board { meta: meta.clone(), ..self.clone() };
                let ls = lanes::apply(now.lanes(), key, change, inside.len())?;
                meta.insert("lanes".into(), lanes::to_meta(&ls));
                Ok(ls)
            })?;
            let now = Board { meta: meta.clone(), ..self.clone() };
            now.keeps_waiting(ctx, self, &cards)?;
            for (cid, before) in inside.iter().zip(&was) {
                now.require_proof(ctx, cid, before.as_deref())?;
            }
            let mut payload = Map::new();
            payload.insert("key".into(), json!(key));
            payload.insert("lanes".into(), lanes::to_meta(&ls));
            append_board_event(ctx, &self.id, "columns", payload, &by)?;
            Ok((meta, ls))
        })?;
        self.meta = meta;
        Ok(ls)
    }

    /// Moves a card to the next column of the column it sits in and returns (new view, the condition written on the column it left); fails with `column <key> has no next column (devboard column <key> --next <column>)` when that column has none.
    pub fn advance(&self, db: &mut Db, cid: &str, by: &str, src: Option<&str>) -> Result<(Map<String, Value>, Option<String>)> {
        let col = self.view(&db.conn, cid)?.get("column").and_then(Value::as_str).unwrap_or("").to_string();
        let ls = self.lanes();
        let lane = lanes::find(&ls, &col)?;
        let Some(next) = lane.next.clone() else {
            return Err(BoardError::Usage(format!("column {col} has no next column (devboard column {col} --next <column>)")));
        };
        Ok((self.move_(db, cid, &next, by, None, src, None)?, lane.when.clone()))
    }

    /// Writes a card's text file atomically inside the transaction (restored if it fails) and records it in the text cache. An edit the file got without devboard and that no event tells yet is logged first (see `log_edit`), so replacing the text never loses it from the history.
    pub fn write_card_md(&self, ctx: &mut WriteCtx, cid: &str, text: &str) -> Result<()> {
        self.log_edit(ctx, cid, OUTSIDE, None, true)?;
        if let Some(was) = self.known_md(&ctx.tx, cid)?.filter(|k| k != text.as_bytes()) {
            crate::sync::keep_base(&ctx.tx, &self.id, cid, &decode(&was))?;
        }
        let path = self.md_path(cid);
        ctx.write_md(&path, text)?;
        match raw_stamp(&path) {
            Some(stamp) => self.cache_md(ctx, cid, stamp, text.as_bytes()),
            None => Ok(()),
        }
    }

    /// Records `text`, read from or written to the file of card `cid` when its stamp was `stamp` (see `raw_stamp`), in the text cache: the last text of the card that devboard knows.
    fn cache_md(&self, ctx: &WriteCtx, cid: &str, stamp: (i64, i64), text: &[u8]) -> Result<()> {
        ctx.tx
            .execute(
                "INSERT OR REPLACE INTO md_cache (board, card, mtime_ns, size, text) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![self.id, cid, stamp.0, stamp.1, text],
            )
            .map_err(sql_err)?;
        Ok(())
    }

    /// Returns the last text of card `cid` that devboard knows (see `cache_md`), None when it knows none.
    fn known_md(&self, conn: &Connection, cid: &str) -> Result<Option<Vec<u8>>> {
        conn.query_row("SELECT text FROM md_cache WHERE board = ?1 AND card = ?2", params![self.id, cid], |r| r.get(0)).optional().map_err(sql_err)
    }

    /// Logs the edit the text file of card `cid` got without devboard, in the open transaction, and returns whether there was one: a `text` event by `by`, from agent session `session` when given, like the one of `rewrite` (`md`, `was`), whose note names the sections that changed and has the old and the new lines (see `derive::edit_note`). The text before is the last one devboard knows (see `cache_md`); the file's becomes that one, so an edit is logged once. Logs nothing when both are the same, when no text is known yet, and for a card or a file that does not exist. With `whole`, the file may have been saved from an older copy: the event says in `lost` what it took out of others (see `lost`).
    fn log_edit(&self, ctx: &WriteCtx, cid: &str, by: &str, session: Option<&str>, whole: bool) -> Result<bool> {
        let path = self.md_path(cid);
        let Some(stamp) = raw_stamp(&path) else { return Ok(false) };
        let stored: Option<i64> = ctx.tx.query_row("SELECT 1 FROM cards WHERE board = ?1 AND id = ?2", params![self.id, cid], |r| r.get(0)).optional().map_err(sql_err)?;
        if stored.is_none() {
            return Ok(false);
        }
        let known = self.known_md(&ctx.tx, cid)?;
        let text = std::fs::read(&path)?;
        self.cache_md(ctx, cid, stamp, &text)?;
        let Some(was) = known.filter(|k| *k != text) else { return Ok(false) };
        let (was, md) = (decode(&was), decode(&text));
        crate::sync::keep_base(&ctx.tx, &self.id, cid, &was)?;
        let parts = derive::edit_note(&was, &md);
        let mut extra = vec![("md", json!(md)), ("was", json!(was))];
        if let Some(s) = session {
            extra.push(("session", json!(s)));
            extra.extend(host_session().map(|h| ("host", json!(h))));
        }
        let lost = if whole { self.lost(&ctx.tx, cid, &was, extra[0].1.as_str().unwrap_or(""), by, session)? } else { Vec::new() };
        if !lost.is_empty() {
            extra.push(("lost", json!(lost)));
        }
        self.append_event(ctx, cid, by, "text", None, Some(&parts), extra, None)?;
        Ok(true)
    }

    /// Returns the lines of text `was` of card `cid` that text `md` no longer has and that someone other than `by`, or `by` in another agent session than `session` when both are known, wrote, each as {line, by, section}: the writer is the one of the last `text` event that brought the line, of the last tick of that item or of the event that added it. An item ticked or unticked by `md` counts only when its tick is gone; a line nobody signed is left out.
    fn lost(&self, conn: &Connection, cid: &str, was: &str, md: &str, by: &str, session: Option<&str>) -> Result<Vec<Value>> {
        let now: std::collections::HashSet<&str> = md.lines().map(str::trim).collect();
        let mut gone = Vec::new();
        let mut section = "";
        for l in was.lines().map(str::trim) {
            section = l.strip_prefix("## ").unwrap_or(section);
            if !l.is_empty() && !l.starts_with('#') && !now.contains(l) && !now.contains(l.replacen("[ ]", "[x]", 1).as_str()) {
                gone.push((l, section));
            }
        }
        if gone.is_empty() {
            return Ok(Vec::new());
        }
        let events = self.events(conn, cid)?;
        let apart = |e: &Map<String, Value>| session.zip(e.get("session").and_then(Value::as_str)).is_some_and(|(a, b)| a != b);
        let who = |l: &str| events.iter().rev().filter(|e| e.get("by").is_none_or(|b| b != "sync")).find(|e| brought(e, l)).and_then(|e| e.get("by")?.as_str().filter(|w| (*w != by || apart(e)) && *w != OUTSIDE));
        Ok(gone.into_iter().filter_map(|(l, s)| who(l).map(|w| json!({"line": l, "by": w, "section": s}))).collect())
    }

    /// Returns the number of the newest event that changed the text of card `cid`, 0 without any.
    pub fn text_seq(&self, conn: &Connection, cid: &str) -> Result<i64> {
        let sql = "SELECT coalesce(max(seq), 0) FROM events WHERE board = ?1 AND card = ?2 AND kind IN ('text', 'items', 'check')";
        conn.query_row(sql, params![self.id, cid], |r| r.get(0)).map_err(sql_err)
    }

    /// Returns what files saved over card `cid`, and whole texts written over it (see `rewrite_with`), took out of its text in the last day and nobody brought back, as `lost` gives it: the `lost` of its `text` events and, when the file changed and nobody signed that yet, what it lacks now, `by` being who asks.
    pub fn missing(&self, conn: &Connection, cid: &str, by: &str) -> Result<Vec<Value>> {
        let md = decode(&self.read_md(conn, cid));
        let mut st = conn.prepare_cached("SELECT 1 FROM events WHERE board = ?1 AND card = ?2 AND kind = 'text' AND line LIKE '%\"lost\":%'").map_err(sql_err)?;
        let events = if st.exists(params![self.id, cid]).map_err(sql_err)? { self.events(conn, cid)? } else { Vec::new() };
        let recent = |e: &Map<String, Value>| e.get("ts").and_then(Value::as_str).and_then(crate::model::time::parse_ts).is_some_and(|t| crate::model::time::now_ts() - t < 86400.0);
        let mut out: Vec<Value> = Vec::new();
        for (i, e) in events.iter().enumerate().filter(|(_, e)| recent(e)) {
            let lost = e.get("lost").and_then(Value::as_array).into_iter().flatten();
            out.extend(lost.filter(|l| !events[i + 1..].iter().any(|e| brought(e, l["line"].as_str().unwrap_or("")))).cloned());
        }
        if let Some(was) = self.known_md(conn, cid)?.filter(|k| *k != md.as_bytes()) {
            out.extend(self.lost(conn, cid, &decode(&was), &md, by, None)?);
        }
        let mut met = std::collections::HashSet::new();
        out.retain(|l| !md.lines().any(|m| m.trim() == l["line"]) && met.insert(l["line"].to_string()));
        Ok(out)
    }

    /// Records the edit the text file of card `cid` got without devboard, as `by` (`OUTSIDE` when nobody knows who), from agent session `session` when given: the event of `log_edit`, then what `rewrite` does after a new text (`updated`, Final instead of Done or none of them without what they need, `next`). A card that waited for a yes, or needed one, and that an agent's edit takes past it goes on waiting (see `still_waits`). Returns whether there was one; the file is never written. `whole` is as in `log_edit`.
    pub fn record_edit(&self, db: &mut Db, cid: &str, by: &str, session: Option<&str>, whole: bool) -> Result<bool> {
        let by = check_by(by)?;
        db.write(|ctx| {
            let before = self.state(&ctx.tx, cid).unwrap_or_default();
            let wait = self.before_yes(ctx, cid).unwrap_or_default();
            if !self.log_edit(ctx, cid, &by, session, whole)? {
                return Ok(false);
            }
            let (mut card, _, _) = self.read_card(&ctx.tx, cid)?;
            card.insert("updated".into(), json!(now()));
            self.store_card(ctx, &card)?;
            let pin = self.hold_final(ctx, cid, before.as_deref())?;
            let pin = self.hold_back(ctx, cid, before.as_deref(), pin)?;
            self.log_pin(ctx, cid, pin, &by, None)?;
            self.carry_next(ctx, cid, before.as_deref(), &by, None)?;
            match self.require_yes(ctx, cid, wait, &by) {
                Err(BoardError::Usage(_)) if self.waits_for_yes(ctx.tx, cid)?.is_none() => self.still_waits(ctx, cid, &by)?,
                Err(BoardError::Usage(_)) => {}
                r => r?,
            }
            Ok(true)
        })
    }

    /// Returns a card's text bytes: the cached copy when the file's size and nanosecond modification time still match it, else the file itself (also when its time has whole seconds only), empty when missing.
    pub fn read_md(&self, conn: &Connection, cid: &str) -> Vec<u8> {
        let path = self.md_path(cid);
        let Some((mtime, size)) = file_stamp(&path) else { return std::fs::read(&path).unwrap_or_default() };
        let cached: Option<Vec<u8>> = conn
            .query_row(
                "SELECT text FROM md_cache WHERE board = ?1 AND card = ?2 AND mtime_ns = ?3 AND size = ?4",
                params![self.id, cid, mtime, size],
                |r| r.get(0),
            )
            .ok();
        cached.unwrap_or_else(|| std::fs::read(&path).unwrap_or_default())
    }

    /// Returns the path of a card's text file: `<home>/<board>/cards/<card>.md`.
    pub fn md_path(&self, cid: &str) -> PathBuf {
        self.dir.join("cards").join(format!("{cid}.md"))
    }

    /// Returns the card text with the board template's `{title}` replaced by `title`, or an empty text when the board has no `card.md.tmpl`.
    pub fn render_template(&self, title: &str) -> String {
        std::fs::read_to_string(self.dir.join("card.md.tmpl")).map(|t| t.replace("{title}", title)).unwrap_or_default()
    }

    /// Reads a card: returns (fields, text, etag), where etag is the first 12 hex digits of sha1(canonical fields + NUL + text); fails with `invalid card id ...` or `card <repr> not found in board <repr>`.
    pub fn read_card(&self, conn: &Connection, cid: &str) -> Result<(Map<String, Value>, String, String)> {
        check_id("card", cid)?;
        let json: Option<String> = conn
            .query_row("SELECT json FROM cards WHERE board = ?1 AND id = ?2", params![self.id, cid], |r| r.get(0))
            .optional()
            .map_err(sql_err)?;
        let Some(json) = json else {
            return Err(BoardError::NotFound(format!("card {} not found in board {}", quoted(cid), quoted(&self.id))));
        };
        let md = self.read_md(conn, cid);
        let etag = etag_of(json.as_bytes(), &md);
        let card: Value = serde_json::from_str(&json).map_err(|e| BoardError::Io(format!("ValueError: {e}")))?;
        Ok((card.as_object().cloned().unwrap_or_default(), decode(&md), etag))
    }

    /// Fails with `Conflict` carrying the current card view when `etag` is given and differs from the card's etag.
    fn guard(&self, conn: &Connection, cid: &str, etag: Option<&str>) -> Result<()> {
        if let Some(e) = etag {
            let (_, _, current) = self.read_card(conn, cid)?;
            if e != current {
                let view = self.view(conn, cid)?;
                return Err(BoardError::Conflict("card changed since you read it; reload and retry".into(), Value::Object(view)));
            }
        }
        Ok(())
    }

    /// Appends one event to a card's history in the open transaction, with keys in the order ts, by, kind, changes (when non-empty), note (when non-empty), the extra keys, the agent session, owner (whose computer writes, see `owner`; not for `OUTSIDE` nor `sync`), src (when given), and updates the message, claim and file projections from it. The agent session is added when an agent writes (`WriteCtx::person` false), `by` is not `OUTSIDE`, the extra keys carry no `session` and `DEVBOARD_SESSION` is set: `session` from it, and `host` as `host_session` gives it. What is signed as the person (`human` or `user`) from there with no session gets `via: terminal`: only the page proves who writes. What the window of the app writes gets its `proof` (see `prove`).
    #[allow(clippy::too_many_arguments)]
    pub fn append_event(
        &self,
        ctx: &WriteCtx,
        cid: &str,
        by: &str,
        kind: &str,
        changes: Option<Map<String, Value>>,
        note: Option<&str>,
        extra: Vec<(&str, Value)>,
        src: Option<&str>,
    ) -> Result<Map<String, Value>> {
        let mut ev = Map::new();
        ev.insert("ts".into(), json!(now()));
        ev.insert("by".into(), json!(by));
        ev.insert("kind".into(), json!(kind));
        if let Some(c) = changes.filter(|c| !c.is_empty()) {
            ev.insert("changes".into(), Value::Object(c));
        }
        if let Some(n) = note.filter(|n| !n.is_empty()) {
            ev.insert("note".into(), json!(n));
        }
        for (k, v) in extra {
            ev.insert(k.into(), v);
        }
        if !ctx.person && by != OUTSIDE && !ev.contains_key("session") {
            if let Some(s) = session(ctx) {
                ev.insert("session".into(), json!(s));
                if let Some(h) = host_session() {
                    ev.insert("host".into(), json!(h));
                }
            } else if matches!(by, "human" | "user") {
                ev.insert("via".into(), json!("terminal"));
            }
        }
        if let Some(o) = crate::store::owner::me(&ctx.tx).filter(|_| by != OUTSIDE && by != "sync") {
            ev.insert("owner".into(), json!(o));
        }
        if let Some(s) = src.filter(|s| !s.is_empty()) {
            ev.insert("src".into(), json!(s));
        }
        prove(ctx, &self.id, cid, &mut ev);
        insert_event(&ctx.tx, &self.id, cid, &crate::store::diff::pack(&ctx.tx, &self.id, cid, &ev)?, None)?;
        Ok(ev)
    }

    /// Stores the card fields (canonical form) in the open transaction, inserting or replacing the row.
    pub fn store_card(&self, ctx: &WriteCtx, card: &Map<String, Value>) -> Result<()> {
        let id = card.get("id").and_then(Value::as_str).unwrap_or_default();
        ctx.tx
            .execute(
                "INSERT OR REPLACE INTO cards (board, id, json, updated) VALUES (?1, ?2, ?3, ?4)",
                params![self.id, id, canonical(card), card.get("updated").and_then(Value::as_str)],
            )
            .map_err(sql_err)?;
        Ok(())
    }

    /// Returns the ids of the cards whose parent is `cid`, in display order.
    pub fn children_ids(&self, conn: &Connection, cid: &str) -> Result<Vec<String>> {
        let mut st = conn
            .prepare_cached("SELECT id FROM cards WHERE board = ?1 AND json_extract(json, '$.parent') = ?2")
            .map_err(sql_err)?;
        let mut ids: Vec<String> = st.query_map(params![self.id, cid], |r| r.get(0)).map_err(sql_err)?.filter_map(|r| r.ok()).collect();
        crate::store::read::sort_ids(&mut ids);
        Ok(ids)
    }

    /// Checks that card `cid` may become a subtask of `parent` (subtasks nest to any depth): fails with `a card cannot be its own parent`, `parent card <repr> not found in board <repr>` and, when `parent` already sits somewhere under `cid`, `card <parent> is inside the subtasks of <cid>, so it cannot be its parent`.
    fn check_parent(&self, conn: &Connection, cid: &str, parent: &str) -> Result<()> {
        if parent == cid {
            return Err(BoardError::Usage("a card cannot be its own parent".into()));
        }
        let (p, _, _) = self
            .read_card(conn, parent)
            .map_err(|_| BoardError::Usage(format!("parent card {} not found in board {}", quoted(parent), quoted(&self.id))))?;
        let mut up = p.get("parent").and_then(Value::as_str).map(str::to_string);
        let mut seen = vec![parent.to_string()];
        while let Some(a) = up.filter(|a| !seen.contains(a)) {
            if a == cid {
                return Err(BoardError::Usage(format!("card {} is inside the subtasks of {}, so it cannot be its parent", quoted(parent), quoted(cid))));
            }
            up = self.read_card(conn, &a).ok().and_then(|(c, _, _)| c.get("parent").and_then(Value::as_str).map(str::to_string));
            seen.push(a);
        }
        Ok(())
    }

    /// Returns what to tell who tries to create card `cid`, which the board already has: its title and column, whether it is archived, and the commands that show and change it.
    pub fn taken(&self, conn: &Connection, cid: &str) -> Result<String> {
        let c = self.view(conn, cid)?;
        let get = |k: &str| c.get(k).and_then(Value::as_str).unwrap_or("");
        let archived = if crate::model::text::truthy(c.get("archived")) { ", archived" } else { "" };
        Ok(format!(
            "card {} already exists: {}, in column {}{archived} (see it: devboard show {cid} --board {b}; change it: devboard set {cid} --board {b})",
            quoted(cid),
            quoted(get("title")),
            get("column"),
            b = self.id
        ))
    }

    /// Creates a card from `fields` plus `title` (validated like `set`; `title` wins over a title in fields), with `md` as its text, else the board template (no text for a divider or link card); refuses a progress when the text has a checklist (`progress comes from the checklist; use check`), a parent `check_parent` refuses, a cover (a new card has no attachment, see `check_cover`), a status that is not a column of the board, and an existing id (see `taken`); logs a `create` event whose changes are [null, value] for every non-empty field.
    #[allow(clippy::too_many_arguments)]
    pub fn add(
        &self,
        db: &mut Db,
        cid: &str,
        title: &str,
        fields: Map<String, Value>,
        md: Option<String>,
        by: &str,
        src: Option<&str>,
    ) -> Result<Map<String, Value>> {
        let by = check_by(by)?;
        let mut all = fields;
        all.insert("title".into(), json!(title));
        let data = validate_changes(all)?;
        let text = md.unwrap_or_else(|| if is_nothing(data.get("kind")) { self.render_template(data.get("title").and_then(Value::as_str).unwrap_or("")) } else { String::new() });
        if !is_nothing(data.get("progress")) && !derive::checklist(&text).is_empty() {
            return Err(BoardError::Usage("progress comes from the checklist; use check".into()));
        }
        check_id("card", cid)?;
        db.write(|ctx| {
            let exists: bool = ctx
                .tx
                .query_row("SELECT 1 FROM cards WHERE board = ?1 AND id = ?2", params![self.id, cid], |_| Ok(true))
                .optional()
                .map_err(sql_err)?
                .unwrap_or(false);
            if exists {
                return Err(BoardError::Usage(self.taken(&ctx.tx, cid)?));
            }
            if let Some(p) = data.get("parent").and_then(Value::as_str) {
                self.check_parent(&ctx.tx, cid, p)?;
            }
            self.check_status(data.get("status"))?;
            if let Some(c) = data.get("cover").and_then(Value::as_str) {
                self.check_cover(&ctx.tx, cid, c)?;
            }
            self.write_card_md(ctx, cid, &text)?;
            let mut card = Map::new();
            card.insert("id".into(), json!(cid));
            for (k, v) in &data {
                card.insert(k.clone(), v.clone());
            }
            card.insert("updated".into(), json!(now()));
            self.store_card(ctx, &card)?;
            let created: Map<String, Value> = data
                .iter()
                .filter(|(_, v)| !is_nothing(Some(v)))
                .map(|(k, v)| (k.clone(), json!([null, v])))
                .collect();
            self.append_event(ctx, cid, &by, "create", Some(created), None, vec![], src)?;
            self.require_new_yes(ctx, cid, &by)
        })?;
        self.reopen_column_of(db, cid, None, &by)?;
        if data.get("assignee").and_then(Value::as_str) == Some("user") {
            let t = data.get("title").and_then(Value::as_str).unwrap_or("");
            crate::notify::tell_user(&self.notice_title(), &self.id, cid, t, None, &by);
        }
        self.view(&db.conn, cid)
    }

    /// Changes card fields: validates them, refuses a progress when the text has a checklist or the card has subtasks, a parent `check_parent` refuses, a status that is not a column of the board and a cover `check_cover` refuses, unpins a dragged card (status null) when a new block or wait arrives without a status, keeps in `related` the links this reader cannot see (see `Veil::whole`), writes only fields whose value really changes (numbers by value; null and [] count as equal), changes the `# ` heading of the card text with the title when it was the old title (see `derive::retitle`), and logs a `set` event with [old, new] pairs, a `note` event when only a note is given, both updating `updated`, or nothing at all; a complete card whose block or wait an agent clears without a status goes to Final, not Done (see `hold_final`); a card that enters Done loses its `next` and one that leaves it gets it back (see `carry_next`); with `etag`, a stale etag fails with `Conflict`.
    #[allow(clippy::too_many_arguments)]
    pub fn set(
        &self,
        db: &mut Db,
        cid: &str,
        changes: Map<String, Value>,
        note: Option<&str>,
        by: &str,
        etag: Option<&str>,
        src: Option<&str>,
    ) -> Result<(Map<String, Value>, Map<String, Value>)> {
        let by = check_by(by)?;
        let mut changes = validate_changes(changes)?;
        let note = note.map(str::trim).filter(|n| !n.is_empty()).map(str::to_string);
        let was = self.view(&db.conn, cid).ok().and_then(|v| v.get("column").and_then(Value::as_str).map(str::to_string));
        let diff = db.write(|ctx| {
            self.guard(&ctx.tx, cid, etag)?;
            let wait = self.before_yes(ctx, cid)?;
            let before = self.state(&ctx.tx, cid)?;
            let (mut card, md, _) = self.read_card(&ctx.tx, cid)?;
            if !is_nothing(changes.get("progress")) && !derive::checklist(&md).is_empty() {
                return Err(BoardError::Usage("progress comes from the checklist; use check".into()));
            }
            if !is_nothing(changes.get("progress")) && self.projections(&ctx.tx)?.children.get(cid).is_some_and(|k| !k.is_empty()) {
                return Err(BoardError::Usage("progress comes from the subtasks".into()));
            }
            if let Some(p) = changes.get("parent").and_then(Value::as_str) {
                self.check_parent(&ctx.tx, cid, p)?;
            }
            self.check_status(changes.get("status"))?;
            if let Some(list) = changes.get_mut("related") {
                *list = crate::store::veil::Veil::read(&ctx.tx).whole(list, card.get("related"));
            }
            if let Some(c) = changes.get("cover").and_then(Value::as_str) {
                self.check_cover(&ctx.tx, cid, c)?;
            }
            let new_block = crate::model::text::truthy(changes.get("blocked")) || crate::model::text::truthy(changes.get("waiting"));
            let status = card.get("status").and_then(Value::as_str);
            if new_block && !changes.contains_key("status") && status.is_some_and(|s| s != "blocked") {
                changes.insert("status".into(), Value::Null);
            }
            let mut diff = Map::new();
            for (k, v) in &changes {
                let old = card.get(k);
                if !same_value(old, Some(v)) && !(is_nothing(Some(v)) && is_nothing(old)) {
                    diff.insert(k.clone(), json!([old.cloned().unwrap_or(Value::Null), v]));
                }
            }
            if diff.is_empty() && note.is_none() {
                return Ok(diff);
            }
            let mut pin = None;
            if !diff.is_empty() {
                for (k, pair) in &diff {
                    card.insert(k.clone(), pair[1].clone());
                }
                card.insert("updated".into(), json!(now()));
                self.store_card(ctx, &card)?;
                let titles = diff.get("title").and_then(|t| Some((t[0].as_str()?, t[1].as_str()?)));
                if let Some(text) = titles.and_then(|(old, new)| derive::retitle(&md, old, new)) {
                    self.write_card_md(ctx, cid, &text)?;
                }
                let freed = !changes.contains_key("status") && ["blocked", "waiting"].iter().any(|k| diff.get(*k).is_some_and(|p| is_nothing(p.get(1))));
                pin = if freed { self.hold_final(ctx, cid, before.as_deref())? } else { None };
                self.require_proof(ctx, cid, before.as_deref())?;
            }
            let kind = if diff.is_empty() { "note" } else { "set" };
            self.append_event(ctx, cid, &by, kind, Some(diff.clone()), note.as_deref(), vec![], src)?;
            self.log_pin(ctx, cid, pin, &by, src)?;
            self.carry_next(ctx, cid, before.as_deref(), &by, src)?;
            self.require_yes(ctx, cid, wait, &by)?;
            Ok(diff)
        })?;
        self.reopen_column_of(db, cid, was.as_deref(), &by)?;
        let view = self.view(&db.conn, cid)?;
        if diff.get("assignee").and_then(|p| p.get(1)).and_then(Value::as_str) == Some("user") {
            let t = view.get("title").and_then(Value::as_str).unwrap_or("").to_string();
            crate::notify::tell_user(&self.notice_title(), &self.id, cid, &t, note.as_deref(), &by);
        }
        Ok((view, diff))
    }

    /// Keeps the `next` of card `cid`, read in the open transaction after a write, in step with Done: a write that took the card into Done from state `before` clears it, and one that took it out of Done brings back the last one it had, unless the card has one already. Logs the change in a `set` event by `by` of its own; does nothing for any other write.
    pub(super) fn carry_next(&self, ctx: &WriteCtx, cid: &str, before: Option<&str>, by: &str, src: Option<&str>) -> Result<()> {
        let (mut card, _, _) = self.read_card(&ctx.tx, cid)?;
        let next = card.remove("next").filter(|n| !n.is_null());
        let was = before == Some("done");
        if was == next.is_some() || was == (self.state(&ctx.tx, cid)?.as_deref() == Some("done")) {
            return Ok(());
        }
        let pair = match next {
            Some(old) => json!([old, null]),
            None => {
                let evs = self.events(&ctx.tx, cid)?;
                let Some(last) = evs.iter().rev().find_map(|e| e.get("changes")?.get("next")?.get(0)).filter(|n| !n.is_null()) else { return Ok(()) };
                card.insert("next".into(), last.clone());
                json!([null, last])
            }
        };
        self.store_card(ctx, &card)?;
        self.append_event(ctx, cid, by, "set", Some(Map::from_iter([("next".to_string(), pair)])), None, vec![], src)?;
        Ok(())
    }

    /// Pins card `cid`, read in the open transaction after a write to its checklist or one that cleared its block or wait, to the column where Final cards land when an agent's write left it complete (see `complete`) from a state `before` that was not Done and it now sits in To do, Doing or Done: only a move, or a `finish` with a proof, closes a card for an agent. Takes that pin off again, whoever writes, once the card is no longer complete, so its column follows the checklist. Returns the change of `status` as [old, new], for `log_pin`, or None when it changed nothing; a person's tick (`WriteCtx::person`) never pins.
    pub(super) fn hold_final(&self, ctx: &WriteCtx, cid: &str, before: Option<&str>) -> Result<Option<Value>> {
        let (mut card, _, _) = self.read_card(&ctx.tx, cid)?;
        let old = card.get("status").cloned().unwrap_or(Value::Null);
        let new = if self.complete(&ctx.tx, cid)? {
            let open = matches!(self.state(&ctx.tx, cid)?.as_deref(), Some("todo" | "doing" | "done"));
            if ctx.person || before == Some("done") || !open {
                return Ok(None);
            }
            json!(lanes::landing(&self.lanes(), "final"))
        } else {
            let evs = self.events(&ctx.tx, cid)?;
            let pin = evs.iter().rev().find(|e| e.get("changes").is_some_and(|c| c.get("status").is_some()));
            if old.is_null() || pin.and_then(|e| e.get("held")) != Some(&json!(true)) {
                return Ok(None);
            }
            Value::Null
        };
        card.insert("status".into(), new.clone());
        self.store_card(ctx, &card)?;
        Ok(Some(json!([old, new])))
    }

    /// Keeps card `cid` out of the Final that `hold_final` gave it (`pin`, its answer) when a move there would be refused (see `require_proof`), so a new text is always saved and never closes what waits for the person or for a proof: the card stays in the column it was pinned to, or goes to where Doing cards land. Returns the change of `status` as `hold_final` does.
    fn hold_back(&self, ctx: &mut WriteCtx, cid: &str, before: Option<&str>, pin: Option<Value>) -> Result<Option<Value>> {
        let Some(held) = pin.as_ref().filter(|p| !p[1].is_null()) else { return Ok(pin) };
        if self.require_proof(ctx, cid, before).is_ok() {
            return Ok(pin);
        }
        let old = held[0].clone();
        let to = if old.is_null() { json!(lanes::landing(&self.lanes(), "doing")) } else { old.clone() };
        let (mut card, _, _) = self.read_card(&ctx.tx, cid)?;
        card.insert("status".into(), to.clone());
        self.store_card(ctx, &card)?;
        Ok((old != to).then(|| json!([old, to])))
    }

    /// Logs the change of `status` that `hold_final` returned in a `set` event by `by`, with `held` true when it pinned the card; does nothing for None.
    pub(super) fn log_pin(&self, ctx: &WriteCtx, cid: &str, pin: Option<Value>, by: &str, src: Option<&str>) -> Result<()> {
        let Some(pin) = pin else { return Ok(()) };
        let extra = if pin[1].is_null() { vec![] } else { vec![("held", json!(true))] };
        self.append_event(ctx, cid, by, "set", Some(Map::from_iter([("status".to_string(), pin)])), None, extra, src)?;
        Ok(())
    }

    /// Returns the derived state of card `cid` (todo, blocked, doing, final or done) as read on `conn`, with the last text devboard knows: ticks made straight in the file count only once their edit is logged (see `record_edit`), so no write takes them for the state the card already had.
    pub(super) fn state(&self, conn: &Connection, cid: &str) -> Result<Option<String>> {
        match self.known_md(conn, cid)? {
            Some(md) => self.state_with(conn, cid, &decode(&md)),
            None => Ok(crate::store::read::state_of(&self.view(conn, cid)?).map(str::to_string)),
        }
    }

    /// Returns the references of card `cid` (see `is_ref`, in card order) with no passing `verified` event logged after the card's last change, a change being its `create`, `set`, `check` or `items` event.
    pub fn unproven(&self, conn: &Connection, cid: &str) -> Result<Vec<String>> {
        let (card, _, _) = self.read_card(conn, cid)?;
        let refs: Vec<String> = card.get("refs").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).filter(|r| crate::model::card::is_ref(r)).map(str::to_string).collect()).unwrap_or_default();
        if refs.is_empty() {
            return Ok(refs);
        }
        let last: i64 = conn
            .query_row(
                "SELECT COALESCE(MAX(seq), 0) FROM events WHERE board = ?1 AND card = ?2 AND kind IN ('create', 'set', 'check', 'items')",
                params![self.id, cid],
                |r| r.get(0),
            )
            .map_err(sql_err)?;
        let mut st = conn.prepare("SELECT line FROM events WHERE board = ?1 AND card = ?2 AND kind = 'verified' AND seq > ?3").map_err(sql_err)?;
        let proven: Vec<String> = st
            .query_map(params![self.id, cid, last], |r| r.get::<_, String>(0))
            .map_err(sql_err)?
            .filter_map(|l| l.ok().and_then(|l| serde_json::from_str::<Value>(&l).ok()))
            .filter(|e| e.get("ok") == Some(&Value::Bool(true)))
            .filter_map(|e| e.get("ref").and_then(Value::as_str).map(str::to_string))
            .collect();
        Ok(refs.into_iter().filter(|r| !proven.contains(r)).collect())
    }

    /// Checks card `cid` like `require_proof` after a write that ticked its checklist, `had_open` being whether it had open items (see `open_items`) before the write. An agent's tick that leaves items open passes even when the progress alone (90 or more) takes the card to Final, and the tick that closes the last one is checked as an entry into Final although the card was already there.
    pub(super) fn require_tick(&self, ctx: &mut WriteCtx, cid: &str, before: Option<&str>, had_open: bool) -> Result<()> {
        if ctx.person {
            return self.require_proof(ctx, cid, before);
        }
        let in_final = self.state(&ctx.tx, cid)?.as_deref() == Some("final");
        if in_final && !self.open_items(&ctx.tx, cid)?.is_empty() {
            return Ok(());
        }
        self.require_proof(ctx, cid, before.filter(|b| !had_open || *b != "final"))
    }

    /// Checks card `cid`, read in the open transaction after a write, when it has entered Final or Done from state `before`: fails with `card <cid> has a divergence waiting for the person: #<n> (they accept or refuse it on the card)` while one of its divergences is unanswered; then, in Done, with the open questions to the person (a person who moves it gets a warning instead); then, for open checklist items no divergence names (see `open_items`), fails with `card <cid> has open checklist items before <state>: #<n> <item>; ... (tick each with devboard check <cid> <n>, or declare the gap with devboard diverge <cid> --item <n> "<why>")`, or, when a person writes (`WriteCtx::person`), passes and adds the notice `card <cid> is in <state> with open checklist items: #<n> <item>; ...` to the context's warnings; last, fails with `card <cid> needs proof before <state>: <refs> (run devboard verify <cid>)` while one of its references is unproven (see `unproven`). Any other write, and a card with none of these, passes.
    pub(super) fn require_proof(&self, ctx: &mut WriteCtx, cid: &str, before: Option<&str>) -> Result<()> {
        let conn = &ctx.tx;
        let after = self.state(conn, cid)?;
        let Some(after) = after.filter(|a| (a == "final" || a == "done") && before != Some(a.as_str())) else { return Ok(()) };
        self.require_answered(conn, cid)?;
        let asks = if after == "done" { self.open_questions(conn, cid)? } else { Vec::new() };
        if !asks.is_empty() {
            let ns = asks.iter().map(|n| format!("#{n}")).collect::<Vec<_>>().join(", ");
            if !ctx.person {
                return Err(BoardError::Usage(format!(
                    "card {cid} still asks the person something: {ns} (wait for the answer; if they gave it in the chat, record it with devboard reply {cid} {} \"<their answer>\")",
                    asks[0]
                )));
            }
            ctx.warnings.push(format!("card {cid} is in done with a question still open: {ns}"));
        }
        let items = self.open_items(&ctx.tx, cid)?;
        if !items.is_empty() {
            let list = items.iter().map(|(n, t)| format!("#{n} {t}")).collect::<Vec<_>>().join("; ");
            if !ctx.person {
                return Err(BoardError::Usage(format!(
                    "card {cid} has open checklist items before {after}: {list} (tick each with devboard check {cid} <n>, or declare the gap with devboard diverge {cid} --item <n> \"<why>\")"
                )));
            }
            ctx.warnings.push(format!("card {cid} is in {after} with open checklist items: {list}"));
        }
        self.require_proven(&ctx.tx, cid, &after)
    }

    /// Fails with `card <cid> has a divergence waiting for the person: #<n> (they accept or refuse it on the card)` while one of the divergences of card `cid` is unanswered and, for one they refused, with what to do next (see `divergences`).
    pub(super) fn require_answered(&self, conn: &Connection, cid: &str) -> Result<()> {
        let held = self.divergences(conn, cid)?;
        let ns: Vec<String> = held.iter().filter(|d| !d.1).map(|d| format!("#{}", d.0)).collect();
        if !ns.is_empty() {
            return Err(BoardError::Usage(format!("card {cid} has a divergence waiting for the person: {} (they accept or refuse it on the card)", ns.join(", "))));
        }
        let Some((n, _, item)) = held.last() else { return Ok(()) };
        let item = item.as_i64().map(|i| format!(" --item {i}")).unwrap_or_default();
        Err(BoardError::Usage(format!("the person refused divergence #{n} of card {cid}: deliver what they asked for, or change it, and ask again with devboard diverge {cid}{item} \"<what you deliver now>\"; only their yes releases the card")))
    }

    /// Fails with `card <cid> needs proof before <after>: <references> (run devboard verify <cid>)` when a reference of card `cid` has no proof (see `unproven`).
    pub(super) fn require_proven(&self, conn: &Connection, cid: &str, after: &str) -> Result<()> {
        let missing = self.unproven(conn, cid)?;
        if missing.is_empty() {
            return Ok(());
        }
        Err(BoardError::Usage(format!("card {cid} needs proof before {after}: {} (run devboard verify {cid})", missing.join(", "))))
    }

    /// Returns the open checklist items of card `cid` as (number, text), 1-based in text order, leaving out the items a divergence names (a `diverged` event with that `item`, whose number follows the items removed after it, see `remove_items`).
    pub fn open_items(&self, conn: &Connection, cid: &str) -> Result<Vec<(i64, String)>> {
        let (_, md, _) = self.read_card(conn, cid)?;
        let mut st = conn
            .prepare("SELECT CAST(json_extract(line, '$.item') AS INTEGER), kind = 'diverged' FROM events WHERE board = ?1 AND card = ?2 AND json_extract(line, '$.item') IS NOT NULL AND (kind = 'diverged' OR (kind = 'items' AND json_extract(line, '$.removed') IS NOT NULL)) ORDER BY seq")
            .map_err(sql_err)?;
        let mut excused: Vec<i64> = Vec::new();
        for (n, diverged) in st.query_map(params![self.id, cid], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, bool>(1)?))).map_err(sql_err)?.flatten() {
            if diverged {
                excused.push(n);
            } else {
                excused.retain(|x| *x != n);
                excused.iter_mut().filter(|x| **x > n).for_each(|x| *x -= 1);
            }
        }
        Ok(derive::checklist(&md)
            .into_iter()
            .enumerate()
            .map(|(i, (_, done, text))| (i as i64 + 1, done, text))
            .filter(|(n, done, _)| !done && !excused.contains(n))
            .map(|(n, _, text)| (n, text))
            .collect())
    }

    /// Logs a `verified` event on card `cid` with the reference `r`, whether it passed (`ok`) and the `extra` keys of the result, without changing the card; fails like `note` for a missing card.
    pub fn verified(&self, db: &mut Db, cid: &str, r: &str, ok: bool, by: &str, mut extra: Vec<(&str, Value)>) -> Result<()> {
        extra.insert(0, ("ok", json!(ok)));
        extra.insert(0, ("ref", json!(r)));
        self.log(db, cid, "verified", by, extra)
    }

    /// Logs an event of kind `kind` with the `extra` keys on card `cid` without changing the card; fails like `note` for a missing card or a blank writer.
    pub fn log(&self, db: &mut Db, cid: &str, kind: &str, by: &str, extra: Vec<(&str, Value)>) -> Result<()> {
        let by = check_by(by)?;
        db.write(|ctx| {
            self.read_card(&ctx.tx, cid)?;
            self.append_event(ctx, cid, &by, kind, None, None, extra, None)?;
            Ok(())
        })
    }

    /// Returns the divergences of card `cid` that hold it, the messages its `diverged` events name, by who asked and when (`of`), else by number, as (number, whether the person refused it, its item or null). What counts is the last answer of the person (see `talk::person`) or, without one, the last answer that is not `to_confirm`, as versions that did not check it recorded; one asked here that other people answered (see `owner::theirs`) waits for the person here. Without an answer, or with none after the last correction of the question, it waits; an answer that is a no (see `talk::refuses`) holds the card until the person says yes to it or to a later divergence on the same item.
    pub(crate) fn divergences(&self, conn: &Connection, cid: &str) -> Result<Vec<(i64, bool, Value)>> {
        let evs = self.events(conn, cid)?;
        let diverged: Vec<&Map<String, Value>> = evs.iter().filter(|e| e.get("kind").is_some_and(|k| k == "diverged")).collect();
        let mine = |v: &Value| v.as_object().is_none_or(|v| crate::store::owner::theirs(v).is_none());
        let mut held: Vec<(i64, bool, Value)> = Vec::new();
        for m in crate::store::read::messages_of(&evs) {
            let Some(e) = diverged.iter().find(|e| e.get("of").map_or_else(|| e.get("n") == m.get("n"), |of| m["ts"] == of["ts"] && m["by"] == of["by"])) else { continue };
            let own = crate::store::owner::theirs(&m).is_none();
            let whole = json!(m);
            let said: Vec<&Value> = m["replies"].as_array().into_iter().flatten().filter(|r| r["to_confirm"] != true && crate::store::read::settles(&whole, r) && (!own || mine(r))).collect();
            let item = e.get("item").cloned().unwrap_or(Value::Null);
            match said.iter().rfind(|r| crate::store::talk::person(r)).or(said.last()).map(|r| crate::store::talk::refused(r)) {
                Some(false) => held.retain(|(_, refused, i)| !(*refused && *i == item)),
                no => held.push((m["n"].as_i64().unwrap_or(0), no.is_some(), item)),
            }
        }
        Ok(held)
    }

    /// Returns the numbers of the divergences that hold card `cid` (see `divergences`).
    pub(crate) fn open_divergences(&self, conn: &Connection, cid: &str) -> Result<Vec<i64>> {
        Ok(self.divergences(conn, cid)?.into_iter().map(|d| d.0).collect())
    }

    /// Returns the numbers of the open questions of card `cid` to the person, in order.
    fn open_questions(&self, conn: &Connection, cid: &str) -> Result<Vec<i64>> {
        let mut st = conn.prepare("SELECT n FROM messages WHERE board = ?1 AND card = ?2 AND to_ = 'user' AND open = 1 ORDER BY n").map_err(sql_err)?;
        let ns = st.query_map(params![self.id, cid], |r| r.get(0)).map_err(sql_err)?.collect::<rusqlite::Result<_>>().map_err(sql_err)?;
        Ok(ns)
    }

    /// Logs a milestone on a card, whose view then has the time of the note as `updated` (see `mark_stale`); fails with `note is empty` for blank text.
    pub fn note(&self, db: &mut Db, cid: &str, text: &str, by: &str, src: Option<&str>) -> Result<Map<String, Value>> {
        let by = check_by(by)?;
        let text = text.trim();
        if text.is_empty() {
            return Err(BoardError::Usage("note is empty".into()));
        }
        db.write(|ctx| {
            self.read_card(&ctx.tx, cid)?;
            self.append_event(ctx, cid, &by, "note", None, Some(text), vec![], src)?;
            Ok(())
        })?;
        self.view(&db.conn, cid)
    }

    /// Replaces a card's text with `text`, updates `updated` and logs a `text` event carrying the new text as `md` and the one it replaced as `was`, so any earlier version can be written back, with the names of the sections that changed as its note (see `derive::changed_sections`); an agent's text that completes the card takes it to Final, not Done (see `hold_final`), or leaves it open while Final would be refused (see `hold_back`), and `next` follows Done (see `carry_next`); an agent's text neither starts a card that waits for a yes, nor ticks an item of a started one, nor leaves it waiting (see `require_yes`); writes nothing when the text is the same, and fails like `note` for a missing card.
    pub fn rewrite(&self, db: &mut Db, cid: &str, text: &str, by: &str, src: Option<&str>) -> Result<Map<String, Value>> {
        self.rewrite_with(db, cid, by, src, None, |_| Ok(text.to_string()))?;
        self.view(&db.conn, cid)
    }

    /// Does what `rewrite` says with the text `make` returns for the current one, read in the same transaction, so what another session wrote just before is never lost; returns the text before and the one after. Writes nothing when `make` fails. With `read`, the number of the newest event of the card when `by` last read its text (0 when unknown), the text may come from an older copy: when it changed since, the event says in `lost` what it takes out of others (see `lost`).
    pub fn rewrite_with(&self, db: &mut Db, cid: &str, by: &str, src: Option<&str>, read: Option<i64>, make: impl FnOnce(&str) -> Result<String>) -> Result<(String, String)> {
        let by = check_by(by)?;
        db.write(|ctx| {
            let (mut card, md, _) = self.read_card(&ctx.tx, cid)?;
            let text = make(&md)?;
            if md == text {
                return Ok((md, text));
            }
            let was = self.state(&ctx.tx, cid)?;
            let wait = self.before_yes(ctx, cid)?;
            let ticked = |t: &str| derive::checklist(t).into_iter().filter(|i| i.1).map(|i| i.2).collect::<std::collections::HashSet<_>>();
            if !ticked(&text).is_subset(&ticked(&md)) {
                self.refuse_work(ctx, cid, &wait)?;
            }
            card.insert("updated".into(), json!(now()));
            self.store_card(ctx, &card)?;
            self.write_card_md(ctx, cid, &text)?;
            let pin = self.hold_final(ctx, cid, was.as_deref())?;
            let pin = self.hold_back(ctx, cid, was.as_deref(), pin)?;
            let parts = derive::changed_sections(&md, &text).join(", ");
            let mut extra = vec![("md", json!(text)), ("was", json!(md))];
            if read.is_some_and(|n| self.text_seq(&ctx.tx, cid).is_ok_and(|now| now > n)) {
                let lost = self.lost(&ctx.tx, cid, &md, &text, &by, session(ctx).as_deref())?;
                extra.extend((!lost.is_empty()).then(|| ("lost", json!(lost))));
            }
            self.append_event(ctx, cid, &by, "text", None, Some(&parts).filter(|p| !p.is_empty()).map(String::as_str), extra, src)?;
            self.log_pin(ctx, cid, pin, &by, src)?;
            self.carry_next(ctx, cid, was.as_deref(), &by, src)?;
            self.require_yes(ctx, cid, wait, &by)?;
            Ok((md, text))
        })
    }

    /// Adds `to` (`<board>:<card>` or `<board>/<card>`) to the card's `related` list, or removes it with `on` false, through `set` (a `set` event with the list before and after); fails with `a card cannot be related to itself`, and writes nothing when the list stays the same.
    pub fn relate(&self, db: &mut Db, cid: &str, to: &str, on: bool, by: &str, src: Option<&str>) -> Result<Map<String, Value>> {
        let to = crate::special::parse_ref(to)?;
        if to == format!("{}:{cid}", self.id) {
            return Err(BoardError::Usage("a card cannot be related to itself".into()));
        }
        db.batch(|db| {
            let (card, _, _) = self.read_card(&db.conn, cid)?;
            let mut list: Vec<Value> = card.get("related").and_then(Value::as_array).cloned().unwrap_or_default();
            list.retain(|r| r.as_str() != Some(to.as_str()));
            if on {
                list.push(json!(to));
            }
            let mut changes = Map::new();
            changes.insert("related".into(), Value::Array(list));
            Ok(self.set(db, cid, changes, None, by, None, src)?.0)
        })
    }

    /// Adds checklist items to a card's text (see `derive::add_items`), updates `updated` and logs an `items` event with the note `+ <item>` per item (joined by `; `) and `items`, the list; a card the new items take out of Done gets its `next` back (see `carry_next`) and one held in Final goes back to follow its checklist (see `hold_final`); fails with `no checklist item to add` when every item is blank and like `note` for a missing card.
    pub fn add_items(&self, db: &mut Db, cid: &str, items: &[String], by: &str, src: Option<&str>) -> Result<Map<String, Value>> {
        let by = check_by(by)?;
        let items: Vec<String> = items.iter().map(|i| i.trim().to_string()).filter(|i| !i.is_empty()).collect();
        if items.is_empty() {
            return Err(BoardError::Usage("no checklist item to add".into()));
        }
        db.write(|ctx| {
            let (mut card, md, _) = self.read_card(&ctx.tx, cid)?;
            let was = self.state(&ctx.tx, cid)?;
            let wait = self.before_yes(ctx, cid)?;
            card.insert("updated".into(), json!(now()));
            self.store_card(ctx, &card)?;
            self.write_card_md(ctx, cid, &derive::add_items(&md, &items))?;
            let pin = self.hold_final(ctx, cid, was.as_deref())?;
            let note = items.iter().map(|i| format!("+ {i}")).collect::<Vec<_>>().join("; ");
            self.append_event(ctx, cid, &by, "items", None, Some(&note), vec![("items", json!(items))], src)?;
            self.log_pin(ctx, cid, pin, &by, src)?;
            self.carry_next(ctx, cid, was.as_deref(), &by, src)?;
            self.require_yes(ctx, cid, wait, &by)
        })?;
        self.view(&db.conn, cid)
    }

    /// Replaces the text of the checklist items `texts`, each as (number from 1, new text) and applied in order (see `derive::retext`), without touching their ticks, updates `updated` and logs one `items` event per item changed with the note `<n>: <old> → <new>`, `item` and `text`, the pair [old, new]. All are written or none is; an item that already has that text is left out, and nothing is written when all do. Fails like `derive::retext` for a bad number or text and like `note` for a missing card.
    pub fn set_items(&self, db: &mut Db, cid: &str, texts: &[(i64, String)], by: &str, src: Option<&str>) -> Result<Map<String, Value>> {
        let by = check_by(by)?;
        db.write(|ctx| {
            let (mut card, mut md, _) = self.read_card(&ctx.tx, cid)?;
            let mut changed = Vec::new();
            for (n, text) in texts {
                let (new_md, old) = derive::retext(&md, *n, text)?;
                if old != text.trim() {
                    changed.push((*n, old, text.trim()));
                    md = new_md;
                }
            }
            if changed.is_empty() {
                return Ok(());
            }
            let wait = self.before_yes(ctx, cid)?;
            card.insert("updated".into(), json!(now()));
            self.store_card(ctx, &card)?;
            self.write_card_md(ctx, cid, &md)?;
            for (n, old, new) in changed {
                self.append_event(ctx, cid, &by, "items", None, Some(&format!("{n}: {old} → {new}")), vec![("item", json!(n)), ("text", json!([old, new]))], src)?;
            }
            self.require_yes(ctx, cid, wait, &by)
        })?;
        self.view(&db.conn, cid)
    }

    /// Takes the checklist items `ns` (numbers from 1, as they are before the call) out of a card's text (see `derive::remove_item`), all of them or none, updates `updated` and logs one `items` event per item, the last one first, with the note `- <item>`, `item` and `removed`, its text, so the history keeps it. A card whose other items are all ticked is then complete, with the checks and the column of a tick (see `check_all`). Fails when no item would be left, when another agent holds one of them, for a number out of range and like `note` for a missing card.
    pub fn remove_items(&self, db: &mut Db, cid: &str, ns: &[i64], by: &str, src: Option<&str>) -> Result<Map<String, Value>> {
        let by = check_by(by)?;
        let mut ns = ns.to_vec();
        ns.sort_unstable_by(|a, b| b.cmp(a));
        ns.dedup();
        db.write(|ctx| {
            let (mut card, mut md, _) = self.read_card(&ctx.tx, cid)?;
            let claims = crate::store::claims::claims_of(&self.events(&ctx.tx, cid)?);
            let mut gone = Vec::new();
            for n in &ns {
                let (new_md, text) = derive::remove_item(&md, *n)?;
                if let Some(c) = claims.iter().find(|c| c.agent != by && c.item.as_deref() == Some(text.as_str())) {
                    return Err(BoardError::Usage(format!("{} works on item {n} of card {cid}; nothing was removed", c.agent)));
                }
                gone.push((*n, text));
                md = new_md;
            }
            if derive::checklist(&md).is_empty() {
                return Err(BoardError::Usage(format!("card {cid} would have no checklist; correct the item instead: devboard set {cid} --item-text <n> \"...\"")));
            }
            let was = self.state(&ctx.tx, cid)?;
            let wait = self.before_yes(ctx, cid)?;
            self.refuse_work(ctx, cid, &wait)?;
            let had_open = !self.open_items(&ctx.tx, cid)?.is_empty();
            card.insert("updated".into(), json!(now()));
            self.store_card(ctx, &card)?;
            self.write_card_md(ctx, cid, &md)?;
            for (n, text) in gone {
                self.append_event(ctx, cid, &by, "items", None, Some(&format!("- {text}")), vec![("item", json!(n)), ("removed", json!(text))], src)?;
            }
            let pin = self.hold_final(ctx, cid, was.as_deref())?;
            self.require_tick(ctx, cid, was.as_deref(), had_open)?;
            self.log_pin(ctx, cid, pin, &by, src)?;
            self.carry_next(ctx, cid, was.as_deref(), &by, src)?;
            self.require_yes(ctx, cid, wait, &by)
        })?;
        self.view(&db.conn, cid)
    }

    /// Corrects a note `by`, or the agent session `session`, left on a card: the last one, or the only one that has `part` in it when `part` is not empty. The history keeps the old note, and a new `note` event has the text `text` with `fixes`, the time of the old one, and `was`, its text (see `read::with_fixes`). Notes an automatic record wrote do not count. Returns the text the note had. Fails with `note is empty` for blank text, when there is no such note, when several have `part`, when the note already says `text`, and like `note` for a missing card.
    #[allow(clippy::too_many_arguments)]
    pub fn renote(&self, db: &mut Db, cid: &str, part: &str, text: &str, by: &str, session: Option<&str>, src: Option<&str>) -> Result<String> {
        let by = check_by(by)?;
        let text = text.trim();
        if text.is_empty() {
            return Err(BoardError::Usage("note is empty".into()));
        }
        db.write(|ctx| {
            self.read_card(&ctx.tx, cid)?;
            let get = |e: &Map<String, Value>, k: &str| e.get(k).and_then(Value::as_str).unwrap_or("").to_string();
            let mut mine = crate::store::read::with_fixes(self.events(&ctx.tx, cid)?);
            mine.retain(|e| get(e, "kind") == "note" && !e.contains_key("auto") && (get(e, "by") == by || session.is_some_and(|s| get(e, "session") == s)) && get(e, "note").contains(part));
            let old = match mine.as_slice() {
                [] => return Err(BoardError::Usage(format!("no note of yours on card {cid}{}", if part.is_empty() { String::new() } else { format!(" with {part:?} in it") }))),
                [.., last] if part.is_empty() => last,
                [one] => one,
                many => return Err(BoardError::Usage(format!("{} notes of yours on card {cid} have {part:?} in them; give a longer part", many.len()))),
            };
            let was = get(old, "note");
            if was == text {
                return Err(BoardError::Usage("the note already says that".into()));
            }
            self.append_event(ctx, cid, &by, "note", None, Some(text), vec![("fixes", old["ts"].clone()), ("was", json!(was))], src)?;
            Ok(was)
        })
    }

    /// Ticks (or unticks) checklist item `n` (1-based) of a card: `check_all` with one item.
    #[allow(clippy::too_many_arguments)]
    pub fn check(&self, db: &mut Db, cid: &str, n: i64, done: bool, by: &str, etag: Option<&str>, src: Option<&str>) -> Result<Map<String, Value>> {
        self.check_all(db, cid, &[n], done, by, etag, src)
    }

    /// Ticks (or unticks) the checklist items `ns` (1-based) in the card text, all of them or none: a number out of range writes nothing. Items that already have that state are left out, and nothing is written when all do; otherwise updates the text and `updated` and logs one `check` event per item changed (see `log_ticks`). An agent's tick that completes the card takes it to Final, not Done (see `hold_final`), and `next` follows Done (see `carry_next`). An agent's tick does not start a card that waits for a yes (see `require_yes`), and an agent ticks nothing on a started one that waits (see `refuse_work`).
    #[allow(clippy::too_many_arguments)]
    pub fn check_all(&self, db: &mut Db, cid: &str, ns: &[i64], done: bool, by: &str, etag: Option<&str>, src: Option<&str>) -> Result<Map<String, Value>> {
        let by = check_by(by)?;
        db.write(|ctx| {
            self.guard(&ctx.tx, cid, etag)?;
            let (mut card, md, _) = self.read_card(&ctx.tx, cid)?;
            let (new_md, ticks) = tick(&card, &md, ns, done)?;
            if ticks.is_empty() {
                return Ok(());
            }
            let was = self.state(&ctx.tx, cid)?;
            let wait = self.before_yes(ctx, cid)?;
            self.refuse_work(ctx, cid, &wait)?;
            let had_open = !self.open_items(&ctx.tx, cid)?.is_empty();
            card.insert("updated".into(), json!(now()));
            self.store_card(ctx, &card)?;
            self.write_card_md(ctx, cid, &new_md)?;
            let pin = self.hold_final(ctx, cid, was.as_deref())?;
            self.require_tick(ctx, cid, was.as_deref(), had_open)?;
            self.log_ticks(ctx, cid, ticks, done, &by, src)?;
            self.log_pin(ctx, cid, pin, &by, src)?;
            self.carry_next(ctx, cid, was.as_deref(), &by, src)?;
            self.require_yes(ctx, cid, wait, &by)
        })?;
        self.view(&db.conn, cid)
    }

    /// Logs one `check` event by `by` for each of `ticks` (see `tick`), with the note `[x] <item>` or `[ ] <item>`, item, done and progress [before, after].
    pub(super) fn log_ticks(&self, ctx: &WriteCtx, cid: &str, ticks: Vec<Tick>, done: bool, by: &str, src: Option<&str>) -> Result<()> {
        let mark = if done { 'x' } else { ' ' };
        for t in ticks {
            let extra = vec![("item", json!(t.n)), ("done", json!(done)), ("progress", json!(t.progress))];
            self.append_event(ctx, cid, by, "check", None, Some(&format!("[{mark}] {}", t.text)), extra, src)?;
        }
        Ok(())
    }

    /// Pins a card to a column (a drag): with `rank` and the card's current column, only the rank changes so an automatic column stays automatic; leaving a column that stands for blocked for one that does not also clears blocked and waiting in the same event; fails with `status must be one of <column keys>` for a column the board does not have (a base status is always accepted).
    #[allow(clippy::too_many_arguments)]
    pub fn move_(&self, db: &mut Db, cid: &str, status: &str, by: &str, etag: Option<&str>, src: Option<&str>, rank: Option<Value>) -> Result<Map<String, Value>> {
        let ls = self.lanes();
        let target = match ls.iter().find(|l| l.key == status) {
            Some(l) => l.status.clone(),
            None if COLUMNS.contains(&status) => Some(status.to_string()),
            None => {
                let keys: Vec<&str> = ls.iter().map(|l| l.key.as_str()).collect();
                return Err(BoardError::Usage(format!("status must be one of {}", keys.join(", "))));
            }
        };
        let view = self.view(&db.conn, cid)?;
        let column = view.get("column").and_then(Value::as_str).unwrap_or("").to_string();
        let mut changes = Map::new();
        if !(rank.is_some() && status == column) {
            changes.insert("status".into(), json!(status));
        }
        if let Some(r) = rank {
            changes.insert("rank".into(), r);
        }
        if target.as_deref() != Some("blocked") && crate::store::read::state_of(&view) == Some("blocked") {
            changes.insert("blocked".into(), Value::Null);
            changes.insert("waiting".into(), Value::Null);
        }
        Ok(self.set(db, cid, changes, None, by, etag, src)?.0)
    }
}

pub(super) struct Tick {
    n: i64,
    text: String,
    progress: [Option<i64>; 2],
}

/// Returns card text `md` with the checklist items `ns` (1-based) set to `done`, and each item whose state that changed, in the order given, with its text and the progress of `card` before and after it; fails like `derive::toggle` when a number is out of range.
pub(super) fn tick(card: &Map<String, Value>, md: &str, ns: &[i64], done: bool) -> Result<(String, Vec<Tick>)> {
    let mut md = md.to_string();
    let mut ticks = Vec::new();
    for n in ns {
        let (new_md, text) = derive::toggle(&md, *n, done)?;
        if new_md != md {
            ticks.push(Tick { n: *n, text, progress: [derive::progress(card, &md), derive::progress(card, &new_md)] });
            md = new_md;
        }
    }
    Ok((md, ticks))
}

/// Returns the etag of a card: the first 12 hex digits of sha1(canonical card bytes + NUL + text bytes).
pub fn etag_of(json: &[u8], md: &[u8]) -> String {
    use sha1::{Digest, Sha1};
    let mut h = Sha1::new();
    h.update(json);
    h.update(b"\0");
    h.update(md);
    let hex: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
    hex[..12].to_string()
}

/// Returns whether event `ev` is of a kind the window of the app signs (see `prove`): an approval, a message, an answer, the correction of one, a note, a change of the columns, and what creates a card or sets its status, its start, the card it is under or its kind. Not one of the sync, nor one that already has a `proof`, which on the note of a step is the list of what proves it.
fn signable(ev: &Map<String, Value>) -> bool {
    let of = ev.contains_key("approval") || ev.get("kind").and_then(Value::as_str).is_some_and(|k| matches!(k, "message" | "reply" | "reword" | "note" | "columns" | "create")) || ev.get("changes").is_some_and(|c| ["status", "started", "parent", "kind"].iter().any(|k| c.get(k).is_some()));
    of && !ev.contains_key("proof") && ev.get("by") != Some(&json!("sync"))
}

/// Adds to event `ev` of card `card` (empty for the board itself) of board `board` the `proof` that the window of the app wrote it (see `window::prove`), which AnyBoard Cloud checks, when it is one the window signs (see `signable`). Does nothing for a write of anyone else, nor in the Cloud itself.
fn prove(ctx: &WriteCtx, board: &str, card: &str, ev: &mut Map<String, Value>) {
    if ctx.window && ctx.person && signable(ev) && !crate::store::owner::behind(&ctx.tx) {
        if let Some(p) = crate::window::prove(ctx.home, board, card, ev) {
            ev.insert("proof".into(), json!(p));
        }
    }
}

/// Appends a board-level event (card `''`) with keys ts, by, kind, then `payload` and `owner`, the person this data root writes as (absent when unknown and on the events of the sync itself), in the open transaction; card readers, history and export skip these events. Returns the new `seq`.
pub fn append_board_event(ctx: &WriteCtx, board: &str, kind: &str, payload: Map<String, Value>, by: &str) -> Result<i64> {
    let mut ev = Map::new();
    ev.insert("ts".into(), json!(now()));
    ev.insert("by".into(), json!(by));
    ev.insert("kind".into(), json!(kind));
    ev.extend(payload);
    if let Some(o) = crate::store::owner::me(&ctx.tx).filter(|_| by != "sync") {
        ev.insert("owner".into(), json!(o));
    }
    prove(ctx, board, "", &mut ev);
    insert_event(&ctx.tx, board, "", &ev, None)?;
    Ok(ctx.tx.last_insert_rowid())
}

/// Changes the metadata of board `bid` with `f`, read and written in the transaction of `ctx`, so a setting another process or a sync just wrote is never put back; writes nothing when `f` fails. Returns the new metadata and what `f` returns; fails with `NotFound` for an unknown board.
pub(crate) fn edit_meta<T>(ctx: &WriteCtx, bid: &str, f: impl FnOnce(&mut Map<String, Value>) -> Result<T>) -> Result<(Map<String, Value>, T)> {
    let mut meta = Board::open(ctx.tx, Path::new(""), bid)?.meta;
    let out = f(&mut meta)?;
    ctx.tx.execute("UPDATE boards SET meta_json = ?1 WHERE id = ?2", params![pretty(&Value::Object(meta.clone())) + "\n", bid]).map_err(sql_err)?;
    Ok((meta, out))
}

/// Inserts one event (as compact JSON, or the given original `line`) into the history and updates the projections it affects: open messages and answers, the active claim, and the current attachments. A new event (no `line`) whose compact JSON is already in the history of that card gets `"again": k` added, with k the smallest number from 1 that makes its line unique there, so two identical actions in the same second stay two events through a sync; a given `line` is stored as it is.
pub fn insert_event(conn: &Connection, board: &str, cid: &str, ev: &Map<String, Value>, line: Option<&str>) -> Result<()> {
    let text = match line {
        Some(l) => l.to_string(),
        None => {
            let mut text = json_text(&Value::Object(ev.clone()));
            let mut copy = ev.clone();
            for k in 1.. {
                let known: Option<i64> = conn.query_row("SELECT 1 FROM events WHERE board = ?1 AND card = ?2 AND line = ?3", params![board, cid, text], |r| r.get(0)).optional().map_err(sql_err)?;
                if known.is_none() {
                    break;
                }
                copy.insert("again".into(), json!(k));
                text = json_text(&Value::Object(copy.clone()));
            }
            text
        }
    };
    let s = |k: &str| ev.get(k).and_then(Value::as_str).map(str::to_string);
    conn.execute(
        "INSERT INTO events (board, card, ts, by_, kind, line) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![board, cid, s("ts"), s("by"), s("kind"), text],
    )
    .map_err(sql_err)?;
    crate::store::owner::sent(conn, conn.last_insert_rowid())?;
    project(conn, board, cid, ev)
}

/// Writes the message rows of card `cid` again from its whole history (see `read::said_of`), for a history that came from another machine, where a number may name another message.
pub fn retell(conn: &Connection, board: &str, cid: &str) -> Result<()> {
    let mut st = conn.prepare("SELECT line FROM events WHERE board = ?1 AND card = ?2 ORDER BY seq").map_err(sql_err)?;
    let lines: Vec<String> = st.query_map(params![board, cid], |r| r.get(0)).map_err(sql_err)?.collect::<rusqlite::Result<_>>().map_err(sql_err)?;
    let evs: Vec<Map<String, Value>> = lines.iter().filter_map(|l| serde_json::from_str(l).ok()).collect();
    conn.execute("DELETE FROM messages WHERE board = ?1 AND card = ?2", params![board, cid]).map_err(sql_err)?;
    for m in crate::store::read::messages_of(&evs) {
        conn.execute(
            "INSERT OR REPLACE INTO messages (board, card, n, to_, open) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![board, cid, m["n"].as_i64(), m["to"].as_str().unwrap_or("agent"), m["open"] == true],
        )
        .map_err(sql_err)?;
    }
    Ok(())
}

/// Updates the projections for one event: `message` adds an open message (to the agent unless `to` says otherwise), `reply` closes the message it answers, unless it is `to_confirm` (one marked `reopen` opens it for the agents instead), `unsay` removes the message, `claim` and `release` change the stored claims (see `claims::project`), `attach` stores the file record and `detach` removes it.
pub fn project(conn: &Connection, board: &str, cid: &str, ev: &Map<String, Value>) -> Result<()> {
    let kind = ev.get("kind").and_then(Value::as_str).unwrap_or("");
    match kind {
        "message" => {
            if let Some(n) = ev.get("n").and_then(Value::as_i64) {
                let to = ev.get("to").and_then(Value::as_str).unwrap_or("agent");
                conn.execute(
                    "INSERT OR REPLACE INTO messages (board, card, n, to_, open) VALUES (?1, ?2, ?3, ?4, 1)",
                    params![board, cid, n, to],
                )
                .map_err(sql_err)?;
            }
        }
        "unsay" => {
            if let Some(n) = ev.get("n").and_then(Value::as_i64) {
                conn.execute("DELETE FROM messages WHERE board = ?1 AND card = ?2 AND n = ?3", params![board, cid, n]).map_err(sql_err)?;
            }
        }
        "resay" => {
            if let Some(n) = ev.get("n").and_then(Value::as_i64) {
                let to = ev.get("to").and_then(Value::as_str).unwrap_or("agent");
                let open = ev.get("open").and_then(Value::as_bool).unwrap_or(false);
                conn.execute(
                    "INSERT OR REPLACE INTO messages (board, card, n, to_, open) VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![board, cid, n, to, open as i64],
                )
                .map_err(sql_err)?;
            }
        }
        "reply" => {
            if let Some(n) = ev.get("reply_to").and_then(Value::as_i64).filter(|_| ev.get("to_confirm") != Some(&Value::Bool(true))) {
                let sql = if ev.get("reopen") == Some(&Value::Bool(true)) {
                    "UPDATE messages SET open = 1, to_ = 'agent' WHERE board = ?1 AND card = ?2 AND n = ?3"
                } else {
                    "UPDATE messages SET open = 0 WHERE board = ?1 AND card = ?2 AND n = ?3"
                };
                conn.execute(sql, params![board, cid, n]).map_err(sql_err)?;
            }
        }
        "renumber" => retell(conn, board, cid)?,
        "claim" | "release" => crate::store::claims::project(conn, board, cid, ev)?,
        "attach" => {
            if let Some(name) = ev.get("name").and_then(Value::as_str) {
                let mut rec = Map::new();
                for k in ["name", "size", "sha1", "mode", "path", "ts", "by"] {
                    rec.insert(k.into(), ev.get(k).cloned().unwrap_or(Value::Null));
                }
                for k in ["url", "place"] {
                    if let Some(v) = ev.get(k).filter(|v| k != "url" || v.as_str().is_some_and(crate::sync::opens)) {
                        rec.insert(k.into(), v.clone());
                    }
                }
                conn.execute(
                    "INSERT OR REPLACE INTO files (board, card, name, record) VALUES (?1, ?2, ?3, ?4)",
                    params![board, cid, name, Value::Object(rec).to_string()],
                )
                .map_err(sql_err)?;
            }
        }
        "detach" => {
            if let Some(name) = ev.get("name").and_then(Value::as_str) {
                conn.execute("DELETE FROM files WHERE board = ?1 AND card = ?2 AND name = ?3 AND coalesce(json_extract(record, '$.sha1') = ?4, 1)", params![board, cid, name, ev.get("sha1").and_then(Value::as_str)])
                    .map_err(sql_err)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// Returns whether event `e` of a card put line `l`, without the spaces around it, in its text: a `text` event that has it and did not before, the tick of that item or the event that added it.
pub fn brought(e: &Map<String, Value>, l: &str) -> bool {
    let has = |k: &str| e.get(k).and_then(Value::as_str).is_some_and(|t| t.lines().any(|x| x.trim() == l));
    match e.get("kind").and_then(Value::as_str) {
        Some("text") => has("md") && !has("was"),
        Some("check") => l.strip_prefix("- ").is_some_and(|i| e.get("note").and_then(Value::as_str) == Some(i)),
        Some("items") => l.strip_prefix("- [ ] ").is_some_and(|i| e.get("items").and_then(Value::as_array).is_some_and(|a| a.iter().any(|x| x == i))),
        _ => false,
    }
}

/// Returns (modification time in nanoseconds, size) of a file usable as a cache key, or None when the file is missing or its filesystem keeps whole-second times only (a change within the same second could not be told apart).
pub fn file_stamp(path: &Path) -> Option<(i64, i64)> {
    raw_stamp(path).filter(|(ns, _)| ns % 1_000_000_000 != 0)
}

/// Returns (modification time in nanoseconds, size) of a file, whatever precision its filesystem keeps, or None when it is missing.
pub fn raw_stamp(path: &Path) -> Option<(i64, i64)> {
    stamp_of(&std::fs::metadata(path).ok()?)
}

/// Returns the stamp of `raw_stamp` from a file's metadata.
pub fn stamp_of(m: &std::fs::Metadata) -> Option<(i64, i64)> {
    Some((m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos() as i64, m.len() as i64))
}

/// Returns the agent session that makes the write of `ctx`, from `DEVBOARD_SESSION`; None for a person and when it is unset or empty.
fn session(ctx: &WriteCtx) -> Option<String> {
    std::env::var("DEVBOARD_SESSION").ok().filter(|s| !ctx.person && !s.is_empty())
}

/// Returns the id under which the app running this agent session shows it: `CLAUDE_CODE_HOST_SESSION_ID` (a `local_…` session of the Claude desktop app), else `CLAUDE_CODE_REMOTE_SESSION_ID` (a `session_…` cloud session of claude.ai/code), else None; empty values count as unset.
pub fn host_session() -> Option<String> {
    ["CLAUDE_CODE_HOST_SESSION_ID", "CLAUDE_CODE_REMOTE_SESSION_ID"].iter().find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
}

/// Returns the way back to the agent session that wrote `ev` (an event, a message or an answer), or None when it names no session, or one whose id has anything but ASCII letters, digits, `_` and `-`, which a command could run: `claude://code/continue?session=<host>` for a `local_…` host (the Claude desktop app), `https://claude.ai/code/<host>` for a `session_…` or `cse_…` host (claude.ai/code), else the command that resumes the session in a terminal, `codex resume <session>` when the writer (`by`, or `agent`) starts with `codex`, otherwise `claude --resume <session>`.
pub fn back_link(ev: &Map<String, Value>) -> Option<String> {
    let get = |k: &str| ev.get(k).and_then(Value::as_str).filter(|v| !v.is_empty());
    let id = |v: &&str| !v.is_empty() && v.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    let session = get("session").filter(id)?;
    match get("host").filter(id) {
        Some(h) if h.starts_with("local_") => Some(format!("claude://code/continue?session={h}")),
        Some(h) if h.starts_with("session_") || h.starts_with("cse_") => Some(format!("https://claude.ai/code/{h}")),
        _ if get("agent").or(get("by")).is_some_and(|a| a.starts_with("codex")) => Some(format!("codex resume {session}")),
        _ => Some(format!("claude --resume {session}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_signs_what_the_person_says_and_never_the_proofs_of_a_step() {
        let signs = |v: Value| signable(v.as_object().unwrap());
        for kind in ["message", "reply", "reword", "note", "columns", "create"] {
            assert!(signs(json!({"by": "human", "kind": kind})), "{kind}");
            assert!(!signs(json!({"by": "sync", "kind": kind})), "{kind}");
        }
        assert!(!signs(json!({"by": "human", "kind": "note", "proof": ["a.png"]})) && !signs(json!({"by": "human", "kind": "check"})));
        let t = tempfile::tempdir().unwrap();
        let mut db = Db::open_rw(t.path()).unwrap();
        let b = Board::init(&mut db, "p", "P", &[], None, t.path()).unwrap();
        b.add(&mut db, "1", "1", Map::new(), None, "ana", None).unwrap();
        for (proof, proven) in [(json!("a signature"), false), (json!(["a.png"]), true)] {
            db.write(|ctx| b.append_event(ctx, "1", "ana", "note", None, Some("x"), vec![("proof", proof)], None)).unwrap();
            assert_eq!(b.proven(&db.conn, "1").unwrap(), proven);
        }
    }
}
