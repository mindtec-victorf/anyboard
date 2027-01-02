use crate::error::{BoardError, Result};
use crate::model::card::validate_changes;
use crate::model::ids::{assignee_for, check_agent};
use crate::model::lanes::landing;
use crate::model::text::truthy;
use crate::model::time::now;
use crate::store::board::{tick, Board, Tick};
use crate::store::db::{Db, WriteCtx};
use crate::store::claims::{claims_of, free_items, Want};
use crate::store::read::{doubts, files_of, state_of};
use rusqlite::Connection;
use serde_json::{json, Map, Value};
use std::path::Path;

#[derive(Default, Clone)]
pub struct Step {
    pub proof: Vec<String>,
    pub unproven: Vec<String>,
    pub proves: Vec<i64>,
}

impl Step {
    /// Returns whether the step says nothing.
    pub fn is_empty(&self) -> bool {
        self.proof.is_empty() && self.unproven.is_empty() && self.proves.is_empty()
    }
}

pub struct Ready {
    pub cards: Vec<Map<String, Value>>,
    pub items: Vec<(Map<String, Value>, i64, String)>,
    pub unplanned: usize,
    pub candidates: Vec<Map<String, Value>>,
}

impl Ready {
    /// Returns the card to start: the first of `cards` that `ok` accepts, or, when there is none, the first of `items` whose card it accepts, with the number and the text of the free item; None when nothing is left. `next`, `next --claim` and the text that opens a session all take it from here.
    pub fn first(&self, ok: impl Fn(&Map<String, Value>) -> bool) -> Option<(&Map<String, Value>, Option<(i64, &str)>)> {
        let card = self.cards.iter().find(|c| ok(c)).map(|c| (c, None));
        card.or_else(|| self.items.iter().find(|(c, _, _)| ok(c)).map(|(c, n, text)| (c, Some((*n, text.as_str())))))
    }
}

impl Board {
    /// Ends `agent`'s work on card `cid` in one transaction: ticks the checklist items `did` (1-based), stores `next` as the card's next step and drops the agent's claim with the handoff `note`. Each item that was open gives a `check` event like the one of `check`, a changed `next` gives a `set` event, and the claim gives a `release` event. When `did` is given and the card is complete after it (see `complete`), the card goes to Final, like the last `check`, while nothing proves it (see `proven`), and else to Done, also from the Final where the last `check` left it or from a column it was moved to, and keeps no `next`; with only `next`, a complete card stays where it is and keeps the new step. While other agents hold items of the card its next step stays as it is, and `next` goes to the end of the handoff note as `next: <text>`: the last one to leave sets it. Neither a claim of the agent nor the absence of others is needed. All of it is written or nothing is: fails with `checklist has <k> item(s); got <n>` for an item out of range, and as `check` does when the ticks take the card into Final or Done without what those need, the references being checked against the state before the first tick. Returns the card's view.
    #[allow(clippy::too_many_arguments)]
    pub fn finish(&self, db: &mut Db, cid: &str, agent: &str, did: &[i64], next: Option<&str>, note: Option<&str>, src: Option<&str>) -> Result<Map<String, Value>> {
        self.end(db, cid, agent, did, next, false, note, &Step::default(), src)
    }

    /// Ends `agent`'s work on card `cid` like `finish` and hands it to the person to test, all of it or nothing: the ticks, one `set` event with `status` the column where Final cards land, `assignee` `user` and `next` the text `test`, then the release. The items still open stay open, waiting for the person's ok (see `read::to_test`). Fails with `say what to test` for a blank text, for a card that is done, while a divergence waits for the person, when a reference has no proof for a card that enters Final, and for a card that is blocked or waits for something.
    #[allow(clippy::too_many_arguments)]
    pub fn hand_over(&self, db: &mut Db, cid: &str, agent: &str, did: &[i64], test: &str, note: Option<&str>, src: Option<&str>) -> Result<Map<String, Value>> {
        if test.trim().is_empty() {
            return Err(BoardError::Usage("say what to test".into()));
        }
        self.end(db, cid, agent, did, Some(test), true, note, &Step::default(), src)
    }

    /// Returns the `note` event of `step` on card `cid`, as its text and its keys, or None for an empty step: `proof` and `unproven` with the texts given, trimmed, and `proves` with the texts of the points `step.proves` numbers. Fails for a blank text, for a number that is not of a point left without proof, and for `proves` without a proof.
    pub fn step_note(&self, conn: &Connection, cid: &str, step: &Step) -> Result<Option<(String, Vec<(&'static str, Value)>)>> {
        if step.is_empty() {
            return Ok(None);
        }
        let texts = |list: &[String]| list.iter().map(|t| Some(t.trim().to_string()).filter(|t| !t.is_empty()).ok_or_else(|| BoardError::Usage("a proof or a point without proof needs a text".into()))).collect::<Result<Vec<_>>>();
        let left = doubts(&self.events(conn, cid)?);
        if !step.proves.is_empty() && step.proof.is_empty() {
            return Err(BoardError::Usage("say what proves it: --proof \"<command, result or file>\"".into()));
        }
        let proves = step.proves.iter().map(|n| usize::try_from(*n - 1).ok().and_then(|i| left.get(i)).cloned().ok_or_else(|| BoardError::Usage(format!("card {cid} has {} point(s) not proven; got {n}", left.len())))).collect::<Result<Vec<_>>>()?;
        let all = [("proof", "proof", texts(&step.proof)?), ("proves", "now proven", proves), ("unproven", "not proven", texts(&step.unproven)?)];
        let told: Vec<String> = all.iter().filter(|a| !a.2.is_empty()).map(|(_, name, list)| format!("{name}: {}", list.join("; "))).collect();
        Ok(Some((told.join(" · "), all.into_iter().filter(|a| !a.2.is_empty()).map(|(key, _, list)| (key, json!(list))).collect())))
    }

    /// Returns whether something on card `cid` proves its work: an attachment, a comparison that passed (a `verified` event with `ok`) or a proof written with a step (see `log_step`).
    pub fn proven(&self, conn: &Connection, cid: &str) -> Result<bool> {
        let evs = self.events(conn, cid)?;
        let kind = |e: &Map<String, Value>, k: &str| e.get("kind").and_then(Value::as_str) == Some(k);
        Ok(evs.iter().any(|e| (kind(e, "note") && e.get("proof").is_some_and(Value::is_array)) || (kind(e, "verified") && e.get("ok") == Some(&json!(true)))) || !files_of(&evs).is_empty())
    }

    /// Logs `step` on card `cid`, signed `by`, as one `note` event (see `step_note`); an empty step writes nothing.
    pub fn log_step(&self, db: &mut Db, cid: &str, by: &str, step: &Step, src: Option<&str>) -> Result<()> {
        let by = crate::model::ids::check_by(by)?;
        db.write(|ctx| self.write_step(ctx, cid, &by, step, src))
    }

    /// Writes the event of `step` in the open transaction (see `step_note`).
    fn write_step(&self, ctx: &WriteCtx, cid: &str, by: &str, step: &Step, src: Option<&str>) -> Result<()> {
        if let Some((text, extra)) = self.step_note(&ctx.tx, cid, step)? {
            self.append_event(ctx, cid, by, "note", None, Some(&text), extra, src)?;
        }
        Ok(())
    }

    /// Does what `finish` says or, with `test`, what `hand_over` says, and logs `step` in the same transaction, before the release.
    #[allow(clippy::too_many_arguments)]
    pub fn end(&self, db: &mut Db, cid: &str, agent: &str, did: &[i64], next: Option<&str>, test: bool, note: Option<&str>, step: &Step, src: Option<&str>) -> Result<Map<String, Value>> {
        let agent = check_agent(agent)?;
        let note = note.map(str::trim).filter(|n| !n.is_empty());
        let next = match next {
            Some(n) => validate_changes(Map::from_iter([("next".to_string(), json!(n))]))?.remove("next"),
            None => None,
        };
        db.write(|ctx| {
            let (mut card, md, _) = self.read_card(&ctx.tx, cid)?;
            let last = !claims_of(&self.events(&ctx.tx, cid)?).iter().any(|c| c.agent != agent && c.item.is_some());
            let before = self.state(&ctx.tx, cid)?;
            let wait = self.before_yes(ctx, cid)?;
            if test && before.as_deref() == Some("done") {
                return Err(BoardError::Usage(format!("card {cid} is done: there is nothing left to test")));
            }
            let had_open = !self.open_items(&ctx.tx, cid)?.is_empty();
            let (text, ticks) = tick(&card, &md, did, true)?;
            if !ticks.is_empty() {
                card.insert("updated".into(), json!(now()));
                self.store_card(ctx, &card)?;
                self.write_card_md(ctx, cid, &text)?;
            }
            let (mut pin, mut held) = (None, None);
            if test {
                self.require_start(&ctx.tx, cid, &wait)?;
                self.store_test(ctx, cid, before.as_deref(), had_open, ticks, next.clone(), &agent, src)?;
                self.write_step(ctx, cid, &agent, step, src)?;
                self.append_event(ctx, cid, &agent, "release", None, note, vec![("agent", json!(agent))], src)?;
                return self.require_yes(ctx, cid, wait, &agent);
            }
            let full = !did.is_empty() && self.complete(&ctx.tx, cid)?;
            if full && before.as_deref() != Some("done") && step.proof.is_empty() && !self.proven(&ctx.tx, cid)? {
                held = self.hold_final(ctx, cid, before.as_deref())?;
            } else if full && self.state(&ctx.tx, cid)?.as_deref() != Some("done") {
                let done = json!(landing(&self.lanes(), "done"));
                pin = Some(json!([card.get("status"), done]));
                card.insert("status".into(), done);
                card.insert("updated".into(), json!(now()));
                self.store_card(ctx, &card)?;
            }
            if !ticks.is_empty() || pin.is_some() || held.is_some() {
                self.require_tick(ctx, cid, before.as_deref(), had_open)?;
                self.log_ticks(ctx, cid, ticks, true, &agent, src)?;
                if let Some(pin) = pin {
                    self.append_event(ctx, cid, &agent, "set", Some(Map::from_iter([("status".to_string(), pin)])), None, vec![], src)?;
                }
                self.log_pin(ctx, cid, held, &agent, src)?;
                self.carry_next(ctx, cid, before.as_deref(), &agent, src)?;
            }
            let handoff = match next.as_ref().and_then(Value::as_str).filter(|_| !last) {
                Some(n) => Some(note.map_or(format!("next: {n}"), |t| format!("{t}; next: {n}"))),
                None => note.map(str::to_string),
            };
            if let Some(next) = next.filter(|_| last) {
                let (mut card, _, _) = self.read_card(&ctx.tx, cid)?;
                let old = card.get("next").cloned().unwrap_or(Value::Null);
                if old != next && self.state(&ctx.tx, cid)?.as_deref() != Some("done") {
                    card.insert("next".into(), next.clone());
                    card.insert("updated".into(), json!(now()));
                    self.store_card(ctx, &card)?;
                    self.append_event(ctx, cid, &agent, "set", Some(Map::from_iter([("next".to_string(), json!([old, next]))])), None, vec![], src)?;
                }
            }
            self.write_step(ctx, cid, &agent, step, src)?;
            self.append_event(ctx, cid, &agent, "release", None, handoff.as_deref(), vec![("agent", json!(agent))], src)?;
            self.require_yes(ctx, cid, wait, &agent)
        })?;
        self.view(&db.conn, cid)
    }

    /// Puts card `cid`, whose ticks are in its text already, in the person's hands inside the transaction of `hand_over`: stores and logs `status`, `assignee` and `next`, after the `check` events of `ticks`, once the checks `hand_over` lists pass.
    #[allow(clippy::too_many_arguments)]
    fn store_test(&self, ctx: &mut WriteCtx, cid: &str, before: Option<&str>, had_open: bool, ticks: Vec<Tick>, next: Option<Value>, by: &str, src: Option<&str>) -> Result<()> {
        let (mut card, _, _) = self.read_card(&ctx.tx, cid)?;
        if ["blocked", "waiting"].iter().any(|k| truthy(card.get(*k))) {
            return Err(BoardError::Usage(format!("card {cid} is blocked or waits for something: clear it before the person tests it")));
        }
        let mut changes = Map::new();
        for (k, new) in [("status", json!(landing(&self.lanes(), "final"))), ("assignee", json!("user")), ("next", next.unwrap_or(Value::Null))] {
            let old = card.get(k).cloned().unwrap_or(Value::Null);
            if old != new {
                changes.insert(k.into(), json!([old, new]));
                card.insert(k.into(), new);
            }
        }
        card.insert("updated".into(), json!(now()));
        self.store_card(ctx, &card)?;
        self.require_answered(&ctx.tx, cid)?;
        if before != Some("final") || (had_open && self.open_items(&ctx.tx, cid)?.is_empty()) {
            self.require_proven(&ctx.tx, cid, "final")?;
        }
        self.log_ticks(ctx, cid, ticks, true, by, src)?;
        if !changes.is_empty() {
            self.append_event(ctx, cid, by, "set", Some(changes), None, vec![], src)?;
        }
        Ok(())
    }

    /// Returns the cards of the board that `agent`, working in `cwd`, can start: in a column that stands for todo and is not `later`, not archived, no divider or link, with no subtasks (the subtasks are the work), not blocked or waiting, with no open request to the person, held by nobody, and assigned to nobody or to this agent (see `assignee_for`). A card with neither a checklist nor a logged reason to have none only counts in `unplanned`, since a claim on it is refused; one that waits for the person's approval (see `Board::mark_candidates`) only goes in `candidates`. `items` lists apart, as (card, item number, item text), the first free item of each card other agents divided among themselves (see `open_place`), in a column that stands for todo or doing. Order: priority (1 first, none last), place in the column, then display order.
    pub fn ready(&self, conn: &Connection, agent: Option<&str>, cwd: &Path) -> Result<Ready> {
        self.ready_among(conn, self.cards_with(conn, false)?, agent, cwd)
    }

    /// Returns what `ready` returns, from `cards`, the open and closed cards of the board that are not archived, already read.
    pub fn ready_among(&self, conn: &Connection, cards: Vec<Map<String, Value>>, agent: Option<&str>, cwd: &Path) -> Result<Ready> {
        let later: Vec<String> = self.lanes().into_iter().filter(|l| l.later).map(|l| l.key).collect();
        let get = |c: &Map<String, Value>, k: &str| c.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let mut out = Ready { cards: Vec::new(), items: Vec::new(), unplanned: 0, candidates: Vec::new() };
        for c in cards {
            let taken = ["kind", "children", "blocked", "waiting", "requests_open"].iter().any(|k| truthy(c.get(*k)));
            let assignee = get(&c, "assignee");
            let waits = truthy(c.get("candidate"));
            if !waits && !taken && truthy(c.get("claims")) && matches!(state_of(&c), Some("todo" | "doing")) && (assignee.is_empty() || assignee_for(Some(assignee.as_str()), cwd, agent)) {
                if let Some((n, text)) = self.open_place(conn, &get(&c, "id"), agent)? {
                    out.items.push((c, n, text));
                }
                continue;
            }
            if taken || truthy(c.get("claimed_by")) || state_of(&c) != Some("todo") || later.contains(&get(&c, "column")) || !(assignee.is_empty() || assignee_for(Some(assignee.as_str()), cwd, agent)) {
                continue;
            }
            if waits {
                out.candidates.push(c);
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
        out.items.sort_by(|a, b| priority(&a.0).cmp(&priority(&b.0)).then_with(|| rank(&a.0).total_cmp(&rank(&b.0))));
        Ok(out)
    }

    /// Returns the first free checklist item of card `cid` as (number, text) when other agents hold items of it, `agent` has no place on it and nobody holds the whole card; else None.
    pub fn open_place(&self, conn: &Connection, cid: &str, agent: Option<&str>) -> Result<Option<(i64, String)>> {
        let list = claims_of(&self.events(conn, cid)?);
        if !list.iter().any(|c| c.item.is_some()) || list.iter().any(|c| c.whole() || Some(c.agent.as_str()) == agent) {
            return Ok(None);
        }
        let (_, md, _) = self.read_card(conn, cid)?;
        Ok(free_items(&md, &list, agent).into_iter().next())
    }

    /// Claims for `agent` the first card `ready` gives or, when no card is free, the first of its free items, choosing and claiming in one transaction, so two agents calling at once never get the same card or item. `ttl` and the claim event are those of `claim`. Returns the card's view, or None when nothing is ready.
    pub fn claim_next(&self, db: &mut Db, agent: &str, cwd: &Path, ttl: &str, src: Option<&str>) -> Result<Option<Map<String, Value>>> {
        let session = std::env::var("DEVBOARD_SESSION").ok().filter(|s| !s.is_empty());
        let picked = db.write(|ctx| {
            let ready = self.ready(&ctx.tx, Some(agent), cwd)?;
            let Some((c, item)) = ready.first(|_| true) else { return Ok(None) };
            let cid = c.get("id").and_then(Value::as_str).unwrap_or_default().to_string();
            let want = item.map_or(Want::Any, |(n, _)| Want::Item(n));
            self.claim_on(ctx, &cid, agent, ttl, None, want, false, src, session.as_deref())?;
            Ok(Some(cid))
        })?;
        picked.map(|cid| self.view(&db.conn, &cid)).transpose()
    }
}
