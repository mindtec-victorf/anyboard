use crate::error::Result;
use crate::model::derive;
use crate::model::lanes::{self, Lane};
use crate::model::text::decode;
use crate::model::time::{now_ts, parse_ts};
use crate::store::board::{etag_of, Board};
pub use crate::store::claims::claim_of;
use crate::store::claims::Claim;
use crate::store::db::sql_err;
use crate::store::veil::Veil;
use crate::store::worktime::{lines, worked_of, Line};
use rusqlite::{params, Connection};
use serde_json::{json, Map, Value};
use std::collections::HashMap;

/// Sorts card ids like devboard 0.7: numeric ids by value first, then the others alphabetically.
pub fn sort_ids(ids: &mut [String]) {
    ids.sort_by_cached_key(|s| {
        if !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()) {
            (0u8, s.parse::<u128>().unwrap_or(u128::MAX), String::new())
        } else {
            (1u8, 0, s.clone())
        }
    });
}

/// Replays a card's events into its messages: each `message` event opens message n (`to` defaults to `agent`, `prev_assignee`, `session`, `host` and the choices of a question, `options`, `suggest` and `meanwhile`, and the agent it calls, `for` and `for_session` (see `Board::call`), kept when present, and `back`, the way back to the session that wrote it, see `board::back_link`; `replies` empty); each `reply` to it adds {ts, by, text, plus session, host and back the same way} to `replies` in order. A reply marked `reopen` leaves the message open for the agents (`to` becomes `agent`); any other reply closes an open message, and the first reply that closes it is its `reply`. An `unsay` event removes message n with its thread. A `react` event turns its writer's reaction `emoji` on (or off, with `on` false) on message n, or on its first answer written by `reply_by` at `reply_ts`, see `react_on`.
pub fn messages_of(evs: &[Map<String, Value>]) -> Vec<Map<String, Value>> {
    said_of(evs).0
}

/// Returns where in `list` is the message event `ev` points to with number `n`: the one its `of` {ts, by} names, whatever number it has now, else the oldest one numbered `n`.
fn pointed(list: &[(i64, Map<String, Value>)], ev: &Map<String, Value>, n: i64) -> Option<usize> {
    let age = |m: &Map<String, Value>| ["ts", "by", "text"].map(|f| m[f].as_str().unwrap_or_default().to_string());
    let named = ev.get("of").and_then(|of| list.iter().enumerate().filter(|(_, (_, m))| m["ts"] == of["ts"] && m["by"] == of["by"]).min_by_key(|(_, (k, _))| *k != n));
    named.or_else(|| list.iter().enumerate().filter(|(_, (k, _))| *k == n).min_by_key(|(_, (_, m))| age(m))).map(|(i, _)| i)
}

/// Returns the messages of a card that share their number with an older one (by `ts`, then `by`), deleted ones included, each as (its number, {ts, by}): two machines gave the number before they met.
pub fn same_number(evs: &[Map<String, Value>]) -> Vec<(i64, Value)> {
    let (live, gone) = said_of(evs);
    let mut all: Vec<(i64, String, String)> = live.iter().chain(&gone).map(|m| (m["n"].as_i64().unwrap_or(0), m["ts"].as_str().unwrap_or_default().to_string(), m["by"].as_str().unwrap_or_default().to_string())).collect();
    all.sort();
    all.windows(2).filter(|w| w[0].0 == w[1].0).map(|w| (w[1].0, json!({"ts": w[1].1, "by": w[1].2}))).collect()
}

/// Replays a card's events like `messages_of` and returns (the messages, the deleted ones): an `unsay` moves message n, as it stood, to the deleted list with `unsaid` {ts, by} added, and a `resay` brings it back without `unsaid`, the messages kept in number order. The deleted list is in the order the messages were deleted. Last, `reword` gives each message and answer, deleted ones included, the text its writer corrected it to.
pub fn said_of(evs: &[Map<String, Value>]) -> (Vec<Map<String, Value>>, Vec<Map<String, Value>>) {
    let mut out: Vec<(i64, Map<String, Value>)> = Vec::new();
    let mut gone: Vec<(i64, Map<String, Value>)> = Vec::new();
    for ev in evs {
        match ev.get("kind").and_then(Value::as_str) {
            Some("message") => {
                let Some(n) = ev.get("n").and_then(Value::as_i64) else { continue };
                let mut m = Map::new();
                m.insert("n".into(), json!(n));
                m.insert("ts".into(), ev.get("ts").cloned().unwrap_or(Value::Null));
                m.insert("by".into(), ev.get("by").cloned().unwrap_or(Value::Null));
                m.insert("text".into(), ev.get("note").cloned().unwrap_or(json!("")));
                m.insert("to".into(), ev.get("to").cloned().unwrap_or(json!("agent")));
                m.insert("open".into(), json!(true));
                m.insert("reply".into(), Value::Null);
                m.insert("replies".into(), json!([]));
                for k in ["prev_assignee", "session", "host", "options", "suggest", "meanwhile", "for", "for_session", "owner", "theirs", "unverified", "via", "unproven", "eid", "platform"] {
                    if let Some(v) = ev.get(k).filter(|v| k != "unproven" || **v == json!(true)) {
                        m.insert(k.into(), v.clone());
                    }
                }
                if let Some(b) = crate::store::board::back_link(ev) {
                    m.insert("back".into(), json!(b));
                }
                match out.iter_mut().find(|(k, o)| *k == n && ["ts", "by", "text"].iter().all(|f| o[*f] == m[*f])) {
                    Some(slot) => slot.1 = m,
                    None => out.push((n, m)),
                }
            }
            Some("unsay") => {
                let Some(n) = ev.get("n").and_then(Value::as_i64) else { continue };
                if let Some(i) = pointed(&out, ev, n) {
                    let (k, mut m) = out.remove(i);
                    m.insert("unsaid".into(), json!({"ts": ev.get("ts").cloned().unwrap_or(Value::Null), "by": ev.get("by").cloned().unwrap_or(Value::Null)}));
                    gone.retain(|(g, o)| *g != k || ["ts", "by", "text"].iter().any(|f| o[*f] != m[*f]));
                    gone.push((k, m));
                }
            }
            Some("renumber") => {
                let (Some(n), Some(to)) = (ev.get("n").and_then(Value::as_i64), ev.get("to_n").and_then(Value::as_i64)) else { continue };
                let same = out.iter_mut().chain(gone.iter_mut()).filter(|(k, m)| *k == n && m["ts"] == ev["of"]["ts"] && m["by"] == ev["of"]["by"]);
                if let Some((k, m)) = same.max_by_key(|(_, m)| m["text"].as_str().unwrap_or_default().to_string()) {
                    *k = to;
                    m.insert("n".into(), json!(to));
                }
            }
            Some("resay") => {
                let Some(n) = ev.get("n").and_then(Value::as_i64) else { continue };
                if let Some(i) = pointed(&gone, ev, n) {
                    let (k, mut m) = gone.remove(i);
                    m.remove("unsaid");
                    let at = out.iter().position(|(o, _)| *o > k).unwrap_or(out.len());
                    out.insert(at, (k, m));
                }
            }
            Some("react") => {
                let (Some(n), Some(emoji)) = (ev.get("n").and_then(Value::as_i64), ev.get("emoji").and_then(Value::as_str)) else { continue };
                let Some((_, m)) = pointed(&out, ev, n).map(|i| &mut out[i]) else { continue };
                let slot = match (ev.get("reply_by"), ev.get("reply_ts")) {
                    (Some(rb), Some(rt)) => m.get_mut("replies").and_then(Value::as_array_mut).and_then(|l| l.iter_mut().find(|x| x["by"] == *rb && x["ts"] == *rt)).and_then(Value::as_object_mut),
                    _ => Some(m),
                };
                if let Some(t) = slot {
                    react_on(t, emoji, ev.get("by").cloned().unwrap_or(Value::Null), ev.get("on") != Some(&json!(false)));
                }
            }
            Some("reply") => {
                let Some(n) = ev.get("reply_to").and_then(Value::as_i64) else { continue };
                if let Some((_, m)) = pointed(&out, ev, n).map(|i| &mut out[i]) {
                    let mut r = json!({"ts": ev.get("ts").cloned().unwrap_or(Value::Null), "by": ev.get("by").cloned().unwrap_or(Value::Null), "text": ev.get("note").cloned().unwrap_or(json!(""))});
                    for k in ["session", "host", "owner", "theirs", "unverified", "via", "heard", "to_confirm", "unproven", "eid", "platform"] {
                        if let Some(v) = ev.get(k).filter(|v| k != "unproven" || **v == json!(true)) {
                            r[k] = v.clone();
                        }
                    }
                    if let Some(b) = crate::store::board::back_link(ev) {
                        r["back"] = json!(b);
                    }
                    if r.get("to_confirm") == Some(&json!(true)) {
                    } else if ev.get("reopen") == Some(&json!(true)) {
                        m.insert("open".into(), json!(true));
                        m.insert("to".into(), json!("agent"));
                    } else if m.get("open") == Some(&json!(true)) {
                        m.insert("open".into(), json!(false));
                        if m.get("reply").is_none_or(Value::is_null) {
                            m.insert("reply".into(), r.clone());
                        }
                    }
                    if let Some(Value::Array(list)) = m.get_mut("replies") {
                        list.push(r);
                    }
                }
            }
            _ => {}
        }
    }
    reword(&mut out, &mut gone, evs);
    (out.into_iter().map(|(_, m)| m).collect(), gone.into_iter().map(|(_, m)| m).collect())
}

/// Returns whose hand signed `v`, an event, a message or an answer: `person` for what the person of its `owner` wrote on a page, whatever name signed it, else its `by`, and `person via` before it when that names the person from an agent session or the command line.
fn hand(v: &Map<String, Value>) -> String {
    let get = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default();
    let by = get("by").to_lowercase();
    if !(matches!(by.as_str(), "human" | "user") || by.starts_with("user:") || (!by.is_empty() && by == get("owner").to_lowercase())) {
        return by;
    }
    if ["session", "via", "theirs"].iter().any(|k| v.contains_key(*k)) { "person via".into() } else { "person".into() }
}

/// Returns whether `ev`, a `reword` or what stands for one, may correct `of`, a message or an answer: one that came from CERNE (its `eid` starts with `cerne:`) only when the Cloud marked both as sent by the same platform (`platform`, its origin), so one kept without the mark stays as it is; any other only when the same person's account sent both and the same hand signed them (see `hand`).
pub(crate) fn may_reword(ev: &Map<String, Value>, of: &Map<String, Value>) -> bool {
    let sent = |v: &Map<String, Value>| v.get("platform").and_then(Value::as_str).map(str::to_string);
    if of.get("eid").and_then(Value::as_str).is_some_and(|e| e.starts_with("cerne:")) {
        return sent(ev).is_some() && sent(ev) == sent(of);
    }
    let owner = |v: &Map<String, Value>| v.get("owner").and_then(Value::as_str).map(str::to_lowercase);
    sent(ev).is_none() && owner(ev) == owner(of) && hand(ev) == hand(of)
}

/// Returns the text message or answer `v` was written with, whatever it was corrected to since.
pub(crate) fn first_text(v: &Value) -> &Value {
    v["edited"].get("first").unwrap_or(&v["text"])
}

/// Returns whether answer `r` to message `m` still settles it: it came after the last correction of the message.
pub(crate) fn settles(m: &Value, r: &Value) -> bool {
    let at = |v: &Value| v.as_str().and_then(crate::model::time::parse_ts).unwrap_or(0.0);
    m["edited"]["ts"].is_null() || at(&r["ts"]) >= at(&m["edited"]["ts"])
}

/// Returns the message or answer among `msgs` that `reword` event `ev` corrects, as (its place, the place of the answer in its `replies`): the one whose `eid` is `of_eid` when the event has it, else the message its `of` {ts, by} names, with number `n` first, and in it the answer `reply_by` gave at `reply_ts`. Of names that differ only in how each computer signs the same person, any fits; of several that fit, the first the event may correct by `may`. None without one.
fn corrected<'a>(msgs: impl Iterator<Item = &'a Map<String, Value>>, ev: &Map<String, Value>, may: fn(&Map<String, Value>, &Map<String, Value>) -> bool) -> Option<(usize, Option<usize>)> {
    let person = |b: &Value, m: &Map<String, Value>| b.as_str().is_some_and(|b| matches!(b, "human" | "user") || b.starts_with("user:") || m.get("owner").and_then(Value::as_str).is_some_and(|o| o.eq_ignore_ascii_case(b)));
    let named = |m: &Map<String, Value>, ts: &Value, by: &Value| m["ts"] == *ts && (m["by"] == *by || (person(by, m) && person(&m["by"], m)));
    let mut found: Vec<(bool, usize, Option<usize>)> = Vec::new();
    for (i, m) in msgs.enumerate() {
        let far = ev.get("n") != m.get("n");
        let replies = m.get("replies").and_then(Value::as_array).into_iter().flatten().enumerate().filter_map(|(j, r)| Some((j, r.as_object()?)));
        if let Some(eid) = ev.get("of_eid").filter(|e| e.is_string()) {
            let mut hits = std::iter::once((None, m)).chain(replies.map(|(j, r)| (Some(j), r))).filter(|(_, x)| x.get("eid") == Some(eid) && may(ev, x));
            found.extend(hits.next().map(|(j, _)| (far, i, j)));
        } else if ev.get("of").is_some_and(|of| named(m, &of["ts"], &of["by"])) {
            match (ev.get("reply_ts"), ev.get("reply_by")) {
                (Some(ts), Some(by)) => found.extend(replies.filter(|(_, r)| named(r, ts, by) && may(ev, r)).map(|(j, _)| (far, i, Some(j))).next()),
                (None, None) if may(ev, m) => found.push((far, i, None)),
                _ => {}
            }
        }
    }
    found.into_iter().min().map(|(_, i, j)| (i, j))
}

/// Returns why `reword` event `ev` changes nothing on the card whose messages are `live` and `gone` (see `said_of`), or None when it counts: `empty` without a text, `not_found` when no message or answer there is its target, `no_platform` for a target that came from CERNE and was kept without the platform that sent it, `other_platform` when another one, or none, sent the correction, `not_author` for the words of someone else, and `time` when it has no valid time or an earlier one than its target.
pub(crate) fn refusal(ev: &Map<String, Value>, live: &[Map<String, Value>], gone: &[Map<String, Value>]) -> Option<&'static str> {
    if ev.get("note").and_then(Value::as_str).is_none_or(|t| t.trim().is_empty()) {
        return Some("empty");
    }
    let all: Vec<&Map<String, Value>> = live.iter().chain(gone).collect();
    let target = |may: fn(&Map<String, Value>, &Map<String, Value>) -> bool| corrected(all.iter().copied(), ev, may).and_then(|(i, j)| j.map_or(Some(all[i]), |j| all[i]["replies"][j].as_object()));
    let at = |v: &Map<String, Value>| v.get("ts").and_then(Value::as_str).and_then(crate::model::time::parse_ts);
    if let Some(of) = target(may_reword) {
        return at(ev).is_none_or(|t| at(of).is_some_and(|from| t < from)).then_some("time");
    }
    let Some(of) = target(|_, _| true) else { return Some("not_found") };
    Some(match of.get("eid").and_then(Value::as_str) {
        Some(e) if e.starts_with("cerne:") => if of.contains_key("platform") { "other_platform" } else { "no_platform" },
        _ => "not_author",
    })
}

/// Puts the corrections of `evs`, its `reword` events, on the messages `live` and `gone` and their answers: from the oldest to the newest, of two at the same instant the one with the greater text last, whatever order they came in, so every computer ends with the same text. The corrected one gets `text`, the new one, and `edited`: {ts, by, was: the text just before, first: the one it was written with}, with `after_reply` on a question to the person that already had an answer by then. It gets `unproven` from a correction AnyBoard Cloud marked so, and loses it with one that carries the `proof` of the window; any other leaves it as it was. One with no text, or older than what it corrects, is left out.
fn reword(live: &mut [(i64, Map<String, Value>)], gone: &mut [(i64, Map<String, Value>)], evs: &[Map<String, Value>]) {
    let at = |v: Option<&Value>| v.and_then(Value::as_str).and_then(crate::model::time::parse_ts);
    let note = |e: &Map<String, Value>| e.get("note").and_then(Value::as_str).unwrap_or_default().trim().to_string();
    let mut list: Vec<(f64, String, &Map<String, Value>)> = evs.iter().filter(|e| e.get("kind").is_some_and(|k| k == "reword")).filter_map(|e| Some((at(e.get("ts"))?, note(e), e))).filter(|e| !e.1.is_empty()).collect();
    list.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    for (t, text, ev) in list {
        let Some((i, j)) = corrected(live.iter().chain(gone.iter()).map(|(_, m)| m), ev, may_reword) else { continue };
        let m = if i < live.len() { &mut live[i].1 } else { &mut gone[i - live.len()].1 };
        let asked = m.contains_key("prev_assignee") || m.get("to").is_some_and(|x| x == "user");
        let answered = asked && j.is_none() && m["replies"].as_array().into_iter().flatten().any(|r| at(r.get("ts")).is_some_and(|x| x <= t));
        let change = |x: &mut Map<String, Value>| {
            if at(x.get("ts")).is_some_and(|from| t < from) {
                return;
            }
            let was = x.get("text").cloned().unwrap_or(json!(""));
            let old = x.get("edited").cloned().unwrap_or(Value::Null);
            let first = old.get("first").cloned().unwrap_or_else(|| was.clone());
            let was = if was == json!(text) { old.get("was").cloned().unwrap_or(was) } else { was };
            let mut e = json!({"ts": ev.get("ts"), "by": ev.get("by"), "was": was, "first": first});
            if answered {
                e["after_reply"] = json!(true);
            }
            x.insert("text".into(), json!(text));
            x.insert("edited".into(), e);
            if ev.get("unproven") == Some(&json!(true)) {
                x.insert("unproven".into(), json!(true));
            } else if ev.get("proof").is_some_and(Value::is_string) {
                x.remove("unproven");
            }
        };
        let Some(j) = j else {
            change(m);
            continue;
        };
        let before = m["replies"][j].clone();
        let closed = ["ts", "by", "text"].iter().all(|k| m["reply"][*k] == before[*k]);
        if let Some(r) = m.get_mut("replies").and_then(|l| l.get_mut(j)?.as_object_mut()) {
            change(r);
        }
        if let Some(r) = m.get_mut("reply").filter(|_| closed).and_then(Value::as_object_mut) {
            change(r);
        }
    }
}

/// Turns the reaction `emoji` of `by` on or off on a message or answer `t`: `reactions` lists {emoji, by: [writers]} in the order each emoji first came, an emoji nobody keeps leaves the list and an empty list leaves `t`.
fn react_on(t: &mut Map<String, Value>, emoji: &str, by: Value, on: bool) {
    let Value::Array(list) = t.entry("reactions").or_insert_with(|| json!([])) else { return };
    let i = match list.iter().position(|x| x["emoji"] == emoji) {
        Some(i) => i,
        None => {
            list.push(json!({"emoji": emoji, "by": []}));
            list.len() - 1
        }
    };
    let gone = match &mut list[i]["by"] {
        Value::Array(who) => {
            who.retain(|w| *w != by);
            if on {
                who.push(by);
            }
            who.is_empty()
        }
        _ => true,
    };
    if gone {
        list.remove(i);
    }
    if list.is_empty() {
        t.remove("reactions");
    }
}

/// Returns who gets a card back once the person answers its last request, by the card's events: the agent it was assigned to before `user`, else `agent`, any agent of the folder. The session that asked is not named: it hears the answer by itself (see `answers::untold`) and its claim keeps the card while it lasts, but a name would hide the card from every later session.
pub fn hand_back(evs: &[Map<String, Value>]) -> String {
    let before = evs.iter().rev().filter_map(|e| e.get("changes")?.get("assignee")?.as_array()).find(|p| p.get(1).and_then(Value::as_str) == Some("user"));
    before.and_then(|p| p[0].as_str()).filter(|a| a.starts_with("agent")).unwrap_or("agent").to_string()
}

/// Returns whether card view `v` waits for the person to test it: it is assigned to `user` in a column that stands for final. Its open items close after their ok.
pub fn to_test(v: &Map<String, Value>) -> bool {
    state_of(v) == Some("final") && v.get("assignee").and_then(Value::as_str) == Some("user")
}

/// Replays a card's events into its current attachments (the last `attach` of a name wins; `detach` removes it, unless it says the sha1 of another file that had the name), each as {name, size, sha1, mode, path, ts, by}.
pub fn files_of(evs: &[Map<String, Value>]) -> Vec<Map<String, Value>> {
    filed_of(evs).0
}

/// Replays a card's events like `files_of` and returns (the attachments, the detached ones): a `detach` moves the record of its name to the detached list with `detached` {ts, by} added, and a later `attach` of that name takes it off the list. The detached list is in the order the files were detached.
pub fn filed_of(evs: &[Map<String, Value>]) -> (Vec<Map<String, Value>>, Vec<Map<String, Value>>) {
    let mut out: Vec<(String, Map<String, Value>)> = Vec::new();
    let mut gone: Vec<(String, Map<String, Value>)> = Vec::new();
    for ev in evs {
        let name = ev.get("name").and_then(Value::as_str).unwrap_or("").to_string();
        match ev.get("kind").and_then(Value::as_str) {
            Some("attach") => {
                let mut rec = Map::new();
                for k in ["name", "size", "sha1", "mode", "path", "ts", "by"] {
                    rec.insert(k.into(), ev.get(k).cloned().unwrap_or(Value::Null));
                }
                for k in ["url", "place"] {
                    if let Some(v) = ev.get(k).filter(|v| k != "url" || v.as_str().is_some_and(crate::sync::opens)) {
                        rec.insert(k.into(), v.clone());
                    }
                }
                gone.retain(|(n, _)| *n != name);
                match out.iter_mut().find(|(n, _)| *n == name) {
                    Some(slot) => slot.1 = rec,
                    None => out.push((name, rec)),
                }
            }
            Some("detach") => {
                let other = |r: &Map<String, Value>| ev.get("sha1").is_some_and(|s| s.is_string() && r.get("sha1").is_some_and(|m| m.is_string() && m != s));
                if let Some(i) = out.iter().position(|(n, r)| *n == name && !other(r)) {
                    let (n, mut r) = out.remove(i);
                    r.insert("detached".into(), json!({"ts": ev.get("ts").cloned().unwrap_or(Value::Null), "by": ev.get("by").cloned().unwrap_or(Value::Null)}));
                    gone.retain(|(g, _)| *g != n);
                    gone.push((n, r));
                }
            }
            _ => {}
        }
    }
    (out.into_iter().map(|(_, r)| r).collect(), gone.into_iter().map(|(_, r)| r).collect())
}

/// Returns the events `evs` with each corrected note in the words of its last correction, at the place and time of the first one, and without the events that only corrected it (see `Board::renote`). A correction counts only on a note of the same person (see `owner::theirs`); any other stays as a note of its own.
pub fn with_fixes(evs: Vec<Map<String, Value>>) -> Vec<Map<String, Value>> {
    let mut out: Vec<Map<String, Value>> = Vec::with_capacity(evs.len());
    for e in evs {
        let old = e.get("fixes").and_then(|ts| out.iter().rposition(|o| crate::store::owner::theirs(o) == crate::store::owner::theirs(&e) && o.get("kind") == e.get("kind") && o.get("ts") == Some(ts) && o.get("note") == e.get("was")));
        match old {
            Some(i) => {
                out[i].insert("note".into(), e.get("note").cloned().unwrap_or(Value::Null));
            }
            None => out.push(e),
        }
    }
    out
}

/// Returns a card's (progress, column, status its column stands for) from its fields, its text and its subtask rows: its own progress when it has no checklist and no subtasks, else the mean over its checklist items (0 or 100 each) and its subtasks (100 when done, else their progress or 0), rounded half to even and never above 99 while a subtask is not done; a card with a subtask in a column standing for doing, final or done counts as started.
fn settle(card: &Map<String, Value>, md: &str, kids: Option<&[(Map<String, Value>, Option<String>)]>, lanes: &[Lane]) -> (Option<i64>, String, Option<String>) {
    let items = derive::checklist(md);
    let done = items.iter().filter(|i| i.1).count();
    let prog = match kids {
        None if items.is_empty() => card.get("progress").and_then(Value::as_i64),
        _ => {
            let ks = kids.unwrap_or_default();
            let sum: i64 = done as i64 * 100
                + ks.iter().map(|(k, st)| if st.as_deref() == Some("done") { 100 } else { k.get("progress").and_then(Value::as_i64).unwrap_or(0) }).sum::<i64>();
            let whole = ks.iter().all(|(_, st)| st.as_deref() == Some("done"));
            Some(derive::round_half_even(sum as f64 / (items.len() + ks.len()) as f64).min(if whole { 100 } else { 99 }))
        }
    };
    let moving = kids.is_some_and(|ks| ks.iter().any(|(_, st)| matches!(st.as_deref(), Some("doing" | "final" | "done"))));
    let (column, state) = if moving && !card.contains_key("started") {
        let mut c = card.clone();
        c.insert("started".into(), json!(true));
        lanes::place(lanes, &c, prog)
    } else {
        lanes::place(lanes, card, prog)
    };
    (prog, column, state)
}

type Row = (Map<String, Value>, Option<String>);

/// Returns whether subtask `row` of the stored card `card` counts in its parent: always, but for one that left the board, archived itself or in an archived column of `lanes`, before it was done.
fn counts(card: &Map<String, Value>, row: &Row, lanes: &[Lane]) -> bool {
    let gone = crate::model::text::truthy(card.get("archived")) || lanes.iter().any(|l| l.archived && row.0.get("column") == Some(&json!(l.key)));
    !gone || row.1.as_deref() == Some("done")
}

struct Tree {
    raw: HashMap<String, (Map<String, Value>, String)>,
    kids_of: HashMap<String, Vec<String>>,
    rows: HashMap<String, Row>,
}

impl Tree {
    /// Returns the subtask row ({id, title, column, progress}, with `delivered: true` when its situation is a commit that names it and it is not done; the status its column stands for) of card `id`, settling its own subtasks that count (see `counts`) first so progress climbs the whole tree; rows already built are reused, and a subtask already on `path` (a cycle) is left out.
    fn row(&mut self, id: &str, lanes: &[Lane], path: &mut Vec<String>) -> Row {
        if let Some(r) = self.rows.get(id) {
            return r.clone();
        }
        path.push(id.to_string());
        let ids: Vec<String> = self.kids_of.get(id).into_iter().flatten().filter(|k| !path.contains(k)).cloned().collect();
        let mut kids: Vec<Row> = ids.iter().map(|k| self.row(k, lanes, path)).collect();
        kids.retain(|r| r.0.get("id").and_then(Value::as_str).is_none_or(|k| counts(&self.raw[k].0, r, lanes)));
        path.pop();
        let (card, md) = &self.raw[id];
        let (prog, col, state) = settle(card, md, (!kids.is_empty()).then_some(kids.as_slice()), lanes);
        let mut row = (json!({"id": id, "title": card.get("title"), "column": col, "progress": prog}).as_object().cloned().unwrap_or_default(), state);
        if row.1.as_deref() != Some("done") && card.get("situation").and_then(Value::as_str).is_some_and(|s| s.starts_with("commit ")) {
            row.0.insert("delivered".into(), json!(true));
        }
        self.rows.insert(id.to_string(), row.clone());
        row
    }
}

/// Appends to `out` the subtask tree of card `cid` depth first, each row with its `depth` (0 for the card's own subtasks); a card already on `path` is not entered again.
fn flatten(children: &HashMap<String, Vec<Row>>, cid: &str, depth: i64, path: &mut Vec<String>, out: &mut Vec<Value>) {
    path.push(cid.to_string());
    for (k, _) in children.get(cid).into_iter().flatten() {
        let id = k.get("id").and_then(Value::as_str).unwrap_or_default().to_string();
        if path.contains(&id) {
            continue;
        }
        let mut row = k.clone();
        row.insert("depth".into(), json!(depth));
        out.push(Value::Object(row));
        flatten(children, &id, depth + 1, path, out);
    }
    path.pop();
}

pub struct Projections {
    pub messages_open: HashMap<String, i64>,
    pub requests_open: HashMap<String, i64>,
    pub files_count: HashMap<String, i64>,
    pub claims: HashMap<String, Vec<Claim>>,
    pub lanes: Vec<Lane>,
    pub children: HashMap<String, Vec<(Map<String, Value>, Option<String>)>>,
    pub whose: HashMap<String, String>,
    pub veil: Veil,
}

/// Returns the base status of a card view: its `state` when the view has one (null for a column that stands for no status), else its column.
pub fn state_of(c: &Map<String, Value>) -> Option<&str> {
    match c.get("state") {
        Some(v) => v.as_str(),
        None => c.get("column").and_then(Value::as_str),
    }
}

const SAID: &str = "NOT (COALESCE(kind, '') = 'note' AND instr(line, '\"auto\":\"subagent\"') > 0 AND (instr(line, '\"note\":\"subagent:') > 0 OR instr(line, '\"note\":\"subagent\"') > 0))";

/// Returns the names of the agents on a card view, in the order they came: those of its `claims`, else the one of `claimed_by`.
pub fn agents_on(c: &Map<String, Value>) -> Vec<&str> {
    match c.get("claims").and_then(Value::as_array) {
        Some(l) => l.iter().filter_map(|x| x.get("agent").and_then(Value::as_str)).collect(),
        None => c.get("claimed_by").and_then(|v| v.get("agent")).and_then(Value::as_str).into_iter().collect(),
    }
}

impl Board {
    /// Returns the board's card ids in display order (numeric ids by value, then the others alphabetically).
    pub fn card_ids(&self, conn: &Connection) -> Result<Vec<String>> {
        let mut st = conn.prepare_cached("SELECT id FROM cards WHERE board = ?1").map_err(sql_err)?;
        let mut ids: Vec<String> = st.query_map([&self.id], |r| r.get(0)).map_err(sql_err)?.filter_map(|r| r.ok()).collect();
        sort_ids(&mut ids);
        Ok(ids)
    }

    /// Returns a card's events in history order, without those `SAID` leaves out, each as the JSON object devboard 0.7 wrote (ts, by, kind, then the other keys) as this connection may see it (see `owner::vouched`, `owner::seen` and `Veil::event`), and with the whole texts of its `text` events (see `diff::unpack`).
    pub fn events(&self, conn: &Connection, cid: &str) -> Result<Vec<Map<String, Value>>> {
        let mut st = conn.prepare_cached(&format!("SELECT line, actor FROM events WHERE board = ?1 AND card = ?2 AND {SAID} ORDER BY seq")).map_err(sql_err)?;
        let lines: Vec<(String, Option<String>)> = st.query_map(params![self.id, cid], |r| Ok((r.get(0)?, r.get(1)?))).map_err(sql_err)?.filter_map(|r| r.ok()).collect();
        let me = crate::store::owner::me(conn);
        let mut evs: Vec<Map<String, Value>> = lines.iter().filter_map(|(l, a)| serde_json::from_str(l).ok().map(|e| (e, a))).map(|(e, a)| crate::store::owner::seen(crate::store::owner::vouched(e, a.as_deref(), me.as_deref()), me.as_deref())).collect();
        crate::store::diff::unpack(&mut evs);
        let veil = Veil::read(conn);
        for ev in &mut evs {
            veil.event(ev);
        }
        Ok(evs)
    }

    /// Returns the per-card counters of the board read from the projections: open messages to the agent, open requests to the user, attachments, active (unexpired) claims in the order the agents came, the board's columns, and per parent card its subtasks (divider and link cards left out, and those that do not count, see `counts`) in display order as ({id, title, column, progress}, the status their column stands for), each subtask's progress and column settled from its own subtasks first.
    pub fn projections(&self, conn: &Connection) -> Result<Projections> {
        let mut p = Projections {
            messages_open: HashMap::new(),
            requests_open: HashMap::new(),
            files_count: HashMap::new(),
            claims: crate::store::claims::active(conn, &self.id)?,
            lanes: self.lanes(),
            children: HashMap::new(),
            whose: HashMap::new(),
            veil: Veil::read(conn),
        };
        let mut st = conn
            .prepare_cached("SELECT id, json FROM cards WHERE board = ?1 AND json_extract(json, '$.parent') IS NOT NULL AND json_extract(json, '$.kind') IS NULL")
            .map_err(sql_err)?;
        let kids: Vec<(String, String)> = st.query_map([&self.id], |r| Ok((r.get(0)?, r.get(1)?))).map_err(sql_err)?.filter_map(|r| r.ok()).collect();
        let mut tree = Tree { raw: HashMap::new(), kids_of: HashMap::new(), rows: HashMap::new() };
        for (id, json) in kids {
            let Ok(Value::Object(card)) = serde_json::from_str::<Value>(&json) else { continue };
            let Some(parent) = card.get("parent").and_then(Value::as_str).map(str::to_string) else { continue };
            let md = decode(&self.read_md(conn, &id));
            tree.kids_of.entry(parent).or_default().push(id.clone());
            tree.raw.insert(id, (card, md));
        }
        for ids in tree.kids_of.values_mut() {
            sort_ids(ids);
        }
        let parents: Vec<String> = tree.kids_of.keys().cloned().collect();
        for parent in parents {
            let ids = tree.kids_of[&parent].clone();
            let list = ids.iter().map(|id| (id, tree.row(id, &p.lanes, &mut vec![parent.clone()]))).collect::<Vec<_>>();
            let list = list.into_iter().filter(|(id, r)| counts(&tree.raw[*id].0, r, &p.lanes)).map(|(_, r)| r).collect();
            p.children.insert(parent, list);
        }
        let mut st = conn
            .prepare_cached(&format!("SELECT card, to_, count(*) FROM messages m WHERE board = ?1 AND open = 1 AND (to_ <> 'user' OR NOT EXISTS (SELECT 1 FROM events e WHERE e.board = m.board AND e.card = m.card AND e.kind = 'message' \
                 AND json_extract(e.line, '$.n') = m.n AND lower({}) <> lower(COALESCE((SELECT name FROM temp.me), '')))) GROUP BY card, to_", crate::store::owner::OF))
            .map_err(sql_err)?;
        let rows = st.query_map([&self.id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?))).map_err(sql_err)?;
        for (card, to, n) in rows.flatten() {
            if to == "user" {
                p.requests_open.insert(card, n);
            } else if to == "agent" {
                p.messages_open.insert(card, n);
            }
        }
        let mut st = conn
            .prepare_cached(&format!("SELECT c.id, (SELECT {} FROM events e WHERE e.board = c.board AND e.card = c.id AND (e.kind = 'create' OR json_extract(e.line, '$.changes.assignee') IS NOT NULL \
                 OR json_type(e.line, '$.prev_assignee') IS NOT NULL) ORDER BY e.seq DESC LIMIT 1) FROM cards c WHERE c.board = ?1 AND json_extract(c.json, '$.assignee') = 'user'", crate::store::owner::OF))
            .map_err(sql_err)?;
        let me = crate::store::owner::me(conn);
        for (card, owner) in st.query_map([&self.id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))).map_err(sql_err)?.flatten() {
            if let Some(o) = owner.filter(|o| crate::store::owner::foreign(Some(o), me.as_deref())) {
                p.whose.insert(card, o);
            }
        }
        let mut st = conn.prepare_cached("SELECT card, count(*) FROM files WHERE board = ?1 GROUP BY card").map_err(sql_err)?;
        for (card, n) in st.query_map([&self.id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))).map_err(sql_err)?.flatten() {
            p.files_count.insert(card, n);
        }
        Ok(p)
    }

    /// Builds a card view: the stored fields this reader may see (see `Veil::card`; with `archived: true` also when the card sits in an archived column) followed by progress, progress_source, checklist ([total, done] or null), children ([total, done] of its own subtasks, only for a card with subtasks), to_check (how many of them are in Final or have a commit that names them and are not done, only when there is one), column, state (only when the column is not a base one: the status it stands for, or null), etag, messages_open, requests_open, files_count, claimed_by (the first agent on the card, see `Claim::view`) and claims (everyone on it in the order they came, only when they are several or one holds a checklist item). Progress and column come from `settle`, each subtask's progress already climbed from its own subtasks; progress_source is `subtasks`, `checklist` or `manual`.
    pub fn build_view(&self, card: Map<String, Value>, md: &str, etag: String, p: &Projections) -> Map<String, Value> {
        let cid = card.get("id").and_then(Value::as_str).unwrap_or("").to_string();
        let items = derive::checklist(md);
        let done = items.iter().filter(|i| i.1).count();
        let kids = p.children.get(&cid).filter(|k| !k.is_empty());
        let (prog, column, state) = settle(&card, md, kids.map(Vec::as_slice), &p.lanes);
        let mut v = card;
        p.veil.card(&mut v);
        v.insert("progress".into(), json!(prog));
        let source = if kids.is_some() { "subtasks" } else if items.is_empty() { "manual" } else { "checklist" };
        v.insert("progress_source".into(), json!(source));
        v.insert("checklist".into(), if items.is_empty() { Value::Null } else { json!([items.len(), done]) });
        if let Some(ks) = kids {
            v.insert("children".into(), json!([ks.len(), ks.iter().filter(|k| k.1.as_deref() == Some("done")).count()]));
            let sent = ks.iter().filter(|k| k.0.contains_key("delivered") || k.1.as_deref() == Some("final")).count();
            if sent > 0 {
                v.insert("to_check".into(), json!(sent));
            }
        }
        if !derive::COLUMNS.contains(&column.as_str()) {
            v.insert("state".into(), json!(state));
        }
        if p.lanes.iter().any(|l| l.archived && l.key == column) {
            v.insert("archived".into(), json!(true));
        }
        v.insert("column".into(), json!(column));
        v.insert("etag".into(), json!(etag));
        if let Some(o) = p.whose.get(&cid) {
            v.insert("assignee".into(), json!(format!("user:{o}")));
        }
        v.insert("messages_open".into(), json!(p.messages_open.get(&cid).copied().unwrap_or(0)));
        v.insert("requests_open".into(), json!(p.requests_open.get(&cid).copied().unwrap_or(0)));
        v.insert("files_count".into(), json!(p.files_count.get(&cid).copied().unwrap_or(0)));
        let held: Vec<Map<String, Value>> = p.claims.get(&cid).into_iter().flatten().map(|c| c.view(&items)).collect();
        v.insert("claimed_by".into(), held.first().cloned().map(Value::Object).unwrap_or(Value::Null));
        if held.len() > 1 || held.iter().any(|c| c.contains_key("item")) {
            v.insert("claims".into(), Value::Array(held.into_iter().map(Value::Object).collect()));
        }
        v
    }

    /// Adds `stale` to the views of the cards that are behind (see `derive::Pulse::stale`), among those that are open (not archived, no divider or link) in a column standing for doing or final, except those the person is to test (see `to_test`). One query reads the kind, time and `auto` of the events of those cards alone, whatever the number of cards. The same events give `updated`: the time of the last note somebody wrote, when it is later than the last change stored, for those cards and for a view given alone; the stored card keeps its own.
    fn mark_stale(&self, conn: &Connection, views: &mut [Map<String, Value>]) -> Result<()> {
        let open = |v: &&Map<String, Value>| matches!(state_of(v), Some("doing" | "final")) && !v.contains_key("archived") && !v.contains_key("kind");
        let one = views.len() == 1;
        let ids: Vec<&str> = views.iter().filter(|v| one || open(v)).filter_map(|v| v.get("id").and_then(Value::as_str)).collect();
        if ids.is_empty() {
            return Ok(());
        }
        let ids = json!(ids).to_string();
        let mut st = conn
            .prepare_cached(&format!(
                "SELECT card, kind, ts, CASE WHEN kind <> 'note' OR instr(line, '\"auto\":\"') = 0 THEN NULL WHEN instr(line, '\"auto\":\"commit\"') > 0 THEN 'commit' ELSE 'other' END
                 FROM events WHERE board = ?1 AND card IN (SELECT value FROM json_each(?2)) AND kind NOT IN ('claim', 'release') AND {SAID} ORDER BY card, seq",
            ))
            .map_err(sql_err)?;
        let rows = st
            .query_map(params![self.id, ids], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?.unwrap_or_default(), r.get::<_, Option<String>>(3)?))
            })
            .map_err(sql_err)?;
        let mut pulses: HashMap<String, derive::Pulse> = HashMap::new();
        let time = |s: &str| parse_ts(s).unwrap_or(0.0);
        let mut noted: HashMap<String, String> = HashMap::new();
        for (card, kind, ts, auto) in rows.flatten() {
            if kind == "note" && auto.is_none() && noted.get(&card).is_none_or(|last| time(last) <= time(&ts)) {
                noted.insert(card.clone(), ts.clone());
            }
            pulses.entry(card).or_default().add(&kind, auto.as_deref(), &ts);
        }
        let now = now_ts();
        for v in views {
            let id = v.get("id").and_then(Value::as_str).unwrap_or_default().to_string();
            if let Some(ts) = noted.get(&id).filter(|ts| time(ts) > v.get("updated").and_then(Value::as_str).map_or(0.0, time)) {
                v.insert("updated".into(), json!(ts));
            }
            let stale = pulses.get(&id).filter(|_| open(&&*v) && !to_test(v)).and_then(|p| p.stale(now));
            if let Some(s) = stale {
                v.insert("stale".into(), s);
            }
        }
        Ok(())
    }

    /// Returns the view of one card (see `build_view`), with `stale` when it is behind (see `mark_stale`) and `time` when time was spent on it (see `mark_time`).
    pub fn view(&self, conn: &Connection, cid: &str) -> Result<Map<String, Value>> {
        let (card, md, etag) = self.read_card(conn, cid)?;
        let p = self.projections(conn)?;
        let mut v = [self.build_view(card, &md, etag, &p)];
        self.mark_stale(conn, &mut v)?;
        self.mark_candidates(conn, &mut v)?;
        self.mark_time(conn, &mut v)?;
        let [v] = v;
        Ok(v)
    }

    /// Returns whether card `cid` would sit in Done if nothing pinned it to a column: its checklist, subtasks and progress are at 100 and it is not blocked or waiting.
    pub(super) fn complete(&self, conn: &Connection, cid: &str) -> Result<bool> {
        let (mut card, md, etag) = self.read_card(conn, cid)?;
        card.remove("status");
        Ok(state_of(&self.build_view(card, &md, etag, &self.projections(conn)?)) == Some("done"))
    }

    /// Returns the derived state card `cid` would have if its text were `md`.
    pub(super) fn state_with(&self, conn: &Connection, cid: &str, md: &str) -> Result<Option<String>> {
        let (card, _, etag) = self.read_card(conn, cid)?;
        Ok(state_of(&self.build_view(card, md, etag, &self.projections(conn)?)).map(str::to_string))
    }

    /// Returns the views of every card that is not archived (see `build_view`) in display order, reading each card row once, the projections once, and each card text from the cache when its file has not changed (see `file_stamp`).
    pub fn cards(&self, conn: &Connection) -> Result<Vec<Map<String, Value>>> {
        self.cards_with(conn, true)
    }

    /// Returns the card views like `cards`, with an empty etag and no `time` when `with_etag` is false (for text output, which never shows them).
    pub fn cards_with(&self, conn: &Connection, with_etag: bool) -> Result<Vec<Map<String, Value>>> {
        Ok(self.all_cards(conn, with_etag)?.into_iter().filter(|c| c.get("archived").is_none()).collect())
    }

    /// Returns the views of every card of the board, archived ones included, like `cards_with`, with `stale` on those that are behind (see `mark_stale`) and `time` on those with time spent (see `mark_time`).
    pub fn all_cards(&self, conn: &Connection, with_etag: bool) -> Result<Vec<Map<String, Value>>> {
        Ok(self.cards_and_texts(conn, with_etag)?.0)
    }

    /// Returns what `all_cards` returns and, in the same order, the text of each card.
    pub fn cards_and_texts(&self, conn: &Connection, with_etag: bool) -> Result<(Vec<Map<String, Value>>, Vec<String>)> {
        self.views(conn, with_etag, None)
    }

    /// Returns what `cards_and_texts` returns, of the cards whose ids are in `only`, the text of a JSON list, when given.
    pub(super) fn views(&self, conn: &Connection, with_etag: bool, only: Option<&str>) -> Result<(Vec<Map<String, Value>>, Vec<String>)> {
        let p = self.projections(conn)?;
        let mut st = conn.prepare_cached("SELECT id, json FROM cards WHERE board = ?1 AND (?2 IS NULL OR id IN (SELECT value FROM json_each(?2)))").map_err(sql_err)?;
        let rows: Vec<(String, String)> =
            st.query_map(params![self.id, only], |r| Ok((r.get(0)?, r.get(1)?))).map_err(sql_err)?.filter_map(|r| r.ok()).collect();
        let mut by_id: HashMap<String, String> = rows.into_iter().collect();
        let mut ids: Vec<String> = by_id.keys().cloned().collect();
        sort_ids(&mut ids);
        let mut cache: HashMap<String, (i64, i64, Vec<u8>)> = HashMap::new();
        if let Ok(mut st) = conn.prepare_cached("SELECT card, mtime_ns, size, text FROM md_cache WHERE board = ?1 AND (?2 IS NULL OR card IN (SELECT value FROM json_each(?2)))") {
            if let Ok(rows) = st.query_map(params![self.id, only], |r| Ok((r.get::<_, String>(0)?, (r.get(1)?, r.get(2)?, r.get(3)?)))) {
                cache.extend(rows.flatten());
            }
        }
        let (mut out, mut texts) = (Vec::with_capacity(ids.len()), Vec::with_capacity(ids.len()));
        for id in ids {
            let json = by_id.remove(&id).unwrap_or_default();
            let path = self.md_path(&id);
            let md = match (crate::store::board::file_stamp(&path), cache.remove(&id)) {
                (Some((m, s)), Some((cm, cs, text))) if m == cm && s == cs => text,
                (None, _) if !path.exists() => Vec::new(),
                _ => std::fs::read(&path).unwrap_or_default(),
            };
            let etag = if with_etag { etag_of(json.as_bytes(), &md) } else { String::new() };
            let card = match serde_json::from_str::<Value>(&json) {
                Ok(Value::Object(o)) => o,
                _ => Map::new(),
            };
            let md = decode(&md);
            out.push(self.build_view(card, &md, etag, &p));
            texts.push(md);
        }
        self.mark_stale(conn, &mut out)?;
        self.mark_candidates(conn, &mut out)?;
        if with_etag {
            self.mark_time(conn, &mut out)?;
        }
        Ok((out, texts))
    }

    /// Returns a card view (with `stale` when it is behind, see `mark_stale`) plus `subtasks` (only when it has some: its whole subtask tree depth first, as {id, title, column, progress, depth} with depth 0 for its own subtasks), `advance` (only when its column has a next one, as {to, when}), `md`, `written_by` (only when another person wrote some of its fields last: {field: name}), `events` (the last `events` of them; 0 means all, a negative n drops the first |n|; each with `back` when an agent session wrote it, see `with_back`), `messages` (each, and each of its answers, with `mine` when the person of this data root may correct it, see `may_reword`), `unproven` (only when it has some: see `doubts`) with `unproven_by` (who said each, in the same order, see `doubter`), `files`, `unsaid` (only when some message was deleted: the deleted messages, see `said_of`), `detached` (only when some detached file can still come back: those records, see `filed_of` and `kept`), `worked` (the whole seconds agents spent on it, see `worked_of`) and `times` (only when it has some: its time lines, see `worktime::lines`).
    pub fn detail(&self, conn: &Connection, cid: &str, events: i64) -> Result<Map<String, Value>> {
        let (card, md, etag) = self.read_card(conn, cid)?;
        let p = self.projections(conn)?;
        let mut subtasks = Vec::new();
        flatten(&p.children, cid, 0, &mut Vec::new(), &mut subtasks);
        let mut v = [self.build_view(card, &md, etag, &p)];
        self.mark_stale(conn, &mut v)?;
        self.mark_candidates(conn, &mut v)?;
        self.mark_time(conn, &mut v)?;
        let [mut v] = v;
        if !subtasks.is_empty() {
            v.insert("subtasks".into(), Value::Array(subtasks));
        }
        let col = v.get("column").and_then(Value::as_str).unwrap_or("");
        if let Some(l) = p.lanes.iter().find(|l| l.key == col && l.next.is_some()) {
            v.insert("advance".into(), json!({"to": l.next, "when": l.when}));
        }
        let evs = self.events(conn, cid)?;
        let shown: Vec<Value> = tail_of(&evs, events).iter().cloned().map(|e| Value::Object(with_back(e))).collect();
        v.insert("md".into(), json!(md));
        let by = crate::store::hands::Hands::of(&evs, &v, crate::store::owner::me(conn).as_deref()).map(|h| h.told(&v)).unwrap_or_default();
        if !by.is_empty() {
            v.insert("written_by".into(), Value::Object(by));
        }
        v.insert("events".into(), Value::Array(shown));
        let (mut said, unsaid) = said_of(&evs);
        let mut me: Map<String, Value> = Map::from_iter([("by".to_string(), json!("human"))]);
        me.extend(crate::store::owner::me(conn).map(|o| ("owner".to_string(), json!(o))));
        for m in &mut said {
            for r in m.get_mut("replies").and_then(Value::as_array_mut).into_iter().flatten().filter_map(Value::as_object_mut).filter(|r| may_reword(&me, r)) {
                r.insert("mine".into(), json!(true));
            }
            if may_reword(&me, m) {
                m.insert("mine".into(), json!(true));
            }
        }
        let doubts = doubts(&evs);
        if !doubts.is_empty() {
            let who: Vec<String> = doubts.iter().map(|t| doubter(&evs, t)).collect();
            v.insert("unproven".into(), json!(doubts));
            v.insert("unproven_by".into(), json!(who));
        }
        let (files, detached) = filed_of(&evs);
        let detached: Vec<Map<String, Value>> = detached.into_iter().filter(|f| self.kept(cid, f)).collect();
        v.insert("messages".into(), Value::Array(said.into_iter().map(Value::Object).collect()));
        v.insert("files".into(), Value::Array(files.into_iter().map(Value::Object).collect()));
        if !unsaid.is_empty() {
            v.insert("unsaid".into(), Value::Array(unsaid.into_iter().map(Value::Object).collect()));
        }
        if !detached.is_empty() {
            v.insert("detached".into(), Value::Array(detached.into_iter().map(Value::Object).collect()));
        }
        let now = now_ts();
        v.insert("worked".into(), json!(worked_of(&evs, now).round() as i64));
        let times: Vec<Value> = lines(&evs, now).iter().map(Line::to_value).collect();
        if !times.is_empty() {
            v.insert("times".into(), Value::Array(times));
        }
        Ok(v)
    }

    /// Returns the board timeline: every event (without those `SAID` leaves out, nor the texts of a `text` event, see `diff::strip`) with `card`, `seq` (its index in the card's history) and, for an event an agent session wrote, `back` (see `with_back`) added, sorted newest first by (time, card id as text, seq), limited to the first `limit` (0 means all). SQLite sorts and cuts, so only the returned events are parsed.
    pub fn history(&self, conn: &Connection, limit: i64) -> Result<Vec<Map<String, Value>>> {
        let mut st = conn
            .prepare_cached(&format!(
                "SELECT card, line, n, actor FROM (SELECT card, line, ts, seq, actor, ROW_NUMBER() OVER (PARTITION BY card ORDER BY seq) - 1 AS n                  FROM events WHERE board = ?1 AND card <> '' AND {SAID}) ORDER BY COALESCE(julianday(ts), 0) DESC, card DESC, n DESC LIMIT ?2",
            ))
            .map_err(sql_err)?;
        let rows: Vec<(String, String, i64, Option<String>)> = st
            .query_map(params![self.id, if limit > 0 { limit } else { -1 }], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .map_err(sql_err)?
            .filter_map(|r| r.ok())
            .collect();
        let (me, veil) = (crate::store::owner::me(conn), Veil::read(conn));
        let all: Vec<Map<String, Value>> = rows
            .into_iter()
            .filter_map(|(card, line, n, actor)| {
                let mut ev = crate::store::owner::seen(crate::store::owner::vouched(serde_json::from_str(&line).ok()?, actor.as_deref(), me.as_deref()), me.as_deref());
                crate::store::diff::strip(&mut ev);
                veil.event(&mut ev);
                ev.insert("card".into(), json!(card));
                ev.insert("seq".into(), json!(n));
                Some(with_back(ev))
            })
            .collect();
        Ok(head_of(all, limit))
    }

    /// Returns the cards that are blocked or waiting, or sit in a column that stands for blocked.
    pub fn pending(&self, conn: &Connection) -> Result<Vec<Map<String, Value>>> {
        Ok(self
            .cards(conn)?
            .into_iter()
            .filter(|c| {
                crate::model::text::truthy(c.get("blocked"))
                    || crate::model::text::truthy(c.get("waiting"))
                    || state_of(c) == Some("blocked")
            })
            .collect())
    }

    /// Returns an opaque change token of the board: 12 hex digits of sha1 over its metadata, its newest event number and the name, modification time and size of every card text file, so any write (including a text edit made outside devboard) changes it.
    pub fn rev(&self, conn: &Connection) -> Result<String> {
        use sha1::{Digest, Sha1};
        let mut h = Sha1::new();
        h.update(serde_json::to_string(&self.meta).unwrap_or_default());
        let seq: Option<i64> = conn.query_row("SELECT max(seq) FROM events WHERE board = ?1", [&self.id], |r| r.get(0)).map_err(sql_err)?;
        h.update(format!("{seq:?};"));
        if let Ok(rd) = std::fs::read_dir(self.dir.join("cards")) {
            let mut names: Vec<_> = rd.flatten().filter(|e| !e.file_name().to_string_lossy().starts_with('.')).collect();
            names.sort_by_key(|e| e.file_name());
            for e in names {
                if let Ok(m) = e.metadata() {
                    let mtime = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_nanos()).unwrap_or(0);
                    h.update(format!("{}:{}:{};", e.file_name().to_string_lossy(), mtime, m.len()));
                }
            }
        }
        Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect::<String>()[..12].to_string())
    }
}

/// Returns what agents said they did not prove on a card, from its events `evs`, the oldest first and each text once: the texts a `note` event carries in `unproven`, without those a later one carries in `proves` (see `Board::log_step`).
pub fn doubts(evs: &[Map<String, Value>]) -> Vec<String> {
    let mut left: Vec<String> = Vec::new();
    for e in evs.iter().filter(|e| e.get("kind").and_then(Value::as_str) == Some("note")) {
        let texts = |k: &str| e.get(k).and_then(Value::as_array).into_iter().flatten().filter_map(|t| t.as_str().map(str::to_string)).collect::<Vec<_>>();
        let proved = texts("proves");
        left.retain(|t| !proved.contains(t));
        for t in texts("unproven") {
            if !left.contains(&t) {
                left.push(t);
            }
        }
    }
    left
}

/// Returns who said point `t` of `doubts` is not proven, as the newest note of `evs` that says so signs it (see `owner::signed`); empty when unsigned.
fn doubter(evs: &[Map<String, Value>], t: &str) -> String {
    let said = |e: &&Map<String, Value>| e.get("unproven").and_then(Value::as_array).is_some_and(|l| l.iter().any(|x| x == t));
    evs.iter().rev().find(said).map(|e| crate::store::owner::signed(e, "by")).unwrap_or_default()
}

/// Returns point `i` (0-based) of the `unproven` list of card detail `d` as it is printed: `<i+1>. <text>`, then who said it when known.
pub fn doubt_line(d: &Map<String, Value>, i: usize, t: &Value) -> String {
    let by = d.get("unproven_by").and_then(|l| l.get(i)).and_then(Value::as_str).filter(|b| !b.is_empty());
    format!("{}. {}{}", i + 1, crate::model::text::flat(t), by.map(|b| format!(" ({b})")).unwrap_or_default())
}

/// Returns the last `n` items (all items for n = 0; a negative n drops the first |n|).
pub fn tail_of<T: Clone>(items: &[T], n: i64) -> Vec<T> {
    let len = items.len() as i64;
    let start = if n == 0 { 0 } else if n > 0 { (len - n).max(0) } else { (-n).min(len) };
    items[start as usize..].to_vec()
}

/// Returns the first `limit` items (all items for limit = 0; a negative limit drops the last |limit|).
pub fn head_of<T>(mut items: Vec<T>, limit: i64) -> Vec<T> {
    let len = items.len() as i64;
    let end = if limit == 0 { len } else if limit > 0 { limit.min(len) } else { (len + limit).max(0) };
    items.truncate(end as usize);
    items
}

impl Board {
    /// Returns when card `cid` started as (time, true): the first event that set `started`, gave it a progress above 0, pinned it to a column standing for doing, final or done, or ticked a checklist item; else (the time of its first event, false), the moment it was created; None for a card with no events.
    pub fn started_at(&self, conn: &Connection, cid: &str) -> Result<Option<(String, bool)>> {
        let evs = self.events(conn, cid)?;
        let lanes = self.lanes();
        let working = |st: &str| lanes::find(&lanes, st).ok().and_then(|l| l.status.clone()).is_some_and(|s| matches!(s.as_str(), "doing" | "final" | "done"));
        let began = |e: &Map<String, Value>| {
            let new = |k: &str| e.get("changes").and_then(|c| c.get(k)).and_then(|p| p.get(1)).cloned().unwrap_or(Value::Null);
            new("started") == json!(true)
                || new("progress").as_i64().is_some_and(|p| p > 0)
                || new("status").as_str().is_some_and(working)
                || (e.get("kind").and_then(Value::as_str) == Some("check") && e.get("done") == Some(&json!(true)))
        };
        let ts = |e: &Map<String, Value>| e.get("ts").and_then(Value::as_str).unwrap_or_default().to_string();
        Ok(match evs.iter().find(|e| began(e)) {
            Some(e) => Some((ts(e), true)),
            None => evs.first().map(|e| (ts(e), false)),
        })
    }
}

/// Returns event `ev` with `back`, the way back to the agent session that wrote it (see `board::back_link`), added when it names a session.
pub fn with_back(mut ev: Map<String, Value>) -> Map<String, Value> {
    if let Some(b) = crate::store::board::back_link(&ev) {
        ev.insert("back".into(), json!(b));
    }
    ev
}

#[cfg(test)]
mod tests {
    use super::*;

    fn evs(list: &[Value]) -> Vec<Map<String, Value>> {
        list.iter().map(|e| e.as_object().unwrap().clone()).collect()
    }

    fn said(list: &[Value]) -> Vec<Value> {
        said_of(&evs(list)).0.into_iter().map(Value::Object).collect()
    }

    fn asked() -> Value {
        json!({"ts": "2026-01-01T10:00:00+00:00", "by": "human", "kind": "message", "n": 1, "note": "old", "owner": "ana", "to": "user"})
    }

    fn fix(ts: &str, text: &str) -> Value {
        json!({"ts": ts, "by": "human", "kind": "reword", "n": 1, "of": {"ts": "2026-01-01T10:00:00+00:00", "by": "human"}, "note": text, "owner": "ana"})
    }

    fn with(mut e: Value, keys: Value) -> Value {
        e.as_object_mut().unwrap().extend(keys.as_object().unwrap().clone());
        e
    }

    #[test]
    fn only_the_mark_of_the_cloud_says_a_text_did_not_come_from_the_window() {
        let answer = json!({"ts": "2026-01-01T11:00:00+00:00", "by": "human", "kind": "reply", "reply_to": 1, "note": "yes", "owner": "ana"});
        for (mark, shows) in [(json!(true), true), (json!(["offline"]), false)] {
            let mark = json!({"unproven": mark});
            let m = &said(&[with(asked(), mark.clone()), with(answer.clone(), mark)])[0];
            assert_eq!((m["unproven"] == true, m["replies"][0]["unproven"] == true, m["open"] == true), (shows, shows, false));
            assert_eq!(crate::store::owner::signed(m.as_object().unwrap(), "by"), if shows { "human (not from the app window)" } else { "human" });
        }
        let step = json!({"by": "human", "kind": "note", "unproven": ["offline"], "unsworn": true});
        assert_eq!(crate::store::owner::signed(step.as_object().unwrap(), "by"), "human (not from the app window)");
    }

    #[test]
    fn a_corrected_text_has_the_mark_of_its_last_correction() {
        let (mark, proof) = (json!({"unproven": true}), json!({"proof": "a signature"}));
        let late = "2026-01-01T13:00:00+00:00";
        let answer = with(asked(), json!({"ts": "2026-01-01T11:00:00+00:00", "kind": "reply", "reply_to": 1, "to": null}));
        let to_answer = |e: Value| with(e, json!({"reply_ts": "2026-01-01T11:00:00+00:00", "reply_by": "human"}));
        let (plain, outside, by_hand) = (fix(late, "c"), with(fix("2026-01-01T12:00:00+00:00", "b"), mark.clone()), with(fix(late, "c"), proof));
        for (first, fixes, shows) in [(json!({}), vec![outside.clone()], true), (json!({}), vec![outside.clone(), by_hand.clone()], false), (mark.clone(), vec![by_hand], false), (mark, vec![plain.clone()], true), (json!({}), vec![outside, plain], true)] {
            let list: Vec<Value> = [with(asked(), first.clone()), with(answer.clone(), first)].into_iter().chain(fixes.iter().cloned()).chain(fixes.iter().cloned().map(to_answer)).collect();
            let m = &said(&list)[0];
            assert_eq!([m, &m["replies"][0], &m["reply"]].map(|x| x["unproven"] == true), [shows; 3], "{list:?}");
        }
    }

    #[test]
    fn corrections_end_in_the_same_text_whatever_order_they_came_in() {
        let a = fix("2026-01-01T09:00:00-03:00", "first");
        let b = fix("2026-01-01T13:00:00+00:00", "b");
        let c = fix("2026-01-01T10:00:00-03:00", "c");
        for order in [[&a, &b, &c], [&a, &c, &b], [&b, &a, &c], [&b, &c, &a], [&c, &a, &b], [&c, &b, &a]] {
            let mut list = vec![asked()];
            list.extend(order.into_iter().cloned());
            list.push(c.clone());
            let m = said(&list).remove(0);
            assert_eq!((&m["text"], &m["edited"]["was"], &m["edited"]["first"]), (&json!("c"), &json!("b"), &json!("old")));
        }
    }

    #[test]
    fn a_question_corrected_after_an_answer_says_so_and_stays_as_open_as_it_was() {
        let reply = json!({"ts": "2026-01-01T11:00:00+00:00", "by": "human", "kind": "reply", "reply_to": 1, "note": "yes", "owner": "ana"});
        let m = said(&[asked(), reply.clone(), fix("2026-01-01T12:00:00+00:00", "new")]).remove(0);
        assert_eq!((&m["text"], &m["edited"]["after_reply"], &m["open"]), (&json!("new"), &json!(true), &json!(false)));
        assert!(!settles(&m, &m["replies"][0]));
        let m = said(&[asked(), fix("2026-01-01T10:30:00+00:00", "new"), reply]).remove(0);
        assert!(m["edited"]["after_reply"].is_null() && settles(&m, &m["replies"][0]));
    }

    #[test]
    fn only_the_hand_that_wrote_a_comment_corrects_it() {
        let ts = "2026-01-01T12:00:00+00:00";
        for keys in [json!({"owner": "bia"}), json!({"by": "claude"}), json!({"session": "s"}), json!({"via": "terminal"}), json!({"platform": "https://cerne.test"}), json!({"note": " "}), json!({"ts": "2026-01-01T09:00:00+00:00"})] {
            assert_eq!(said(&[asked(), with(fix(ts, "new"), keys.clone())])[0]["text"], "old", "{keys}");
        }
        let seen = with(asked(), json!({"by": "user:ana"}));
        assert_eq!(said(&[seen, fix(ts, "new")])[0]["text"], "new");
    }

    #[test]
    fn a_comment_from_cerne_changes_only_through_the_platform() {
        let ts = "2026-01-01T12:00:00+00:00";
        let m = with(asked(), json!({"eid": "cerne:1", "platform": "https://cerne.test"}));
        assert_eq!(said(&[m.clone(), fix(ts, "new")])[0]["text"], "old");
        let through = with(fix(ts, "new"), json!({"of_eid": "cerne:1", "platform": "https://cerne.test", "by": "user:caio"}));
        assert_eq!(said(&[m.clone(), through.clone()])[0]["text"], "new");
        assert_eq!(said(&[m, with(through.clone(), json!({"platform": "https://other.test"}))])[0]["text"], "old");
        assert_eq!(said(&[with(asked(), json!({"eid": "cerne:1"})), through])[0]["text"], "old");
    }

    #[test]
    fn a_correction_that_does_not_count_says_why() {
        let ts = "2026-01-01T12:00:00+00:00";
        let kept = with(asked(), json!({"eid": "cerne:1", "platform": "https://cerne.test"}));
        let sent = with(fix(ts, "new"), json!({"of_eid": "cerne:1", "platform": "https://cerne.test"}));
        let why = |of: Value, ev: Value| {
            let (live, gone) = said_of(&evs(&[of, ev.clone()]));
            refusal(ev.as_object().unwrap(), &live, &gone)
        };
        assert_eq!(why(kept.clone(), sent.clone()), None);
        assert_eq!(why(kept.clone(), with(sent.clone(), json!({"note": " "}))), Some("empty"));
        assert_eq!(why(kept.clone(), with(sent.clone(), json!({"of_eid": "cerne:2"}))), Some("not_found"));
        assert_eq!(why(kept.clone(), with(sent.clone(), json!({"platform": "https://other.test"}))), Some("other_platform"));
        assert_eq!(why(kept, with(sent.clone(), json!({"ts": "2026-01-01T09:00:00+00:00"}))), Some("time"));
        assert_eq!(why(with(asked(), json!({"eid": "cerne:1"})), sent), Some("no_platform"));
        assert_eq!(why(asked(), with(fix(ts, "new"), json!({"by": "claude"}))), Some("not_author"));
    }

    #[test]
    fn an_answer_is_corrected_wherever_it_shows_and_a_no_never_becomes_a_yes() {
        let at = "2026-01-01T11:00:00+00:00";
        let reply = json!({"ts": at, "by": "human", "kind": "reply", "reply_to": 1, "note": "no", "owner": "ana"});
        let m = said(&[asked(), reply, with(fix("2026-01-01T12:00:00+00:00", "yes"), json!({"reply_ts": at, "reply_by": "human"}))]).remove(0);
        assert_eq!((&m["text"], &m["replies"][0]["text"], &m["reply"]["text"]), (&json!("old"), &json!("yes"), &json!("yes")));
        assert!(m["edited"].is_null() && crate::store::talk::refused(&m["replies"][0]));
    }

    #[test]
    fn a_deleted_comment_comes_back_corrected() {
        let gone = |kind: &str, ts: &str| json!({"ts": ts, "by": "human", "kind": kind, "n": 1, "owner": "ana"});
        let list = [asked(), gone("unsay", "2026-01-01T11:00:00+00:00"), fix("2026-01-01T12:00:00+00:00", "new"), gone("resay", "2026-01-01T13:00:00+00:00")];
        assert_eq!(said_of(&evs(&list[..3])).1[0]["text"], "new");
        assert_eq!(said(&list)[0]["text"], "new");
    }
}
