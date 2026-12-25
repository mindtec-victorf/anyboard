use crate::cli::args::{numbers, Common};
use crate::cli::commands::{agent_name, board_of, brief_levels, require_checklist, require_open, shown, some, step_told, Ctx};
use crate::cli::fmt::{line, out, plain};
use crate::cli::{crew, handoff};
use crate::cli::context::clip;
use crate::cli::hook::{cli_invocation, load_seen, seen_file};
use crate::cli::navigate::arg;
use crate::cli::screen::{Sheet, OPENING};
use crate::cli::notice::{caller, held, how_to_watch, lock, once, save, Who};
use crate::model::derive::checklist;
use crate::error::{BoardError, Result};
use crate::model::ids::check_agent;
use crate::store::board::{etag_of, Board};
use crate::store::db::Db;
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

/// Returns the lines about the next card of board `b` that `agent` can start, only among the subcards of card `under` when given and leaving out card `but`: its id and title with the command that takes it, else the first free item of a card other agents divided, or that none is ready, and how many cards wait for a checklist when none is.
fn next_lines(ctx: &Ctx, b: &Board, db: &Db, agent: Option<&str>, but: Option<&str>, under: Option<&str>) -> Result<String> {
    let ready = b.ready(&db.conn, agent, &ctx.cwd)?;
    let id = |c: &Map<String, Value>| c.get("id").map(plain).unwrap_or_default();
    let other = |c: &Map<String, Value>| Some(id(c).as_str()) != but && under.is_none_or(|p| c.get("parent").and_then(Value::as_str) == Some(p));
    let title = |c: &Map<String, Value>| c.get("title").map(plain).unwrap_or_default();
    Ok(match (ready.cards.iter().find(|c| other(c)), ready.items.iter().find(|(c, _, _)| other(c))) {
        (Some(c), _) => {
            let take = if under.is_some() { format!("claim {}", arg(&id(c))) } else { "next --claim".into() };
            format!("next ready card: {} · {}\n  start: {} {take} --board {}\n", id(c), title(c), cli_invocation(), b.id)
        }
        (None, Some((c, n, text))) => format!("next free item: {} · {} · {n}. {text}\n  start: {} claim {} --item {n} --board {}\n", id(c), title(c), cli_invocation(), id(c), b.id),
        (None, None) if under.is_some() => String::new(),
        (None, None) if ready.unplanned > 0 => format!("no card is ready: {} in To do need a checklist first (devboard set <card> --item \"...\")\n", ready.unplanned),
        (None, None) => "no card is ready\n".into(),
    })
}

/// Returns the column a card view `v` is in and why, as `<column> (<why>)`: its block or what it waits for, every item ticked (in Final, with what is still missing), how many of its items or subcards are open, or that it was moved there when none of these puts it there.
fn placed(v: &Map<String, Value>) -> String {
    let count = |k: &str| v.get(k).and_then(Value::as_array).and_then(|c| Some((c.first()?.as_i64()?, c.get(1)?.as_i64()?)));
    let items = count("checklist");
    let full = items.is_some_and(|(all, done)| all == done);
    let said = |k: &str| v.get(k).filter(|x| crate::model::text::truthy(Some(x))).map(plain);
    let pinned = said("status").is_some();
    let why = match state_of(v) {
        Some("blocked") => said("blocked").map(|b| format!("blocked: {b}")).or(said("waiting").map(|w| format!("waiting: {w}"))).unwrap_or("it was moved there".into()),
        Some("done") if full => "every item is ticked".into(),
        Some("final") if full => "every item is ticked; the proof and the approval are missing".into(),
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

/// Returns what `check` did to the items `ns` (1 for the first) of a card whose text went from `was` to `now`, as the parts of a one-line answer (see `commands::some`): each item with its text cut to 60 characters (`already` when it had that state), then the next open item with how many more are open, or that none is; nothing of these on a card with no items.
pub fn ticked(was: &str, now: &str, ns: &[i64], done: bool) -> Vec<String> {
    let items = checklist(now);
    let name = |i: usize| items.get(i).map(|x| clip(&x.2, 60)).unwrap_or_default();
    let before = checklist(was);
    let lines = ns.iter().map(|n| {
        let i = usize::try_from(*n).unwrap_or(0).saturating_sub(1);
        let already = if before.get(i).is_some_and(|x| x.1 == done) { "already " } else { "" };
        format!("{already}{} {n}: {}", if done { "ticked" } else { "unticked" }, name(i))
    });
    let mut parts = some(lines.collect());
    let open: Vec<usize> = (0..items.len()).filter(|i| !items[*i].1).collect();
    parts.extend(match open.as_slice() {
        [] if items.is_empty() => None,
        [] => Some("every item is ticked".to_string()),
        [i] => Some(format!("last open item {}: {}", i + 1, name(*i))),
        [i, rest @ ..] => Some(format!("next open item {}: {} (+{} more)", i + 1, name(*i), rest.len())),
    });
    parts
}

/// Returns what card `cid` of `tb` still needs when every item of its checklist is ticked and it waits in Final: its whole text, to compare the work with, when it says more than its items (see `handoff::whole`), then what nobody proved yet (see `read::doubts`), then a line with the proof (`verify` when a reference of the card has none since its last change, else an attachment) and the move to Done. Returns nothing for any other card.
pub fn to_close(tb: &Board, db: &Db, cid: &str) -> Result<String> {
    let v = tb.view(&db.conn, cid)?;
    let full = v.get("checklist").and_then(Value::as_array).is_some_and(|c| c[0] == c[1]);
    if !full || state_of(&v) != Some("final") {
        return Ok(String::new());
    }
    let at = format!("--board {}", arg(&tb.id));
    let id = arg(cid);
    let proof = if tb.unproven(&db.conn, cid)?.is_empty() { format!("devboard attach {id} <file> {at}") } else { format!("devboard verify {id} --proof <file> {at}") };
    let (_, md, _) = tb.read_card(&db.conn, cid)?;
    let whole = crate::cli::handoff::whole(&md, &v, &tb.render_template(v.get("title").and_then(Value::as_str).unwrap_or("")));
    let check = if whole.is_empty() { String::new() } else { format!("  every item is ticked; compare what you did with the card, whole:\n{whole}---\n") };
    let doubts = crate::store::read::doubts(&tb.events(&db.conn, cid)?);
    let doubts = if doubts.is_empty() { String::new() } else { format!("  not proven yet: {}\n", doubts.iter().enumerate().map(|(i, t)| format!("{}. {t}", i + 1)).collect::<Vec<_>>().join("; ")) };
    Ok(format!("{check}{doubts}  card {cid} is in final, not done: add the proof ({proof}), then close it: devboard move {id} done {at}\n"))
}

/// Claims card `card` of board `b` for `agent` for 2h, as `claim` does, and returns (its board, its id there, whether `agent` was not on it before). Fails, writing nothing, when the card does not exist, is done, has no checklist or another agent holds it.
fn take(b: &Board, db: &mut Db, card: &str, agent: &str) -> Result<(Board, String, bool)> {
    let (tb, tc, _) = crate::special::AnyBoard::Board(b.clone()).target(db, card)?;
    require_open(&tb, db, &tc, card)?;
    require_checklist(&tb, db, &tc, card, agent, None)?;
    let new = !crate::store::read::agents_on(&tb.view(&db.conn, &tc)?).contains(&agent);
    tb.claim(db, &tc, agent, "2h", None, false, None)?;
    Ok((tb, tc, new))
}

/// Returns the item numbers `--did` names (see `args::numbers`); fails with what it takes and an example, since words about the work go in `--note`.
pub fn ticks(did: &[String]) -> Result<Vec<i64>> {
    numbers(did).map_err(|_| BoardError::Usage(format!("--did takes the numbers of the items done, such as --did 1-4,6, not {:?}; what you did in words goes in --note \"...\"", clip(&did.join(" "), 60))))
}

/// Runs `finish`: ends the caller's work on `card`, or on the only card it holds, in one step (see `Board::finish`), then prints one line with the column the card is in and why (see `placed`), the release with the agents still on the card, what was ticked, the next step and the items still open, and under it only what is to be done next: the free item to take there, what a card waiting in Final needs (see `to_close`) and the next ready card under the same parent, nothing when the card has no parent or no such card is ready. Fails with `nothing to finish with: ...` when neither items, nor a step (see `commands::step_of`), nor a next step are given; the files among the proofs are attached once the work ended. A card that is done already and that `agent` does not hold any more, as after `move <card> done`, is no error: the answer says it is closed, the step and the note are logged, and `did` and `next` change nothing. With `then`, takes that card of the same board as well (see `take`) before anything else, so nothing changes when it cannot be taken, and drops it again when the work on `card` cannot end; its claim and checklist are printed in place of the next ready card. With `test`, the card goes to the person to test instead (see `Board::hand_over`), and the answer says so, with the items that wait for their ok and the message to send them.
#[allow(clippy::too_many_arguments)]
pub fn finish(ctx: &Ctx, c: &Common, card: Option<String>, did: &[i64], next: Option<&str>, test: Option<&str>, (step, files): (Step, Vec<String>), note: Option<&str>, then: Option<&str>, as_: Option<&str>) -> Result<()> {
    if step.is_empty() && did.is_empty() && next.is_none_or(|n| n.trim().is_empty()) && test.is_none() && then.is_none() {
        return Err(BoardError::Usage("nothing to finish with: give --did <items>, --next \"<next step>\" or both, or --test \"<what to test>\"".into()));
    }
    let mut db = ctx.rw()?;
    let (tb, tc, agent) = match card {
        Some(card) => {
            let (tb, tc, _) = board_of(ctx, Some(&db), c)?.target(&db, &card)?;
            (tb, tc, agent_name(as_)?)
        }
        None => only_held(&db, c.board.as_deref(), as_)?,
    };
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
    let ended = if closed {
        tb.log_step(&mut db, &tc, &agent, &step, None).and_then(|_| match note.filter(|n| !n.trim().is_empty()) {
            Some(n) => tb.note(&mut db, &tc, n, &agent, None),
            None => tb.view(&db.conn, &tc),
        })
    } else {
        tb.end(&mut db, &tc, &agent, did, test.or(next), test.is_some(), note, &step, None)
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
    let still = tb.open_items(&db.conn, &tc)?;
    let at = placed(&view);
    let told = if did.is_empty() || closed { String::new() } else { format!("ticked: {}", did.iter().map(i64::to_string).collect::<Vec<_>>().join(", ")) };
    if let Some(t) = test {
        first.extend([format!("card {tc} waits for the user to test it, in {}; released", plain(&view["column"])), told]);
        if !still.is_empty() {
            first.push(format!("closes after their ok, not counted as behind: {}", some(still.iter().map(|(n, text)| format!("{n}. {}", clip(text, 60))).collect()).join("; ")));
        }
        s.push_str(&format!("Mensagem pronta para enviar: {}:{tc} está pronto. Teste: {}\n", tb.id, t.split_whitespace().collect::<Vec<_>>().join(" ")));
    } else if closed {
        first.push(format!("card {tc} is already closed, in {at}: nothing to release"));
        first.extend(next.map(|_| "no next step on a closed card".to_string()));
    } else if state_of(&view) == Some("done") {
        first.extend([format!("card {tc} is in {at}; released"), told]);
    } else {
        let left = crew::others(&view, &agent);
        let next = view.get("next").filter(|n| !n.is_null() && left.is_none()).map(|n| format!("next step: {}", clip(&plain(n), 120)));
        first.push(match (item, left) {
            (Some(n), Some(who)) => format!("card {tc} is in {at}; released item {n}; still on the card: {who}"),
            (None, Some(who)) => format!("card {tc} is in {at}; released; still on the card: {who}"),
            (_, None) => format!("card {tc} is in {at}; released"),
        });
        first.push(told);
        first.extend(next);
        if let Some((n, text)) = tb.open_place(&db.conn, &tc, Some(&agent))? {
            s.push_str(&format!("next here: {n}. {text}\n  take it: {} claim {tc} --item {n} --board {}\n", cli_invocation(), tb.id));
        }
    }
    if test.is_none() {
        if !still.is_empty() {
            first.push(format!("still open: {}", some(still.iter().map(|(n, text)| format!("{n}. {}{}", clip(text, 60), crew::owner(&view, *n))).collect()).join("; ")));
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

/// Returns what a claim of `agent` prints: the item it took, when it took one, the card line, the briefs to work from (see `briefs`), where a report goes (see `handoff::place`), the card itself, whole or as the short screen with the index of its sections, by its size (see `Sheet::opening` and `screen::OPENING`), and, for an agent session no watch serves, how to start one (see `how_to_watch`).
pub fn claimed(ctx: &Ctx, tb: &Board, db: &Db, cid: &str, view: Map<String, Value>, linked: bool, agent: &str) -> Result<String> {
    let detail = tb.detail(&db.conn, cid, 0)?;
    let sheet = Sheet::new(db, tb, cid, &detail);
    let first = crew::confirmed(&view, agent);
    let mut card = shown(tb, linked, view);
    if !sheet.fits(OPENING) {
        card.remove("next");
    }
    let head = format!("{first}{}\n{}{}\n", line(&card), briefs(ctx, tb, db, cid, agent)?, handoff::place(tb, cid, ctx.only.is_none()));
    once(&ctx.home, &format!("add:here:{}:{cid}", tb.id));
    let watch = how_to_watch(&ctx.home);
    Ok(format!("{head}{}{watch}", sheet.opening(OPENING, head.chars().count() + watch.chars().count(), false)))
}
