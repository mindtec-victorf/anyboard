use crate::error::{BoardError, Result};
use crate::model::ids::{check_agent, check_by, parse_ttl};
use crate::model::text::{mentions, quoted};
use crate::model::time::{iso, now, now_ts, parse_ts, short_time};
use crate::store::board::{host_session, Board};
use crate::store::db::{sql_err, Db, WriteCtx};
use crate::store::read::{claim_of, hand_back, messages_of};
use serde_json::{json, Map, Value};

impl Board {
    /// Returns the board title for notices: its `title`, else its id.
    pub fn notice_title(&self) -> String {
        self.meta.get("title").and_then(Value::as_str).filter(|t| !t.is_empty()).unwrap_or(&self.id).to_string()
    }

    /// Records that `agent` works on a card for `ttl` (30m, 2h, 1d): renewing one's own claim extends it; another agent's active claim fails with `card <repr> is claimed by <agent> until <short time>[ (<note>)]; pick another card or use --force` unless `force`, which logs `forced_from`. The event carries agent, ttl, until (ISO), until_ts (epoch seconds) and, when `DEVBOARD_SESSION` is set, the agent session it came from as `session` and, when the app running that session names it (see `host_session`), that name as `host`.
    #[allow(clippy::too_many_arguments)]
    pub fn claim(&self, db: &mut Db, cid: &str, agent: &str, ttl: &str, note: Option<&str>, force: bool, src: Option<&str>) -> Result<Map<String, Value>> {
        let session = std::env::var("DEVBOARD_SESSION").ok().filter(|s| !s.is_empty());
        self.claim_in(db, cid, agent, ttl, note, force, src, session.as_deref())
    }

    /// Keeps `agent` of agent session `session` on a card: claims it for 2h when nobody holds it, renews the claim when `agent` holds it with less than an hour left, and leaves the card alone when another agent holds it or the claim has an hour or more left. Returns whether a claim was written.
    pub fn hold(&self, db: &mut Db, cid: &str, agent: &str, session: &str) -> Result<bool> {
        let due = match claim_of(&self.events(&db.conn, cid)?) {
            None => true,
            Some(c) if c.get("agent").and_then(Value::as_str) == Some(agent) => {
                c.get("until").and_then(Value::as_str).and_then(parse_ts).unwrap_or(0.0) - now_ts() < 3600.0
            }
            Some(_) => false,
        };
        if due {
            self.claim_in(db, cid, agent, "2h", None, false, None, Some(session))?;
        }
        Ok(due)
    }

    /// Writes a claim (see `claim_on`) in a transaction of its own and returns the card's view.
    #[allow(clippy::too_many_arguments)]
    fn claim_in(&self, db: &mut Db, cid: &str, agent: &str, ttl: &str, note: Option<&str>, force: bool, src: Option<&str>, session: Option<&str>) -> Result<Map<String, Value>> {
        db.write(|ctx| self.claim_on(ctx, cid, agent, ttl, note, force, src, session))?;
        self.view(&db.conn, cid)
    }

    /// Writes a claim as described by `claim` in the open transaction, tagging the event with `session` when given, and then with `host` as `claim` describes.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn claim_on(&self, ctx: &WriteCtx, cid: &str, agent: &str, ttl: &str, note: Option<&str>, force: bool, src: Option<&str>, session: Option<&str>) -> Result<()> {
        let agent = check_agent(agent)?;
        let seconds = parse_ttl(ttl)?;
        let note = note.map(str::trim).filter(|n| !n.is_empty());
        self.read_card(&ctx.tx, cid)?;
        let cur = claim_of(&self.events(&ctx.tx, cid)?);
        let mut extra = Vec::new();
        if let Some(c) = cur {
            let holder = c.get("agent").and_then(Value::as_str).unwrap_or("").to_string();
            if holder != agent {
                if !force {
                    let until = short_time(c.get("until").and_then(Value::as_str).unwrap_or(""));
                    let why = c.get("note").and_then(Value::as_str).filter(|n| !n.is_empty()).map(|n| format!(" ({n})")).unwrap_or_default();
                    return Err(BoardError::Claimed(format!(
                        "card {} is claimed by {holder} until {until}{why}; pick another card or use --force",
                        quoted(cid)
                    )));
                }
                extra.push(("forced_from", json!(holder)));
            }
        }
        let until = now_ts() + seconds as f64;
        let mut fields = vec![("agent", json!(agent)), ("ttl", json!(ttl)), ("until", json!(iso(until))), ("until_ts", json!(until))];
        fields.extend(extra);
        if let Some(s) = session {
            fields.push(("session", json!(s)));
            if let Some(h) = host_session() {
                fields.push(("host", json!(h)));
            }
        }
        self.append_event(ctx, cid, &agent, "claim", None, note, fields, src)?;
        Ok(())
    }

    /// Drops `agent`'s claim on a card, with an optional handoff note; fails with `card <repr> is not claimed` when nobody holds it and with a conflict `card <repr> is claimed by <holder>, not <agent>` when someone else does.
    pub fn release(&self, db: &mut Db, cid: &str, agent: &str, note: Option<&str>, src: Option<&str>) -> Result<Map<String, Value>> {
        let agent = check_agent(agent)?;
        let note = note.map(str::trim).filter(|n| !n.is_empty());
        db.write(|ctx| {
            self.read_card(&ctx.tx, cid)?;
            let Some(cur) = claim_of(&self.events(&ctx.tx, cid)?) else {
                return Err(BoardError::Usage(format!("card {} is not claimed", quoted(cid))));
            };
            let holder = cur.get("agent").and_then(Value::as_str).unwrap_or("");
            if holder != agent {
                return Err(BoardError::Claimed(format!("card {} is claimed by {holder}, not {agent}", quoted(cid))));
            }
            self.append_event(ctx, cid, &agent, "release", None, note, vec![("agent", json!(agent))], src)?;
            Ok(())
        })?;
        self.view(&db.conn, cid)
    }

    /// Ends whatever claim an agent holds on a card, on behalf of `by`: logs a `release` event signed `by` with {agent, forced_from} set to the holder; does nothing when nobody holds the card.
    pub fn force_release(&self, db: &mut Db, cid: &str, by: &str, src: Option<&str>) -> Result<()> {
        let by = check_by(by)?;
        db.write(|ctx| {
            if let Some(cur) = claim_of(&self.events(&ctx.tx, cid)?) {
                let holder = cur.get("agent").cloned().unwrap_or(Value::Null);
                self.append_event(ctx, cid, &by, "release", None, None, vec![("agent", holder.clone()), ("forced_from", holder)], src)?;
            }
            Ok(())
        })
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
        let by = check_by(by)?;
        let text = text.trim();
        if text.is_empty() {
            return Err(BoardError::Usage("message is empty".into()));
        }
        let (n, title) = db.write(|ctx| {
            let (card, _, _) = self.read_card(&ctx.tx, cid)?;
            let n = next_n(&self.events(&ctx.tx, cid)?);
            self.append_event(ctx, cid, &by, "message", None, Some(text), vec![("n", json!(n))], src)?;
            Ok((n, card.get("title").and_then(Value::as_str).unwrap_or("").to_string()))
        })?;
        self.tell_mentioned(cid, &title, text, &by);
        self.message_n(db, cid, n)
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
            let mut fields = vec![("n", json!(n)), ("emoji", json!(emoji)), ("on", json!(!had))];
            if let Some((rb, rt)) = reply {
                fields.push(("reply_by", json!(rb)));
                fields.push(("reply_ts", json!(rt)));
            }
            self.append_event(ctx, cid, &by, "react", None, None, fields, src)
        })?;
        self.message_n(db, cid, n)
    }

    /// An agent asks the person for something: logs a message to `user` with the card's previous assignee (with the agent session it came from, see `append_event`, so that session hears about the open question), assigns the card to `user` (a `set` event, only when it was not already), and shows a desktop notice; fails with `request is empty` for blank text.
    pub fn ask(&self, db: &mut Db, cid: &str, text: &str, by: &str, src: Option<&str>) -> Result<Map<String, Value>> {
        let by = check_by(by)?;
        let text = text.trim();
        if text.is_empty() {
            return Err(BoardError::Usage("request is empty".into()));
        }
        let (n, title) = db.write(|ctx| {
            let (mut card, _, _) = self.read_card(&ctx.tx, cid)?;
            let n = next_n(&self.events(&ctx.tx, cid)?);
            let prev = card.get("assignee").cloned().unwrap_or(Value::Null);
            self.append_event(ctx, cid, &by, "message", None, Some(text), vec![("n", json!(n)), ("to", json!("user")), ("prev_assignee", prev.clone())], src)?;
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

    /// Answers message `n` of a card, adding the answer to its thread. The person (`by` = `human`) answering an open request to the user closes it, and when it was the last open request and the card is still for the user, the card goes back to whoever should have it (see `hand_back`) in a `set` event. Any other answer by the person leaves the message open for the agents (the event is marked `reopen`), so they read it in their inbox. An agent's answer closes an open message and only adds to the thread of a closed one. An answer that mentions a person tells the person (see `tell_mentioned`). Fails with `reply is empty` or `message <n> not found on card <repr>`.
    pub fn reply(&self, db: &mut Db, cid: &str, n: i64, text: &str, by: &str, src: Option<&str>) -> Result<Map<String, Value>> {
        let by = check_by(by)?;
        let text = text.trim();
        if text.is_empty() {
            return Err(BoardError::Usage("reply is empty".into()));
        }
        let title = db.write(|ctx| {
            let (mut card, _, _) = self.read_card(&ctx.tx, cid)?;
            let title = card.get("title").and_then(Value::as_str).unwrap_or("").to_string();
            let msgs = messages_of(&self.events(&ctx.tx, cid)?);
            let Some(m) = msgs.iter().find(|m| m.get("n").and_then(Value::as_i64) == Some(n)).cloned() else {
                return Err(BoardError::NotFound(format!("message {n} not found on card {}", quoted(cid))));
            };
            let open = m.get("open").and_then(Value::as_bool).unwrap_or(false);
            let request = m.get("to").and_then(Value::as_str) == Some("user");
            let reopen = by == "human" && !(open && request);
            let mut fields = vec![("reply_to", json!(n))];
            if reopen {
                fields.push(("reopen", json!(true)));
            }
            self.append_event(ctx, cid, &by, "reply", None, Some(text), fields, src)?;
            if reopen || !open {
                return Ok(title);
            }
            let still_open = msgs.iter().any(|x| {
                x.get("open").and_then(Value::as_bool) == Some(true)
                    && x.get("to").and_then(Value::as_str) == Some("user")
                    && x.get("n").and_then(Value::as_i64) != Some(n)
            });
            if m.get("to").and_then(Value::as_str) == Some("user") && !still_open && card.get("assignee").and_then(Value::as_str) == Some("user") {
                let back = hand_back(&m);
                card.insert("assignee".into(), json!(back));
                card.insert("updated".into(), json!(now()));
                self.store_card(ctx, &card)?;
                let mut ch = Map::new();
                ch.insert("assignee".into(), json!(["user", back]));
                self.append_event(ctx, cid, &by, "set", Some(ch), None, vec![], src)?;
            }
            Ok(title)
        })?;
        self.tell_mentioned(cid, &title, text, &by);
        self.message_n(db, cid, n)
    }

    /// Deletes message `n` of a card with its thread: an `unsay` event takes it out of the card's messages, the inbox and the requests, while the history keeps what was said; its number is not given to a later message. Fails with `message <n> not found on card <repr>`.
    pub fn unsay(&self, db: &mut Db, cid: &str, n: i64, by: &str, src: Option<&str>) -> Result<Map<String, Value>> {
        let by = check_by(by)?;
        db.write(|ctx| {
            self.read_card(&ctx.tx, cid)?;
            if !messages_of(&self.events(&ctx.tx, cid)?).iter().any(|m| m.get("n").and_then(Value::as_i64) == Some(n)) {
                return Err(BoardError::NotFound(format!("message {n} not found on card {}", quoted(cid))));
            }
            self.append_event(ctx, cid, &by, "unsay", None, None, vec![("n", json!(n))], src)
        })?;
        Ok(json!({"n": n, "deleted": true}).as_object().cloned().unwrap_or_default())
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
            let extra = vec![("n", json!(n)), ("to", m.get("to").cloned().unwrap_or(json!("agent"))), ("open", m.get("open").cloned().unwrap_or(json!(false)))];
            self.append_event(ctx, cid, &by, "resay", None, None, extra, src)
        })?;
        self.message_n(db, cid, n)
    }

    /// Returns the open messages of the board addressed to `to` (`agent` for the inbox, `user` for requests), oldest first by (time, card, number), each with `card` and `title` added.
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
                if m.get("open").and_then(Value::as_bool) != Some(true) || m.get("to").and_then(Value::as_str) != Some(to) {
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

    /// Returns the active claims of the board in card order, each {agent, since, until, note, card, title}.
    pub fn claims(&self, conn: &rusqlite::Connection) -> Result<Vec<Map<String, Value>>> {
        let p = self.projections(conn)?;
        let mut out = Vec::new();
        for cid in self.card_ids(conn)? {
            if let Some(c) = p.claims.get(&cid) {
                let mut c = c.clone();
                let title = self.read_card(conn, &cid)?.0.get("title").cloned().unwrap_or(Value::Null);
                c.insert("card".into(), json!(cid));
                c.insert("title".into(), title);
                out.push(c);
            }
        }
        Ok(out)
    }
}

/// Returns the next message number of a card from its events: the highest number any `message` event used plus one (deleted messages count), or 1.
fn next_n(evs: &[Map<String, Value>]) -> i64 {
    1 + evs.iter().filter(|e| e.get("kind").and_then(Value::as_str) == Some("message")).filter_map(|e| e.get("n").and_then(Value::as_i64)).max().unwrap_or(0)
}

