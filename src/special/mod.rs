pub mod rollout;
pub mod today;
pub mod userboard;

use crate::error::{BoardError, Result};
use crate::model::ids::check_id;
use crate::model::text::quoted;
use crate::store::board::{Board, ROLLOUT_PREFIX, USER_BOARD};
use crate::store::db::{sql_err, Db};
use crate::store::read::head_of;
use rollout::RolloutBoard;
use serde_json::{json, Map, Value};

pub const MISSING: &str = "source card not found (devboard unlink-card removes the link)";

pub enum AnyBoard {
    Board(Board),
    User,
    Rollout(RolloutBoard),
}

/// Opens any board by id: `rollout-…` ids are rollout ledgers, `user` is the automatic board of what is for the person, anything else is a regular board (with its linked cards).
pub fn open(db: &Db, bid: &str) -> Result<AnyBoard> {
    if bid.starts_with(ROLLOUT_PREFIX) {
        check_id("board", bid)?;
        return Ok(AnyBoard::Rollout(RolloutBoard::open(&db.home, bid)?));
    }
    if bid == USER_BOARD {
        return Ok(AnyBoard::User);
    }
    Ok(AnyBoard::Board(Board::open(&db.conn, &db.home, bid)?))
}

/// Returns the linked refs of a regular board (`<board>:<card>`, in order).
pub fn links(b: &Board) -> Vec<String> {
    b.meta.get("links").and_then(Value::as_array).map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default()
}

/// Returns the linked refs a reader of the board sees: all of them, or with `db.only` (a guest of AnyBoard Cloud) only those of the boards it may open.
pub fn visible(db: &Db, b: &Board) -> Vec<String> {
    links(b).into_iter().filter(|r| db.only.as_ref().is_none_or(|o| r.split_once(':').is_some_and(|(bid, _)| o.iter().any(|x| x == bid)))).collect()
}

/// Returns a source card view as shown on a delivery board: id `<board>:<card>`, source_board, source_id, source_title and a null rank; messages and files (objects without a column) are returned unchanged.
pub fn link_view(src: &Board, mut c: Map<String, Value>) -> Map<String, Value> {
    if !c.contains_key("column") {
        return c;
    }
    let id = c.get("id").and_then(Value::as_str).unwrap_or("").to_string();
    c.insert("id".into(), json!(format!("{}:{id}", src.id)));
    c.insert("source_board".into(), json!(src.id));
    c.insert("source_id".into(), json!(id));
    c.insert("source_title".into(), src.meta.get("title").cloned().unwrap_or(json!(src.id)));
    c.insert("rank".into(), Value::Null);
    c
}

/// Returns the view of a card linked on board `b` (see `link_view`) in a column `b` shows: a column `b` does not have, or has archived, becomes the one where cards of the same status land on `b`, todo when the source column stands for no status, and `source_column` keeps the key it has on its own board.
fn landed(b: &Board, src: &Board, c: Map<String, Value>) -> Map<String, Value> {
    let mut c = link_view(src, c);
    let Some(col) = c.get("column").and_then(Value::as_str).map(str::to_string) else { return c };
    let lanes = b.lanes();
    if lanes.iter().any(|l| l.key == col && !l.archived) {
        return c;
    }
    let status = crate::store::read::state_of(&c).unwrap_or("todo").to_string();
    let at = crate::model::lanes::landing(&lanes, &status).to_string();
    c.insert("source_column".into(), json!(col));
    c.insert("column".into(), json!(at));
    if at != status {
        c.insert("state".into(), json!(status));
    } else {
        c.remove("state");
    }
    c
}

/// Returns the placeholder shown for a link whose source card is gone: a blocked card telling to unlink it.
fn missing(r: &str) -> Map<String, Value> {
    let (bid, card) = r.split_once(':').unwrap_or((r, ""));
    json!({"id": r, "title": r, "status": "blocked", "column": "blocked", "progress": null, "blocked": MISSING,
           "source_board": bid, "source_id": card, "source_title": bid, "missing": true, "etag": "",
           "messages_open": 0, "requests_open": 0, "files_count": 0})
    .as_object()
    .cloned()
    .unwrap_or_default()
}

/// Returns where a card id of a regular board lives: None for its own cards, or the source board and card for a `<board>:<card>` id listed in its links (see `visible`); an id with `:` that is not linked, or whose board `db.only` leaves out, fails with `card <repr> is not linked on board <repr>`.
pub fn route(db: &Db, b: &Board, cid: &str) -> Result<Option<(Board, String)>> {
    let refs = visible(db, b);
    if refs.is_empty() {
        return Ok(None);
    }
    let Some((bid, card)) = cid.split_once(':') else { return Ok(None) };
    if !refs.iter().any(|r| r == cid) {
        return Err(BoardError::NotFound(format!("card {} is not linked on board {}", quoted(cid), quoted(&b.id))));
    }
    Ok(Some((Board::open(&db.conn, &db.home, bid)?, card.to_string())))
}

/// Returns whether a linked ref still points to an existing card.
fn live(db: &Db, r: &str) -> bool {
    let Some((bid, card)) = r.split_once(':') else { return false };
    Board::open(&db.conn, &db.home, bid).and_then(|s| s.read_card(&db.conn, card)).is_ok()
}

/// Rewrites a board's links with `f` (the key is removed when the list ends empty) and, when they changed, logs a `links` board event by `by`, in one transaction; the event names no card, as the linked board may be hidden from who reads this one.
fn edit_links(db: &mut Db, bid: &str, by: &str, f: impl FnOnce(Vec<String>) -> Result<Vec<String>>) -> Result<usize> {
    let by = crate::model::ids::check_by(by)?;
    let home = db.home.clone();
    db.write(|ctx| {
        let old = links(&Board::open(ctx.tx, &home, bid)?);
        let new = f(old.clone())?;
        if new != old {
            crate::store::board::edit_meta(ctx, bid, |m| Ok(if new.is_empty() { m.remove("links") } else { m.insert("links".into(), json!(new)) }))?;
            crate::store::board::append_board_event(ctx, bid, "links", Map::new(), &by)?;
        }
        Ok(new.len())
    })
}

/// Returns a link ref in its stored form `<board>:<card>` from `board/card` or `board:card`, both parts checked; fails with `link <repr> must look like <board>/<card>`.
pub fn parse_ref(r: &str) -> Result<String> {
    let norm = r.replace('/', ":");
    let Some((bid, card)) = norm.split_once(':') else {
        return Err(BoardError::Usage(format!("link {} must look like <board>/<card>", quoted(r))));
    };
    check_id("board", bid)?;
    check_id("card", card)?;
    Ok(format!("{bid}:{card}"))
}

/// Links a card of another regular board onto `bid` (linking twice is a no-op) and returns the number of links; refuses the board itself, `user` and rollouts (`cannot link <repr>: link a card of another regular board`) and missing cards.
pub fn link(db: &mut Db, bid: &str, r: &str, by: &str) -> Result<usize> {
    let r = parse_ref(r)?;
    let (src, card) = r.split_once(':').map(|(a, b)| (a.to_string(), b.to_string())).unwrap_or_default();
    if src == bid || src == USER_BOARD || src.starts_with(ROLLOUT_PREFIX) {
        return Err(BoardError::Usage(format!("cannot link {}: link a card of another regular board", quoted(&r))));
    }
    Board::open(&db.conn, &db.home, &src)?.read_card(&db.conn, &card)?;
    edit_links(db, bid, by, |mut refs| {
        if !refs.contains(&r) {
            refs.push(r.clone());
        }
        Ok(refs)
    })
}

/// Removes a link and returns the number left; fails with `<repr> is not linked on board <repr>`.
pub fn unlink(db: &mut Db, bid: &str, r: &str, by: &str) -> Result<usize> {
    let r = parse_ref(r)?;
    edit_links(db, bid, by, |refs| {
        if !refs.contains(&r) {
            return Err(BoardError::NotFound(format!("{} is not linked on board {}", quoted(&r), quoted(bid))));
        }
        Ok(refs.into_iter().filter(|x| *x != r).collect())
    })
}

/// Makes every board that links `old` link `new` in its place; a board that holds `new` itself, or links it already, only loses the old link.
pub fn relink(db: &mut Db, old: &str, new: &str, by: &str) -> Result<()> {
    let mut st = db.conn.prepare("SELECT b.id FROM boards b, json_each(b.meta_json, '$.links') j WHERE j.value = ?1").map_err(sql_err)?;
    let found: Vec<String> = st.query_map([old], |r| r.get(0)).map_err(sql_err)?.filter_map(|r| r.ok()).collect();
    drop(st);
    for bid in found {
        let own = new.split_once(':').is_some_and(|(b, _)| b == bid);
        edit_links(db, &bid, by, |refs| {
            let known = own || refs.iter().any(|r| r == new);
            Ok(refs.into_iter().filter(|r| r != old || !known).map(|r| if r == old { new.to_string() } else { r }).collect())
        })?;
    }
    Ok(())
}

/// Returns the cards related to card `cid` of board `b`: first the ones its `related` list names (`dir` out), then the cards whose list names it (`dir` in), each as {ref, dir, board, board_title, id, title, column}. With `db.only` (a guest of AnyBoard Cloud) a card of a board outside it is only {ref, dir: out, hidden: true} and one that names this card is left out; a named card that is gone is {ref, dir: out, missing: true}.
fn related_cards(db: &Db, b: &Board, cid: &str, refs: Option<&Value>) -> Result<Vec<Value>> {
    let sees = |bid: &str| db.only.as_ref().is_none_or(|o| o.iter().any(|x| x == bid));
    let card = |bid: &str, id: &str| -> Result<Map<String, Value>> {
        let ob = Board::open(&db.conn, &db.home, bid)?;
        let v = ob.view(&db.conn, id)?;
        Ok(json!({"board": bid, "board_title": ob.meta.get("title").cloned().unwrap_or(json!(bid)), "id": id, "title": v.get("title"), "column": v.get("column")}).as_object().cloned().unwrap_or_default())
    };
    let mut out = Vec::new();
    for r in refs.and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
        let (bid, id) = r.split_once(':').unwrap_or((r, ""));
        let mut v = if sees(bid) { card(bid, id).unwrap_or_else(|_| json!({"missing": true}).as_object().cloned().unwrap_or_default()) } else { json!({"hidden": true}).as_object().cloned().unwrap_or_default() };
        v.insert("ref".into(), json!(r));
        v.insert("dir".into(), json!("out"));
        out.push(Value::Object(v));
    }
    let me = format!("{}:{cid}", b.id);
    let mut st = db.conn.prepare("SELECT c.board, c.id FROM cards c, json_each(c.json, '$.related') j WHERE j.value = ?1 ORDER BY c.board, c.id").map_err(sql_err)?;
    let found: Vec<(String, String)> = st.query_map([&me], |r| Ok((r.get(0)?, r.get(1)?))).map_err(sql_err)?.filter_map(|r| r.ok()).collect();
    for (bid, id) in found.into_iter().filter(|(bid, _)| sees(bid)) {
        if let Ok(mut v) = card(&bid, &id) {
            v.insert("ref".into(), json!(format!("{bid}:{id}")));
            v.insert("dir".into(), json!("in"));
            out.push(Value::Object(v));
        }
    }
    Ok(out)
}

impl AnyBoard {
    /// Returns the board id.
    pub fn id(&self) -> String {
        match self {
            AnyBoard::Board(b) => b.id.clone(),
            AnyBoard::User => USER_BOARD.into(),
            AnyBoard::Rollout(r) => r.id.clone(),
        }
    }

    /// Returns the board metadata as the page and listings show it: archived columns are left out of `lanes`, and `links` holds only the links `visible` returns.
    pub fn meta(&self, db: &Db) -> Map<String, Value> {
        match self {
            AnyBoard::Board(b) => {
                let mut m = b.meta.clone();
                if let Some(ls) = m.get_mut("lanes").and_then(Value::as_array_mut) {
                    ls.retain(|l| l.get("archived").and_then(Value::as_bool) != Some(true));
                }
                if m.contains_key("links") {
                    m.insert("links".into(), json!(visible(db, b)));
                }
                m
            }
            AnyBoard::User => userboard::meta(),
            AnyBoard::Rollout(r) => r.meta.clone(),
        }
    }

    /// Returns the kind: `board`, `user` or `rollout`.
    pub fn kind(&self) -> &'static str {
        match self {
            AnyBoard::Board(_) => "board",
            AnyBoard::User => "user",
            AnyBoard::Rollout(_) => "rollout",
        }
    }

    /// Returns whether writes are refused (the user and rollout boards).
    pub fn readonly(&self) -> bool {
        !matches!(self, AnyBoard::Board(_))
    }

    /// Returns the regular board to write on; fails with the read-only message of the user or rollout board.
    pub fn writable(&self) -> Result<&Board> {
        match self {
            AnyBoard::Board(b) => Ok(b),
            AnyBoard::User => Err(BoardError::ReadOnly(userboard::READ_ONLY.into())),
            AnyBoard::Rollout(_) => Err(BoardError::ReadOnly(rollout::READ_ONLY.into())),
        }
    }

    /// Returns (board, card id, linked) to write a card on: the source board for a linked card, else this board; fails for read-only boards.
    pub fn target(&self, db: &Db, cid: &str) -> Result<(Board, String, bool)> {
        let b = self.writable()?;
        Ok(match route(db, b, cid)? {
            Some((src, card)) => (src, card, true),
            None => (b.clone(), cid.to_string(), false),
        })
    }

    /// Returns every card view like `cards`, skipping the etag of own cards when `with_etag` is false (text output never shows it).
    pub fn cards_with(&self, db: &Db, with_etag: bool) -> Result<Vec<Map<String, Value>>> {
        match self {
            AnyBoard::Board(b) if !with_etag && visible(db, b).is_empty() => b.cards_with(&db.conn, false),
            _ => self.cards(db),
        }
    }

    /// Returns what a regular board archived, for the page to restore: {columns: the archived columns as stored, cards: the views of its archived cards, those of archived columns included}; other boards have none.
    pub fn archived(&self, db: &Db) -> Result<Value> {
        let AnyBoard::Board(b) = self else { return Ok(json!({"columns": [], "cards": []})) };
        let cols: Vec<Value> = b.meta.get("lanes").and_then(Value::as_array).into_iter().flatten().filter(|l| l.get("archived").and_then(Value::as_bool) == Some(true)).cloned().collect();
        let cards: Vec<Map<String, Value>> = b.all_cards(&db.conn, true)?.into_iter().filter(|c| c.get("archived").is_some()).collect();
        Ok(json!({"columns": cols, "cards": cards}))
    }

    /// Returns the next free number for a card of a regular board, archived cards counted; None for the others.
    pub fn next_id(&self, db: &Db) -> Result<Option<i64>> {
        let AnyBoard::Board(b) = self else { return Ok(None) };
        Ok(Some(b.card_ids(&db.conn)?.iter().filter_map(|i| i.parse::<i64>().ok()).max().unwrap_or(0).max(0) + 1))
    }

    /// Returns every card view: own cards then linked cards (a gone source shows as a blocked placeholder) for a regular board; the person's cards for `user`; the units for a rollout.
    pub fn cards(&self, db: &Db) -> Result<Vec<Map<String, Value>>> {
        match self {
            AnyBoard::Board(b) => {
                let mut out = b.cards(&db.conn)?;
                let gates = crate::store::approvals::gates(&db.conn, b)?;
                for r in visible(db, b) {
                    match route(db, b, &r)? {
                        Some((src, card)) if live(db, &r) => {
                            let mut v = landed(b, &src, src.view(&db.conn, &card)?);
                            let gated = v.get("column").and_then(Value::as_str).is_some_and(|c| gates.iter().any(|g| g == c));
                            if gated && !src.approved(&db.conn, &card)? {
                                v.insert("candidate".into(), json!(true));
                            }
                            out.push(v);
                        }
                        _ => out.push(missing(&r)),
                    }
                }
                Ok(out)
            }
            AnyBoard::User => userboard::cards(db),
            AnyBoard::Rollout(r) => r.cards(),
        }
    }

    /// Returns the card ids of the board, linked cards (see `visible`) included only while their source exists.
    pub fn card_ids(&self, db: &Db) -> Result<Vec<String>> {
        match self {
            AnyBoard::Board(b) => {
                let mut ids = b.card_ids(&db.conn)?;
                ids.extend(visible(db, b).into_iter().filter(|r| live(db, r)));
                Ok(ids)
            }
            AnyBoard::User => Ok(userboard::cards(db)?.into_iter().filter_map(|c| c.get("id").and_then(Value::as_str).map(str::to_string)).collect()),
            AnyBoard::Rollout(r) => Ok(r.card_ids()),
        }
    }

    /// Returns one card view (routed to the source for linked and user-board ids).
    pub fn view(&self, db: &Db, cid: &str) -> Result<Map<String, Value>> {
        match self {
            AnyBoard::Board(b) => match route(db, b, cid)? {
                Some((src, card)) => Ok(landed(b, &src, src.view(&db.conn, &card)?)),
                None => b.view(&db.conn, cid),
            },
            AnyBoard::User => {
                let (src, card) = userboard::split(db, cid)?;
                Ok(userboard::wrap(&src, src.view(&db.conn, &card)?))
            }
            AnyBoard::Rollout(r) => r.card(cid),
        }
    }

    /// Returns a card's detail (view plus md, events, messages, files and, when there are any, `related_cards`, see `related_cards`), routed like `view`.
    pub fn detail(&self, db: &Db, cid: &str, events: i64) -> Result<Map<String, Value>> {
        let (src, card, mut v) = match self {
            AnyBoard::Board(b) => match route(db, b, cid)? {
                Some((src, card)) => {
                    let v = landed(b, &src, src.detail(&db.conn, &card, events)?);
                    (src, card, v)
                }
                None => (b.clone(), cid.to_string(), b.detail(&db.conn, cid, events)?),
            },
            AnyBoard::User => {
                let (src, card) = userboard::split(db, cid)?;
                let v = userboard::wrap(&src, src.detail(&db.conn, &card, events)?);
                (src, card, v)
            }
            AnyBoard::Rollout(r) => return r.detail(cid),
        };
        let related = related_cards(db, &src, &card, v.get("related"))?;
        if !related.is_empty() {
            v.insert("related_cards".into(), Value::Array(related));
        }
        Ok(v)
    }

    /// Returns the board timeline newest first, linked cards (see `visible`) included with `<board>:<card>` ids, cut like `[:limit]` (0 = all).
    pub fn history(&self, db: &Db, limit: i64) -> Result<Vec<Map<String, Value>>> {
        match self {
            AnyBoard::Board(b) => {
                if visible(db, b).is_empty() {
                    return b.history(&db.conn, limit);
                }
                let mut evs: Vec<(f64, String, i64, Map<String, Value>)> = b
                    .history(&db.conn, 0)?
                    .into_iter()
                    .map(|e| (ts_of(&e), e["card"].as_str().unwrap_or("").to_string(), e["seq"].as_i64().unwrap_or(0), e))
                    .collect();
                for r in visible(db, b).into_iter().filter(|r| live(db, r)) {
                    let Some((src, card)) = route(db, b, &r)? else { continue };
                    for (i, mut ev) in src.events(&db.conn, &card)?.into_iter().enumerate() {
                        ev.insert("card".into(), json!(r));
                        ev.insert("seq".into(), json!(i));
                        evs.push((ts_of(&ev), r.clone(), i as i64, ev));
                    }
                }
                evs.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| b.1.cmp(&a.1)).then_with(|| b.2.cmp(&a.2)));
                Ok(head_of(evs.into_iter().map(|e| e.3).collect(), limit))
            }
            AnyBoard::User => userboard::history(db, limit),
            AnyBoard::Rollout(r) => Ok(r.history(limit)),
        }
    }

    /// Returns the Timeline rows: one per card shown on the board (archived ones left out) that has a due date, in board order, as {id, title, column, start, end, started, color}: start is the date (YYYY-MM-DD) the card started, or was created when it has not started (`started` says which; see `Board::started_at`, read on the source board for linked and For you cards), and end is its due date.
    pub fn timeline(&self, db: &Db) -> Result<Vec<Map<String, Value>>> {
        let mut out = Vec::new();
        for c in self.cards(db)? {
            let Some(due) = c.get("due").and_then(Value::as_str).map(str::to_string) else { continue };
            let s = |k: &str| c.get(k).and_then(Value::as_str).map(str::to_string);
            let (src, cid) = match (s("source_board"), s("source_id"), self) {
                (Some(sb), Some(si), _) => match crate::store::board::Board::open(&db.conn, &db.home, &sb) {
                    Ok(b) => (b, si),
                    Err(_) => continue,
                },
                (_, _, AnyBoard::Board(b)) => (b.clone(), s("id").unwrap_or_default()),
                _ => continue,
            };
            let Some((ts, started)) = src.started_at(&db.conn, &cid)? else { continue };
            out.push(serde_json::json!({"id": c.get("id"), "title": c.get("title"), "column": c.get("column"), "start": ts.get(..10).unwrap_or(&ts), "end": due, "started": started, "color": c.get("color")}).as_object().cloned().unwrap_or_default());
        }
        Ok(out)
    }

    /// Returns the blocked and waiting cards (and cards in the blocked column).
    pub fn pending(&self, db: &Db) -> Result<Vec<Map<String, Value>>> {
        match self {
            AnyBoard::Rollout(r) => r.pending(),
            _ => Ok(self
                .cards(db)?
                .into_iter()
                .filter(|c| {
                    crate::model::text::truthy(c.get("blocked"))
                        || crate::model::text::truthy(c.get("waiting"))
                        || crate::store::read::state_of(c) == Some("blocked")
                })
                .collect()),
        }
    }

    /// Returns the open messages addressed to `to` (`agent` or `user`), linked cards (see `visible`) included; the user board has requests only, rollouts have none.
    pub fn inbox(&self, db: &Db, to: &str) -> Result<Vec<Map<String, Value>>> {
        match self {
            AnyBoard::Board(b) => {
                let mut msgs = b.inbox(&db.conn, to)?;
                if !visible(db, b).is_empty() {
                    for r in visible(db, b).into_iter().filter(|r| live(db, r)) {
                        let Some((src, card)) = route(db, b, &r)? else { continue };
                        for mut m in src.inbox(&db.conn, to)?.into_iter().filter(|m| m.get("card").and_then(Value::as_str) == Some(card.as_str())) {
                            m.insert("card".into(), json!(r));
                            msgs.push(m);
                        }
                    }
                    msgs.sort_by(|a, b| {
                        ts_of(a).total_cmp(&ts_of(b)).then_with(|| a["card"].as_str().cmp(&b["card"].as_str())).then_with(|| a["n"].as_i64().cmp(&b["n"].as_i64()))
                    });
                }
                Ok(msgs)
            }
            AnyBoard::User => if to == "user" { userboard::requests(db) } else { Ok(vec![]) },
            AnyBoard::Rollout(_) => Ok(vec![]),
        }
    }

    /// Returns the active claims, linked cards (see `visible`) included with `<board>:<card>` ids; none on the user and rollout boards.
    pub fn claims(&self, db: &Db) -> Result<Vec<Map<String, Value>>> {
        match self {
            AnyBoard::Board(b) => {
                let mut out = b.claims(&db.conn)?;
                for r in visible(db, b).into_iter().filter(|r| live(db, r)) {
                    let Some((src, card)) = route(db, b, &r)? else { continue };
                    for mut c in src.claims(&db.conn)?.into_iter().filter(|c| c.get("card").and_then(Value::as_str) == Some(card.as_str())) {
                        c.insert("card".into(), json!(r));
                        out.push(c);
                    }
                }
                Ok(out)
            }
            _ => Ok(vec![]),
        }
    }

    /// Returns a card's attachments, routed like `view`; rollouts have none.
    pub fn files(&self, db: &Db, cid: &str) -> Result<Vec<Map<String, Value>>> {
        match self {
            AnyBoard::Board(b) => match route(db, b, cid)? {
                Some((src, card)) => src.files(&db.conn, &card),
                None => b.files(&db.conn, cid),
            },
            AnyBoard::User => {
                let (src, card) = userboard::split(db, cid)?;
                src.files(&db.conn, &card)
            }
            AnyBoard::Rollout(_) => Ok(vec![]),
        }
    }

    /// Returns where an attachment's bytes live, routed like `view`; rollouts fail with `rollout boards have no attachments`.
    pub fn file_path(&self, db: &Db, cid: &str, name: &str) -> Result<std::path::PathBuf> {
        match self {
            AnyBoard::Board(b) => match route(db, b, cid)? {
                Some((src, card)) => src.file_path(&db.conn, &card, name),
                None => b.file_path(&db.conn, cid, name),
            },
            AnyBoard::User => {
                let (src, card) = userboard::split(db, cid)?;
                src.file_path(&db.conn, &card, name)
            }
            AnyBoard::Rollout(_) => Err(BoardError::NotFound("rollout boards have no attachments".into())),
        }
    }

    /// Returns the board's change token; for a board with links it also follows the source boards of the links `visible` returns (`-` for a gone source).
    pub fn rev(&self, db: &Db) -> Result<String> {
        match self {
            AnyBoard::Board(b) => {
                let own = b.rev(&db.conn)?;
                let refs = visible(db, b);
                if refs.is_empty() {
                    return Ok(own);
                }
                use sha1::{Digest, Sha1};
                let mut parts = vec![own];
                let mut seen: Vec<String> = Vec::new();
                for r in refs {
                    let bid = r.split(':').next().unwrap_or("").to_string();
                    if seen.contains(&bid) {
                        continue;
                    }
                    seen.push(bid.clone());
                    parts.push(Board::open(&db.conn, &db.home, &bid).and_then(|s| s.rev(&db.conn)).unwrap_or_else(|_| "-".into()));
                }
                Ok(Sha1::digest(parts.join(";")).iter().map(|b| format!("{b:02x}")).collect::<String>()[..12].to_string())
            }
            AnyBoard::User => userboard::rev(db),
            AnyBoard::Rollout(r) => r.rev(),
        }
    }

    /// Returns the board's problems; a regular board also reports links whose source card is gone; the user and rollout boards report none.
    pub fn validate(&self, db: &Db) -> Result<Vec<String>> {
        match self {
            AnyBoard::Board(b) => {
                let mut probs = b.validate(db)?;
                probs.extend(links(b).into_iter().filter(|r| !live(db, r)).map(|r| format!("board.json: link {r} points to a missing card")));
                Ok(probs)
            }
            _ => Ok(vec![]),
        }
    }

    /// Returns cards changed outside devboard (own cards only); none for the user and rollout boards.
    pub fn audit(&self, db: &Db) -> Result<std::collections::BTreeMap<String, Vec<String>>> {
        match self {
            AnyBoard::Board(b) => b.audit(&db.conn),
            _ => Ok(Default::default()),
        }
    }
}

/// Returns the epoch time of an event or message (`ts`), 0 when missing or unreadable.
fn ts_of(e: &Map<String, Value>) -> f64 {
    e.get("ts").and_then(Value::as_str).and_then(crate::model::time::parse_ts).unwrap_or(0.0)
}
