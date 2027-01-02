use crate::cli::args::{numbers, Common};
use crate::cli::commands::{agent_name, board_of, brief_levels, require_checklist, require_open, shown, some, step_told, Ctx};
use crate::cli::fmt::{either, line, out, plain, portuguese};
use crate::cli::{crew, handoff};
use crate::cli::context::clip;
use crate::cli::hook::{cli_invocation, load_seen, seen_file};
use crate::cli::navigate::arg;
use crate::cli::screen::{Sheet, OPENING};
use crate::cli::notice::{caller, held, how_to_watch, lock, once, save, Who};
use crate::model::derive::checklist;
use crate::error::{BoardError, Result};
use crate::model::ids::{check_agent, is_id};
use crate::query::fold;
use crate::store::board::{etag_of, Board};
use crate::store::db::{sql_err, Db};
use crate::store::flow::Step;
use crate::store::read::state_of;
use serde_json::{Map, Value};

/// Returns (board, card, agent) of the one card the caller holds, on the board of `--board` when given (see `notice::caller`). In a session where DEVBOARD_AGENT names an agent, only the cards that agent claimed count, so a subagent never ends the work of another one; fails with `you hold no card; name one: devboard finish <card>` when it holds none, and with the list of them when it holds several.
fn only_held(db: &Db, board: Option<&str>, as_: Option<&str>) -> Result<(Board, String, String)> {
    let mut mine = held(db, &caller(as_)?)?;
    mine.retain(|h| h.active);
    mine.retain(|h| board.is_none_or(|b| b == h.board));
    if let Some(me) = std::env::var("DEVBOARD_AGENT").ok().filter(|a| !a.is_empty() && as_.is_none()) {
        mine.retain(|h| h.agent == me);
    }
    match mine.as_slice() {
        [h] => Ok((Board::open(&db.conn, &db.home, &h.board)?, h.card.clone(), h.agent.clone())),
        [] => Err(BoardError::Usage("you hold no card; name one: devboard finish <card>".into())),
        many => Err(BoardError::Usage(format!(
            "you hold {} cards; name one: {}",
            many.len(),
            many.iter().map(|h| format!("devboard finish {} --board {}", h.card, h.board)).collect::<Vec<_>>().join(" · ")
        ))),
    }
}

/// Returns the lines about the next card of board `b` that `agent` can start, only among the subcards of card `under` when given and leaving out card `but`: its id and title with the command that takes it, else the first free item of a card other agents divided, else, without `under`, the started card nobody holds that changed last (see `hook::left_cards`), or that none is ready, and how many cards wait for a checklist when none is, or for the person's yes, with up to three that wait because of what another person did. Without `under`, a whole card comes with what is next on it (see `screen::upcoming`), and the cards of the board that only wait for finished cards come last, each with the command that releases it (see `settled`).
fn next_lines(ctx: &Ctx, b: &Board, db: &Db, agent: Option<&str>, but: Option<&str>, under: Option<&str>) -> Result<String> {
    let ready = b.ready(&db.conn, agent, &ctx.cwd)?;
    let id = |c: &Map<String, Value>| c.get("id").map(plain).unwrap_or_default();
    let other = |c: &Map<String, Value>| Some(id(c).as_str()) != but && under.is_none_or(|p| c.get("parent").and_then(Value::as_str) == Some(p));
    let title = |c: &Map<String, Value>| c.get("title").map(plain).unwrap_or_default();
    let picked = ready.first(&other);
    let started = if picked.is_none() && under.is_none() { crate::cli::hook::left_cards(&b.cards_with(&db.conn, false)?, &ctx.cwd).into_iter().find(|c| other(c)).cloned() } else { None };
    let (picked, started) = (picked.map(|(c, i)| (b.signed_view(&db.conn, c), i)), started.map(|c| b.signed_view(&db.conn, &c)));
    let ahead = |c: &Map<String, Value>| {
        let line = if under.is_none() { crate::cli::screen::upcoming(db, b, &id(c)) } else { String::new() };
        if line.is_empty() { line } else { format!("  {line}") }
    };
    let yes = |c: &Map<String, Value>| needs_yes(b, db, &id(c));
    let told = match (picked, started) {
        (Some((c, None)), _) => {
            let take = if under.is_some() { format!("claim {}", arg(&id(&c))) } else { "next --claim".into() };
            format!("next ready card: {} · {}\n{}{}  start: {} {take} --board {}\n", id(&c), title(&c), ahead(&c), yes(&c)?, cli_invocation(), b.id)
        }
        (Some((c, Some((n, text)))), _) => {
            let text = crate::store::hands::item(b.hands(&db.conn, &id(&c))?.as_ref(), text, text);
            format!("next free item: {} · {} · {n}. {text}\n{}  start: {} claim {} --item {n} --board {}\n", id(&c), title(&c), yes(&c)?, cli_invocation(), id(&c), b.id)
        }
        (None, Some(c)) => format!("started, and nobody is on it: {} · {}\n{}  go on with it: {} claim {} --board {}\n", id(&c), title(&c), ahead(&c), cli_invocation(), arg(&id(&c)), arg(&b.id)),
        (None, None) if under.is_some() => String::new(),
        (None, None) if !ready.candidates.is_empty() => {
            let why: String = ready.candidates.iter().filter(|c| c.contains_key("waits")).take(3).map(|c| b.signed_view(&db.conn, c)).map(|c| format!("  {} · {}: {}\n", id(&c), clip(&title(&c), 60), c.get("waits").map(plain).unwrap_or_default())).collect();
            let bare = if ready.unplanned > 0 { format!("  {} more need no yes but have no checklist: devboard set <card> --item \"...\"\n", ready.unplanned) } else { String::new() };
            format!("no card is ready: {} are candidates and wait for the person's yes; they give it with the Approve button of each card; to ask them there: approve <card> --quote \"<what they typed, word for word>\" --covers \"...\"\n{why}{bare}", ready.candidates.len())
        }
        (None, None) if ready.unplanned > 0 => format!("no card is ready: {} in To do need a checklist first (devboard set <card> --item \"...\")\n", ready.unplanned),
        (None, None) => "no card is ready\n".into(),
    };
    Ok(told + &if under.is_none() { settled(db, b)? } else { String::new() })
}

/// Returns the line that says card `cid` of `b` needs the person's yes before an agent works on it (see `Board::lacks_yes`), empty when it does not.
fn needs_yes(b: &Board, db: &Db, cid: &str) -> Result<String> {
    let needs = b.lacks_yes(&db.conn, &b.view(&db.conn, cid)?)?;
    Ok(if needs { format!("  before you start it needs the person's yes, with the Approve button of the card; to ask them there: {} approve {} --quote \"<their words>\" --covers \"...\" --board {}\n", cli_invocation(), arg(cid), arg(&b.id)) } else { String::new() })
}

/// Returns the cards that `text`, what a card of board `bid` waits for, names, as (board, card) that exist: each part between commas or semicolons that is a card id of `bid`, alone or after `#` or `card `, and each word written `<board>:<card>` or `<board>/<card>`.
fn named(db: &Db, bid: &str, text: &str) -> Result<Vec<(String, String)>> {
    let ok = |b: &str, c: &str| (is_id(b) && is_id(c)).then(|| (b.to_string(), c.to_string()));
    let mut out: Vec<(String, String)> = Vec::new();
    for part in text.split([',', ';']).map(str::trim) {
        let id = part.strip_prefix("card ").unwrap_or(part).trim().trim_start_matches('#');
        let far = part.split_whitespace().filter_map(|w| w.trim_matches(|c: char| !c.is_ascii_alphanumeric()).split_once([':', '/'])).filter_map(|(b, c)| ok(b, c));
        for x in ok(bid, id).into_iter().chain(far) {
            let there = db.only.as_ref().is_none_or(|o| o.contains(&x.0)) && db.conn.prepare_cached("SELECT 1 FROM cards WHERE board = ?1 AND id = ?2").and_then(|mut st| st.exists([&x.0, &x.1])).map_err(sql_err)?;
            if there && !out.contains(&x) {
                out.push(x);
            }
        }
    }
    Ok(out)
}

/// Returns the cards that wait for a card by its id (see `named`), as (board, card view, cards it names), ordered by board and card: those of board `on`, or of every board that is not archived; done and archived cards are left out.
fn waiting(db: &Db, on: Option<&str>) -> Result<Vec<(Board, Map<String, Value>, Vec<(String, String)>)>> {
    let mut st = db.conn.prepare_cached("SELECT board, id, json_extract(json, '$.waiting') FROM cards WHERE json_extract(json, '$.waiting') IS NOT NULL AND (?1 IS NULL OR board = ?1) ORDER BY board, id").map_err(sql_err)?;
    let rows: Vec<(String, String, String)> = st.query_map([on], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map_err(sql_err)?.flatten().collect();
    let away = if rows.is_empty() { Default::default() } else { crate::store::home::archived(Some(db))? };
    let mut out = Vec::new();
    for (bid, cid, text) in rows {
        if away.contains(&bid) || db.only.as_ref().is_some_and(|o| !o.contains(&bid)) {
            continue;
        }
        let cards = named(db, &bid, &text)?;
        if cards.is_empty() {
            continue;
        }
        let b = Board::open(&db.conn, &db.home, &bid)?;
        let v = b.view(&db.conn, &cid)?;
        if state_of(&v) != Some("done") && !v.contains_key("archived") {
            out.push((b, v, cards));
        }
    }
    Ok(out)
}

/// Returns the line about card `v` of `b`, which waits for `cards`: its id, title and what it waits for, with the command that releases it when every one of them is done, else the ones that are not.
fn release_line(db: &Db, b: &Board, v: &Map<String, Value>, cards: &[(String, String)]) -> Result<String> {
    let mut open = Vec::new();
    for (bid, cid) in cards {
        if state_of(&Board::open(&db.conn, &db.home, bid)?.view(&db.conn, cid)?) != Some("done") {
            open.push(format!("{bid}:{cid}"));
        }
    }
    let v = b.signed_view(&db.conn, v);
    let said = |k: &str| v.get(k).map(plain).unwrap_or_default();
    let then = if open.is_empty() { format!("release it: {} set {} --unwait --board {}", cli_invocation(), arg(&said("id")), arg(&b.id)) } else { format!("it still waits for {}", open.join(", ")) };
    Ok(format!("  {}:{} · {} (waiting: {}); {then}\n", b.id, said("id"), clip(&said("title"), 60), clip(&said("waiting"), 80)))
}

/// Returns, when card `cid` of `tb` is done, one line for each card of any board that waits for it (see `waiting` and `release_line`) under a heading; empty when none does. It never releases a card: who planned the wait may have meant more than the end of the other card.
pub fn freed(db: &Db, tb: &Board, cid: &str) -> Result<String> {
    if state_of(&tb.view(&db.conn, cid)?) != Some("done") {
        return Ok(String::new());
    }
    let me = (tb.id.clone(), cid.to_string());
    let lines = waiting(db, None)?.iter().filter(|(_, _, cards)| cards.contains(&me)).map(|(b, v, cards)| release_line(db, b, v, cards)).collect::<Result<String>>()?;
    Ok(if lines.is_empty() { lines } else { format!("cards that waited for {}:{cid}, which is done:\n{lines}", tb.id) })
}

/// Returns the lines of the cards of `b` that still wait although every card they name is done, under a heading; empty when there is none.
fn settled(db: &Db, b: &Board) -> Result<String> {
    let mut lines = String::new();
    for (b, v, cards) in waiting(db, Some(&b.id))? {
        let line = release_line(db, &b, &v, &cards)?;
        lines.push_str(if line.contains("; release it: ") { &line } else { "" });
    }
    Ok(if lines.is_empty() { lines } else { format!("still marked as waiting for cards that are done:\n{lines}") })
}

/// Returns the column a card view `v` is in and why, as `<column> (<why>)`: its block or what it waits for, every item ticked (in Final, with the proof as missing unless `proven`), how many of its items or subcards are open, or that it was moved there when none of these puts it there.
fn placed(v: &Map<String, Value>, proven: bool) -> String {
    let count = |k: &str| v.get(k).and_then(Value::as_array).and_then(|c| Some((c.first()?.as_i64()?, c.get(1)?.as_i64()?)));
    let items = count("checklist");
    let full = items.is_some_and(|(all, done)| all == done);
    let said = |k: &str| v.get(k).filter(|x| crate::model::text::truthy(Some(x))).map(plain);
    let pinned = said("status").is_some();
    let why = match state_of(v) {
        Some("blocked") => said("blocked").map(|b| format!("blocked: {b}")).or(said("waiting").map(|w| format!("waiting: {w}"))).unwrap_or("it was moved there".into()),
        Some("done") if full => "every item is ticked".into(),
        Some("final") if full => (if proven { "every item is ticked; only the move to done is missing" } else { "every item is ticked; the proof is missing" }).into(),
        _ if pinned => "it was moved there".into(),
        _ => match (count("children"), items, v.get("progress").and_then(Value::as_i64)) {
            (Some((all, done)), _, _) => format!("{done} of {all} subcard(s) done"),
            (_, Some((all, done)), _) => format!("{} of {all} item(s) open", all - done),
            (_, _, Some(p)) => format!("{p}%"),
            _ => "no checklist".into(),
        },
    };
    format!("{} ({why})", v.get("column").map(plain).unwrap_or_default())
}

/// Returns the numbers `ns`, in order and joined by commas, with each run of three or more as a range: `1-4, 6`.
pub fn spans(ns: &[i64]) -> String {
    let mut ns = ns.to_vec();
    ns.sort_unstable();
    let runs = ns.chunk_by(|a, b| a + 1 == *b).flat_map(|r| match r {
        [a, .., b] if b - a > 1 => vec![format!("{a}-{b}")],
        r => r.iter().map(i64::to_string).collect(),
    });
    runs.collect::<Vec<_>>().join(", ")
}

/// Returns what `check` did to the items `ns` (1 for the first) of a card whose text went from `was` to `now`, as the parts of a one-line answer: the numbers of the items out of how many there are (`already` for those that had that state), then the next open item with its text cut to 60 characters, or that none is open; nothing of these on a card with no items.
pub fn ticked(was: &str, now: &str, ns: &[i64], done: bool) -> Vec<String> {
    let items = checklist(now);
    let before = checklist(was);
    let had = |n: &i64| usize::try_from(*n - 1).ok().and_then(|i| before.get(i)).is_some_and(|x| x.1 == done);
    let (same, new): (Vec<i64>, Vec<i64>) = ns.iter().copied().partition(had);
    let (state, pt) = if done { ("ticked", "marcado") } else { ("unticked", "desmarcado") };
    let mut parts: Vec<String> = [(new, "", ""), (same, "already ", "já ")].iter().filter(|l| !l.0.is_empty()).map(|(l, already, ja)| either(format!("{already}{state} {} of {}", spans(l), items.len()), format!("{ja}{pt} {} de {}", spans(l), items.len()))).collect();
    parts.extend(match items.iter().position(|i| !i.1) {
        None if items.is_empty() => None,
        None => Some(either("every item is ticked", "todos os itens estão marcados")),
        Some(i) => Some(format!("{} {}: {}", either("next item", "próximo item"), i + 1, clip(&items[i].2, 60))),
    });
    parts
}

/// Returns what card `cid` of `tb` still needs when every item of its checklist is ticked and it waits in Final: its whole text, to compare the work with, when it says more than its items (see `handoff::whole`), then what nobody proved yet (see `read::doubts`), then a line with the proof it lacks (`verify` when a reference of the card has none since its last change, else an attachment when nothing proves the card yet) and the move to Done. Returns nothing for any other card.
pub fn to_close(tb: &Board, db: &Db, cid: &str) -> Result<String> {
    let v = tb.view(&db.conn, cid)?;
    let full = v.get("checklist").and_then(Value::as_array).is_some_and(|c| c[0] == c[1]);
    if !full || state_of(&v) != Some("final") {
        return Ok(String::new());
    }
    let at = format!("--board {}", arg(&tb.id));
    let id = arg(cid);
    let proof = match (tb.unproven(&db.conn, cid)?.is_empty(), tb.proven(&db.conn, cid)?) {
        (false, _) => format!(": add the proof (devboard verify {id} --proof <file> {at}), then "),
        (true, false) => format!(": add the proof (devboard attach {id} <file> {at}), then "),
        (true, true) => "; ".into(),
    };
    let (_, md, _) = tb.read_card(&db.conn, cid)?;
    let whole = crate::cli::handoff::whole(&md, &v, &tb.render_template(v.get("title").and_then(Value::as_str).unwrap_or("")), tb.hands(&db.conn, cid)?.as_ref());
    let check = if whole.is_empty() { String::new() } else { format!("  every item is ticked; compare what you did with the card, whole:\n{whole}---\n") };
    let evs = tb.events(&db.conn, cid)?;
    let from = |t: &str| evs.iter().rfind(|e| e.get("unproven").and_then(Value::as_array).is_some_and(|l| l.iter().any(|x| x == t))).and_then(crate::store::owner::theirs);
    let doubts: Vec<String> = crate::store::read::doubts(&evs).into_iter().map(|t| crate::store::hands::credited(&t, from(&t).as_deref())).collect();
    let doubts = if doubts.is_empty() { String::new() } else { format!("  not proven yet: {}\n", doubts.iter().enumerate().map(|(i, t)| format!("{}. {t}", i + 1)).collect::<Vec<_>>().join("; ")) };
    let close = either(format!("card {cid} is in final, not done{proof}close it"), format!("o card {cid} está em final, ainda não feito{}feche com", proof.replace(": add the proof", ": junte a prova").replace("), then ", "), depois ")));
    Ok(format!("{check}{doubts}  {close}: devboard move {id} done {at}\n"))
}

/// Claims card `card` of board `b` for `agent` for 2h, as `claim` does, and returns (its board, its id there, whether `agent` was not on it before). Fails, writing nothing, when the card does not exist, is done or has no checklist.
fn take(b: &Board, db: &mut Db, card: &str, agent: &str) -> Result<(Board, String, bool)> {
    let (tb, tc, _) = crate::special::AnyBoard::Board(b.clone()).target(db, card)?;
    require_open(&tb, db, &tc, card)?;
    require_checklist(&tb, db, &tc, card, agent, None)?;
    let new = !crate::store::read::agents_on(&tb.view(&db.conn, &tc)?).contains(&agent);
    tb.claim(db, &tc, agent, "2h", None, None)?;
    Ok((tb, tc, new))
}

/// Returns the numbers of the items of card text `md` that `said` names: numbers and ranges (see `args::numbers`), or the text of an item, or a part only that item has, whatever its case and accents; words given apart are one text when an item has them so. An item whose whole text is the one said wins over those that only have it. Fails with the numbered candidates when several have it, and when none has.
pub fn items(said: &[String], md: &str) -> Result<Vec<i64>> {
    let list = checklist(md);
    let having = |text: &str| -> Vec<usize> {
        let text = fold(text.trim());
        let all: Vec<usize> = (0..list.len()).filter(|i| !text.is_empty() && fold(&list[*i].2).contains(&text)).collect();
        let same: Vec<usize> = all.iter().copied().filter(|i| fold(&list[*i].2) == text).collect();
        if same.len() == 1 { same } else { all }
    };
    if said.len() > 1 && said.iter().all(|s| numbers(&[s]).is_err()) {
        if let [i] = having(&said.join(" ")).as_slice() {
            return Ok(vec![*i as i64 + 1]);
        }
    }
    let mut out = Vec::new();
    for s in said {
        if let Ok(ns) = numbers(&[s]) {
            out.extend(ns);
            continue;
        }
        match having(s).as_slice() {
            [i] => out.push(*i as i64 + 1),
            [] => return Err(BoardError::Usage(format!("no checklist item has {:?}; name the items by number, such as 2 or 5-7, or by a text only one has", clip(s, 60)))),
            many => {
                let found = some(many.iter().map(|i| format!("{}. {}", i + 1, clip(&list[*i].2, 60))).collect());
                return Err(BoardError::Usage(format!("{} items have {:?}; give the number: {}", many.len(), clip(s, 60), found.join("; "))));
            }
        }
    }
    let mut met = std::collections::HashSet::new();
    out.retain(|n| met.insert(*n));
    Ok(out)
}

/// Returns the item numbers `--did` names on card text `md` (see `items`); when no item has the text, fails with what it takes and an example, since words about the work go in `--note`.
pub fn ticks(did: &[String], md: &str) -> Result<Vec<i64>> {
    items(did, md).map_err(|e| match e {
        BoardError::Usage(m) if m.starts_with("no checklist item") => BoardError::Usage(format!("--did takes the numbers of the items done, such as --did 1-4,6, or a text only one item has, not {:?}; what you did in words goes in --note \"...\"", clip(&did.join(" "), 60))),
        e => e,
    })
}

/// Returns the note of a card handed to the person to test: `note` and, after it, the step `next` that comes after the test, since the next step of the card is the test itself; None when both are blank.
fn after_test(note: Option<&str>, next: Option<&str>) -> Option<String> {
    let said = |t: Option<&str>| t.map(str::trim).filter(|t| !t.is_empty()).map(str::to_string);
    let next = said(next).map(|n| format!("next, after the test: {n}"));
    let all: Vec<String> = said(note).into_iter().chain(next).collect();
    (!all.is_empty()).then(|| all.join("; "))
}

/// Runs `finish`: ends the caller's work on `card`, or on the only card it holds, in one step (see `Board::finish`), then prints one line with the column the card is in and why (see `placed`), the release with the agents still on the card, what was ticked, the next step, or that `next` did not change it because other agents hold items (see `Board::finish`), and the items still open, and under it only what is to be done next: the free item to take there, what a card waiting in Final needs (see `to_close`) and the next ready card under the same parent, nothing when the card has no parent or no such card is ready. With nothing but the card it only releases it. The files among the proofs are attached once the work ended. A card that is done already and that `agent` does not hold any more, as after `move <card> done`, is no error: the answer says it is closed, the step and the note are logged, and `did` and `next` change nothing. With `then`, takes that card of the same board as well (see `take`) before anything else, so nothing changes when it cannot be taken, and drops it again when the work on `card` cannot end; its claim and checklist are printed in place of the next ready card. With `test`, the card goes to the person to test instead (see `Board::hand_over`), and the answer says so, with the items that wait for their ok and the message to send them.
#[allow(clippy::too_many_arguments)]
pub fn finish(ctx: &Ctx, c: &Common, card: Option<String>, did: &[String], next: Option<&str>, test: Option<&str>, (step, files): (Step, Vec<String>), note: Option<&str>, then: Option<&str>, as_: Option<&str>) -> Result<()> {
    let mut db = ctx.rw()?;
    let (tb, tc, agent) = match card {
        Some(card) => {
            let (tb, tc, _) = board_of(ctx, Some(&db), c)?.target(&db, &card)?;
            (tb, tc, agent_name(as_)?)
        }
        None => only_held(&db, c.board.as_deref(), as_)?,
    };
    let did = &ticks(did, &tb.read_card(&db.conn, &tc)?.1)?;
    if then == Some(tc.as_str()) {
        return Err(BoardError::Usage(format!("--then {tc} is the card you are finishing; name the next one")));
    }
    let closed = state_of(&tb.view(&db.conn, &tc)?) == Some("done") && !tb.holds(&db.conn, &tc, &agent)?;
    if closed && test.is_some() {
        return Err(BoardError::Usage(format!("card {tc} is done: there is nothing left to test")));
    }
    let taken = then.map(|t| take(&tb, &mut db, t, &agent)).transpose()?;
    let item = crew::item_of(&tb.view(&db.conn, &tc)?, &agent);
    if test.is_some_and(|t| t.trim().is_empty()) {
        return Err(BoardError::Usage("say what to test".into()));
    }
    let handed = test.and_then(|_| after_test(note, next));
    let ended = if closed {
        tb.log_step(&mut db, &tc, &agent, &step, None).and_then(|_| match note.filter(|n| !n.trim().is_empty()) {
            Some(n) => tb.note(&mut db, &tc, n, &agent, None),
            None => tb.view(&db.conn, &tc),
        })
    } else {
        tb.end(&mut db, &tc, &agent, did, test.or(next), test.is_some(), handed.as_deref().or(note), &step, None)
    };
    let view = match (ended, &taken) {
        (Err(e), Some((to, id, true))) => {
            to.release(&mut db, id, &agent, None, None)?;
            return Err(e);
        }
        (done, _) => done?,
    };
    if !files.is_empty() {
        tb.attach_all(&mut db, &tc, &files, false, &agent, None, &ctx.cwd)?;
    }
    let mut first = Vec::new();
    let mut s = String::new();
    let hands = tb.hands(&db.conn, &tc)?;
    let named = |text: &str, shown: &str| crate::store::hands::item(hands.as_ref(), text, shown);
    let still = tb.open_items(&db.conn, &tc)?;
    let proven = tb.proven(&db.conn, &tc)? && tb.unproven(&db.conn, &tc)?.is_empty();
    let at = placed(&view, proven);
    let told = if did.is_empty() || closed { String::new() } else { format!("ticked: {}", did.iter().map(i64::to_string).collect::<Vec<_>>().join(", ")) };
    if let Some(t) = test {
        first.extend([format!("card {tc} waits for the user to test it, in {}; released", plain(&view["column"])), told]);
        if !still.is_empty() {
            first.push(format!("closes after their ok, not counted as behind: {}", some(still.iter().map(|(n, text)| format!("{n}. {}", named(text, &clip(text, 60)))).collect()).join("; ")));
        }
        first.extend(next.map(str::trim).filter(|n| !n.is_empty()).map(|n| format!("after the test: {}", clip(n, 120))));
        let what = t.split_whitespace().collect::<Vec<_>>().join(" ");
        s.push_str(&if portuguese() { format!("Mensagem pronta para enviar: {}:{tc} está pronto. Teste: {what}\n", tb.id) } else { format!("Message ready to send: {}:{tc} is ready. Test: {what}\n", tb.id) });
    } else if closed {
        first.push(format!("card {tc} is already closed, in {at}: nothing to release"));
        first.extend(next.map(|_| "no next step on a closed card".to_string()));
    } else if state_of(&view) == Some("done") {
        first.extend([format!("card {tc} is in {at}; released"), told]);
    } else {
        let left = crew::others(&view, &agent);
        let kept = next.map(str::trim).is_some_and(|n| !n.is_empty() && view.get("next").and_then(Value::as_str) != Some(n));
        let next = view.get("next").filter(|n| !n.is_null() && left.is_none()).map(|n| format!("next step: {}", crate::store::hands::credited(&clip(&plain(n), 120), hands.as_ref().and_then(|h| h.field("next")))));
        first.push(match (item, left) {
            (Some(n), Some(who)) => format!("card {tc} is in {at}; released item {n}; still on the card: {who}"),
            (None, Some(who)) => format!("card {tc} is in {at}; released; still on the card: {who}"),
            (_, None) => format!("card {tc} is in {at}; released"),
        });
        first.push(told);
        first.extend(next);
        first.extend(kept.then(|| format!("next step NOT changed while others hold items; yours is in your release note, and set {} --next \"...\" changes it", arg(&tc))));
        if let Some((n, text)) = tb.open_place(&db.conn, &tc, Some(&agent))? {
            let text = named(&text, &text);
            s.push_str(&format!("next here: {n}. {text}\n  take it: {} claim {tc} --item {n} --board {}\n", cli_invocation(), tb.id));
        }
    }
    if !closed {
        s.push_str(&freed(&db, &tb, &tc)?);
    }
    if test.is_none() {
        if !still.is_empty() {
            first.push(format!("still open: {}", some(still.iter().map(|(n, text)| format!("{n}. {}{}", named(text, &clip(text, 60)), crew::owner(&view, *n))).collect()).join("; ")));
        }
        s.push_str(&to_close(&tb, &db, &tc)?);
    }
    match taken {
        None => {
            if let Some(p) = view.get("parent").and_then(Value::as_str).filter(|p| !p.is_empty()) {
                s.push_str(&next_lines(ctx, &tb, &db, Some(&agent), Some(&tc), Some(p))?);
            }
        }
        Some((to, id, _)) => {
            if state_of(&to.view(&db.conn, &id)?) == Some("todo") {
                to.set(&mut db, &id, Map::from_iter([("started".to_string(), Value::Bool(true))]), None, &agent, None, None)?;
            }
            let view = to.view(&db.conn, &id)?;
            s.push_str(&format!("\nnow on {id}:\n{}", claimed(ctx, &to, &db, &id, view, false, &agent)?));
        }
    }
    first.extend(step_told(&step, &tb, &db, &tc)?);
    first.retain(|p| !p.is_empty());
    out(&format!("saved · {}\n{s}", first.join(" · ")));
    Ok(())
}

/// Runs `next`: prints the first card of the board the caller can start (see `Board::ready`) with the command that takes it. With `claim`, takes it instead (see `Board::claim_next`) and prints what `claim` prints: the card line, the briefs, the checklist and how to hear about comments; when none is ready it says so and claims nothing.
pub fn next(ctx: &Ctx, c: &Common, claim: bool, as_: Option<&str>) -> Result<()> {
    if !claim {
        let db = ctx.ro()?.expect("ro always opens");
        let b = board_of(ctx, Some(&db), c)?;
        let agent = agent_name(as_).ok();
        out(&next_lines(ctx, b.writable()?, &db, agent.as_deref(), None, None)?);
        return Ok(());
    }
    let agent = check_agent(&agent_name(as_)?)?;
    let mut db = ctx.rw()?;
    let b = board_of(ctx, Some(&db), c)?;
    let tb = b.writable()?;
    let Some(view) = tb.claim_next(&mut db, &agent, &ctx.cwd, "2h", None)? else {
        out(&next_lines(ctx, tb, &db, Some(&agent), None, None)?);
        return Ok(());
    };
    let id = view.get("id").map(plain).unwrap_or_default();
    out(&claimed(ctx, tb, &db, &id, view, false, &agent)?);
    Ok(())
}

/// Returns the briefs a claim of card `cid` by `agent` shows (see `brief_levels`). In an agent session, a brief of the board or of a parent that this agent was already shown there, with the same text, gives way to one line with the levels left out and the command that reads them; the brief of the card itself always comes whole. What is shown is kept in the seen-file of the session as `brief:<agent>:<board>:<level>:<etag of the line>`, which a session that starts again or is compacted forgets.
fn briefs(ctx: &Ctx, tb: &Board, db: &Db, cid: &str, agent: &str) -> Result<String> {
    let levels = brief_levels(tb, db, cid)?;
    let session = caller(None).ok().and_then(|w| if let Who::Session(s) = w { Some(s) } else { None });
    let Some(mark) = session.and_then(|s| seen_file(&ctx.home, &s)).filter(|_| !levels.is_empty()) else {
        return Ok(levels.into_iter().map(|l| l.1).collect());
    };
    let _lock = lock(&mark);
    let mut seen = load_seen(&mark);
    let (mut s, mut known) = (String::new(), Vec::new());
    for (level, line) in levels {
        let key = format!("brief:{agent}:{}:{level}:{}", tb.id, etag_of(line.as_bytes(), b""));
        if level != format!("#{cid}") && seen.contains(&key) {
            known.push(level);
        } else {
            s.push_str(&line);
            seen.push(key);
        }
    }
    let _ = save(&mark, seen);
    if !known.is_empty() {
        s = format!("briefs you already read in this session: {} · again: {} brief {} --board {}\n{s}", known.join(", "), cli_invocation(), arg(cid), arg(&tb.id));
    }
    Ok(s)
}

/// Returns what a claim of `agent` prints: the item it took, when it took one, the card line, that it still needs the person's yes, when it does (see `needs_yes`), the briefs to work from (see `briefs`), where a report goes (see `handoff::place`), what else to record, once for each session (see `handoff::duties`), the card itself, whole or as the short screen with the index of its sections, by its size (see `Sheet::opening` and `screen::OPENING`), and, for an agent session no watch serves, how to start one (see `how_to_watch`).
pub fn claimed(ctx: &Ctx, tb: &Board, db: &Db, cid: &str, view: Map<String, Value>, linked: bool, agent: &str) -> Result<String> {
    let detail = tb.detail(&db.conn, cid, 0)?;
    let sheet = Sheet::new(db, tb, cid, &detail);
    let first = crew::confirmed(&view, agent);
    let mut card = shown(tb, linked, view);
    if !sheet.fits(OPENING) {
        card.remove("next");
    }
    let first_words = handoff::undecided(detail.get("md").and_then(Value::as_str).unwrap_or(""), &tb.render_template(detail.get("title").and_then(Value::as_str).unwrap_or("")));
    let duties = if once(&ctx.home, "add:duties") == Some(false) { String::new() } else { handoff::duties(&format!("{}:{cid}", tb.id)) + "\n" };
    let head = format!("{first}{}\n{}{}{}\n{}", line(&tb.signed_view(&db.conn, &card)), needs_yes(tb, db, cid)?, briefs(ctx, tb, db, cid, agent)?, handoff::place(tb, cid, ctx.only.is_none(), first_words), duties);
    once(&ctx.home, &format!("add:here:{}:{cid}", tb.id));
    let watch = how_to_watch(&ctx.home);
    Ok(format!("{head}{}{watch}", sheet.opening(OPENING, head.chars().count() + watch.chars().count(), false)))
}

#[cfg(test)]
mod tests {
    use super::{after_test, items, spans, ticked, ticks};

    #[test]
    fn an_item_is_named_by_its_number_or_by_a_text_only_it_has() {
        let md = "- [ ] abre no Excel\n- [x] exporta, com acentuação\n- [ ] abre\n- [ ] exporta em PDF\n";
        let of = |l: &[&str]| items(&l.iter().map(|s| s.to_string()).collect::<Vec<_>>(), md).map_err(|e| e.message());
        assert_eq!(of(&["1", "3-4"]).unwrap(), [1, 3, 4]);
        assert_eq!(of(&["exporta, com ACENTUACAO"]).unwrap(), [2]);
        assert_eq!((of(&["Abre"]).unwrap(), of(&["em", "pdf"]).unwrap(), of(&["2", "em pdf", "2"]).unwrap()), (vec![3], vec![4], vec![2, 4]));
        assert_eq!(of(&["exporta"]).unwrap_err(), "2 items have \"exporta\"; give the number: 2. exporta, com acentuação; 4. exporta em PDF");
        assert!(of(&["18 steps"]).unwrap_err().starts_with("no checklist item has \"18 steps\""));
        assert!(ticks(&["18 steps".to_string()], md).unwrap_err().message().contains("--did 1-4,6"));
    }

    #[test]
    fn a_tick_answers_with_numbers_and_the_next_item() {
        let (was, now) = ("- [x] a\n- [ ] b\n- [ ] c\n- [ ] d\n- [ ] e\n", "- [x] a\n- [x] b\n- [x] c\n- [x] d\n- [ ] e\n");
        assert_eq!(ticked(was, now, &[4, 1, 2, 3], true), ["ticked 2-4 of 5", "already ticked 1 of 5", "next item 5: e"]);
        assert_eq!(ticked(now, &now.replace("[ ]", "[x]"), &[5], true), ["ticked 5 of 5", "every item is ticked"]);
        assert_eq!((spans(&[6, 1, 2]), ticked("", "", &[], true).len()), ("1, 2, 6".to_string(), 0));
    }

    #[test]
    fn a_test_keeps_the_step_that_comes_after_it() {
        assert_eq!(after_test(Some("careful"), Some(" ship it ")).as_deref(), Some("careful; next, after the test: ship it"));
        assert_eq!((after_test(None, Some("ship it")).as_deref(), after_test(Some("a"), None).as_deref(), after_test(None, Some(" "))), (Some("next, after the test: ship it"), Some("a"), None));
    }
}
