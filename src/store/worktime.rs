//! `AGENTS`: source of the time measured from the agents' claims.
//!
//! `TYPED`: source of the time a person or an agent typed.
//!
//! `Period`: a stretch of time an agent spent on a card, in epoch seconds.
//!
//! `Entry`: one time entry in the neutral format any program can send: `seconds` spent on `day` (YYYY-MM-DD), `measured` by a clock or typed, named by `source` (the program) and `id` (its own, stable name for the entry).
//!
//! `Line`: one line of a card's time: what a source says about a day. `seconds` is what counts, `was` the original of a corrected line, `off` a measure left out because another source measured that day, `agents` who worked and `each` the sum of what each did, for a line measured from the claims, with `from` and `to` when a single agent worked.

use crate::error::{BoardError, Result};
use crate::model::ids::check_by;
use crate::model::time::{iso, now, now_ts, parse_ts};
use crate::store::board::Board;
use crate::store::claims::{self, Claim};
use crate::store::db::{sql_err, Db};
use chrono::NaiveDate;
use rusqlite::{params, Connection};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub const AGENTS: &str = "agents";
pub const TYPED: &str = "typed";
const DAY: i64 = 86_400;

#[derive(Debug, Clone, PartialEq)]
pub struct Period {
    pub agent: String,
    pub start: f64,
    pub end: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub source: String,
    pub id: String,
    pub day: String,
    pub seconds: i64,
    pub measured: bool,
    pub note: Option<String>,
}

impl Entry {
    /// Reads an entry from {day, seconds, how: measured or typed, source, id, note?}; fails naming the first field that is wrong: a `day` that is not a date, `seconds` that is not an integer from 0 to 86400, another `how`, a `source` that is empty, longer than 60 characters or one of the names AnyBoard uses (`agents` and `typed`), an `id` that is empty or longer than 200.
    pub fn parse(o: &Map<String, Value>) -> Result<Entry> {
        let bad = |m: &str| Err(BoardError::Usage(m.to_string()));
        let text = |k: &str| o.get(k).and_then(Value::as_str).map(str::trim).unwrap_or("").to_string();
        let measured = match text("how").as_str() {
            "measured" => true,
            "typed" => false,
            _ => return bad("how must be measured or typed"),
        };
        let (source, id) = (text("source"), text("id"));
        if source.is_empty() || source.chars().count() > 60 || source == AGENTS || source == TYPED {
            return bad("source must name the program that sends the time (1 to 60 characters, not agents or typed)");
        }
        if id.is_empty() || id.chars().count() > 200 {
            return bad("id must name the entry in its source (1 to 200 characters)");
        }
        Ok(Entry { source, id, day: check_day(&text("day"))?, seconds: check_seconds(o.get("seconds"))?, measured, note: Some(text("note")).filter(|n| !n.is_empty()) })
    }
}

/// Returns `day` when it is a date YYYY-MM-DD, else fails with `day must be a date YYYY-MM-DD`.
pub fn check_day(day: &str) -> Result<String> {
    match NaiveDate::parse_from_str(day, "%Y-%m-%d") {
        Ok(_) if day.len() == 10 => Ok(day.to_string()),
        _ => Err(BoardError::Usage("day must be a date YYYY-MM-DD".into())),
    }
}

/// Returns `v` when it is an integer from 0 to 86400, else fails with `seconds must be an integer from 0 to 86400`.
pub fn check_seconds(v: Option<&Value>) -> Result<i64> {
    v.and_then(Value::as_i64).filter(|s| (0..=DAY).contains(s)).ok_or_else(|| BoardError::Usage("seconds must be an integer from 0 to 86400".into()))
}

/// Returns the periods agents spent on a card, replayed from its events up to `now`, in the order they ended: a claim opens a period of its agent, a renewal or any event by that agent moves its last activity, and the period ends at the agent's last activity, never after `now`: time with a claim open and nothing written after it is waiting, whether the claim still runs, expired or was ended by someone else (see `claims::apply`).
pub fn periods(evs: &[Map<String, Value>], now: f64) -> Vec<Period> {
    struct Open {
        agent: String,
        start: f64,
        last: f64,
        until: f64,
    }
    let mut out = Vec::new();
    let mut open: Vec<Open> = Vec::new();
    let mut held: Vec<Claim> = Vec::new();
    for ev in evs {
        let s = |k: &str| ev.get(k).and_then(Value::as_str).unwrap_or("");
        let t = parse_ts(s("ts")).unwrap_or(0.0);
        open.retain(|o| {
            if t > o.until {
                out.push(Period { agent: o.agent.clone(), start: o.start, end: o.last });
            }
            t <= o.until
        });
        let claim = s("kind") == "claim";
        let who = if claim { s("agent") } else { s("by") };
        match open.iter_mut().find(|o| o.agent == who) {
            Some(o) => {
                o.last = t;
                if claim {
                    o.until = ev.get("until_ts").and_then(Value::as_f64).unwrap_or(t);
                }
            }
            None if claim => open.push(Open { agent: who.to_string(), start: t, last: t, until: ev.get("until_ts").and_then(Value::as_f64).unwrap_or(t) }),
            None => {}
        }
        claims::apply(&mut held, ev);
        open.retain(|o| {
            let on = held.iter().any(|c| c.agent == o.agent);
            if !on {
                out.push(Period { agent: o.agent.clone(), start: o.start, end: o.last });
            }
            on
        });
    }
    out.extend(open.into_iter().map(|o| Period { end: o.last.min(now), agent: o.agent, start: o.start }));
    out.retain(|p| p.end > p.start);
    out
}

/// Returns the seconds covered by at least one of the periods: agents working at the same time count once.
fn covered(list: &[Period]) -> f64 {
    let mut spans: Vec<(f64, f64)> = list.iter().map(|p| (p.start, p.end)).collect();
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (mut total, mut reach) = (0.0, f64::MIN);
    for (a, b) in spans {
        total += (b - a.max(reach)).max(0.0);
        reach = reach.max(b);
    }
    total
}

/// Returns the seconds agents spent on a card up to `now` (see `periods`), agents working at the same time counting once.
pub fn worked_of(evs: &[Map<String, Value>], now: f64) -> f64 {
    covered(&periods(evs, now))
}

/// Splits periods by local day (YYYY-MM-DD), cutting at midnight a period that crosses it.
fn by_day(list: Vec<Period>) -> BTreeMap<String, Vec<Period>> {
    let mut out: BTreeMap<String, Vec<Period>> = BTreeMap::new();
    for p in list {
        let mut start = p.start;
        while start < p.end {
            let day: String = iso(start).chars().take(10).collect();
            let midnight = NaiveDate::parse_from_str(&day, "%Y-%m-%d").ok().and_then(|d| d.succ_opt()).and_then(|d| parse_ts(&d.to_string()));
            let end = midnight.filter(|m| *m > start).unwrap_or(p.end).min(p.end);
            out.entry(day).or_default().push(Period { agent: p.agent.clone(), start, end });
            start = end;
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub entry: Entry,
    pub was: Option<i64>,
    pub off: bool,
    pub by: String,
    pub agents: Vec<String>,
    pub each: i64,
    pub from: Option<String>,
    pub to: Option<String>,
}

impl Line {
    /// Returns the line as JSON: source, id, day, seconds, how (measured, typed or corrected), by and note, then was, off, agents, each, from and to only when they say something.
    pub fn to_value(&self) -> Value {
        let e = &self.entry;
        let how = if self.was.is_some() { "corrected" } else if e.measured { "measured" } else { "typed" };
        let mut v = json!({"source": e.source, "id": e.id, "day": e.day, "seconds": e.seconds, "how": how, "by": self.by, "note": e.note});
        for (k, x) in [("was", json!(self.was)), ("from", json!(self.from)), ("to", json!(self.to))] {
            if !x.is_null() {
                v[k] = x;
            }
        }
        if self.off {
            v["off"] = json!(true);
        }
        if !self.agents.is_empty() {
            v["agents"] = json!(self.agents);
            v["each"] = json!(self.each);
        }
        v
    }
}

/// Replays a card's events up to `now` into its time lines, the newest day first and, in a day, the measure that counts, the ones left out, then what was typed. `time` stores an entry, replacing the one of the same source and id (0 seconds removes it); the days agents worked a minute or more give one line each, of source `agents` with the day as id. `time_fix` {source, id, seconds, note} corrects a line and keeps its original, and with null seconds undoes it. One measure counts per day: that of the source `time_use` {day, source} names, else of the program that sent one last, else of the agents. Typed time always counts.
pub fn lines(evs: &[Map<String, Value>], now: f64) -> Vec<Line> {
    let mut entries: Vec<(Entry, String)> = Vec::new();
    let mut fixes: HashMap<(String, String), (i64, Option<String>, String)> = HashMap::new();
    let mut picked: HashMap<String, String> = HashMap::new();
    for ev in evs {
        let s = |k: &str| ev.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let seconds = ev.get("seconds").and_then(Value::as_i64);
        match s("kind").as_str() {
            "time" => {
                entries.retain(|(e, _)| !(e.source == s("source") && e.id == s("id")));
                if let Some(n) = seconds.filter(|n| *n > 0) {
                    let note = Some(s("note")).filter(|n| !n.is_empty());
                    entries.push((Entry { source: s("source"), id: s("id"), day: s("day"), seconds: n, measured: s("how") == "measured", note }, s("by")));
                }
            }
            "time_fix" => {
                match seconds {
                    Some(n) => fixes.insert((s("source"), s("id")), (n, Some(s("note")).filter(|n| !n.is_empty()), s("by"))),
                    None => fixes.remove(&(s("source"), s("id"))),
                };
            }
            "time_use" => {
                picked.insert(s("day"), s("source"));
            }
            _ => {}
        }
    }
    let blank = |entry: Entry, by: String| Line { entry, was: None, off: false, by, agents: Vec::new(), each: 0, from: None, to: None };
    let mut out: Vec<Line> = Vec::new();
    for (day, list) in by_day(periods(evs, now)) {
        let seconds = covered(&list).round() as i64;
        if seconds < 60 && !fixes.contains_key(&(AGENTS.to_string(), day.clone())) {
            continue;
        }
        let agents: BTreeSet<String> = list.iter().map(|p| p.agent.clone()).collect();
        let alone = agents.len() == 1;
        let edge = |f: fn(f64, f64) -> f64, k: fn(&Period) -> f64| alone.then(|| list.iter().map(k).reduce(f).map(iso)).flatten();
        let entry = Entry { source: AGENTS.into(), id: day.clone(), day, seconds, measured: true, note: None };
        out.push(Line {
            each: list.iter().map(|p| p.end - p.start).sum::<f64>().round() as i64,
            from: edge(f64::min, |p| p.start),
            to: edge(f64::max, |p| p.end),
            agents: agents.into_iter().collect(),
            ..blank(entry, AGENTS.into())
        });
    }
    let mut last: HashMap<String, String> = HashMap::new();
    for (e, by) in entries {
        if e.measured {
            last.insert(e.day.clone(), e.source.clone());
        }
        out.push(blank(e, by));
    }
    for l in &mut out {
        if let Some((n, note, by)) = fixes.get(&(l.entry.source.clone(), l.entry.id.clone())) {
            l.was = Some(l.entry.seconds);
            l.entry.seconds = *n;
            l.entry.note = note.clone();
            l.by = by.clone();
        }
    }
    let has = |day: &str, source: &str| out.iter().any(|l| l.entry.measured && l.entry.day == day && l.entry.source == source);
    let days: BTreeSet<String> = out.iter().map(|l| l.entry.day.clone()).collect();
    let counts: HashMap<String, String> = days
        .into_iter()
        .map(|d| {
            let source = picked.get(&d).filter(|s| has(&d, s)).or(last.get(&d)).cloned().unwrap_or_else(|| AGENTS.into());
            (d, source)
        })
        .collect();
    for l in &mut out {
        l.off = l.entry.measured && counts.get(&l.entry.day) != Some(&l.entry.source);
    }
    out.sort_by(|a, b| b.entry.day.cmp(&a.entry.day).then_with(|| (!a.entry.measured, a.off).cmp(&(!b.entry.measured, b.off))));
    out
}

/// Returns (measured, typed) seconds of time lines, leaving out the ones that do not count; a corrected line counts as typed.
pub fn totals(lines: &[Line]) -> (i64, i64) {
    lines.iter().filter(|l| !l.off).fold((0, 0), |(m, t), l| if l.entry.measured && l.was.is_none() { (m + l.entry.seconds, t) } else { (m, t + l.entry.seconds) })
}

/// Returns the length of time `text` says in seconds: numbers with the units `d` (a day of 24 h), `h`, `m` or `min` and `s`, in that order, such as `12h37`, `1h30m`, `45min` or `1d 2h`; digits after hours with no unit are minutes. Fails with `time must look like 1h30, 45m or 2h` for anything else.
pub fn parse_length(text: &str) -> Result<i64> {
    let bad = || BoardError::Usage("time must look like 1h30, 45m or 2h".into());
    let t: String = text.trim().to_lowercase().chars().filter(|c| !c.is_whitespace()).collect();
    let (mut total, mut num, mut unit, mut rank) = (0i64, String::new(), String::new(), 0);
    let mut add = |num: &mut String, unit: &mut String| -> Result<()> {
        let n: i64 = num.parse().map_err(|_| bad())?;
        let (r, k) = match unit.as_str() {
            "d" => (1, DAY),
            "h" => (2, 3600),
            "m" | "min" => (3, 60),
            "" if rank == 2 => (3, 60),
            "s" => (4, 1),
            _ => return Err(bad()),
        };
        if r <= rank {
            return Err(bad());
        }
        rank = r;
        total = n.checked_mul(k).and_then(|x| total.checked_add(x)).ok_or_else(bad)?;
        num.clear();
        unit.clear();
        Ok(())
    };
    for c in t.chars() {
        if c.is_ascii_digit() {
            if !unit.is_empty() {
                add(&mut num, &mut unit)?;
            }
            num.push(c);
        } else {
            unit.push(c);
        }
    }
    add(&mut num, &mut unit)?;
    Ok(total)
}

impl Board {
    /// Stores entry `e` on a card as a `time` event {source, id, day, seconds, how} with its note, replacing the entry of the same source and id; 0 seconds removes it. Returns whether something was written: an entry already stored as it is, or the removal of a missing one, writes nothing.
    pub fn put_time(&self, db: &mut Db, cid: &str, e: &Entry, by: &str, src: Option<&str>) -> Result<bool> {
        let by = check_by(by)?;
        db.write(|ctx| {
            self.read_card(&ctx.tx, cid)?;
            let evs = self.events(&ctx.tx, cid)?;
            let is = |ev: &&Map<String, Value>, k: &str, v: &str| ev.get(k).and_then(Value::as_str) == Some(v);
            let old = evs.iter().rfind(|ev| is(ev, "kind", "time") && is(ev, "source", &e.source) && is(ev, "id", &e.id));
            let how = if e.measured { "measured" } else { "typed" };
            let same = match old {
                None => e.seconds == 0,
                Some(o) if e.seconds == 0 => o.get("seconds") == Some(&json!(0)),
                Some(o) => o.get("seconds") == Some(&json!(e.seconds)) && is(&o, "day", &e.day) && is(&o, "how", how) && o.get("note").and_then(Value::as_str) == e.note.as_deref(),
            };
            if !same {
                let fields = vec![("source", json!(e.source)), ("id", json!(e.id)), ("day", json!(e.day)), ("seconds", json!(e.seconds)), ("how", json!(how))];
                self.append_event(ctx, cid, &by, "time", None, e.note.as_deref(), fields, src)?;
            }
            Ok(!same)
        })
    }

    /// Adds `seconds` typed for `day` on a card, or changes the typed entry `id` when given (0 seconds removes it); fails with `time entry <id> not found on card <card>` for an id the card has no typed entry of. A new entry gets the id `<time it was typed>` and, when taken, `-2`, `-3` and so on after it.
    #[allow(clippy::too_many_arguments)]
    pub fn type_time(&self, db: &mut Db, cid: &str, id: Option<&str>, day: &str, seconds: i64, note: Option<&str>, by: &str, src: Option<&str>) -> Result<Map<String, Value>> {
        let evs = self.events(&db.conn, cid)?;
        let known: Vec<&str> = evs.iter().filter(|e| e.get("source") == Some(&json!(TYPED))).filter_map(|e| e.get("id").and_then(Value::as_str)).collect();
        let id = match id {
            Some(i) if known.contains(&i) => i.to_string(),
            Some(i) => return Err(BoardError::NotFound(format!("time entry {i} not found on card {cid}"))),
            None => {
                let at = now();
                (1..).map(|k| if k == 1 { at.clone() } else { format!("{at}-{k}") }).find(|i| !known.contains(&i.as_str())).unwrap_or_default()
            }
        };
        let note = note.map(str::trim).filter(|n| !n.is_empty()).map(str::to_string);
        self.put_time(db, cid, &Entry { source: TYPED.into(), id, day: check_day(day)?, seconds, measured: false, note }, by, src)?;
        self.view(&db.conn, cid)
    }

    /// Corrects the measured time line `source` + `id` of a card to `seconds`, keeping the original, or undoes the correction with None: a `time_fix` event {source, id, seconds} with the reason as its note. Fails with `measured time <source> <id> not found on card <card>` for a line the card does not have or that was typed.
    #[allow(clippy::too_many_arguments)]
    pub fn fix_time(&self, db: &mut Db, cid: &str, source: &str, id: &str, seconds: Option<i64>, note: Option<&str>, by: &str, src: Option<&str>) -> Result<Map<String, Value>> {
        let by = check_by(by)?;
        let found = lines(&self.events(&db.conn, cid)?, now_ts()).iter().any(|l| l.entry.measured && l.entry.source == source && l.entry.id == id);
        if !found {
            return Err(BoardError::NotFound(format!("measured time {source} {id} not found on card {cid}")));
        }
        db.write(|ctx| {
            let fields = vec![("source", json!(source)), ("id", json!(id)), ("seconds", json!(seconds))];
            self.append_event(ctx, cid, &by, "time_fix", None, note.map(str::trim), fields, src)?;
            Ok(())
        })?;
        self.view(&db.conn, cid)
    }

    /// Makes the measure of `source` the one that counts on `day` of a card, with a `time_use` event {day, source}; fails with `<source> measured no time on <day>` when that source has no measure of the day.
    pub fn use_time(&self, db: &mut Db, cid: &str, day: &str, source: &str, by: &str, src: Option<&str>) -> Result<Map<String, Value>> {
        let by = check_by(by)?;
        let found = lines(&self.events(&db.conn, cid)?, now_ts()).iter().any(|l| l.entry.measured && l.entry.source == source && l.entry.day == day);
        if !found {
            return Err(BoardError::Usage(format!("{source} measured no time on {day}")));
        }
        db.write(|ctx| {
            self.append_event(ctx, cid, &by, "time_use", None, None, vec![("day", json!(day)), ("source", json!(source))], src)?;
            Ok(())
        })?;
        self.view(&db.conn, cid)
    }

    /// Adds `time` {measured, typed}, in seconds, to the views of the cards with a minute or more in their time lines (see `lines` and `totals`). One query reads the events of the cards among `views` that have a claim or a time entry, and only the events about claims and time are parsed.
    pub(crate) fn mark_time(&self, conn: &Connection, views: &mut [Map<String, Value>]) -> Result<()> {
        let ids: Vec<&str> = views.iter().filter_map(|v| v.get("id").and_then(Value::as_str)).collect();
        let ids = json!(ids).to_string();
        let mut st = conn
            .prepare_cached(
                "SELECT card, ts, kind, by_, CASE WHEN kind IN ('claim', 'release', 'time', 'time_fix', 'time_use') THEN line END FROM events
                 WHERE board = ?1 AND card IN (SELECT DISTINCT card FROM events WHERE board = ?1 AND card IN (SELECT value FROM json_each(?2)) AND kind IN ('claim', 'time')) ORDER BY card, seq",
            )
            .map_err(sql_err)?;
        let rows = st
            .query_map(params![self.id, ids], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, Option<String>>(3)?, r.get::<_, Option<String>>(4)?)))
            .map_err(sql_err)?;
        let mut evs: HashMap<String, Vec<Map<String, Value>>> = HashMap::new();
        for (card, ts, kind, by, line) in rows.flatten() {
            let ev = match line.and_then(|l| serde_json::from_str::<Value>(&l).ok()) {
                Some(Value::Object(o)) => o,
                _ => Map::from_iter([("ts".to_string(), json!(ts)), ("kind".to_string(), json!(kind)), ("by".to_string(), json!(by))]),
            };
            evs.entry(card).or_default().push(ev);
        }
        let now = now_ts();
        for v in views {
            let Some(list) = v.get("id").and_then(Value::as_str).and_then(|id| evs.get(id)) else { continue };
            let (measured, typed) = totals(&lines(list, now));
            if measured + typed >= 60 {
                v.insert("time".into(), json!({"measured": measured, "typed": typed}));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const H: f64 = 3600.0;

    fn ev(v: Value) -> Map<String, Value> {
        v.as_object().cloned().unwrap()
    }

    fn act(kind: &str, who: &str, at: f64, until: f64) -> Map<String, Value> {
        let key = if kind == "claim" { "agent" } else { "by" };
        let mut e = ev(json!({"kind": kind, key: who, "ts": iso(at), "until_ts": until}));
        if kind == "release" {
            e.insert("agent".into(), json!(who));
        }
        e
    }

    fn on_item(who: &str, item: &str, at: f64) -> Map<String, Value> {
        let mut e = act("claim", who, at, at + 2.0 * H);
        e.insert("item".into(), json!(item));
        e
    }

    fn sent(day: &str, seconds: i64, source: &str, how: &str) -> Map<String, Value> {
        ev(json!({"kind": "time", "by": "x", "source": source, "id": "1", "day": day, "seconds": seconds, "how": how}))
    }

    fn noon() -> f64 {
        parse_ts("2026-12-21T12:00:00").unwrap()
    }

    #[test]
    fn worked_time_sums_claim_periods() {
        let evs = vec![
            act("claim", "claude", 0.0, 2.0 * H),
            act("set", "claude", 0.5 * H, 0.0),
            act("release", "claude", H, 0.0),
            act("claim", "codex", 10.0 * H, 12.0 * H),
            act("set", "codex", 10.25 * H, 0.0),
            act("set", "user", 20.0 * H, 0.0),
            act("claim", "claude", 30.0 * H, 32.0 * H),
        ];
        assert_eq!(worked_of(&evs, 30.5 * H), H + 0.25 * H);
        assert_eq!(worked_of(&evs[..5], 11.0 * H), H + 0.25 * H);
        assert_eq!(worked_of(&evs[..4], 10.0 * H + 60.0), H);
    }

    #[test]
    fn agents_together_count_the_hour_once() {
        let t = noon();
        let evs = vec![on_item("a", "Pay", t), on_item("b", "Test", t), on_item("c", "Write", t), act("release", "a", t + H, 0.0), act("release", "b", t + H, 0.0), act("release", "c", t + H, 0.0)];
        let l = lines(&evs, t + 9.0 * H);
        assert_eq!((l.len(), l[0].entry.seconds, l[0].each, l[0].agents.len()), (1, 3600, 10800, 3));
        assert_eq!(totals(&l), (3600, 0));
    }

    #[test]
    fn a_period_past_midnight_goes_to_both_days() {
        let t = parse_ts("2026-12-21T23:30:00").unwrap();
        let l = lines(&[act("claim", "a", t, t + 2.0 * H), act("release", "a", t + H, 0.0)], t + 9.0 * H);
        assert_eq!(l.iter().map(|l| (l.entry.day.as_str(), l.entry.seconds)).collect::<Vec<_>>(), [("2026-12-22", 1800), ("2026-12-21", 1800)]);
    }

    #[test]
    fn one_measure_counts_per_day_and_typed_time_adds_to_it() {
        let t = noon();
        let mut evs = vec![act("claim", "a", t, t + 2.0 * H), act("release", "a", t + H, 0.0), sent("2026-12-21", 7200, "tracker", "measured"), sent("2026-12-21", 600, TYPED, "typed")];
        let l = lines(&evs, t + 9.0 * H);
        assert_eq!(l.iter().map(|l| (l.entry.source.as_str(), l.off)).collect::<Vec<_>>(), [("tracker", false), (AGENTS, true), (TYPED, false)]);
        assert_eq!(totals(&l), (7200, 600));
        evs.push(ev(json!({"kind": "time_use", "day": "2026-12-21", "source": AGENTS})));
        assert_eq!(totals(&lines(&evs, t + 9.0 * H)), (3600, 600));
    }

    #[test]
    fn sending_an_entry_again_replaces_it() {
        let mut evs = vec![sent("2026-12-21", 7200, "tracker", "measured"), sent("2026-12-21", 9000, "tracker", "measured")];
        assert_eq!(totals(&lines(&evs, 0.0)), (9000, 0));
        evs.push(sent("2026-12-21", 0, "tracker", "measured"));
        assert!(lines(&evs, 0.0).is_empty());
    }

    #[test]
    fn a_correction_keeps_the_original_and_can_be_undone() {
        let mut evs = vec![sent("2026-12-21", 12000, "tracker", "measured"), ev(json!({"kind": "time_fix", "by": "human", "source": "tracker", "id": "1", "seconds": 5400, "note": "idle"}))];
        let l = lines(&evs, 0.0);
        assert_eq!((l[0].entry.seconds, l[0].was, totals(&l)), (5400, Some(12000), (0, 5400)));
        assert_eq!(l[0].to_value()["how"], "corrected");
        evs.push(ev(json!({"kind": "time_fix", "source": "tracker", "id": "1", "seconds": null})));
        assert_eq!(totals(&lines(&evs, 0.0)), (12000, 0));
    }

    #[test]
    fn lengths_read_the_way_people_write_them() {
        for (t, s) in [("1h30", 5400), ("45m", 2700), ("45min", 2700), ("2h", 7200), ("1h 5m", 3900), ("1d2h", 93600)] {
            assert_eq!(parse_length(t).unwrap(), s, "{t}");
        }
        for t in ["", "30", "h", "2x", "30m1h", "-1h"] {
            assert!(parse_length(t).is_err(), "{t}");
        }
    }

    #[test]
    fn the_board_and_the_card_tell_the_same_time() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = Db::open_rw(dir.path()).unwrap();
        let b = Board::init(&mut db, "p", "P", &[], None, dir.path()).unwrap();
        b.add(&mut db, "1", "Checkout", Map::new(), None, "human", None).unwrap();
        let e = Entry::parse(&ev(json!({"day": "2026-12-21", "seconds": 7200, "how": "measured", "source": "tracker", "id": "x"}))).unwrap();
        assert!(b.put_time(&mut db, "1", &e, "human", None).unwrap());
        assert!(!b.put_time(&mut db, "1", &e, "human", None).unwrap(), "the same entry again writes nothing");
        b.type_time(&mut db, "1", None, "2026-12-22", 1800, Some("call"), "human", None).unwrap();
        let want = json!({"measured": 7200, "typed": 1800});
        assert_eq!(b.cards(&db.conn).unwrap()[0]["time"], want);
        let d = b.detail(&db.conn, "1", 0).unwrap();
        assert_eq!((&d["time"], d["times"].as_array().unwrap().len()), (&want, 2));
        assert!(b.fix_time(&mut db, "1", "tracker", "nope", Some(60), None, "human", None).is_err());
        let v = b.fix_time(&mut db, "1", "tracker", "x", Some(3600), Some("idle"), "human", None).unwrap();
        assert_eq!(v["time"], json!({"measured": 0, "typed": 5400}));
    }
}
