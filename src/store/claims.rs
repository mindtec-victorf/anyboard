//! `Claim`: one agent's place on a card. With `item` (the text of a checklist item) it holds that item alone; with `presence` it only says the agent wrote on the card, holding nothing; with neither it holds the whole card.
//!
//! `Want`: what a claim asks for: `Any` renews the item the agent holds, else takes the whole card; `Item` takes the checklist item of that number (1-based); `Presence` renews the item or the whole card the agent holds, else marks it as being on the card, holding nothing.

use crate::error::{BoardError, Result};
use crate::model::derive;
use crate::model::ids::{check_agent, check_by, parse_ttl};
use crate::model::text::quoted;
use crate::model::time::{iso, now_ts, parse_ts, short_time};
use crate::store::board::{host_session, Board};
use crate::store::db::{sql_err, Db, WriteCtx};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};

#[derive(Debug, Clone, PartialEq)]
pub struct Claim {
    pub agent: String,
    pub item: Option<String>,
    pub presence: bool,
    pub since: Option<String>,
    pub until: Option<String>,
    pub until_ts: f64,
    pub note: Option<String>,
    pub session: Option<String>,
    pub host: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Want {
    Any,
    Item(i64),
    Presence,
}

impl Claim {
    /// Returns whether the claim holds the whole card.
    pub fn whole(&self) -> bool {
        self.item.is_none() && !self.presence
    }

    /// Returns the claim as JSON: agent, since, until and note, then session, host, item and `presence: true` only when set.
    pub fn to_map(&self) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert("agent".into(), json!(self.agent));
        m.insert("since".into(), json!(self.since));
        m.insert("until".into(), json!(self.until));
        m.insert("note".into(), json!(self.note));
        for (k, v) in [("session", &self.session), ("host", &self.host), ("item", &self.item)] {
            if let Some(v) = v.as_deref().filter(|v| !v.is_empty()) {
                m.insert(k.into(), json!(v));
            }
        }
        if self.presence {
            m.insert("presence".into(), json!(true));
        }
        m
    }

    /// Returns the claim as `to_map` does, with `n` added: the number of the first item of `items` whose text is the claim's item, absent when the item was rewritten or removed.
    pub fn view(&self, items: &[(usize, bool, String)]) -> Map<String, Value> {
        let mut m = self.to_map();
        if let Some(n) = self.item.as_ref().and_then(|t| number_of(items, t)) {
            m.insert("n".into(), json!(n));
        }
        m
    }
}

/// Returns the 1-based number of the first checklist item whose text is `text`.
pub fn number_of(items: &[(usize, bool, String)], text: &str) -> Option<i64> {
    items.iter().position(|i| i.2 == text).map(|i| i as i64 + 1)
}

/// Applies one event to the claims of a card, expired ones included. A `claim` replaces the claim of the same agent in its place, keeping `since` when that one had not expired at the event's time. A claim on the whole card ends every other claim; a claim on an item ends any other on that item and any on the whole card. Either way the other agents' claims that had expired and hold no other item end too. A `release` ends the claim of its `agent`, or every claim when it names none. Other kinds change nothing.
pub fn apply(list: &mut Vec<Claim>, ev: &Map<String, Value>) {
    let s = |k: &str| ev.get(k).and_then(Value::as_str).map(str::to_string);
    match ev.get("kind").and_then(Value::as_str) {
        Some("claim") => {
            let at = s("ts").as_deref().and_then(parse_ts).unwrap_or(0.0);
            let mut new = Claim {
                agent: s("agent").unwrap_or_default(),
                item: s("item"),
                presence: ev.get("presence") == Some(&json!(true)),
                since: s("ts"),
                until: s("until"),
                until_ts: ev.get("until_ts").and_then(Value::as_f64).unwrap_or(0.0),
                note: s("note"),
                session: s("session"),
                host: s("host"),
            };
            let own = list.iter().position(|c| c.agent == new.agent);
            if let Some(old) = own.map(|i| &list[i]).filter(|c| c.until_ts > at) {
                new.since = old.since.clone();
            }
            match own {
                Some(i) => list[i] = new.clone(),
                None => list.push(new.clone()),
            }
            list.retain(|c| {
                c.agent == new.agent
                    || !(new.whole() || (new.item.is_some() && (c.item == new.item || c.whole())) || (c.item.is_none() && c.until_ts <= at))
            });
        }
        Some("release") => match s("agent") {
            Some(a) => list.retain(|c| c.agent != a),
            None => list.clear(),
        },
        _ => {}
    }
}

/// Replays a card's events into its claims still active at `now`, in the order the agents came.
pub fn claims_at(evs: &[Map<String, Value>], now: f64) -> Vec<Claim> {
    let mut list = Vec::new();
    evs.iter().for_each(|e| apply(&mut list, e));
    list.retain(|c| c.until_ts > now);
    list
}

/// Replays a card's events into its active claims (see `claims_at`).
pub fn claims_of(evs: &[Map<String, Value>]) -> Vec<Claim> {
    claims_at(evs, now_ts())
}

/// Returns the first active claim of a card (see `claims_of`) as JSON (see `Claim::to_map`).
pub fn claim_of(evs: &[Map<String, Value>]) -> Option<Map<String, Value>> {
    claims_of(evs).first().map(Claim::to_map)
}

/// Returns the open checklist items of `md` nobody but `agent` holds, as (number, text).
pub fn free_items(md: &str, claims: &[Claim], agent: Option<&str>) -> Vec<(i64, String)> {
    derive::checklist(md)
        .into_iter()
        .enumerate()
        .filter(|(_, (_, done, text))| !done && !claims.iter().any(|c| Some(c.agent.as_str()) != agent && c.item.as_deref() == Some(text.as_str())))
        .map(|(i, (_, _, text))| (i as i64 + 1, text))
        .collect()
}

/// Returns the lines that tell which items of card `cid` are free and the command that takes the first, or that none is.
pub fn free_text(cid: &str, free: &[(i64, String)]) -> String {
    match free.first() {
        Some((n, _)) => {
            let list = free.iter().map(|(n, t)| format!("{n} {t}")).collect::<Vec<_>>().join("; ");
            format!("free: {list}\ntake it: devboard claim {cid} --item {n}")
        }
        None => "free: no item left".into(),
    }
}

/// Reads the claims stored for a card, expired ones included.
fn stored(conn: &Connection, board: &str, cid: &str) -> Result<Vec<Claim>> {
    let mut st = conn
        .prepare_cached("SELECT agent, item, presence, since, until, until_ts, note, session, host FROM holds WHERE board = ?1 AND card = ?2 ORDER BY pos")
        .map_err(sql_err)?;
    let rows = st.query_map(params![board, cid], |r| from_row(r, 0)).map_err(sql_err)?;
    rows.collect::<rusqlite::Result<_>>().map_err(sql_err)
}

/// Builds a claim from the nine columns of `holds` that start at `at`: agent, item, presence, since, until, until_ts, note, session, host.
fn from_row(r: &rusqlite::Row, at: usize) -> rusqlite::Result<Claim> {
    Ok(Claim {
        agent: r.get(at)?,
        item: r.get(at + 1)?,
        presence: r.get::<_, Option<i64>>(at + 2)?.unwrap_or(0) == 1,
        since: r.get(at + 3)?,
        until: r.get(at + 4)?,
        until_ts: r.get(at + 5)?,
        note: r.get(at + 6)?,
        session: r.get(at + 7)?,
        host: r.get(at + 8)?,
    })
}

/// Returns the active claims of every card of a board, each card's in the order the agents came.
pub fn active(conn: &Connection, board: &str) -> Result<std::collections::HashMap<String, Vec<Claim>>> {
    let mut st = conn
        .prepare_cached("SELECT card, agent, item, presence, since, until, until_ts, note, session, host FROM holds WHERE board = ?1 AND until_ts > ?2 ORDER BY card, pos")
        .map_err(sql_err)?;
    let rows = st.query_map(params![board, now_ts()], |r| Ok((r.get::<_, String>(0)?, from_row(r, 1)?))).map_err(sql_err)?;
    let mut out: std::collections::HashMap<String, Vec<Claim>> = std::collections::HashMap::new();
    for (card, c) in rows.flatten() {
        out.entry(card).or_default().push(c);
    }
    Ok(out)
}

/// Updates the stored claims of a card for a `claim` or `release` event (see `apply`). A card has one row, whose own columns are those of its first claim that is still active at the event's time (its first one when none is), which is what an earlier version reads; `list` keeps every claim as JSON, and is null when the only claim is on the whole card.
pub fn project(conn: &Connection, board: &str, cid: &str, ev: &Map<String, Value>) -> Result<()> {
    let mut list = stored(conn, board, cid)?;
    apply(&mut list, ev);
    let at = ev.get("ts").and_then(Value::as_str).and_then(parse_ts).unwrap_or(0.0);
    let Some(first) = list.iter().find(|c| c.until_ts > at).or(list.first()) else {
        conn.execute("DELETE FROM claims WHERE board = ?1 AND card = ?2", params![board, cid]).map_err(sql_err)?;
        return Ok(());
    };
    let all = (list.len() > 1 || !first.whole()).then(|| {
        let rows: Vec<Value> = list
            .iter()
            .map(|c| {
                let mut m = c.to_map();
                m.insert("until_ts".into(), json!(c.until_ts));
                Value::Object(m)
            })
            .collect();
        Value::Array(rows).to_string()
    });
    conn.execute(
        "INSERT OR REPLACE INTO claims (board, card, agent, since, until, until_ts, note, session, host, list) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![board, cid, first.agent, first.since, first.until, first.until_ts, first.note, first.session, first.host, all],
    )
    .map_err(sql_err)?;
    Ok(())
}

/// Makes the temporary view `holds` of this connection, one row per claim with the columns board, card, pos (its place on the card), agent, item, presence (1 or 0), since, until, until_ts, note, session and host. It also reads a database whose `claims` table has no `list` column yet.
pub fn make_view(conn: &Connection) -> Result<()> {
    let has_list = conn
        .query_row("SELECT 1 FROM pragma_table_info('claims') WHERE name = 'list'", [], |_| Ok(()))
        .optional()
        .map_err(sql_err)?
        .is_some();
    let plain = "SELECT board, card, 0 AS pos, agent, NULL AS item, 0 AS presence, since, until, until_ts, note, session, host FROM main.claims";
    let get = |k: &str| format!("json_extract(j.value, '$.{k}')");
    let sql = if has_list {
        let cols = ["agent", "item", "presence", "since", "until", "until_ts", "note", "session", "host"].map(get).join(", ");
        format!("{plain} WHERE list IS NULL UNION ALL SELECT c.board, c.card, j.key, {cols} FROM main.claims c, json_each(c.list) j WHERE c.list IS NOT NULL")
    } else {
        plain.to_string()
    };
    conn.execute_batch(&format!("DROP VIEW IF EXISTS temp.holds; CREATE TEMP VIEW holds AS {sql}")).map_err(sql_err)
}

/// Returns why `agent` may not take what it asked of card `cid`: a line for the agent in the way and, on a card already divided into items, the free ones with the command that takes one.
fn refusal(cid: &str, item: Option<i64>, holder: &Claim, others: &[Claim], free: &[(i64, String)]) -> BoardError {
    let until = short_time(holder.until.as_deref().unwrap_or(""));
    BoardError::Claimed(if let Some(n) = item.filter(|_| holder.item.is_some()) {
        format!("item {n} of card {} is claimed by {} until {until}\n{}", quoted(cid), holder.agent, free_text(cid, free))
    } else if others.iter().any(|c| c.item.is_some()) {
        let who = if others.len() == 1 { "1 agent".to_string() } else { format!("{} agents", others.len()) };
        format!("card {} has {who} on its items; say which item you take\n{}", quoted(cid), free_text(cid, free))
    } else {
        let why = holder.note.as_deref().filter(|n| !n.is_empty()).map(|n| format!(" ({n})")).unwrap_or_default();
        format!("card {} is claimed by {} until {until}{why}; pick another card or use --force", quoted(cid), holder.agent)
    })
}

impl Board {
    /// Records that `agent` works on a card for `ttl` (30m, 2h, 1d): renews the item it holds, else takes the whole card, which needs nobody else on it. What another agent holds fails as `refusal` says unless `force`, which takes it and logs `forced_from`. The event is the one `claim_on` writes, with the agent session of `DEVBOARD_SESSION` when set.
    #[allow(clippy::too_many_arguments)]
    pub fn claim(&self, db: &mut Db, cid: &str, agent: &str, ttl: &str, note: Option<&str>, force: bool, src: Option<&str>) -> Result<Map<String, Value>> {
        self.claim_want(db, cid, agent, ttl, note, Want::Any, force, src)
    }

    /// Records, like `claim`, that `agent` works on checklist item `n` (1-based) of a card alone. An item is refused while another agent holds it or the whole card, when it is already ticked and when the checklist has no such number; an agent holds one item at a time, so a claim on another item moves it.
    #[allow(clippy::too_many_arguments)]
    pub fn claim_item(&self, db: &mut Db, cid: &str, agent: &str, ttl: &str, note: Option<&str>, n: i64, force: bool, src: Option<&str>) -> Result<Map<String, Value>> {
        self.claim_want(db, cid, agent, ttl, note, Want::Item(n), force, src)
    }

    /// Writes a claim (see `claim_on`) in a transaction of its own, from the agent session of `DEVBOARD_SESSION` when set, and returns the card's view.
    #[allow(clippy::too_many_arguments)]
    fn claim_want(&self, db: &mut Db, cid: &str, agent: &str, ttl: &str, note: Option<&str>, want: Want, force: bool, src: Option<&str>) -> Result<Map<String, Value>> {
        let session = std::env::var("DEVBOARD_SESSION").ok().filter(|s| !s.is_empty());
        db.write(|ctx| self.claim_on(ctx, cid, agent, ttl, note, want, false, force, src, session.as_deref()))?;
        self.view(&db.conn, cid)
    }

    /// Keeps `agent` of agent session `session` on a card: marks it as present for 2h when nobody is on the card, renews its claim as it is with less than an hour left, and leaves the card alone when only others are on it or the claim has an hour or more left. The event carries `auto: true`, so it does not pass for a claim the agent asked for (see `home::idle`). Returns whether a claim was written.
    pub fn hold(&self, db: &mut Db, cid: &str, agent: &str, session: &str) -> Result<bool> {
        let list = claims_of(&self.events(&db.conn, cid)?);
        let due = match list.iter().find(|c| c.agent == agent) {
            Some(c) => c.until_ts - now_ts() < 3600.0,
            None => list.is_empty(),
        };
        if due {
            db.write(|ctx| self.claim_on(ctx, cid, agent, "2h", None, Want::Presence, true, false, None, Some(session)))?;
        }
        Ok(due)
    }

    /// Gives agent session `session` back the claim `agent` had on a card when it ran out and nobody is on the card now, as it was: the whole card, the item while it is still open, else the presence, for the same length and with the same note. A claim that was released, or that another session made, does not come back. The event carries `auto: true` like the one of `hold`. Returns whether a claim was written.
    pub fn renew(&self, db: &mut Db, cid: &str, agent: &str, session: &str) -> Result<bool> {
        let events = self.events(&db.conn, cid)?;
        let all = claims_at(&events, 0.0);
        let Some(old) = all.iter().find(|c| c.agent == agent && c.session.as_deref() == Some(session)).filter(|_| claims_of(&events).is_empty()) else { return Ok(false) };
        let (_, md, _) = self.read_card(&db.conn, cid)?;
        let want = match &old.item {
            None if old.presence => Want::Presence,
            None => Want::Any,
            Some(text) => free_items(&md, &[], None).into_iter().find(|i| i.1 == *text).map_or(Want::Presence, |i| Want::Item(i.0)),
        };
        let ttl = events.iter().rev().find(|e| e.get("kind") == Some(&json!("claim")) && e.get("agent") == Some(&json!(agent))).and_then(|e| e.get("ttl")).and_then(Value::as_str).unwrap_or("2h");
        db.write(|ctx| self.claim_on(ctx, cid, agent, ttl, old.note.as_deref(), want, true, false, None, Some(session)))?;
        Ok(true)
    }

    /// Writes a claim of what `want` says in the open transaction. The event carries agent, ttl, until (ISO), until_ts (epoch seconds), `item` (the text of the item) or `presence` when the claim has them, `auto: true` when `auto` says nobody asked for it, and, when `session` is given, that agent session and, when the app running it names it (see `host_session`), that name as `host`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn claim_on(&self, ctx: &WriteCtx, cid: &str, agent: &str, ttl: &str, note: Option<&str>, want: Want, auto: bool, force: bool, src: Option<&str>, session: Option<&str>) -> Result<()> {
        let agent = check_agent(agent)?;
        let seconds = parse_ttl(ttl)?;
        let note = note.map(str::trim).filter(|n| !n.is_empty());
        let (_, md, _) = self.read_card(&ctx.tx, cid)?;
        let items = derive::checklist(&md);
        let (mine, others): (Vec<Claim>, Vec<Claim>) = claims_of(&self.events(&ctx.tx, cid)?).into_iter().partition(|c| c.agent == agent);
        let free = free_items(&md, &others, None);
        let mut item = match want {
            Want::Item(_) => None,
            _ => mine.first().and_then(|c| c.item.clone()).filter(|t| number_of(&items, t).is_some()),
        };
        let mut blocker = None;
        if let Want::Item(n) = want {
            let (_, text) = derive::toggle(&md, n, true)?;
            if items[n as usize - 1].1 {
                return Err(BoardError::Usage(format!("item {n} of card {} is already done\n{}", quoted(cid), free_text(cid, &free))));
            }
            blocker = others.iter().find(|c| c.whole() || c.item.as_deref() == Some(text.as_str()));
            item = Some(text);
        } else if want == Want::Any && item.is_none() {
            blocker = others.iter().find(|c| !c.presence);
        }
        let mut fields = Vec::new();
        if let Some(b) = blocker {
            if !force {
                return Err(refusal(cid, if let Want::Item(n) = want { Some(n) } else { None }, b, &others, &free));
            }
            let from = if item.is_some() { b.agent.clone() } else { others.iter().map(|c| c.agent.as_str()).collect::<Vec<_>>().join(", ") };
            fields.push(("forced_from", json!(from)));
        }
        let until = now_ts() + seconds as f64;
        let mut all = vec![("agent", json!(agent)), ("ttl", json!(ttl)), ("until", json!(iso(until))), ("until_ts", json!(until))];
        all.append(&mut fields);
        if let Some(t) = item {
            all.push(("item", json!(t)));
        } else if want == Want::Presence && !mine.first().is_some_and(Claim::whole) {
            all.push(("presence", json!(true)));
        }
        if auto {
            all.push(("auto", json!(true)));
        }
        if let Some(s) = session {
            all.push(("session", json!(s)));
            if let Some(h) = host_session() {
                all.push(("host", json!(h)));
            }
        }
        self.append_event(ctx, cid, &agent, "claim", None, note, all, src)?;
        Ok(())
    }

    /// Returns the claims of card `cid` that count for `agent` ending its own: the active ones and its last one even when its time ran out, as long as nobody took its place since. Fails when `agent` has none: with `card <repr> is not claimed` when nobody holds it and with a conflict `card <repr> is claimed by <holders>, not <agent>` when only others do.
    pub(super) fn held_with(&self, conn: &Connection, cid: &str, agent: &str) -> Result<Vec<Claim>> {
        self.read_card(conn, cid)?;
        let now = now_ts();
        let mut list = claims_at(&self.events(conn, cid)?, f64::NEG_INFINITY);
        list.retain(|c| c.until_ts > now || c.agent == agent);
        if list.is_empty() {
            return Err(BoardError::Usage(format!("card {} is not claimed", quoted(cid))));
        }
        if !list.iter().any(|c| c.agent == agent) {
            let who = list.iter().map(|c| c.agent.as_str()).collect::<Vec<_>>().join(", ");
            return Err(BoardError::Claimed(format!("card {} is claimed by {who}, not {agent}", quoted(cid))));
        }
        Ok(list)
    }

    /// Returns whether `agent` has a claim of card `cid` to end (see `held_with`).
    pub fn holds(&self, conn: &Connection, cid: &str, agent: &str) -> Result<bool> {
        self.read_card(conn, cid)?;
        Ok(self.held_with(conn, cid, agent).is_ok())
    }

    /// Drops `agent`'s claim on a card, leaving those of the others, with an optional handoff note; fails as `held_with` says.
    pub fn release(&self, db: &mut Db, cid: &str, agent: &str, note: Option<&str>, src: Option<&str>) -> Result<Map<String, Value>> {
        let agent = check_agent(agent)?;
        let note = note.map(str::trim).filter(|n| !n.is_empty());
        db.write(|ctx| {
            self.held_with(&ctx.tx, cid, &agent)?;
            self.append_event(ctx, cid, &agent, "release", None, note, vec![("agent", json!(agent))], src)?;
            Ok(())
        })?;
        self.view(&db.conn, cid)
    }

    /// Ends the claims agents hold on a card, on behalf of `by`: that of `agent` alone when given, else every one. Logs one `release` event per claim signed `by` with {agent, forced_from} set to its holder; does nothing when there is none to end.
    pub fn force_release(&self, db: &mut Db, cid: &str, agent: Option<&str>, by: &str, src: Option<&str>) -> Result<()> {
        let by = check_by(by)?;
        db.write(|ctx| {
            for c in claims_of(&self.events(&ctx.tx, cid)?).into_iter().filter(|c| agent.is_none_or(|a| a == c.agent)) {
                self.append_event(ctx, cid, &by, "release", None, None, vec![("agent", json!(c.agent)), ("forced_from", json!(c.agent))], src)?;
            }
            Ok(())
        })
    }

    /// Returns the active claims of the board in card order, one row per agent on a card: {agent, since, until, note, card, title}, plus session, host, item, n and presence as `Claim::view` gives them.
    pub fn claims(&self, conn: &Connection) -> Result<Vec<Map<String, Value>>> {
        let all = active(conn, &self.id)?;
        let mut out = Vec::new();
        for cid in self.card_ids(conn)? {
            let Some(list) = all.get(&cid) else { continue };
            let (card, md, _) = self.read_card(conn, &cid)?;
            let items = derive::checklist(&md);
            for c in list {
                let mut c = c.view(&items);
                c.insert("card".into(), json!(cid));
                c.insert("title".into(), card.get("title").cloned().unwrap_or(Value::Null));
                out.push(c);
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(v: Value) -> Map<String, Value> {
        v.as_object().cloned().unwrap()
    }

    fn claim(agent: &str, at: f64, more: Value) -> Map<String, Value> {
        let mut e = ev(json!({"kind": "claim", "agent": agent, "by": agent, "ts": iso(at), "until_ts": at + 7200.0}));
        e.extend(ev(more));
        e
    }

    fn who(evs: &[Map<String, Value>], now: f64) -> Vec<(String, Option<String>)> {
        claims_at(evs, now).into_iter().map(|c| (c.agent, c.item)).collect()
    }

    #[test]
    fn items_of_one_card_go_to_different_agents() {
        let mut evs = vec![claim("a", 0.0, json!({"item": "Pay"})), claim("b", 10.0, json!({"item": "Test"}))];
        assert_eq!(who(&evs, 20.0), [("a".into(), Some("Pay".into())), ("b".into(), Some("Test".into()))]);
        evs.push(ev(json!({"kind": "release", "agent": "a", "ts": iso(30.0)})));
        assert_eq!(who(&evs, 40.0), [("b".to_string(), Some("Test".to_string()))]);
        evs.push(claim("b", 50.0, json!({"item": "Write"})));
        assert_eq!(who(&evs, 60.0), [("b".to_string(), Some("Write".to_string()))]);
    }

    #[test]
    fn a_claim_of_an_earlier_version_still_replaces_the_one_before() {
        let evs = vec![claim("a", 0.0, json!({})), claim("b", 10.0, json!({"forced_from": "a"}))];
        assert_eq!(who(&evs, 20.0), [("b".to_string(), None)]);
        assert!(who(&evs, 8000.0).is_empty());
    }

    #[test]
    fn a_presence_leaves_the_items_free() {
        let evs = vec![claim("a", 0.0, json!({"presence": true})), claim("b", 10.0, json!({"item": "Test"}))];
        assert_eq!(who(&evs, 20.0).len(), 2);
        let free = free_items("- [x] Plan\n- [ ] Pay\n- [ ] Test\n", &claims_at(&evs, 20.0), Some("a"));
        assert_eq!(free, [(2, "Pay".to_string())]);
    }

    #[test]
    fn a_moved_item_keeps_its_claim_and_a_rewritten_one_loses_it() {
        let c = claims_at(&[claim("a", 0.0, json!({"item": "Pay"}))], 1.0).remove(0);
        assert_eq!(c.view(&derive::checklist("- [ ] New\n- [ ] Pay\n"))["n"], 2);
        assert!(!c.view(&derive::checklist("- [ ] Pay by card\n")).contains_key("n"));
    }

    fn board() -> (tempfile::TempDir, Db, Board) {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Db::open_rw(dir.path()).unwrap();
        let b = Board::init(&mut db, "p", "P", &[], None, dir.path()).unwrap();
        b.add(&mut db, "1", "Checkout", Map::new(), Some("- [ ] Pay\n- [ ] Test\n- [ ] Write\n".into()), "human", None).unwrap();
        (dir, db, b)
    }

    #[test]
    fn a_taken_item_is_refused_with_the_free_ones() {
        let (_dir, mut db, b) = board();
        b.claim_item(&mut db, "1", "a", "2h", None, 1, false, None).unwrap();
        let e = b.claim_item(&mut db, "1", "b", "2h", None, 1, false, None).unwrap_err().message().to_string();
        assert!(e.contains("claimed by a") && e.contains("free: 2 Test; 3 Write") && e.ends_with("devboard claim 1 --item 2"), "{e}");
        assert!(b.claim(&mut db, "1", "b", "2h", None, false, None).is_err());
        let v = b.claim_item(&mut db, "1", "b", "2h", None, 2, false, None).unwrap();
        assert_eq!(v["claimed_by"]["agent"], "a");
        assert_eq!((&v["claims"][1]["agent"], &v["claims"][1]["n"]), (&json!("b"), &json!(2)));
        let v = b.claim(&mut db, "1", "c", "2h", None, true, None).unwrap();
        assert_eq!(v["claimed_by"]["agent"], "c");
        assert!(v.get("claims").is_none());
    }

    #[test]
    fn finishing_frees_only_the_callers_part_and_the_last_one_sets_the_next_step() {
        let (_dir, mut db, b) = board();
        b.claim_item(&mut db, "1", "a", "2h", None, 1, false, None).unwrap();
        b.claim_item(&mut db, "1", "b", "2h", None, 2, false, None).unwrap();
        let v = b.finish(&mut db, "1", "a", &[1], Some("Ship it"), None, None).unwrap();
        assert!(v.get("next").is_none());
        assert_eq!(v["claimed_by"]["agent"], "b");
        let evs = b.events(&db.conn, "1").unwrap();
        assert_eq!(evs.last().unwrap()["note"], "next: Ship it");
        let v = b.finish(&mut db, "1", "b", &[2], Some("Write it"), None, None).unwrap();
        assert_eq!((&v["next"], &v["claimed_by"]), (&json!("Write it"), &Value::Null));
    }

    #[test]
    fn the_stored_claims_match_the_history_and_an_earlier_version_reads_the_first() {
        let (_dir, mut db, b) = board();
        b.hold(&mut db, "1", "a", "s1").unwrap();
        b.claim_item(&mut db, "1", "b", "2h", None, 2, false, None).unwrap();
        let evs = b.events(&db.conn, "1").unwrap();
        let kept = active(&db.conn, "p").unwrap().remove("1").unwrap();
        assert_eq!(kept.iter().map(|c| &c.agent).collect::<Vec<_>>(), claims_of(&evs).iter().map(|c| &c.agent).collect::<Vec<_>>());
        let first: String = db.conn.query_row("SELECT agent FROM claims", [], |r| r.get(0)).unwrap();
        assert_eq!(first, "a");
        db.conn.execute("UPDATE claims SET agent = 'old', list = NULL", []).unwrap();
        assert_eq!(active(&db.conn, "p").unwrap()["1"][0].agent, "old");
    }

    #[test]
    fn the_next_free_item_of_a_divided_card_is_offered_after_the_free_cards() {
        let (dir, mut db, b) = board();
        b.claim_item(&mut db, "1", "a", "2h", None, 1, false, None).unwrap();
        let v = b.claim_next(&mut db, "b", dir.path(), "2h", None).unwrap().unwrap();
        assert_eq!(v["claims"][1]["n"], 2);
        b.add(&mut db, "2", "Other", Map::new(), Some("- [ ] One\n".into()), "human", None).unwrap();
        assert_eq!(b.claim_next(&mut db, "c", dir.path(), "2h", None).unwrap().unwrap()["id"], "2");
    }
}
