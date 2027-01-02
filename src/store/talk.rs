use crate::error::{BoardError, Result};
use crate::model::ids::check_by;
use crate::model::text::{mentions, quoted};
use crate::model::time::{iso, now, now_ts, parse_ts};
use crate::store::board::Board;
use crate::store::db::{sql_err, Db};
use crate::store::read::{first_text, hand_back, may_reword, messages_of};
use rusqlite::OptionalExtension;
use serde_json::{json, Map, Value};

/// What makes a comment of the page go out once however many times it is sent: `eid`, the id the page gave it, kept in its event, and `person`, who wrote it, empty when the page did not know.
pub struct Once {
    pub eid: String,
    pub person: String,
}

/// Returns whether the history `evs` already has the comment `once` names, an event of `kind` with its `eid`, deleted since or not. Fails with a conflict when the connection writes as someone other than who wrote it.
fn went_out(conn: &rusqlite::Connection, evs: &[Map<String, Value>], kind: &str, once: Option<&Once>) -> Result<bool> {
    let Some(once) = once else { return Ok(false) };
    if !once.person.is_empty() && crate::store::owner::me(conn).is_some_and(|m| m != once.person) {
        return Err(BoardError::Conflict("another person wrote this comment".into(), Value::Null));
    }
    Ok(evs.iter().any(|e| e.get("kind").is_some_and(|k| k == kind) && e.get("eid").is_some_and(|v| *v == once.eid.as_str())))
}

impl Board {
    /// Returns the board title for notices: its `title`, else its id.
    pub fn notice_title(&self) -> String {
        self.meta.get("title").and_then(Value::as_str).filter(|t| !t.is_empty()).unwrap_or(&self.id).to_string()
    }

    /// Returns message `n` of a card as replayed from its events.
    fn message_n(&self, db: &Db, cid: &str, n: i64) -> Result<Map<String, Value>> {
        messages_of(&self.events(&db.conn, cid)?)
            .into_iter()
            .find(|m| m.get("n").and_then(Value::as_i64) == Some(n))
            .ok_or_else(|| BoardError::NotFound(format!("message {n} not found on card {}", quoted(cid))))
    }

    /// Leaves a message for the agents on a card (number = highest so far + 1), telling the person when it mentions a person (see `tell_mentioned`); fails with `message is empty` for blank text.
    pub fn message(&self, db: &mut Db, cid: &str, text: &str, by: &str, src: Option<&str>) -> Result<Map<String, Value>> {
        let n = self.message_once(db, cid, text, by, None, src)?.unwrap_or_default();
        self.message_n(db, cid, n)
    }

    /// Leaves a message like `message` and returns its number; with `once`, one already there is not written again and gives None (see `went_out`).
    pub fn message_once(&self, db: &mut Db, cid: &str, text: &str, by: &str, once: Option<&Once>, src: Option<&str>) -> Result<Option<i64>> {
        let by = check_by(by)?;
        let text = text.trim();
        if text.is_empty() {
            return Err(BoardError::Usage("message is empty".into()));
        }
        let wrote = db.write(|ctx| {
            let (card, _, _) = self.read_card(&ctx.tx, cid)?;
            let evs = self.events(&ctx.tx, cid)?;
            if went_out(&ctx.tx, &evs, "message", once)? {
                return Ok(None);
            }
            let n = next_n(&evs);
            let mut keys = vec![("n", json!(n))];
            keys.extend(once.map(|o| ("eid", json!(o.eid))));
            self.append_event(ctx, cid, &by, "message", None, Some(text), keys, src)?;
            Ok(Some((n, card.get("title").and_then(Value::as_str).unwrap_or("").to_string())))
        })?;
        let Some((n, title)) = wrote else { return Ok(None) };
        self.tell_mentioned(cid, &title, text, &by);
        Ok(Some(n))
    }

    /// Shows the person a desktop notice (see `notify::tell_user`, which keeps writes by `human` silent) when `text`, written by `by` on card `cid` titled `title`, mentions a person (see `text::mentions`).
    fn tell_mentioned(&self, cid: &str, title: &str, text: &str, by: &str) {
        if mentions(text).iter().any(|(kind, _)| kind == "user") {
            crate::notify::tell_user(&self.notice_title(), &self.id, cid, title, Some(text), by);
        }
    }

    /// Turns `by`'s reaction `emoji` on message `n` of a card, or on its answer `reply` = (writer, time) when given, on when it was off and off when it was on: a `react` event records {n, reply_by, reply_ts, emoji, on}. An answer is named by who wrote it and when, which stays the same on every copy of the board; of two answers by the same writer in the same second, the first one gets the reaction. Fails with `reaction must be an emoji` (anything but 1 to 16 characters outside ASCII), `message <n> not found on card <repr>` or `answer by <writer> at <time> not found on message <n>`.
    #[allow(clippy::too_many_arguments)]
    pub fn react(&self, db: &mut Db, cid: &str, n: i64, reply: Option<(&str, &str)>, emoji: &str, by: &str, src: Option<&str>) -> Result<Map<String, Value>> {
        let by = check_by(by)?;
        let emoji = emoji.trim();
        if emoji.is_empty() || emoji.chars().count() > 16 || emoji.chars().any(|c| c.is_ascii() || c.is_whitespace()) {
            return Err(BoardError::Usage("reaction must be an emoji".into()));
        }
        db.write(|ctx| {
            self.read_card(&ctx.tx, cid)?;
            let msgs = messages_of(&self.events(&ctx.tx, cid)?);
            let Some(m) = msgs.iter().find(|m| m.get("n").and_then(Value::as_i64) == Some(n)) else {
                return Err(BoardError::NotFound(format!("message {n} not found on card {}", quoted(cid))));
            };
            let target = match reply {
                Some((rb, rt)) => m.get("replies").and_then(Value::as_array).and_then(|l| l.iter().find(|x| x["by"] == rb && x["ts"] == rt)).cloned(),
                None => Some(Value::Object(m.clone())),
            };
            let Some(target) = target else {
                let (rb, rt) = reply.unwrap_or_default();
                return Err(BoardError::NotFound(format!("answer by {rb} at {rt} not found on message {n}")));
            };
            let had = target["reactions"].as_array().is_some_and(|l| l.iter().any(|x| x["emoji"] == emoji && x["by"].as_array().is_some_and(|w| w.iter().any(|b| *b == by.as_str()))));
            let mut fields = vec![("n", json!(n)), ("emoji", json!(emoji)), ("on", json!(!had)), ("of", named(m))];
            if let Some((rb, rt)) = reply {
                fields.push(("reply_by", json!(rb)));
                fields.push(("reply_ts", json!(rt)));
            }
            self.append_event(ctx, cid, &by, "react", None, None, fields, src)
        })?;
        self.message_n(db, cid, n)
    }

    /// An agent asks the person for something: logs a message to `user` with the card's previous assignee (with the agent session it came from, see `append_event`, so that session hears about the open question), assigns the card to `user` (a `set` event, only when it was not already), and shows a desktop notice; fails with `request is empty` for blank text. The event also carries the `extra` keys, such as the options of the answer (see `choices`).
    pub fn ask(&self, db: &mut Db, cid: &str, text: &str, extra: Vec<(&str, Value)>, by: &str, src: Option<&str>) -> Result<Map<String, Value>> {
        let by = check_by(by)?;
        let text = text.trim();
        if text.is_empty() {
            return Err(BoardError::Usage("request is empty".into()));
        }
        let (n, title) = db.write(|ctx| {
            let (mut card, _, _) = self.read_card(&ctx.tx, cid)?;
            let n = next_n(&self.events(&ctx.tx, cid)?);
            let prev = card.get("assignee").cloned().unwrap_or(Value::Null);
            let keys = [vec![("n", json!(n)), ("to", json!("user")), ("prev_assignee", prev.clone())], extra].concat();
            self.append_event(ctx, cid, &by, "message", None, Some(text), keys, src)?;
            if prev.as_str() != Some("user") {
                card.insert("assignee".into(), json!("user"));
                card.insert("updated".into(), json!(now()));
                self.store_card(ctx, &card)?;
                let mut ch = Map::new();
                ch.insert("assignee".into(), json!([prev, "user"]));
                self.append_event(ctx, cid, &by, "set", Some(ch), None, vec![], src)?;
            }
            Ok((n, card.get("title").and_then(Value::as_str).unwrap_or("").to_string()))
        })?;
        self.reopen_column_of(db, cid, None, &by)?;
        crate::notify::tell_user(&self.notice_title(), &self.id, cid, &title, Some(text), &by);
        self.message_n(db, cid, n)
    }

    /// An agent that stopped calls agent `who` (an optional `agent:` prefix is dropped): logs a message to `agent` with `for`, that name, and `for_session`, the session that last wrote under it, so that session is told even when it is not on the card (see `notice::called`), and leaves the assignee as it is. The message stays open until someone answers it. Fails with `request is empty` for blank text, with `call another agent: ...` for the caller itself, and with `no agent <repr> has written on a board; on this card: ...` for a name nobody used.
    pub fn call(&self, db: &mut Db, cid: &str, text: &str, who: &str, by: &str, src: Option<&str>) -> Result<Map<String, Value>> {
        let by = check_by(by)?;
        let (text, who) = (text.trim(), who.trim().trim_start_matches("agent:"));
        if text.is_empty() {
            return Err(BoardError::Usage("request is empty".into()));
        }
        if who == by {
            return Err(BoardError::Usage(format!("call another agent: {} is you", quoted(who))));
        }
        let n = db.write(|ctx| {
            self.read_card(&ctx.tx, cid)?;
            let evs = self.events(&ctx.tx, cid)?;
            let last: Option<Option<String>> = ctx
                .tx
                .query_row("SELECT json_extract(line, '$.session') FROM events WHERE by_ = ?1 ORDER BY seq DESC LIMIT 1", [who], |r| r.get(0))
                .optional()
                .map_err(sql_err)?;
            let Some(session) = last else {
                let here: Vec<String> = crate::store::claims::claims_of(&evs).into_iter().map(|c| c.agent).filter(|a| *a != by).collect();
                let here = if here.is_empty() { "nobody else".into() } else { here.join(", ") };
                return Err(BoardError::NotFound(format!("no agent {} has written on a board; on this card: {here}", quoted(who))));
            };
            let n = next_n(&evs);
            let mut keys = vec![("n", json!(n)), ("to", json!("agent")), ("for", json!(who))];
            keys.extend(session.map(|s| ("for_session", json!(s))));
            self.append_event(ctx, cid, &by, "message", None, Some(text), keys, src)?;
            Ok(n)
        })?;
        self.message_n(db, cid, n)
    }

    /// Answers message `n` of a card, adding the answer to its thread. The person (`by` = `human`) answering an open request to the user closes it, and when it was the last open request and the card is still for the user, the card goes back to whoever should have it (see `hand_back`) in a `set` event. Any other answer by the person leaves the message open for the agents (the event is marked `reopen`), so they read it in their inbox. An agent's answer closes an open message and only adds to the thread of a closed one. An answer that mentions a person tells the person (see `tell_mentioned`). Fails with `reply is empty` or `message <n> not found on card <repr>`. An agent's answer to a divergence or to the message about an approval is only `to_confirm` (see `answer`).
    pub fn reply(&self, db: &mut Db, cid: &str, n: i64, text: &str, by: &str, src: Option<&str>) -> Result<Map<String, Value>> {
        self.answer(db, cid, n, text, by, None, false, src)
    }

    /// Answers message `n` like `reply`, for a comment the page sends until it goes out: one already there is not written again (see `went_out`), and an answer to a question to the person is refused with a conflict, so a late one never settles what the card asks now.
    pub fn reply_once(&self, db: &mut Db, cid: &str, n: i64, text: &str, by: &str, once: &Once, src: Option<&str>) -> Result<()> {
        self.say(db, cid, n, text, by, None, false, Some(once), src).map(|_| ())
    }

    /// Does what `reply` says. `heard` says how the words are known to be the person's (see `Board::approve`) and stays in the event. Without it, what an agent answers to an open question that only the person's word settles, a divergence or the message about an approval, is marked `to_confirm`: it goes to the thread and the question stays open; from a page that is not surely the person's (see `Board::by_hand`) it is refused. `settle` closes such a question without an answer, when a newer record replaces it.
    #[allow(clippy::too_many_arguments)]
    pub fn answer(&self, db: &mut Db, cid: &str, n: i64, text: &str, by: &str, heard: Option<&str>, settle: bool, src: Option<&str>) -> Result<Map<String, Value>> {
        self.say(db, cid, n, text, by, heard, settle, None, src)?;
        self.message_n(db, cid, n)
    }

    /// Writes what `answer` says, or what `reply_once` says with `once`.
    #[allow(clippy::too_many_arguments)]
    fn say(&self, db: &mut Db, cid: &str, n: i64, text: &str, by: &str, heard: Option<&str>, settle: bool, once: Option<&Once>, src: Option<&str>) -> Result<()> {
        let by = check_by(by)?;
        let text = text.trim();
        if text.is_empty() {
            return Err(BoardError::Usage("reply is empty".into()));
        }
        let title = db.write(|ctx| {
            let (mut card, _, _) = self.read_card(&ctx.tx, cid)?;
            let title = card.get("title").and_then(Value::as_str).unwrap_or("").to_string();
            let evs = self.events(&ctx.tx, cid)?;
            if went_out(&ctx.tx, &evs, "reply", once)? {
                return Ok(None);
            }
            let msgs = messages_of(&evs);
            let Some(m) = msgs.iter().find(|m| m.get("n").and_then(Value::as_i64) == Some(n)).cloned() else {
                return Err(BoardError::NotFound(format!("message {n} not found on card {}", quoted(cid))));
            };
            if once.is_some() && (m.contains_key("prev_assignee") || m.get("to").is_some_and(|t| t == "user") || only_theirs(&evs, &m)) {
                return Err(BoardError::Conflict("an answer to a question is not sent later".into(), Value::Null));
            }
            let open = m.get("open").and_then(Value::as_bool).unwrap_or(false);
            let request = m.get("to").and_then(Value::as_str) == Some("user");
            let reopen = by == "human" && !(open && request);
            let mut fields = vec![("reply_to", json!(n)), ("of", named(&m))];
            if reopen {
                fields.push(("reopen", json!(true)));
            }
            fields.extend(heard.map(|h| ("heard", json!(h))));
            fields.extend(once.map(|o| ("eid", json!(o.eid))));
            if request && heard.is_none() && !settle && only_theirs(&evs, &m) && !self.by_hand(ctx)? {
                if ctx.person {
                    return Err(super::approvals::only_by_hand());
                }
                fields.retain(|f| f.0 != "reopen");
                fields.push(("to_confirm", json!(true)));
                self.append_event(ctx, cid, &by, "reply", None, Some(text), fields, src)?;
                return Ok(Some(title));
            }
            self.append_event(ctx, cid, &by, "reply", None, Some(text), fields, src)?;
            if reopen || !open {
                return Ok(Some(title));
            }
            let still_open = msgs.iter().any(|x| {
                x.get("open").and_then(Value::as_bool) == Some(true)
                    && x.get("to").and_then(Value::as_str) == Some("user")
                    && x.get("n").and_then(Value::as_i64) != Some(n)
            });
            if m.get("to").and_then(Value::as_str) == Some("user") && !still_open && card.get("assignee").and_then(Value::as_str) == Some("user") {
                let back = hand_back(&evs);
                card.insert("assignee".into(), json!(back));
                card.insert("updated".into(), json!(now()));
                self.store_card(ctx, &card)?;
                let mut ch = Map::new();
                ch.insert("assignee".into(), json!(["user", back]));
                self.append_event(ctx, cid, &by, "set", Some(ch), None, vec![], src)?;
            }
            Ok(Some(title))
        })?;
        if let Some(title) = title {
            self.tell_mentioned(cid, &title, text, &by);
        }
        Ok(())
    }

    /// Returns when message `n` of card `cid` asked the person something that only their word settles (see `only_theirs`); None for any other message.
    pub fn asked_of(&self, conn: &rusqlite::Connection, cid: &str, n: i64) -> Result<Option<f64>> {
        let evs = self.events(conn, cid)?;
        Ok(messages_of(&evs).iter().find(|m| m["n"] == n && only_theirs(&evs, m)).and_then(|m| m["ts"].as_str()).and_then(parse_ts))
    }

    /// Deletes message `n` of a card with its thread: an `unsay` event takes it out of the card's messages, the inbox and the requests, while the history keeps what was said; its number is not given to a later message. Fails with `message <n> not found on card <repr>`, and with `message <n> of card <repr> is a divergence waiting for the person: ...` when what takes back a divergence nobody answered is not the person's hand (see `by_hand`).
    pub fn unsay(&self, db: &mut Db, cid: &str, n: i64, by: &str, src: Option<&str>) -> Result<Map<String, Value>> {
        let by = check_by(by)?;
        db.write(|ctx| {
            self.read_card(&ctx.tx, cid)?;
            let msgs = messages_of(&self.events(&ctx.tx, cid)?);
            let Some(m) = msgs.iter().find(|m| m.get("n").and_then(Value::as_i64) == Some(n)) else {
                return Err(BoardError::NotFound(format!("message {n} not found on card {}", quoted(cid))));
            };
            if !self.by_hand(ctx)? && self.open_divergences(&ctx.tx, cid)?.contains(&n) {
                return Err(BoardError::Usage(format!("message {n} of card {} is a divergence waiting for the person: it stays until they answer it", quoted(cid))));
            }
            self.append_event(ctx, cid, &by, "unsay", None, None, vec![("n", json!(n)), ("of", named(m))], src)
        })?;
        Ok(json!({"n": n, "deleted": true}).as_object().cloned().unwrap_or_default())
    }

    /// Corrects the text of message `n` of a card, or of its answer `reply` = (writer, time) when given: a `reword` event {n, of, was, note, reply_by, reply_ts} keeps both texts in the history, and the number, the thread and whether it waits for an answer stay as they are (see `read::reword`). Its time is never before that of what it corrects nor that of an earlier correction. The same text again writes nothing. Fails with `message is empty` for blank text, `message <n> not found on card <repr>`, `answer by <writer> at <time> not found on message <n>`, with `only who wrote it edits a comment` for the words of anyone else (see `read::may_reword`) and, for the message that tells the person about an approval (see `Board::approve`), by saying to ask again.
    #[allow(clippy::too_many_arguments)]
    pub fn reword(&self, db: &mut Db, cid: &str, n: i64, reply: Option<(&str, &str)>, text: &str, by: &str, src: Option<&str>) -> Result<Map<String, Value>> {
        let by = check_by(by)?;
        let text = text.trim();
        if text.is_empty() {
            return Err(BoardError::Usage("message is empty".into()));
        }
        db.write(|ctx| {
            self.read_card(&ctx.tx, cid)?;
            let evs = self.events(&ctx.tx, cid)?;
            let msgs = messages_of(&evs);
            let Some(m) = msgs.iter().find(|m| m.get("n").and_then(Value::as_i64) == Some(n)) else {
                return Err(BoardError::NotFound(format!("message {n} not found on card {}", quoted(cid))));
            };
            let of = match reply {
                Some((rb, rt)) => m["replies"].as_array().into_iter().flatten().filter_map(Value::as_object).find(|r| r["by"] == rb && r["ts"] == rt).ok_or_else(|| BoardError::NotFound(format!("answer by {rb} at {rt} not found on message {n}")))?,
                None => m,
            };
            if reply.is_none() && asks_yes(&evs, m) {
                return Err(BoardError::Usage(format!("the message that asks for an approval is not edited: ask again with devboard approve {cid} --quote \"<their words>\" --covers \"...\"")));
            }
            if of["text"] == text {
                return Ok(());
            }
            let at = |v: Option<&Value>| v.and_then(Value::as_str).and_then(parse_ts).unwrap_or(0.0);
            let last = of.get("edited").map_or(0.0, |e| at(e.get("ts")) + 1.0);
            let ts = iso(now_ts().max(at(of.get("ts"))).max(last));
            let mut fields = vec![("ts", json!(ts)), ("n", json!(n)), ("of", named(m)), ("was", of["text"].clone())];
            if let Some((rb, rt)) = reply {
                fields.push(("reply_by", json!(rb)));
                fields.push(("reply_ts", json!(rt)));
            }
            let ev = self.append_event(ctx, cid, &by, "reword", None, Some(text), fields, src)?;
            if !may_reword(&ev, of) {
                return Err(BoardError::Usage("only who wrote it edits a comment".into()));
            }
            Ok(())
        })?;
        self.message_n(db, cid, n)
    }

    /// Brings back deleted message `n` of a card with its thread, as it stood when deleted: a `resay` event {n, to, open} puts it back in the card's messages and, while still open, in the inbox or the requests. Fails with `message <n> of card <repr> was not deleted`.
    pub fn resay(&self, db: &mut Db, cid: &str, n: i64, by: &str, src: Option<&str>) -> Result<Map<String, Value>> {
        let by = check_by(by)?;
        db.write(|ctx| {
            self.read_card(&ctx.tx, cid)?;
            let (_, gone) = crate::store::read::said_of(&self.events(&ctx.tx, cid)?);
            let m = gone
                .into_iter()
                .find(|m| m.get("n").and_then(Value::as_i64) == Some(n))
                .ok_or_else(|| BoardError::NotFound(format!("message {n} of card {} was not deleted", quoted(cid))))?;
            let extra = vec![("n", json!(n)), ("of", named(&m)), ("to", m.get("to").cloned().unwrap_or(json!("agent"))), ("open", m.get("open").cloned().unwrap_or(json!(false)))];
            self.append_event(ctx, cid, &by, "resay", None, None, extra, src)
        })?;
        self.message_n(db, cid, n)
    }

    /// Returns the open messages of the board addressed to `to` (`agent` for the inbox, `user` for requests, without those of another person's agents), oldest first by (time, card, number), each with `card` and `title` added.
    pub fn inbox(&self, conn: &rusqlite::Connection, to: &str) -> Result<Vec<Map<String, Value>>> {
        let mut out: Vec<(f64, String, i64, Map<String, Value>)> = Vec::new();
        let mut st = conn
            .prepare_cached("SELECT DISTINCT card FROM messages WHERE board = ?1 AND open = 1 AND to_ = ?2")
            .map_err(sql_err)?;
        let cards: Vec<String> = st.query_map(rusqlite::params![self.id, to], |r| r.get(0)).map_err(sql_err)?.flatten().collect();
        for cid in cards {
            let Ok((card, _, _)) = self.read_card(conn, &cid) else { continue };
            let title = card.get("title").cloned().unwrap_or(Value::Null);
            for mut m in messages_of(&self.events(conn, &cid)?) {
                if m.get("open").and_then(Value::as_bool) != Some(true) || m.get("to").and_then(Value::as_str) != Some(to) || (to == "user" && m.contains_key("theirs")) {
                    continue;
                }
                let t = m.get("ts").and_then(Value::as_str).and_then(parse_ts).unwrap_or(0.0);
                let n = m.get("n").and_then(Value::as_i64).unwrap_or(0);
                m.insert("card".into(), json!(cid));
                m.insert("title".into(), title.clone());
                out.push((t, cid.clone(), n, m));
            }
        }
        out.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)).then_with(|| a.2.cmp(&b.2)));
        Ok(out.into_iter().map(|x| x.3).collect())
    }
}

/// Returns whether message `m` is the one that `x` names by when it was written and, when it says so, by whom and its first text.
fn is(m: &Map<String, Value>, x: &Value) -> bool {
    m["ts"] == x["ts"] && x.get("by").is_none_or(|b| *b == m["by"]) && x.get("text").is_none_or(|t| t == first_text(&json!(m)))
}

/// Returns whether message `m`, of a card with events `evs`, tells the person about an approval to confirm (see `Board::approve`).
fn asks_yes(evs: &[Map<String, Value>], m: &Map<String, Value>) -> bool {
    evs.iter().filter_map(|e| e.get("approval")).any(|a| a["ask"].is_object() && is(m, &a["ask"]))
}

/// Returns whether only the person's word settles question `m`, of a card with events `evs`: it is a divergence, or tells them about an approval (see `asks_yes`).
fn only_theirs(evs: &[Map<String, Value>], m: &Map<String, Value>) -> bool {
    asks_yes(evs, m) || evs.iter().any(|e| e.get("kind").is_some_and(|k| k == "diverged") && e.get("of").map_or_else(|| e.get("n") == m.get("n"), |x| is(m, x)))
}

/// Returns whether answer `r` is known to be a person's: `heard` tells how (see `Board::approve`), or they wrote it on the page, signed as a person, from no agent session and not from the command line.
pub fn person(r: &Value) -> bool {
    let signed = r["by"].as_str().is_some_and(|b| b == "human" || b.starts_with("user:") || r["owner"].as_str().is_some_and(|o| o.eq_ignore_ascii_case(b)));
    matches!(r["heard"].as_str(), Some("chat" | "terminal")) || (signed && ["session", "via", "theirs", "to_confirm"].iter().all(|k| r[*k].is_null()))
}

/// Returns whether answer `text` is a no: its first word, case and accents aside, refuses or asks to wait (`não`, `no`, `not`, `never`, `espera`, `wait` and the like), also after a word that puts it off (`ainda`, `still`).
pub fn refuses(text: &str) -> bool {
    let text = crate::query::fold(text);
    let mut words = text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).skip_while(|w| matches!(*w, "ainda" | "still" | "por" | "enquanto" | "melhor"));
    words.next().is_some_and(|w| matches!(w, "nao" | "n" | "nunca" | "nem" | "negativo" | "recuso" | "recusado" | "espera" | "espere" | "aguarde" | "pare" | "no" | "nope" | "not" | "never" | "wait" | "stop" | "don" | "refuse" | "refused" | "reject" | "rejected"))
}

/// Returns whether answer `r` is a no (see `refuses`), in the words it was written with or in the ones it was corrected to: a correction never turns a no into a yes.
pub fn refused(r: &Value) -> bool {
    [first_text(r), &r["text"]].iter().any(|t| refuses(t.as_str().unwrap_or("")))
}

/// Returns the keys a question to the person carries besides its text, those that have something: `options`, the answers they can pick, trimmed; `suggest`, the number of the one the asker recommends (1 for the first); `meanwhile`, what holds until they answer. Fails with `an option is empty` for a blank option and with `suggest must be the number of an option, 1 to <k>; got <n>` for any other number.
pub fn choices(options: &[String], suggest: Option<i64>, meanwhile: Option<&str>) -> Result<Vec<(&'static str, Value)>> {
    let options: Vec<&str> = options.iter().map(|o| o.trim()).collect();
    if options.contains(&"") {
        return Err(BoardError::Usage("an option is empty".into()));
    }
    if let Some(n) = suggest.filter(|n| *n < 1 || *n > options.len() as i64) {
        return Err(BoardError::Usage(format!("suggest must be the number of an option, 1 to {}; got {n}", options.len())));
    }
    let mut out = Vec::new();
    if !options.is_empty() {
        out.push(("options", json!(options)));
    }
    out.extend(suggest.map(|n| ("suggest", json!(n))));
    out.extend(meanwhile.map(str::trim).filter(|m| !m.is_empty()).map(|m| ("meanwhile", json!(m))));
    Ok(out)
}

/// Returns {ts, by} of message `m`, which names it on every machine whatever its number: the `of` of the events that point to it.
pub(crate) fn named(m: &Map<String, Value>) -> Value {
    json!({"ts": m.get("ts"), "by": m.get("by")})
}

/// Returns the next message number of a card from its events: the highest number any `message` or `renumber` event gave plus one (deleted messages count), or 1.
pub(crate) fn next_n(evs: &[Map<String, Value>]) -> i64 {
    1 + evs.iter().filter_map(|e| match e.get("kind").and_then(Value::as_str) {
        Some("message") => e.get("n").and_then(Value::as_i64),
        Some("renumber") => e.get("to_n").and_then(Value::as_i64),
        _ => None,
    }).max().unwrap_or(0)
}

