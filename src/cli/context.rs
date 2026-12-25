use crate::cli::{crew, handoff};
use crate::cli::hook::cli_invocation;
use crate::cli::notice::{held, Who};
use crate::model::text::{plain, truthy};
use crate::model::time::short_time;
use crate::store::board::Board;
use crate::store::db::Db;
use crate::store::home::{archived, held_by, touched_by};
use crate::store::read::state_of;
use serde_json::{Map, Value};

pub const LIMIT: usize = 2500;

const HANDOFF: usize = 1200;

pub const MAX_CARDS: usize = 3;

const LAST_CARDS: usize = 5;

pub struct OwnCard {
    pub board: String,
    pub view: Map<String, Value>,
    pub items: Vec<(i64, String)>,
    pub crew: Vec<String>,
    pub names: Vec<String>,
    pub handoff: usize,
    pub told: Vec<String>,
    pub older: bool,
}

impl OwnCard {
    /// Returns the card's id.
    pub fn id(&self) -> &str {
        self.view.get("id").and_then(Value::as_str).unwrap_or("")
    }
}

#[derive(Default)]
pub struct Focus {
    pub boards: Vec<Board>,
    pub cards: Vec<OwnCard>,
    pub held: bool,
}

impl Focus {
    /// Adds a card and, when not there yet, its board.
    fn add(&mut self, b: Board, card: OwnCard) {
        if !self.boards.iter().any(|x| x.id == b.id) {
            self.boards.push(b);
        }
        self.cards.push(card);
    }
}

/// Returns whether the text of card `cid` of board `bid` was last written, or the card created, more than a minute before its next step last changed; false when either has no record.
fn text_is_older(db: &Db, bid: &str, cid: &str) -> bool {
    db.conn
        .query_row(
            "SELECT (SELECT max(julianday(ts)) FROM events WHERE board = ?1 AND card = ?2 AND kind = 'set' AND json_type(line, '$.changes.next') IS NOT NULL)
                  - (SELECT max(julianday(ts)) FROM events WHERE board = ?1 AND card = ?2 AND kind IN ('create', 'text')) > 1.0 / 1440",
            [bid, cid],
            |r| r.get::<_, Option<bool>>(0),
        )
        .is_ok_and(|older| older == Some(true))
}

/// Returns a card one can go on with and its board, or None when the board or card cannot be read, the card is done or archived, or others hold it and no claim on it is of `who`, by the field `key` of the claims (`session` or `agent`).
fn open_card(db: &Db, key: &str, who: &str, bid: &str, cid: &str) -> Option<(Board, OwnCard)> {
    let b = Board::open(&db.conn, &db.home, bid).ok()?;
    let view = b.view(&db.conn, cid).ok()?;
    let one = view.get("claimed_by").filter(|c| !c.is_null()).map(std::slice::from_ref);
    let holders = view.get("claims").and_then(Value::as_array).map(Vec::as_slice).or(one).unwrap_or_default();
    let own: Vec<&Value> = holders.iter().filter(|c| c.get(key).and_then(Value::as_str) == Some(who)).collect();
    let taken = !holders.is_empty() && own.is_empty();
    let names = own.iter().filter_map(|c| c.get("agent").and_then(Value::as_str)).map(str::to_string).collect();
    if taken || truthy(view.get("archived")) || state_of(&view) == Some("done") {
        return None;
    }
    let items = b.open_items(&db.conn, cid).unwrap_or_default().into_iter().map(|(n, t)| (n, t + &crew::owner(&view, n))).collect();
    let crew = crew::standing(&view, key, who);
    let title = view.get("title").and_then(Value::as_str).unwrap_or("");
    let told = b.read_card(&db.conn, cid).map(|(_, md, _)| handoff::prose(&md, &b.render_template(title))).unwrap_or_default();
    let handoff = told.iter().map(|l| l.chars().count()).sum();
    let older = !told.is_empty() && truthy(view.get("next")) && text_is_older(db, bid, cid);
    Some((b, OwnCard { board: bid.to_string(), view, items, crew, names, handoff, told, older }))
}

/// Returns the cards agent `agent` holds now, from any session, with their boards, by board and card (see `notice::held` and `open_card`). Archived boards are left out.
pub fn held_as(db: &Db, agent: &str) -> crate::error::Result<Focus> {
    let mut f = Focus::default();
    let hidden = archived(Some(db))?;
    for h in held(db, &Who::Agent(agent.to_string()))?.into_iter().filter(|h| !hidden.contains(&h.board)) {
        if let Some((b, card)) = open_card(db, "agent", agent, &h.board, &h.card) {
            f.add(b, card);
        }
    }
    f.held = !f.cards.is_empty();
    Ok(f)
}

/// Returns where agent session `session` works, whatever the names its agents claimed with. When it holds cards: up to `max` of them, the most recently written first, with their boards. Else: the board of its latest event and, among the last `LAST_CARDS` cards it claimed, the latest one it can go on with (see `open_card`), whose board comes second when it is another one. Archived boards are left out. Empty for an empty session id and for a session with no recent event (see `touched_by`).
pub fn focus(db: &Db, session: &str, max: usize) -> crate::error::Result<Focus> {
    let mut f = Focus::default();
    if session.is_empty() {
        return Ok(f);
    }
    let hidden = archived(Some(db))?;
    for (bid, cid) in held_by(db, session)?.into_iter().filter(|(b, _)| !hidden.contains(b)) {
        if f.cards.len() == max {
            break;
        }
        if let Some((b, card)) = open_card(db, "session", session, &bid, &cid) {
            f.add(b, card);
        }
    }
    f.held = !f.cards.is_empty();
    if f.held {
        return Ok(f);
    }
    let mut touched = touched_by(db, session)?;
    touched.retain(|t| !hidden.contains(&t.0));
    f.boards.extend(touched.iter().find_map(|t| Board::open(&db.conn, &db.home, &t.0).ok()));
    if let Some((b, card)) = touched.iter().filter(|t| t.2).take(LAST_CARDS).find_map(|t| open_card(db, "session", session, &t.0, &t.1)) {
        f.add(b, card);
    }
    Ok(f)
}

/// Returns the latest card agent session `session` wrote on, as (board, card), held by it or by others; None when it wrote on none lately, when that card is done or archived, and when its board is archived.
pub fn wrote_on(db: &Db, session: &str) -> crate::error::Result<Option<(String, String)>> {
    let hidden = archived(Some(db))?;
    let Some((bid, cid, _)) = touched_by(db, session)?.into_iter().find(|t| !t.1.is_empty()) else { return Ok(None) };
    let view = if hidden.contains(&bid) { None } else { Board::open(&db.conn, &db.home, &bid).ok().and_then(|b| b.view(&db.conn, &cid).ok()) };
    Ok(view.filter(|v| !truthy(v.get("archived")) && state_of(v) != Some("done")).map(|_| (bid, cid)))
}

/// Returns `text` on one line, cut to `max` characters with `…` as the last one when longer.
pub fn clip(text: &str, max: usize) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= max {
        return line;
    }
    line.chars().take(max.saturating_sub(1)).chain(std::iter::once('…')).collect()
}

/// Returns (key, line) for a card view of board `bid` whose `stale` field says the card is behind the work, or None for a current card: the line says since when, after how many commits or in silence, and the command that updates the card; the key `s:<board>:<card>:<since>` is the same for the whole stale episode.
pub fn stale_line(bid: &str, view: &Map<String, Value>) -> Option<(String, String)> {
    let stale = view.get("stale").filter(|s| s.is_object())?;
    let id = view.get("id").map(plain).unwrap_or_default();
    let since = stale.get("since").and_then(Value::as_str).unwrap_or("");
    let why = match stale.get("why").and_then(Value::as_str) {
        Some("commits") => format!("{} commits not told on it since {}", stale.get("commits").and_then(Value::as_i64).unwrap_or(0), short_time(since)),
        _ => format!("no update since {}", short_time(since)),
    };
    let line = format!(
        "card {bid}:{id} is out of date ({why}); update it: {} set {id} --situation \"<where it stands>\" --next \"<next step>\" --board {bid}",
        cli_invocation()
    );
    Some((format!("s:{bid}:{id}:{since}"), line))
}

/// Returns the lines of `facts`, as (key, line), whose key is not in `seen`, in order, and adds every key to `seen`.
pub fn untold(seen: &mut Vec<String>, facts: Vec<(String, String)>) -> Vec<String> {
    let mut out = Vec::new();
    for (key, line) in facts {
        if !seen.contains(&key) {
            seen.push(key);
            out.push(line);
        }
    }
    out
}

/// Returns the text that puts a session back on its cards, at most `limit` characters: `head`, then for each card a line with board, id, title, column and progress (`You hold …`, or `Your last card, not held now …` when `held` is false), what is stale, whether its handoff text is older than the next step (see `text_is_older`), that text, the first lines of it that fit in `HANDOFF` characters shared among the cards, followed by how many characters stayed out and how to read them when they are not all (see `handoff::cut`), its place on a card agents divided (see `crew::standing`), what is blocked, waiting, next, brief and situation when set, and each open checklist item with its number, and at the end, for a single card held, where a report about it goes (see `handoff::place`), then the command that shows a card whole. A title is cut to 120 characters, a brief to 400 and the other fields to 300, these two shared among the cards. Lines enter whole while they fit, in the order: head, cards, stale and place, blocked, waiting and next, brief and handoff, the first 3 open items of each card, situation, the other items; the last line counts the ones left out.
pub fn capsule(head: &str, cards: &[OwnCard], held: bool, limit: usize) -> String {
    let share = cards.len().max(1);
    let mut ends: Vec<(usize, usize)> = Vec::new();
    let mut lines: Vec<(u8, String)> = vec![(0, head.to_string())];
    for c in cards {
        let get = |k: &str| c.view.get(k).map(plain).unwrap_or_default();
        let lead = if held { "You hold" } else { "Your last card, not held now (claim it to go on):" };
        let progress = c.view.get("progress").and_then(Value::as_i64).map(|p| format!(", {p}%")).unwrap_or_default();
        lines.push((1, format!("{lead} {}:{} — {} ({}{progress})", c.board, c.id(), clip(&get("title"), 120), get("column"))));
        if let Some((_, line)) = stale_line(&c.board, &c.view) {
            lines.push((2, format!("  {line}")));
        }
        lines.extend(c.crew.iter().map(|l| (2, format!("  {}", clip(l, 300)))));
        for (rank, key, max) in [(3, "blocked", 300), (3, "waiting", 300), (3, "next", 300), (4, "brief", 400), (6, "situation", 300)] {
            if truthy(c.view.get(key)) {
                lines.push((rank, format!("  {key}: {}", clip(&get(key), max / share))));
            }
        }
        if c.older {
            lines.push((4, "  the handoff text is older than the next step; where they differ, the next step is right (then correct the text)".to_string()));
        }
        let start = lines.len();
        let mut room = HANDOFF / share;
        for l in &c.told {
            let size = l.chars().count();
            if size > room {
                break;
            }
            room -= size;
            lines.push((4, format!("  handoff: {l}")));
        }
        ends.push((start, lines.len()));
        for (i, (n, text)) in c.items.iter().enumerate() {
            lines.push((if i < 3 { 5 } else { 7 }, format!("  open item {n}: {}", clip(text, 300))));
        }
    }
    let show = match cards {
        [c] => format!("{} show {} --board {}", cli_invocation(), c.id(), c.board),
        _ => format!("{} show <card> --board <board>", cli_invocation()),
    };
    let place = match cards {
        [c] if held => format!("{}\n", handoff::place(c.id(), &c.board)),
        _ => String::new(),
    };
    let tail = |left: usize| if left == 0 { format!("{place}See all: {show}") } else { format!("{place}{left} more lines left out. See all: {show}") };
    let mut order: Vec<usize> = (0..lines.len()).collect();
    order.sort_by_key(|i| lines[*i].0);
    let fit = |reserved: usize| {
        let mut room = limit.saturating_sub(tail(lines.len()).chars().count() + reserved);
        let mut keep = vec![false; lines.len()];
        for i in &order {
            let size = lines[*i].1.chars().count() + 1;
            if size <= room {
                keep[*i] = true;
                room -= size;
            }
        }
        keep
    };
    let cuts = |keep: &[bool]| -> Vec<String> {
        let shown = |(from, to): &(usize, usize)| (*from..*to).filter(|i| keep[*i]).map(|i| lines[i].1.chars().count() - "  handoff: ".len()).sum::<usize>();
        cards.iter().zip(&ends).map(|(c, e)| handoff::cut(c.handoff - shown(e), c.handoff, c.id(), &c.board)).collect()
    };
    let size = |cuts: &[String]| cuts.iter().filter(|l| !l.is_empty()).map(|l| l.chars().count() + 1).sum::<usize>();
    let mut keep = fit(0);
    if size(&cuts(&keep)) > 0 {
        keep = fit(size(&cuts(&vec![false; lines.len()])));
    }
    let cut = cuts(&keep);
    let left = keep.iter().filter(|k| !**k).count();
    let mut out: Vec<&str> = Vec::new();
    for (i, (_, l)) in lines.iter().enumerate() {
        out.extend(ends.iter().zip(&cut).filter(|((_, end), c)| *end == i && !c.is_empty()).map(|(_, c)| c.as_str()));
        if keep[i] {
            out.push(l);
        }
    }
    out.extend(ends.iter().zip(&cut).filter(|((_, end), c)| *end == lines.len() && !c.is_empty()).map(|(_, c)| c.as_str()));
    let tail = tail(left);
    out.push(&tail);
    out.join("\n")
}
