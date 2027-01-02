use crate::cli::commands::os_error;
use crate::error::{BoardError, Result};
use crate::model::card::validate_changes;
use crate::model::derive;
use crate::model::ids::check_id;
use crate::model::text::json_text;
use crate::special::AnyBoard;
use crate::store::board::Board;
use crate::store::db::Db;
use crate::store::talk::Once;
use serde_json::{json, Map, Value};
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum OpSet {
    Apply07,
    Page,
}

pub enum Op {
    Add { card: String, title: String, fields: Map<String, Value>, md: Option<String>, no_checklist: Option<String> },
    Set { card: String, changes: Map<String, Value>, note: Option<String>, items: Vec<String>, texts: Vec<(i64, String)>, no_checklist: Option<String> },
    Note { card: String, text: String },
    Ask { card: String, text: String },
    Check { card: String, item: i64, done: bool },
    Relate { card: String, to: String, on: bool },
    Text { card: String, md: String },
    Append { card: String, section: Option<String>, text: String, near: Option<(bool, String)> },
    Move { card: String, status: String, rank: Option<Value>, force: bool },
    MoveBoard { card: String, to: String },
    Message { card: String, text: String, once: Option<Once> },
    Reply { card: String, n: i64, text: String, once: Option<Once> },
    TypeTime { card: String, id: Option<String>, day: String, seconds: i64, note: Option<String> },
    FixTime { card: String, source: String, id: String, seconds: Option<i64>, note: Option<String> },
    UseTime { card: String, day: String, source: String },
    Free { card: String, agent: String },
    Unsay { card: String, n: i64 },
    Resay { card: String, n: i64 },
    Reword { card: String, n: i64, reply: Option<(String, String)>, text: String },
    React { card: String, n: i64, reply: Option<(String, String)>, emoji: String },
    Detach { card: String, name: String },
    Reattach { card: String, name: String },
    Archive { on: bool },
    Background { value: Value },
    Column { key: String, title: Option<Option<String>>, color: Option<Option<String>>, archived: Option<bool> },
    TagColor { tag: String, color: Option<String> },
    UserOrder { cards: Vec<String> },
    Bookmark { url: String, name: Option<String>, icon: Option<String>, pinned: Option<bool> },
    Unbookmark { url: String },
    NewColumn { title: Option<String>, from: Option<(String, String)> },
    SaveTemplate { key: String, name: String, content: bool },
    SaveBoardTemplate { name: String, keep: String, background: bool, auto: Option<String> },
    Approve { card: String, yes: bool, text: String, etag: String },
}

impl Op {
    /// Returns the card id the op writes on, or None for board-level ops.
    pub fn card(&self) -> Option<&str> {
        match self {
            Op::Append { card, .. } | Op::Add { card, .. } | Op::Set { card, .. } | Op::Note { card, .. } | Op::Ask { card, .. } | Op::Check { card, .. } | Op::Relate { card, .. } | Op::Text { card, .. } => Some(card),
            Op::Move { card, .. } | Op::MoveBoard { card, .. } | Op::Message { card, .. } | Op::Reply { card, .. } | Op::Unsay { card, .. } | Op::Resay { card, .. } | Op::Reword { card, .. } | Op::React { card, .. } | Op::Detach { card, .. } | Op::Reattach { card, .. } => Some(card),
            Op::TypeTime { card, .. } | Op::FixTime { card, .. } | Op::UseTime { card, .. } | Op::Free { card, .. } => Some(card),
            Op::Archive { .. } | Op::Background { .. } | Op::Column { .. } | Op::TagColor { .. } | Op::UserOrder { .. } | Op::Bookmark { .. } | Op::Unbookmark { .. } => None,
            Op::NewColumn { .. } | Op::SaveTemplate { .. } | Op::SaveBoardTemplate { .. } => None,
            Op::Approve { card, .. } => Some(card),
        }
    }
}

/// Returns the trimmed non-empty text under `key`, or the usage error `<kind> needs <key>`.
fn need_text(o: &Map<String, Value>, kind: &str, key: &str) -> Result<String> {
    o.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .ok_or_else(|| BoardError::Usage(format!("{kind} needs {key}")))
}

/// Returns the source board and card id a page op writes on: `<board>:<card>` on the `user` board, a linked id on a regular board, else the board's own card; fails with `card <repr> not found` for an unknown card.
pub(crate) fn locate(db: &Db, board: &AnyBoard, cid: &str) -> Result<(Board, String)> {
    let (tb, tc) = match board {
        AnyBoard::User => crate::special::userboard::split(db, cid)?,
        _ => {
            let (tb, tc, _) = board.target(db, cid)?;
            (tb, tc)
        }
    };
    tb.read_card(&db.conn, &tc).map_err(|_| BoardError::Usage(format!("card {} not found", crate::model::text::quoted(cid))))?;
    Ok((tb, tc))
}

/// Checks the rules of an op on an existing card that need the stored card: a given `etag` must equal the card's current etag, but for `approve`, whose etag is of its request and is checked as it runs (see `Board::decide`), and, on the page (`page`), a `move` to done of a card an agent holds needs `force`, which the page sends once the person confirms; both fail with a conflict carrying the card view.
fn guard_page(db: &Db, tb: &Board, tc: &str, o: &Map<String, Value>, page: bool) -> Result<()> {
    if let Some(e) = o.get("etag").and_then(Value::as_str).filter(|_| o.get("op") != Some(&json!("approve"))) {
        let (_, _, current) = tb.read_card(&db.conn, tc)?;
        if e != current {
            return Err(BoardError::Conflict("card changed since you read it; reload and retry".into(), Value::Object(tb.view(&db.conn, tc)?)));
        }
    }
    let force = o.get("force").and_then(Value::as_bool).unwrap_or(false);
    let to_done = page && o.get("op").and_then(Value::as_str) == Some("move") && o.get("status").and_then(Value::as_str) == Some("done");
    if to_done && !force {
        let held = crate::store::claims::claims_of(&tb.events(&db.conn, tc)?);
        if !held.is_empty() {
            let agent = held.iter().map(|c| c.agent.as_str()).collect::<Vec<_>>().join(", ");
            let msg = format!("card {} is claimed by {agent}; send force to deliver it anyway", crate::model::text::quoted(tc));
            return Err(BoardError::Conflict(msg, Value::Object(tb.view(&db.conn, tc)?)));
        }
    }
    Ok(())
}

/// Validates a page op about the time or the agents of an existing card: type_time {day, seconds, id? of the typed entry to change, note?}, fix_time {source, id, seconds or null to undo, note?}, use_time {day, source} or free {agent}, which ends that agent's claim.
fn plan_time(kind: &str, cid: String, o: &Map<String, Value>) -> Result<Op> {
    use crate::store::worktime::{check_day, check_seconds};
    let note = o.get("note").and_then(Value::as_str).map(str::trim).filter(|n| !n.is_empty()).map(str::to_string);
    Ok(match kind {
        "type_time" => {
            let id = o.get("id").and_then(Value::as_str).filter(|i| !i.is_empty()).map(str::to_string);
            Op::TypeTime { card: cid, id, day: check_day(&need_text(o, kind, "day")?)?, seconds: check_seconds(o.get("seconds"))?, note }
        }
        "fix_time" => {
            let seconds = match o.get("seconds") {
                None | Some(Value::Null) => None,
                v => Some(check_seconds(v)?),
            };
            Op::FixTime { card: cid, source: need_text(o, kind, "source")?, id: need_text(o, kind, "id")?, seconds, note }
        }
        "use_time" => Op::UseTime { card: cid, day: check_day(&need_text(o, kind, "day")?)?, source: need_text(o, kind, "source")? },
        _ => Op::Free { card: cid, agent: need_text(o, kind, "agent")? },
    })
}

/// Returns what makes the comment of op `o` go out once (see `Once`): its `eid`, `page-` and up to 59 letters, digits or hyphens, and its `person`; None without an `eid`, and `eid must be ...` for any other value.
fn once_of(o: &Map<String, Value>) -> Result<Option<Once>> {
    let Some(v) = o.get("eid").filter(|v| !v.is_null()) else { return Ok(None) };
    let eid = v.as_str().filter(|e| e.len() > 5 && e.len() <= 64 && e.starts_with("page-") && e.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'));
    let Some(eid) = eid else { return Err(BoardError::Usage("eid must be page- and letters, digits or hyphens".into())) };
    Ok(Some(Once { eid: eid.into(), person: o.get("person").and_then(Value::as_str).unwrap_or_default().into() }))
}

/// Validates one page-only op on an existing card: move (status a base status or a column id, which the board checks; optional numeric rank, optional force), message (text), reply (integer n, text), unsay (integer n), resay (integer n), reword (integer n, text, and reply_by with reply_ts to aim at an answer), react (integer n, emoji, and reply_by with reply_ts to aim at an answer), detach (name) or reattach (name).
fn plan_page_card(kind: &str, cid: String, o: &Map<String, Value>) -> Result<Op> {
    Ok(match kind {
        "move" => {
            let status = o.get("status").and_then(Value::as_str).unwrap_or("").to_string();
            if !derive::COLUMNS.contains(&status.as_str()) && check_id("column", &status).is_err() {
                return Err(BoardError::Usage(format!("status must be one of {}", derive::COLUMNS.join(", "))));
            }
            let rank = o.get("rank").filter(|r| !r.is_null()).cloned();
            if rank.as_ref().is_some_and(|r| !r.is_number()) {
                return Err(BoardError::Usage("rank must be a number".into()));
            }
            Op::Move { card: cid, status, rank, force: o.get("force").and_then(Value::as_bool).unwrap_or(false) }
        }
        "message" => Op::Message { card: cid, text: need_text(o, kind, "text")?, once: once_of(o)? },
        "reply" => {
            let Some(n) = o.get("n").filter(|v| v.is_i64() || v.is_u64()).and_then(Value::as_i64) else {
                return Err(BoardError::Usage("n must be the message number".into()));
            };
            Op::Reply { card: cid, n, text: need_text(o, kind, "text")?, once: once_of(o)? }
        }
        "unsay" => {
            let Some(n) = o.get("n").filter(|v| v.is_i64() || v.is_u64()).and_then(Value::as_i64) else {
                return Err(BoardError::Usage("n must be the message number".into()));
            };
            Op::Unsay { card: cid, n }
        }
        "resay" => {
            let Some(n) = o.get("n").filter(|v| v.is_i64() || v.is_u64()).and_then(Value::as_i64) else {
                return Err(BoardError::Usage("n must be the message number".into()));
            };
            Op::Resay { card: cid, n }
        }
        "reattach" => Op::Reattach { card: cid, name: need_text(o, kind, "name")? },
        "react" | "reword" => {
            let Some(n) = o.get("n").filter(|v| v.is_i64() || v.is_u64()).and_then(Value::as_i64) else {
                return Err(BoardError::Usage("n must be the message number".into()));
            };
            let text = |k: &str| o.get(k).filter(|v| !v.is_null());
            let reply = match (text("reply_by"), text("reply_ts")) {
                (None, None) => None,
                (Some(Value::String(b)), Some(Value::String(t))) => Some((b.clone(), t.clone())),
                _ => return Err(BoardError::Usage("reply_by and reply_ts name the answer together".into())),
            };
            if kind == "reword" {
                return Ok(Op::Reword { card: cid, n, reply, text: o.get("text").and_then(Value::as_str).unwrap_or_default().to_string() });
            }
            Op::React { card: cid, n, reply, emoji: need_text(o, kind, "emoji")? }
        }
        _ => Op::Detach { card: cid, name: need_text(o, kind, "name")? },
    })
}

/// Validates a board-level page op: archive, unarchive, background whose value is {kind: builtin|gradient|upload, id: lowercase letters, digits and '-'}, or column {key, title: the name shown, or empty or null for the standard name, color: #rrggbb, or empty or null for the color of its status, archived: true/false} changing only the parts it carries, bookmark {url: http or https, name?, icon?, pinned?} unbookmark {url} or tag_color {tag, color: #rrggbb, or empty or null for the automatic color}; running a column op on a key the board lacks fails with `unknown column`.
fn plan_board_op(kind: &str, o: &Map<String, Value>) -> Result<Op> {
    if kind == "bookmark" || kind == "unbookmark" {
        let url = crate::store::bookmarks::check_url(o.get("url").and_then(Value::as_str).unwrap_or(""))?;
        if kind == "unbookmark" {
            return Ok(Op::Unbookmark { url });
        }
        let text = |k: &str| o.get(k).and_then(Value::as_str);
        let (name, icon) = crate::store::bookmarks::check(text("name"), text("icon"))?;
        let pinned = match o.get("pinned") {
            None | Some(Value::Null) => None,
            Some(Value::Bool(p)) => Some(*p),
            Some(_) => return Err(BoardError::Usage("pinned must be true/false".into())),
        };
        return Ok(Op::Bookmark { url, name, icon: icon.map(str::to_string), pinned });
    }
    if kind == "column" {
        let key = need_text(o, "column", "key")?;
        check_id("column", &key)?;
        let color = o.contains_key("color").then(|| o.get("color").and_then(Value::as_str).map(str::trim).filter(|c| !c.is_empty()));
        let title = o.contains_key("title").then(|| o.get("title").and_then(Value::as_str).map(str::trim).filter(|t| !t.is_empty()).map(str::to_string));
        let archived = match o.get("archived") {
            None => None,
            Some(Value::Bool(b)) => Some(*b),
            Some(_) => return Err(BoardError::Usage("archived must be true/false".into())),
        };
        let color = color.map(|c| c.map(|c| crate::model::card::check_color("column color", c)).transpose()).transpose()?;
        return Ok(Op::Column { key, title, color, archived });
    }
    if kind == "tag_color" {
        let color = o.get("color").and_then(Value::as_str).map(str::trim).filter(|c| !c.is_empty());
        return Ok(Op::TagColor { tag: need_text(o, kind, "tag")?, color: color.map(|c| crate::model::card::check_color("tag color", c)).transpose()? });
    }
    if kind != "background" {
        return Ok(Op::Archive { on: kind == "archive" });
    }
    let v = o.get("value").cloned().unwrap_or(Value::Null);
    let k = v.get("kind").and_then(Value::as_str).unwrap_or("");
    let id = v.get("id").and_then(Value::as_str).unwrap_or("");
    if !["builtin", "gradient", "upload"].contains(&k) || !crate::model::ids::is_id(id) {
        return Err(BoardError::Usage("background needs value {kind: builtin|gradient|upload, id}".into()));
    }
    Ok(Op::Background { value: json!({"kind": k, "id": id}) })
}

/// Validates a template page op: new_column {title?, from?: {board, template}} (title or from; the column template must exist), save_template {key, name, content?: true/false} or save_board_template {name, cards?: none|titles|full (titles when missing), background?: true/false, auto_background?: the id of the built-in photo the page shows on a board with no background}.
fn plan_template_op(db: &Db, kind: &str, o: &Map<String, Value>) -> Result<Op> {
    if kind == "save_board_template" {
        let keep = match o.get("cards") {
            None | Some(Value::Null) => "titles".to_string(),
            Some(Value::String(k)) if ["none", "titles", "full"].contains(&k.as_str()) => k.clone(),
            Some(_) => return Err(BoardError::Usage("cards must be none, titles or full".into())),
        };
        let background = match o.get("background") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(b)) => *b,
            Some(_) => return Err(BoardError::Usage("background must be true/false".into())),
        };
        let auto = match o.get("auto_background") {
            None | Some(Value::Null) => None,
            Some(Value::String(id)) if crate::model::ids::is_id(id) => Some(id.clone()),
            Some(_) => return Err(BoardError::Usage("auto_background must be a built-in background id".into())),
        };
        return Ok(Op::SaveBoardTemplate { name: need_text(o, kind, "name")?, keep, background, auto });
    }
    if kind == "save_template" {
        let content = match o.get("content") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(b)) => *b,
            Some(_) => return Err(BoardError::Usage("content must be true/false".into())),
        };
        return Ok(Op::SaveTemplate { key: need_text(o, kind, "key")?, name: need_text(o, kind, "name")?, content });
    }
    let title = o.get("title").and_then(Value::as_str).map(str::trim).filter(|t| !t.is_empty()).map(str::to_string);
    let from = match o.get("from") {
        None | Some(Value::Null) => None,
        Some(Value::Object(f)) => {
            let (b, t) = (need_text(f, "from", "board")?, need_text(f, "from", "template")?);
            check_id("board", &b)?;
            crate::cli::column_templates::find(db, &b, &t)?;
            Some((b, t))
        }
        Some(_) => return Err(BoardError::Usage("from must be {board, template}".into())),
    };
    if title.is_none() && from.is_none() {
        return Err(BoardError::Usage("new_column needs title or from".into()));
    }
    Ok(Op::NewColumn { title, from })
}

/// Validates one op of a page batch on the `user` board: `move` of a `<board>:<card>` id (etag and claim rules as on any board) or `user_order {cards: [ids]}`; anything else fails with the board's read-only message.
fn plan_user(db: &Db, op: &Value) -> Result<Op> {
    let Some(o) = op.as_object() else { return Err(BoardError::Usage("must be an object".into())) };
    match o.get("op").and_then(Value::as_str) {
        Some("user_order") => {
            let cards = o.get("cards").and_then(Value::as_array).filter(|a| a.iter().all(Value::is_string));
            let Some(cards) = cards else { return Err(BoardError::Usage("user_order needs cards: a list of <board>:<card> ids".into())) };
            Ok(Op::UserOrder { cards: cards.iter().filter_map(|c| c.as_str().map(str::to_string)).collect() })
        }
        Some("move") => {
            let cid = o.get("card").and_then(Value::as_str).unwrap_or("").to_string();
            let (tb, tc) = locate(db, &AnyBoard::User, &cid)?;
            guard_page(db, &tb, &tc, o, true)?;
            plan_page_card("move", cid, o)
        }
        _ => Err(BoardError::ReadOnly(crate::special::userboard::READ_ONLY.into())),
    }
}

/// Reads a batch file and returns (spec, src) where src is `apply:` + the first 8 hex digits of the sha1 of the file bytes; a bare list of ops is read as `{"ops": [...]}`, a batch that names no board. Fails with the OS error, `<path>: invalid JSON (<reason>)` or `<path>: expected {"board": "<id>", "ops": [...]} or a list of ops`.
pub fn load(path: &str) -> Result<(Map<String, Value>, String)> {
    use sha1::{Digest, Sha1};
    let raw = std::fs::read(path).map_err(|e| os_error(&e, path))?;
    let spec: Value = serde_json::from_slice(&raw).map_err(|e| BoardError::Usage(format!("{path}: invalid JSON ({e})")))?;
    let spec = if spec.is_array() { json!({"ops": spec}) } else { spec };
    let ok = spec.as_object().is_some_and(|o| o.get("ops").is_some_and(Value::is_array));
    if !ok {
        return Err(BoardError::Usage(format!("{path}: expected {{\"board\": \"<id>\", \"ops\": [...]}} or a list of ops")));
    }
    let src: String = Sha1::digest(&raw).iter().map(|b| format!("{b:02x}")).collect::<String>()[..8].to_string();
    Ok((spec.as_object().cloned().unwrap_or_default(), format!("apply:{src}")))
}

/// Validates one op against the board plus the earlier ops (`known` maps card ids to their text as it will be); the card id is checked before the op kind. Outside the page, `move` takes only the card and its `status`, a base status or a column of the board.
fn plan_one(db: &Db, any: &AnyBoard, board: &Board, op: &Value, known: &mut HashMap<String, String>, set: OpSet) -> Result<Op> {
    let Some(o) = op.as_object() else { return Err(BoardError::Usage("must be an object".into())) };
    if let Some(k @ ("archive" | "unarchive" | "background" | "column" | "bookmark" | "unbookmark" | "tag_color")) = o.get("op").and_then(Value::as_str).filter(|_| set == OpSet::Page) {
        return plan_board_op(k, o);
    }
    if let Some(k @ ("new_column" | "save_template" | "save_board_template")) = o.get("op").and_then(Value::as_str).filter(|_| set == OpSet::Page) {
        return plan_template_op(db, k, o);
    }
    let cid = match o.get("card") {
        Some(Value::String(s)) => {
            match s.split_once(':').filter(|_| set == OpSet::Page) {
                Some((b, c)) => {
                    check_id("board", b)?;
                    check_id("card", c)?;
                }
                None => check_id("card", s)?,
            }
            s.clone()
        }
        other => {
            let shown = other.map(json_text).unwrap_or_else(|| "null".into());
            return Err(BoardError::Usage(format!("invalid card id {shown}: lowercase letters, digits and '-', max 41 chars")));
        }
    };
    let kind = o.get("op").cloned().unwrap_or(Value::Null);
    if set == OpSet::Page && kind.as_str() != Some("add") {
        match locate(db, any, &cid) {
            Ok((tb, tc)) => {
                guard_page(db, &tb, &tc, o, true)?;
                if !known.contains_key(&cid) {
                    let (_, md, _) = tb.read_card(&db.conn, &tc)?;
                    known.insert(cid.clone(), md);
                }
            }
            Err(e) if !known.contains_key(&cid) => return Err(e),
            Err(_) => {}
        }
    }
    if set != OpSet::Page && o.contains_key("etag") && board.read_card(&db.conn, &cid).is_ok() {
        guard_page(db, board, &cid, o, false)?;
    }
    if kind.as_str() == Some("approve") && set == OpSet::Page {
        let Some(yes) = o.get("yes").and_then(Value::as_bool) else { return Err(BoardError::Usage("yes must be true/false".into())) };
        return Ok(Op::Approve { card: cid, yes, text: o.get("text").and_then(Value::as_str).unwrap_or_default().to_string(), etag: need_text(o, "approve", "etag")? });
    }
    if kind.as_str() == Some("move_board") && (set == OpSet::Page || db.only.is_none()) {
        if !known.contains_key(&cid) {
            return Err(BoardError::Usage(format!("card {} not found", crate::model::text::quoted(&cid))));
        }
        let to = need_text(o, "move_board", "to")?;
        check_id("board", &to)?;
        if to == board.id {
            return Err(BoardError::Usage(format!("card {} is already on board {}", crate::model::text::quoted(&cid), crate::model::text::quoted(&to))));
        }
        Board::open(&db.conn, &db.home, &to)?;
        return Ok(Op::MoveBoard { card: cid, to });
    }
    if let Some(k @ ("type_time" | "fix_time" | "use_time" | "free")) = kind.as_str().filter(|_| set == OpSet::Page) {
        if !known.contains_key(&cid) {
            return Err(BoardError::Usage(format!("card {} not found", crate::model::text::quoted(&cid))));
        }
        return plan_time(k, cid, o);
    }
    if let Some(k @ ("move" | "message" | "reply" | "unsay" | "resay" | "reword" | "react" | "detach" | "reattach")) = kind.as_str().filter(|_| set == OpSet::Page) {
        if !known.contains_key(&cid) {
            return Err(BoardError::Usage(format!("card {} not found", crate::model::text::quoted(&cid))));
        }
        return plan_page_card(k, cid, o);
    }
    if kind.as_str() == Some("move") {
        if !known.contains_key(&cid) {
            return Err(BoardError::Usage(format!("card {} not found", crate::model::text::quoted(&cid))));
        }
        let status = need_text(o, "move", "status")?;
        board.check_status(Some(&json!(status)))?;
        return Ok(Op::Move { card: cid, status, rank: None, force: false });
    }
    let has_checklist = |md: &str| !derive::checklist(md).is_empty();
    let no_checklist = o.get("no_checklist").and_then(Value::as_str).map(str::trim).filter(|r| !r.is_empty()).map(str::to_string);
    match kind.as_str() {
        Some("add") => {
            let mut all = o.get("fields").and_then(Value::as_object).cloned().unwrap_or_default();
            all.insert("title".into(), o.get("title").cloned().unwrap_or(Value::Null));
            let mut data = validate_changes(all)?;
            let md = match o.get("md") {
                None | Some(Value::Null) => None,
                Some(Value::String(s)) => Some(s.clone()),
                Some(_) => return Err(BoardError::Usage("md must be text".into())),
            };
            let title = data.remove("title").and_then(|t| t.as_str().map(str::to_string)).unwrap_or_default();
            let text = md.clone().unwrap_or_else(|| board.render_template(&title));
            if !data.get("progress").is_none_or(Value::is_null) && has_checklist(&text) {
                return Err(BoardError::Usage("progress comes from the checklist; use check".into()));
            }
            if set != OpSet::Page && data.get("started") == Some(&json!(true)) && !has_checklist(&text) && no_checklist.is_none() {
                return Err(BoardError::Usage(format!("card {} has no checklist: give it items with what delivery means before you create it started (\"md\" with - [ ] items), or say why it needs none (\"no_checklist\": \"<reason>\")", crate::model::text::quoted(&cid))));
            }
            known.insert(cid.clone(), text);
            Ok(Op::Add { card: cid, title, fields: data, md, no_checklist })
        }
        Some("set") | Some("note") | Some("check") | Some("ask") | Some("relate") | Some("unrelate") | Some("text") => {
            let Some(md) = known.get(&cid).cloned() else {
                return Err(BoardError::Usage(format!("card {} not found", crate::model::text::quoted(&cid))));
            };
            match kind.as_str() {
                Some("set") => {
                    let changes = validate_changes(o.get("changes").and_then(Value::as_object).cloned().unwrap_or_default())?;
                    let note = o.get("note").and_then(Value::as_str).map(str::trim).filter(|n| !n.is_empty()).map(str::to_string);
                    let items: Vec<String> = match o.get("items") {
                        None | Some(Value::Null) => Vec::new(),
                        Some(Value::Array(a)) if a.iter().all(Value::is_string) => a.iter().filter_map(Value::as_str).map(str::trim).filter(|i| !i.is_empty()).map(str::to_string).collect(),
                        Some(_) => return Err(BoardError::Usage("items must be a list of texts".into())),
                    };
                    let texts = match o.get("item_text") {
                        None | Some(Value::Null) => Some(Vec::new()),
                        Some(Value::Object(m)) => m.iter().map(|(n, t)| Some((n.parse::<i64>().ok()?, t.as_str()?.to_string()))).collect::<Option<Vec<(i64, String)>>>(),
                        Some(_) => None,
                    };
                    let texts = texts.ok_or_else(|| BoardError::Usage("item_text must give the new text of each item by its number, such as {\"2\": \"new text\"}".into()))?;
                    let mut md = md;
                    for (n, text) in &texts {
                        md = derive::retext(&md, *n, text)?.0;
                    }
                    let md = derive::add_items(&md, &items);
                    if !changes.get("progress").is_none_or(Value::is_null) && has_checklist(&md) {
                        return Err(BoardError::Usage("progress comes from the checklist; use check".into()));
                    }
                    if set != OpSet::Page && changes.get("started") == Some(&json!(true)) && !has_checklist(&md) && no_checklist.is_none() && board.children_ids(&db.conn, &cid).map_or(true, |c| c.is_empty()) {
                        return Err(BoardError::Usage(format!("card {} has no checklist: add items with what delivery means before you start it ({{\"op\": \"set\", \"card\": \"{cid}\", \"items\": [\"...\"]}}), or say why it needs none (\"no_checklist\": \"<reason>\")", crate::model::text::quoted(&cid))));
                    }
                    if changes.is_empty() && note.is_none() && items.is_empty() && texts.is_empty() {
                        return Err(BoardError::Usage("set needs changes, note, items or item_text".into()));
                    }
                    known.insert(cid.clone(), md);
                    Ok(Op::Set { card: cid, changes, note, items, texts, no_checklist })
                }
                Some(k @ ("relate" | "unrelate")) => {
                    let to = crate::special::parse_ref(&need_text(o, k, "to")?)?;
                    if to == cid || to == format!("{}:{cid}", board.id) {
                        return Err(BoardError::Usage("a card cannot be related to itself".into()));
                    }
                    Ok(Op::Relate { card: cid, to, on: k == "relate" })
                }
                Some("text") if o.contains_key("add") => {
                    if o.contains_key("md") {
                        return Err(BoardError::Usage("text takes md or add, not both".into()));
                    }
                    let text = need_text(o, "text", "add")?;
                    let section = o.get("section").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
                    let at = |k: &str| o.get(k).and_then(Value::as_str).map(str::to_string);
                    let near = match (at("after"), at("before")) {
                        (Some(_), Some(_)) => return Err(BoardError::Usage("text takes after or before, not both".into())),
                        (after, before) => after.map(|t| (true, t)).or(before.map(|t| (false, t))),
                    };
                    known.insert(cid.clone(), crate::cli::handoff::put(&md, section.as_deref(), &text, near.as_ref().map(|n| (n.0, n.1.as_str())))?);
                    Ok(Op::Append { card: cid, section, text, near })
                }
                Some("text") => {
                    let Some(md) = o.get("md").and_then(Value::as_str) else { return Err(BoardError::Usage("text needs md or add".into())) };
                    known.insert(cid.clone(), md.to_string());
                    Ok(Op::Text { card: cid, md: md.to_string() })
                }
                Some(k @ ("note" | "ask")) => {
                    let text = o.get("text").and_then(Value::as_str).map(str::trim).filter(|t| !t.is_empty());
                    let Some(text) = text else { return Err(BoardError::Usage(format!("{k} needs text"))) };
                    Ok(if k == "note" { Op::Note { card: cid, text: text.into() } } else { Op::Ask { card: cid, text: text.into() } })
                }
                _ => {
                    let item = o.get("item").filter(|v| v.is_i64() || v.is_u64()).and_then(Value::as_i64);
                    let done = o.get("done").cloned().unwrap_or(json!(true));
                    let (Some(item), Some(done)) = (item, done.as_bool()) else {
                        return Err(BoardError::Usage("check needs an integer item and a true/false done".into()));
                    };
                    let (new_md, _) = derive::toggle(&md, item, done)?;
                    known.insert(cid.clone(), new_md);
                    Ok(Op::Check { card: cid, item, done })
                }
            }
        }
        _ if set == OpSet::Page => Err(BoardError::Usage(format!(
            "unknown op {} (add, set, note, check, ask, relate, unrelate, text, move, move_board, message, reply, unsay, resay, reword, react, detach, reattach, type_time, fix_time, use_time, free, archive, unarchive, background, column, bookmark, unbookmark, tag_color, new_column, save_template, save_board_template)",
            json_text(&kind)
        ))),
        _ => Err(BoardError::Usage(format!("unknown op {} (add, set, move, note, check, ask, relate, unrelate, text)", json_text(&kind)))),
    }
}

/// Returns the message that refuses a batch for adding cards that are already there: every `add` whose card board `b` has (see `Board::taken`) or an earlier op of the batch adds, as `op <n>: <why>` (1-based), and that nothing was written.
fn repeated(db: &Db, b: &Board, ops: &[Value]) -> Result<String> {
    let mut first: HashMap<&str, usize> = HashMap::new();
    let mut lines = Vec::new();
    for (i, op) in ops.iter().enumerate().filter(|(_, op)| op["op"] == "add") {
        let Some(cid) = op["card"].as_str() else { continue };
        if b.read_card(&db.conn, cid).is_ok() {
            lines.push(format!("op {}: {}", i + 1, b.taken(&db.conn, cid)?));
        } else if let Some(n) = first.get(cid) {
            lines.push(format!("op {}: card {} is already added by op {n} of this batch", i + 1, crate::model::text::quoted(cid)));
        } else {
            first.insert(cid, i + 1);
        }
    }
    let tail = if lines.len() == 1 { "nothing was written".to_string() } else { format!("nothing was written: {} cards of this batch already exist", lines.len()) };
    lines.push(tail);
    Ok(lines.join("\n"))
}

/// Validates every op of a batch against the board and the earlier ops, writing nothing. With `OpSet::Apply07` every error is prefixed `op <n>: ` (1-based): a conflict for an `etag` that is not the current one, else a usage error, and read-only boards fail with `rollout boards are read-only`. The first `add` of a card that is already there refuses the batch naming every one like it (see `repeated`). With `OpSet::Page` usage errors are prefixed the same way, conflicts and read-only errors pass through unchanged, the `user` board takes `move` and `user_order`, and rollouts fail with their read-only message.
pub fn plan(db: &Db, board: &AnyBoard, ops: &[Value], set: OpSet) -> Result<Vec<Op>> {
    let wrap = |i: usize, e: BoardError| match e {
        BoardError::Conflict(..) | BoardError::ReadOnly(_) if set == OpSet::Page => e,
        BoardError::Conflict(m, v) => BoardError::Conflict(format!("op {}: {m}", i + 1), v),
        other => BoardError::Usage(format!("op {}: {}", i + 1, other.message())),
    };
    let b = match board {
        AnyBoard::Board(b) => b,
        AnyBoard::User if set == OpSet::Page => return ops.iter().enumerate().map(|(i, op)| plan_user(db, op).map_err(|e| wrap(i, e))).collect(),
        AnyBoard::Rollout(_) if set == OpSet::Page => return Err(BoardError::ReadOnly(crate::special::rollout::READ_ONLY.into())),
        _ => return Err(BoardError::ReadOnly("rollout boards are read-only".into())),
    };
    let mut known: HashMap<String, String> = HashMap::new();
    for cid in b.card_ids(&db.conn)? {
        let (_, md, _) = b.read_card(&db.conn, &cid)?;
        known.insert(cid, md);
    }
    let mut out = Vec::new();
    for (i, op) in ops.iter().enumerate() {
        if op["op"] == "add" && op["card"].as_str().is_some_and(|c| known.contains_key(c)) {
            return Err(BoardError::Usage(repeated(db, b, ops)?));
        }
        out.push(plan_one(db, board, b, op, &mut known, set).map_err(|e| wrap(i, e))?);
    }
    Ok(out)
}

/// Runs validated ops in order through the normal writes (notices, unpinning and hand-back included), every card event carrying `src` when given. Ops on linked ids and on `<board>:<card>` ids of the `user` board write on the source card and drop `rank`; a forced `move` first releases every agent's claim with `forced_from`. All of them go in one transaction: when one is refused, none stays. Returns how many ran.
pub fn run(db: &mut Db, board: &AnyBoard, ops: Vec<Op>, src: Option<&str>, by: &str) -> Result<usize> {
    let n = ops.len();
    db.batch(|db| ops.into_iter().try_for_each(|op| step(db, board, op, src, by)))?;
    Ok(n)
}

/// Runs one validated op of `run`.
fn step(db: &mut Db, board: &AnyBoard, op: Op, src: Option<&str>, by: &str) -> Result<()> {
    let target = match &op {
        Op::Add { .. } => None,
        o => o.card().map(|c| locate(db, board, c)).transpose()?,
    };
    let own = matches!((board, &target), (AnyBoard::Board(b), Some((tb, _))) if b.id == tb.id);
    match (op, target) {
        (Op::Add { card, title, fields, md, no_checklist }, _) => {
            let started = fields.get("started") == Some(&json!(true));
            let tb = board.writable()?;
            tb.add(db, &card, &title, fields, md, by, src)?;
            if let Some(r) = no_checklist.filter(|_| started) {
                tb.log(db, &card, "no_checklist", by, vec![("note", json!(r))])?;
            }
        }
        (Op::Set { changes, note, items, texts, no_checklist, .. }, Some((tb, tc))) => {
            if !texts.is_empty() {
                tb.set_items(db, &tc, &texts, by, src)?;
            }
            if let Some(r) = no_checklist.filter(|_| changes.get("started") == Some(&json!(true))) {
                tb.log(db, &tc, "no_checklist", by, vec![("note", json!(r))])?;
            }
            if !items.is_empty() {
                tb.add_items(db, &tc, &items, by, src)?;
            }
            if !changes.is_empty() || note.is_some() {
                tb.set(db, &tc, changes, note.as_deref(), by, None, src)?;
            }
        }
        (Op::Note { text, .. }, Some((tb, tc))) => {
            tb.note(db, &tc, &text, by, src)?;
        }
        (Op::Ask { text, .. }, Some((tb, tc))) => {
            tb.ask(db, &tc, &text, vec![], by, src)?;
        }
        (Op::Check { item, done, .. }, Some((tb, tc))) => {
            tb.check(db, &tc, item, done, by, None, src)?;
        }
        (Op::Relate { to, on, .. }, Some((tb, tc))) => {
            tb.relate(db, &tc, &to, on, by, src)?;
        }
        (Op::Append { section, text, near, .. }, Some((tb, tc))) => {
            tb.rewrite_with(db, &tc, by, src, None, |md| crate::cli::handoff::put(md, section.as_deref(), &text, near.as_ref().map(|n| (n.0, n.1.as_str()))))?;
        }
        (Op::Text { md, .. }, Some((tb, tc))) => {
            tb.rewrite(db, &tc, &md, by, src)?;
        }
        (Op::Move { status, rank, force, .. }, Some((tb, tc))) => {
            if force {
                tb.force_release(db, &tc, None, by, src)?;
            }
            tb.move_(db, &tc, &status, by, None, src, if own { rank } else { None })?;
        }
        (Op::MoveBoard { to, .. }, Some((tb, tc))) => {
            crate::cli::move_card::move_cards(db, &tb, &[tc], &to, by)?;
        }
        (Op::Approve { yes, text, etag, .. }, Some((tb, tc))) => {
            tb.decide(db, &tc, yes, &text, &etag, by)?;
        }
        (Op::Message { text, once, .. }, Some((tb, tc))) => {
            tb.message_once(db, &tc, &text, by, once.as_ref(), src)?;
        }
        (Op::Reply { n, text, once: Some(once), .. }, Some((tb, tc))) => {
            tb.reply_once(db, &tc, n, &text, by, &once, src)?;
        }
        (Op::Reply { n, text, .. }, Some((tb, tc))) => {
            tb.reply(db, &tc, n, &text, by, src)?;
        }
        (Op::TypeTime { id, day, seconds, note, .. }, Some((tb, tc))) => {
            tb.type_time(db, &tc, id.as_deref(), &day, seconds, note.as_deref(), by, src)?;
        }
        (Op::FixTime { source, id, seconds, note, .. }, Some((tb, tc))) => {
            tb.fix_time(db, &tc, &source, &id, seconds, note.as_deref(), by, src)?;
        }
        (Op::UseTime { day, source, .. }, Some((tb, tc))) => {
            tb.use_time(db, &tc, &day, &source, by, src)?;
        }
        (Op::Free { agent, .. }, Some((tb, tc))) => {
            tb.force_release(db, &tc, Some(&agent), by, src)?;
        }
        (Op::Unsay { n, .. }, Some((tb, tc))) => {
            tb.unsay(db, &tc, n, by, src)?;
        }
        (Op::Resay { n, .. }, Some((tb, tc))) => {
            tb.resay(db, &tc, n, by, src)?;
        }
        (Op::Reword { n, reply, text, .. }, Some((tb, tc))) => {
            tb.reword(db, &tc, n, reply.as_ref().map(|(b, t)| (b.as_str(), t.as_str())), &text, by, src)?;
        }
        (Op::React { n, reply, emoji, .. }, Some((tb, tc))) => {
            tb.react(db, &tc, n, reply.as_ref().map(|(b, t)| (b.as_str(), t.as_str())), &emoji, by, src)?;
        }
        (Op::Detach { name, .. }, Some((tb, tc))) => {
            tb.detach(db, &tc, &name, by, src)?;
        }
        (Op::Reattach { name, .. }, Some((tb, tc))) => {
            tb.reattach(db, &tc, &name, by, src)?;
        }
        (Op::Archive { on }, _) => {
            crate::store::admin::set_archived(db, &board.id(), on, by)?;
        }
        (Op::Background { value }, _) => {
            crate::store::admin::set_background(db, &board.id(), value, by)?;
        }
        (Op::Column { key, title, color, archived }, _) => {
            let mut tb = board.writable()?.clone();
            crate::model::lanes::find(&tb.lanes(), &key)?;
            let change = crate::model::lanes::Change { title, status: None, default: None, next: None, when: None, after: None, color, archived, remove: false };
            tb.set_lane(db, &key, change, by)?;
        }
        (Op::TagColor { tag, color }, _) => {
            crate::store::tags::set_color(db, &board.writable()?.id, &tag, color.as_deref(), by)?;
        }
        (Op::UserOrder { cards }, _) => {
            crate::special::userboard::set_order(db, &cards, by)?;
        }
        (Op::Bookmark { url, name, icon, pinned }, _) => {
            crate::store::bookmarks::put(db, &board.writable()?.id, &url, name.as_deref(), icon.as_deref(), pinned, by)?;
        }
        (Op::Unbookmark { url }, _) => {
            crate::store::bookmarks::remove(db, &board.writable()?.id, &url, by)?;
        }
        (Op::NewColumn { title, from }, _) => {
            crate::cli::column_templates::add_column(db, board, title.as_deref(), from.as_ref().map(|(b, t)| (b.as_str(), t.as_str())), by)?;
        }
        (Op::SaveTemplate { key, name, content }, _) => {
            crate::cli::column_templates::save(db, board, &key, &name, content, by)?;
        }
        (Op::SaveBoardTemplate { name, keep, background, auto }, _) => {
            crate::cli::board_templates::save(db, board, &name, &keep, background, auto.as_deref())?;
        }
        _ => return Err(BoardError::Usage("op has no card".into())),
    }
    Ok(())
}
