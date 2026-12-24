use crate::error::{BoardError, Result};
use crate::model::card::validate_changes;
use crate::model::derive;
use crate::model::ids::{assignee_for, check_agent};
use crate::model::lanes::landing;
use crate::model::text::{quoted, truthy};
use crate::model::time::now;
use crate::store::board::Board;
use crate::store::db::Db;
use crate::store::read::{claim_of, state_of};
use rusqlite::Connection;
use serde_json::{json, Map, Value};
use std::path::Path;

pub struct Ready {
    pub cards: Vec<Map<String, Value>>,
    pub unplanned: usize,
}

impl Board {
    /// Ends `agent`'s work on card `cid` in one transaction: ticks the checklist items `did` (1-based), stores `next` as the card's next step and drops the agent's claim with the handoff `note`. Each item that was open gives a `check` event like the one of `check`, a changed `next` gives a `set` event, and the claim gives a `release` event. When `did` is given and the card is complete after it (see `complete`), the card goes to Done, also from the Final where the last `check` left it or from a column it was moved to, and keeps no `next`; with only `next`, a complete card stays where it is and keeps the new step. All of it is written or nothing is: fails like `release` when nobody or someone else holds the card, with `checklist has <k> item(s); got <n>` for an item out of range, and as `check` does when the ticks take the card into Final or Done without what those need, the references being checked against the state before the first tick. Returns the card's view.
    #[allow(clippy::too_many_arguments)]
    pub fn finish(&self, db: &mut Db, cid: &str, agent: &str, did: &[i64], next: Option<&str>, note: Option<&str>, src: Option<&str>) -> Result<Map<String, Value>> {
        let agent = check_agent(agent)?;
        let note = note.map(str::trim).filter(|n| !n.is_empty());
        let next = match next {
            Some(n) => validate_changes(Map::from_iter([("next".to_string(), json!(n))]))?.remove("next"),
            None => None,
        };
        db.write(|ctx| {
            let (mut card, md, _) = self.read_card(&ctx.tx, cid)?;
            let Some(cur) = claim_of(&self.events(&ctx.tx, cid)?) else {
                return Err(BoardError::Usage(format!("card {} is not claimed", quoted(cid))));
            };
            let holder = cur.get("agent").and_then(Value::as_str).unwrap_or("");
            if holder != agent {
                return Err(BoardError::Claimed(format!("card {} is claimed by {holder}, not {agent}", quoted(cid))));
            }
            let before = self.state(&ctx.tx, cid)?;
            let mut text = md.clone();
            let mut ticks = Vec::new();
            for n in did {
                let (ticked, item) = derive::toggle(&text, *n, true)?;
                if ticked != text {
                    ticks.push((*n, item, derive::progress(&card, &text), derive::progress(&card, &ticked)));
                    text = ticked;
                }
            }
            if !ticks.is_empty() {
                card.insert("updated".into(), json!(now()));
                self.store_card(ctx, &card)?;
                self.write_card_md(ctx, cid, &text)?;
            }
            let mut pin = None;
            if !did.is_empty() && self.state(&ctx.tx, cid)?.as_deref() != Some("done") && self.complete(&ctx.tx, cid)? {
                let done = json!(landing(&self.lanes(), "done"));
                pin = Some(json!([card.get("status"), done]));
                card.insert("status".into(), done);
                card.insert("updated".into(), json!(now()));
                self.store_card(ctx, &card)?;
            }
            if !ticks.is_empty() || pin.is_some() {
                self.require_proof(ctx, cid, before.as_deref())?;
                for (n, item, was, is) in ticks {
                    let extra = vec![("item", json!(n)), ("done", json!(true)), ("progress", json!([was, is]))];
                    self.append_event(ctx, cid, &agent, "check", None, Some(&format!("[x] {item}")), extra, src)?;
                }
                if let Some(pin) = pin {
                    self.append_event(ctx, cid, &agent, "set", Some(Map::from_iter([("status".to_string(), pin)])), None, vec![], src)?;
                }
                self.carry_next(ctx, cid, before.as_deref(), &agent, src)?;
            }
            if let Some(next) = next {
                let (mut card, _, _) = self.read_card(&ctx.tx, cid)?;
                let old = card.get("next").cloned().unwrap_or(Value::Null);
                if old != next && self.state(&ctx.tx, cid)?.as_deref() != Some("done") {
                    card.insert("next".into(), next.clone());
                    card.insert("updated".into(), json!(now()));
                    self.store_card(ctx, &card)?;
                    self.append_event(ctx, cid, &agent, "set", Some(Map::from_iter([("next".to_string(), json!([old, next]))])), None, vec![], src)?;
                }
            }
            self.append_event(ctx, cid, &agent, "release", None, note, vec![("agent", json!(agent))], src)?;
            Ok(())
        })?;
        self.view(&db.conn, cid)
    }

    /// Returns the cards of the board that `agent`, working in `cwd`, can start: in a column that stands for todo and is not `later`, not archived, no divider or link, with no subtasks (the subtasks are the work), not blocked or waiting, with no open request to the person, held by nobody, and assigned to nobody or to this agent (see `assignee_for`). A card with neither a checklist nor a logged reason to have none only counts in `unplanned`, since a claim on it is refused. Order: priority (1 first, none last), place in the column, then display order.
    pub fn ready(&self, conn: &Connection, agent: Option<&str>, cwd: &Path) -> Result<Ready> {
        let later: Vec<String> = self.lanes().into_iter().filter(|l| l.later).map(|l| l.key).collect();
        let get = |c: &Map<String, Value>, k: &str| c.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let mut out = Ready { cards: Vec::new(), unplanned: 0 };
        for c in self.cards_with(conn, false)? {
            let taken = ["kind", "children", "blocked", "waiting", "requests_open", "claimed_by"].iter().any(|k| truthy(c.get(*k)));
            let assignee = get(&c, "assignee");
            if taken || state_of(&c) != Some("todo") || later.contains(&get(&c, "column")) || !(assignee.is_empty() || assignee_for(Some(assignee.as_str()), cwd, agent)) {
                continue;
            }
            let planned = truthy(c.get("checklist")) || self.events(conn, &get(&c, "id"))?.iter().any(|e| get(e, "kind") == "no_checklist");
            if planned {
                out.cards.push(c);
            } else {
                out.unplanned += 1;
            }
        }
        let rank = |c: &Map<String, Value>| c.get("rank").and_then(Value::as_f64).unwrap_or(f64::MAX);
        let priority = |c: &Map<String, Value>| c.get("priority").and_then(Value::as_i64).unwrap_or(i64::MAX);
        out.cards.sort_by(|a, b| priority(a).cmp(&priority(b)).then_with(|| rank(a).total_cmp(&rank(b))));
        Ok(out)
    }

    /// Claims for `agent` the first card `ready` gives, choosing and claiming in one transaction, so two agents calling at once never get the same card. `ttl` and the claim event are those of `claim`. Returns the card's view, or None when no card is ready.
    pub fn claim_next(&self, db: &mut Db, agent: &str, cwd: &Path, ttl: &str, src: Option<&str>) -> Result<Option<Map<String, Value>>> {
        let session = std::env::var("DEVBOARD_SESSION").ok().filter(|s| !s.is_empty());
        let picked = db.write(|ctx| {
            let Some(cid) = self.ready(&ctx.tx, Some(agent), cwd)?.cards.first().and_then(|c| c.get("id")).and_then(Value::as_str).map(str::to_string) else {
                return Ok(None);
            };
            self.claim_on(ctx, &cid, agent, ttl, None, false, src, session.as_deref())?;
            Ok(Some(cid))
        })?;
        picked.map(|cid| self.view(&db.conn, &cid)).transpose()
    }
}
