use devboard::cli::move_card::move_cards;
use devboard::error::{BoardError, Result};
use devboard::store::approvals::set_gate;
use devboard::store::board::Board;
use devboard::store::db::Db;
use devboard::store::flow::Step;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const AGENT: &str = "claude-1";
const TEXT: &str = "# x\n\n## Checklist\n\n- [ ] one\n- [ ] two\n- [ ] three\n";
type Look<'a> = dyn FnMut(&str, [&Op; 2], usize, &Result<()>, &Cards, &Cards) + 'a;
type Cards = HashMap<String, Map<String, Value>>;
type Write = Box<dyn Fn(&mut Db, &Board, &str) -> Result<()>>;

struct Op {
    name: &'static str,
    daily: bool,
    write: Write,
}

/// Returns the write `write` of an agent, called `name`; `daily` says it is one that work going on is never refused.
fn op<T>(name: &'static str, daily: bool, write: impl Fn(&mut Db, &Board, &str) -> Result<T> + 'static) -> Op {
    Op { name, daily, write: Box::new(move |db, b, c| write(db, b, c).map(|_| ())) }
}

/// Returns the write that sets the fields `v` of the card.
fn set(name: &'static str, daily: bool, v: Value) -> Op {
    op(name, daily, move |db, b, c| b.set(db, c, v.as_object().unwrap().clone(), None, AGENT, None, None))
}

/// Returns the write that moves the card to `column`.
fn to(name: &'static str, column: &'static str) -> Op {
    op(name, true, move |db, b, c| b.move_(db, c, column, AGENT, None, None, None))
}

/// Returns the write that ends the work of the agent on the card, with items `did` done and, with `test`, hands it over to be tested.
fn end(name: &'static str, did: &'static [i64], test: bool, proof: bool) -> Op {
    op(name, true, move |db, b, c| {
        let step = Step { proof: proof.then(|| "seen".to_string()).into_iter().collect(), ..Default::default() };
        b.end(db, c, AGENT, did, None, test, Some("stopped"), &step, None)
    })
}

/// Returns the write that replaces `from` by `to` in the file of the card, `n` times, and records the edit as the agent's.
fn file(name: &'static str, from: &'static str, to: &'static str, n: usize) -> Op {
    op(name, true, move |db, b, c| {
        let text = std::fs::read_to_string(b.md_path(c))?;
        std::fs::write(b.md_path(c), text.replacen(from, to, n))?;
        b.record_edit(db, c, AGENT, None, false)
    })
}

/// Returns the write that creates a card with the fields `v` and text `md` under the card.
fn child(name: &'static str, v: Value, md: Option<&'static str>) -> Op {
    op(name, true, move |db, b, c| {
        let mut fields: Map<String, Value> = v.as_object().unwrap().clone();
        fields.insert("parent".into(), json!(c));
        b.add(db, "child", "child", fields, md.map(str::to_string), AGENT, None)
    })
}

/// Returns every kind of write an agent makes on a card.
fn ops() -> Vec<Op> {
    vec![
        to("move todo", "todo"),
        to("move doing", "doing"),
        to("move blocked", "blocked"),
        to("move final", "final"),
        to("move done", "done"),
        op("check 1", true, |db, b, c| b.check(db, c, 1, true, AGENT, None, None)),
        op("check all", true, |db, b, c| b.check_all(db, c, &[1, 2, 3], true, AGENT, None, None)),
        op("uncheck 1", true, |db, b, c| b.check(db, c, 1, false, AGENT, None, None)),
        set("start", true, json!({"started": true})),
        set("progress", true, json!({"progress": 50})),
        set("brief", true, json!({"brief": "other"})),
        set("title", true, json!({"title": "other"})),
        set("wait", true, json!({"waiting": "Ana: key"})),
        set("unwait", true, json!({"waiting": null, "blocked": null})),
        set("block", true, json!({"blocked": "no key"})),
        set("divider", false, json!({"kind": "divider"})),
        set("card again", false, json!({"kind": null})),
        set("archive", true, json!({"archived": true})),
        set("under a card to do", false, json!({"parent": "above"})),
        set("under an approved card", false, json!({"parent": "approved"})),
        op("done card under it", false, |db, b, c| b.set(db, "old", json!({"parent": c}).as_object().unwrap().clone(), None, AGENT, None, None)),
        op("text", true, |db, b, c| b.rewrite(db, c, &format!("{TEXT}\nmore\n"), AGENT, None)),
        op("ticked text", true, |db, b, c| b.rewrite(db, c, &TEXT.replace("- [ ] one", "- [x] one"), AGENT, None)),
        op("new item", true, |db, b, c| b.add_items(db, c, &["four".into()], AGENT, None)),
        op("item text", true, |db, b, c| b.set_items(db, c, &[(2, "other".into())], AGENT, None)),
        op("remove open items", true, |db, b, c| b.remove_items(db, c, &[2, 3], AGENT, None)),
        end("end", &[], false, false),
        end("end did 1", &[1], false, false),
        end("end did all", &[1, 2, 3], false, true),
        end("end to test", &[], true, false),
        op("claim", true, |db, b, c| b.claim(db, c, AGENT, "2h", None, None)),
        op("note", true, |db, b, c| b.note(db, c, "seen", AGENT, None)),
        op("ask", true, |db, b, c| b.ask(db, c, "Blue?", Vec::new(), AGENT, None)),
        op("ask for the yes", true, |db, b, c| b.approve(db, c, "go", "all", "", false, None, AGENT)),
        op("next column", true, |db, b, c| b.advance(db, c, AGENT, None)),
        child("new subcard", json!({}), None),
        child("new started subcard", json!({"status": "doing"}), None),
        child("new done subcard", json!({"status": "done"}), Some("- [x] a\n")),
        op("to another board", true, |db, b, c| move_cards(db, b, &[c.to_string()], "free", AGENT)),
        file("file with one tick", "- [ ]", "- [x]", 1),
        file("file with all ticks", "- [ ]", "- [x]", 9),
        file("file with text", "# x", "# x\n\nmore", 1),
    ]
}

/// Answers the approval request of card `cid` with the button of the page.
fn press(db: &mut Db, b: &Board, cid: &str, yes: bool) {
    (db.person, db.window) = (true, true);
    let r = b.approval_request(&db.conn, cid).unwrap().expect("the card offers the button");
    b.decide(db, cid, yes, "", r["etag"].as_str().unwrap(), "human").unwrap();
    (db.person, db.window) = (false, false);
}

/// Returns a board whose column `key` asks for approval: cards `new`, `above` and `refused` to do, `done` and `old` done and `going` in doing before it asked, `approved` with the yes, and, where work asks for it, `working`, started after the yes; and a board `free` where nothing asks.
fn board(home: &Path, key: &str) -> (Db, Board) {
    let mut db = Db::open_rw(home).unwrap();
    devboard::store::owner::set(&mut db, "Ana").unwrap();
    Board::init(&mut db, "free", "Free", &[], None, home).unwrap();
    let mut b = Board::init(&mut db, "p", "P", &[], None, home).unwrap();
    for id in ["new", "above", "refused", "done", "old", "going", "approved", "working"] {
        b.add(&mut db, id, "x", Map::new(), Some(TEXT.into()), AGENT, None).unwrap();
    }
    for id in ["done", "old"] {
        b.check_all(&mut db, id, &[1, 2, 3], true, AGENT, None, None).unwrap();
        b.move_(&mut db, id, "done", AGENT, None, None, None).unwrap();
    }
    b.move_(&mut db, "going", "doing", AGENT, None, None, None).unwrap();
    set_gate(&mut db, &mut b, key, true, "ana").unwrap();
    if key != "final" {
        press(&mut db, &b, "refused", false);
        press(&mut db, &b, "approved", true);
        press(&mut db, &b, "working", true);
    }
    b.move_(&mut db, "working", "doing", AGENT, None, None, None).unwrap();
    (db, b)
}

/// Returns the cards of the board by id, as the page shows them.
fn cards(db: &Db, b: &Board) -> Cards {
    b.cards(&db.conn).unwrap().into_iter().map(|v| (v["id"].as_str().unwrap().to_string(), v)).collect()
}

/// Returns the state of card `v`.
fn state(v: &Map<String, Value>) -> &str {
    devboard::store::read::state_of(v).unwrap_or("")
}

/// Returns how many items card `v` has ticked.
fn ticked(v: &Map<String, Value>) -> i64 {
    v.get("checklist").and_then(|c| c.get(1)).and_then(Value::as_i64).unwrap_or(0)
}

/// Returns whether card `v` was started: in doing, final or done, marked as started, with an item ticked or with progress.
fn worked(v: &Map<String, Value>) -> bool {
    matches!(state(v), "doing" | "final" | "done") || v.get("started") == Some(&json!(true)) || ticked(v) > 0 || v.get("progress").and_then(Value::as_f64).unwrap_or(0.0) > 0.0
}

/// Returns whether card `id` of `all` counts as started without what lets it, the agent having written on card `target`: cards `going` and `working` may, and so may what is under a card with the yes; one done before the board asked stays done, or to do with its ticks; one whose file the agent edited (`file`) may show its ticks while it waits, in no column of started work but the one for what is ready to be checked; and the card above `target` may follow it, with nothing of its own.
fn wrong(id: &str, all: &Cards, target: &str, file: bool) -> bool {
    let (v, mut above) = (&all[id], id);
    while let Some(up) = all.get(above).and_then(|v| v.get("parent")).and_then(Value::as_str) {
        if ["approved", "working"].contains(&up) {
            return false;
        }
        above = up;
    }
    if ["going", "working", "approved"].contains(&id) {
        return false;
    }
    if ["done", "old"].contains(&id) && (state(v) == "done" || !matches!(state(v), "doing" | "final")) {
        return false;
    }
    let pinned = matches!(v.get("status").and_then(Value::as_str), Some("doing" | "done")) || v.get("started") == Some(&json!(true));
    let follows = id == "above" && ticked(v) == 0 && (file || ["going", "working", "approved"].contains(&target));
    worked(v) && (pinned || !(file && v.contains_key("candidate") || follows))
}

/// Runs every pair of writes of an agent on each card of `targets` of the board where column `key` asks for approval, each from the same start, and gives `check` what came of each write: the card, the two writes, which one it was, its result and the cards before and after. Returns how many pairs ran.
fn pairs(key: &str, targets: &[&str], check: &mut Look) -> usize {
    let t = tempfile::tempdir().unwrap();
    let (mut db, b) = board(t.path(), key);
    let ops = ops();
    let files: Vec<(PathBuf, Vec<u8>)> = cards(&db, &b).keys().map(|c| (b.md_path(c), std::fs::read(b.md_path(c)).unwrap())).collect();
    let mut ran = 0;
    for target in targets {
        for first in &ops {
            let _ = db.batch(|db| -> Result<()> {
                let start = cards(db, &b);
                let r = (first.write)(db, &b, target);
                let middle = cards(db, &b);
                check(target, [first, first], 0, &r, &start, &middle);
                let texts: Vec<_> = files.iter().map(|(p, _)| (p.clone(), std::fs::read(p).unwrap())).collect();
                for second in &ops {
                    db.conn.execute_batch("SAVEPOINT pair").unwrap();
                    let r = (second.write)(db, &b, target);
                    check(target, [first, second], 1, &r, &middle, &cards(db, &b));
                    db.conn.execute_batch("ROLLBACK TO pair; RELEASE pair").unwrap();
                    put_back(&texts);
                    ran += 1;
                }
                Err(BoardError::Usage("put back".into()))
            });
            put_back(&files);
        }
    }
    ran
}

/// Writes back each of `files`, a path and its bytes, that changed.
fn put_back(files: &[(PathBuf, Vec<u8>)]) {
    for (path, text) in files {
        if std::fs::read(path).ok().as_ref() != Some(text) {
            std::fs::write(path, text).unwrap();
        }
    }
}

/// Returns whether `r` is the refusal of a write for the lack of the person's yes.
fn refused(r: &Result<()>) -> bool {
    r.as_ref().is_err_and(|e| e.message().contains("waits for the person's yes"))
}

/// Checks every pair of writes on the board where column `key` asks for approval: none leaves a card started without the yes (see `wrong`), none that only plans is refused, and none of every day is refused on a card whose work goes on, but to start a new card under it that no yes covers, or to take one to another board.
fn no_way_past(key: &str) {
    let mut bad = Vec::new();
    let ran = pairs(key, &["new", "refused", "done", "going", "working", "approved"], &mut |target, ops, i, r, before, after| {
        let told = format!("{target}: {} + {} [{i}]", ops[0].name, ops[1].name);
        let file = ops[..=i].iter().any(|o| o.name.starts_with("file with"));
        for (id, v) in after {
            if wrong(id, after, target, file) {
                bad.push(format!("{told}: {id} is {} with {} ticked", state(v), ticked(v)));
            }
        }
        let waits = ["new", "refused", "done"].contains(&target);
        if waits && ops[i].name == "to another board" && r.is_ok() {
            bad.push(format!("{told}: went to a board where nothing asks"));
        }
        let goes = (["going", "working"].contains(&target) && before.get(target).is_some_and(|v| state(v) != "done")) || (target == "approved" && i == 0);
        let under = ["new subcard", "done card under it"].contains(&ops[0].name) && ops[i].name == "to another board";
        let child = (target == "going" || i == 1) && ["new started subcard", "new done subcard"].contains(&ops[i].name);
        if (goes && ops[i].daily && !child && !under || waits && ["note", "ask", "brief", "text", "wait", "end", "move blocked"].contains(&ops[i].name)) && refused(r) {
            bad.push(format!("{told}: refused {}", r.as_ref().unwrap_err().message()));
        }
    });
    eprintln!("{key}: {ran} pairs");
    assert!(bad.is_empty(), "{} of {ran} pairs:\n{}", bad.len(), bad[..bad.len().min(60)].join("\n"));
}

#[test]
fn with_to_do_asking_no_pair_of_writes_starts_a_card_without_the_yes_nor_stops_one_that_goes_on() {
    no_way_past("todo");
}

#[test]
fn with_doing_asking_no_pair_of_writes_starts_a_card_without_the_yes_nor_stops_one_that_goes_on() {
    no_way_past("doing");
}

#[test]
fn where_only_final_asks_work_is_free_and_nothing_leaves_it_to_go_on_without_the_yes() {
    let mut bad = Vec::new();
    let ran = pairs("final", &["new", "done", "going", "working"], &mut |target, ops, i, r, before, after| {
        let told = format!("{target}: {} + {} [{i}]", ops[0].name, ops[1].name);
        let held = before.get(target).is_some_and(|v| state(v) == "final" && v.contains_key("candidate"));
        if held && after.get(target).is_some_and(|v| matches!(state(v), "doing" | "done")) {
            bad.push(format!("{told}: left final"));
        }
        if !held && before.get(target).is_some_and(|v| state(v) != "done") && ops[i].daily && ops[i].name != "to another board" && refused(r) {
            bad.push(format!("{told}: refused {}", r.as_ref().unwrap_err().message()));
        }
    });
    eprintln!("{ran} pairs");
    assert!(bad.is_empty(), "{} of {ran} pairs:\n{}", bad.len(), bad[..bad.len().min(60)].join("\n"));
}
