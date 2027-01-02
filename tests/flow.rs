use devboard::store::board::Board;
use devboard::store::db::Db;
use devboard::store::read::claim_of;
use serde_json::{json, Map, Value};
use std::collections::HashSet;
use std::path::Path;

/// Returns a data root with an empty board `p`, with the desktop notices of this process turned off.
fn root() -> (tempfile::TempDir, Db, Board) {
    std::env::set_var("DEVBOARD_NOTIFY", "0");
    let t = tempfile::tempdir().unwrap();
    let mut db = Db::open_rw(t.path()).unwrap();
    let b = Board::init(&mut db, "p", "P", &[], None, t.path()).unwrap();
    (t, db, b)
}

/// Adds card `id` with `fields` and a checklist of `items` open items.
fn card(db: &mut Db, b: &Board, id: &str, fields: Value, items: usize) {
    let md: String = (1..=items).map(|i| format!("- [ ] item {i}\n")).collect();
    b.add(db, id, &format!("Card {id}"), fields.as_object().cloned().unwrap(), Some(md), "ana", None).unwrap();
}

/// Returns the kinds of the events of card `id`, in order.
fn kinds(db: &Db, b: &Board, id: &str) -> Vec<String> {
    b.events(&db.conn, id).unwrap().iter().map(|e| e["kind"].as_str().unwrap().to_string()).collect()
}

/// Returns the ids of the cards agent `a1` can take, in order, and how many wait for a checklist.
fn ready(db: &Db, b: &Board) -> (Vec<String>, usize) {
    let r = b.ready(&db.conn, Some("a1"), Path::new("/work")).unwrap();
    (r.cards.iter().map(|c| c["id"].as_str().unwrap().to_string()).collect(), r.unplanned)
}

#[test]
fn finish_ticks_saves_the_next_step_and_releases() {
    let (_t, mut db, b) = root();
    card(&mut db, &b, "1", json!({"next": "old"}), 3);
    b.claim(&mut db, "1", "a1", "2h", None, None).unwrap();
    let v = b.finish(&mut db, "1", "a1", &[1, 2], Some(" Ana checks it "), Some("careful"), None).unwrap();
    assert_eq!((&v["checklist"], &v["next"], &v["claimed_by"]), (&json!([3, 2]), &json!("Ana checks it"), &Value::Null));
    assert_eq!(kinds(&db, &b, "1"), ["create", "claim", "check", "check", "set", "release"]);
    let evs = b.events(&db.conn, "1").unwrap();
    assert_eq!((&evs[3]["note"], &evs[3]["progress"], &evs[5]["note"]), (&json!("[x] item 2"), &json!([33, 67]), &json!("careful")));
}

#[test]
fn finish_writes_all_or_nothing() {
    let (_t, mut db, b) = root();
    card(&mut db, &b, "1", json!({"next": "old"}), 2);
    card(&mut db, &b, "2", json!({"refs": ["anyfeedback:c/a@http://127.0.0.1:1/x"]}), 1);
    for id in ["1", "2"] {
        b.claim(&mut db, id, "a1", "2h", None, None).unwrap();
    }
    assert!(b.finish(&mut db, "1", "a1", &[1, 9], Some("new"), None, None).unwrap_err().render().contains("got 9"));
    assert!(b.finish(&mut db, "2", "a1", &[1], None, None, None).unwrap_err().render().contains("needs proof"));
    for id in ["1", "2"] {
        assert_eq!(kinds(&db, &b, id), ["create", "claim"]);
        assert!(!b.read_card(&db.conn, id).unwrap().1.contains("[x]"), "the text is put back");
    }
    assert_eq!(b.view(&db.conn, "1").unwrap()["next"], "old");
}

#[test]
fn finish_needs_no_claim_and_nobody_in_the_way_stops_it() {
    let (_t, mut db, b) = root();
    let lapse = |db: &Db| db.conn.execute("UPDATE events SET line = json_set(line, '$.until_ts', 1.0) WHERE kind = 'claim'", []).unwrap();
    for id in ["1", "2", "3"] {
        card(&mut db, &b, id, json!({}), 2);
        b.claim(&mut db, id, "a1", "2h", None, None).unwrap();
    }
    lapse(&db);
    assert_eq!(b.finish(&mut db, "1", "a1", &[1], Some("go on"), None, None).unwrap()["next"], "go on");
    b.release(&mut db, "3", "a1", Some("later"), None).unwrap();
    assert_eq!(b.finish(&mut db, "3", "a1", &[1], None, None, None).unwrap()["checklist"], json!([2, 1]));
    b.claim(&mut db, "2", "a2", "2h", None, None).unwrap();
    let v = b.finish(&mut db, "2", "a1", &[1], Some("a2 goes on"), None, None).unwrap();
    assert_eq!((&v["next"], &v["claimed_by"]["agent"]), (&json!("a2 goes on"), &json!("a2")));
}

#[test]
fn finish_leaves_a_done_card_without_a_next_step() {
    let (_t, mut db, b) = root();
    card(&mut db, &b, "1", json!({"next": "old"}), 2);
    b.claim(&mut db, "1", "a1", "2h", None, None).unwrap();
    b.log_step(&mut db, "1", "a1", &devboard::store::flow::Step { proof: vec!["cargo test: ok".into()], ..Default::default() }, None).unwrap();
    let v = b.finish(&mut db, "1", "a1", &[1, 2], Some("more"), None, None).unwrap();
    assert!(v["column"] == "done" && v.get("next").is_none_or(Value::is_null), "{v:?}");
    assert!(claim_of(&b.events(&db.conn, "1").unwrap()).is_none());
}

#[test]
fn the_last_tick_of_an_agent_leaves_the_card_in_final_with_its_next_and_claim() {
    let (_t, mut db, b) = root();
    card(&mut db, &b, "1", json!({"next": "publish"}), 2);
    b.claim(&mut db, "1", "a1", "2h", None, None).unwrap();
    b.check(&mut db, "1", 1, true, "a1", None, None).unwrap();
    let v = b.check(&mut db, "1", 2, true, "a1", None, None).unwrap();
    assert_eq!((&v["column"], &v["progress"], &v["next"], &v["claimed_by"]["agent"]), (&json!("final"), &json!(100), &json!("publish"), &json!("a1")));
    let v = b.check(&mut db, "1", 2, false, "ana", None, None).unwrap();
    assert_eq!(v["column"], "doing", "an open item takes the card out of Final");
    b.check(&mut db, "1", 2, true, "a1", None, None).unwrap();
    let v = b.add_items(&mut db, "1", &["item 3".to_string()], "a1", None).unwrap();
    assert_eq!(v["column"], "doing");
    let v = b.rewrite(&mut db, "1", "- [x] item 1\n", "a1", None).unwrap();
    assert_eq!((&v["column"], &v["next"]), (&json!("final"), &json!("publish")));
    assert!(b.audit(&db.conn).unwrap().is_empty(), "the history explains the column");
}

#[test]
fn the_last_tick_of_a_reopened_card_goes_to_final_and_a_card_moved_to_final_stays_there() {
    let (_t, mut db, b) = root();
    for id in ["1", "2"] {
        card(&mut db, &b, id, json!({}), 1);
    }
    b.move_(&mut db, "1", "doing", "a1", None, None, None).unwrap();
    assert_eq!(b.check(&mut db, "1", 1, true, "a1", None, None).unwrap()["column"], "final");
    b.check(&mut db, "2", 1, true, "a1", None, None).unwrap();
    b.move_(&mut db, "2", "doing", "ana", None, None, None).unwrap();
    b.move_(&mut db, "2", "final", "ana", None, None, None).unwrap();
    assert_eq!(b.check(&mut db, "2", 1, false, "ana", None, None).unwrap()["column"], "final", "a column chosen by hand stays");
}

#[test]
fn the_last_tick_of_a_person_closes_the_card() {
    let (_t, mut db, b) = root();
    db.person = true;
    card(&mut db, &b, "1", json!({"next": "publish"}), 1);
    let v = b.check(&mut db, "1", 1, true, "ana", None, None).unwrap();
    assert!(v["column"] == "done" && v.get("next").is_none_or(Value::is_null), "{v:?}");
    let v = b.check(&mut db, "1", 1, false, "ana", None, None).unwrap();
    assert_eq!((&v["column"], &v["next"]), (&json!("todo"), &json!("publish")));
}

#[test]
fn a_person_who_ends_the_wait_of_a_complete_card_closes_it_and_an_agent_leaves_it_in_final() {
    let (_t, mut db, b) = root();
    for (id, person, column) in [("1", true, "done"), ("2", false, "final")] {
        db.person = false;
        card(&mut db, &b, id, json!({}), 1);
        b.check(&mut db, id, 1, true, "a1", None, None).unwrap();
        b.set(&mut db, id, Map::from_iter([("waiting".to_string(), json!("ana"))]), None, "a1", None, None).unwrap();
        db.person = person;
        let (v, _) = b.set(&mut db, id, Map::from_iter([("waiting".to_string(), Value::Null)]), None, "a1", None, None).unwrap();
        assert_eq!(v["column"], column);
    }
    assert!(b.audit(&db.conn).unwrap().is_empty());
}

#[test]
fn a_reopened_card_gets_its_last_next_back() {
    let (_t, mut db, b) = root();
    card(&mut db, &b, "1", json!({"next": "publish"}), 1);
    b.check(&mut db, "1", 1, true, "a1", None, None).unwrap();
    let v = b.move_(&mut db, "1", "done", "a1", None, None, None).unwrap();
    assert!(v.get("next").is_none_or(Value::is_null), "{v:?}");
    let v = b.move_(&mut db, "1", "doing", "a1", None, None, None).unwrap();
    assert_eq!(v["next"], "publish");
    assert!(b.audit(&db.conn).unwrap().is_empty());
}

#[test]
fn finish_without_a_proof_leaves_the_card_in_final_with_its_next_step() {
    let (_t, mut db, b) = root();
    card(&mut db, &b, "1", json!({"next": "publish"}), 2);
    b.claim(&mut db, "1", "a1", "2h", None, None).unwrap();
    let v = b.finish(&mut db, "1", "a1", &[1, 2], None, None, None).unwrap();
    assert_eq!((&v["column"], &v["next"], &v["claimed_by"]), (&json!("final"), &json!("publish"), &Value::Null));
    assert_eq!(kinds(&db, &b, "1"), ["create", "claim", "check", "check", "set", "release"]);
    b.claim(&mut db, "1", "a1", "2h", None, None).unwrap();
    assert_eq!(b.finish(&mut db, "1", "a1", &[1], None, None, None).unwrap()["column"], "final");
    assert!(b.audit(&db.conn).unwrap().is_empty());
}

#[test]
fn finish_closes_a_card_the_last_tick_left_in_final_and_a_next_step_alone_does_not() {
    let (_t, mut db, b) = root();
    card(&mut db, &b, "1", json!({}), 1);
    b.claim(&mut db, "1", "a1", "2h", None, None).unwrap();
    b.check(&mut db, "1", 1, true, "a1", None, None).unwrap();
    let v = b.finish(&mut db, "1", "a1", &[], Some("publish"), None, None).unwrap();
    assert_eq!((&v["column"], &v["next"]), (&json!("final"), &json!("publish")));
    b.claim(&mut db, "1", "a1", "2h", None, None).unwrap();
    b.log_step(&mut db, "1", "a1", &devboard::store::flow::Step { proof: vec!["cargo test: ok".into()], ..Default::default() }, None).unwrap();
    let v = b.finish(&mut db, "1", "a1", &[1], None, None, None).unwrap();
    assert!(v["column"] == "done" && v.get("next").is_none_or(Value::is_null), "{v:?}");
    assert!(b.audit(&db.conn).unwrap().is_empty());
}

#[test]
fn ready_leaves_out_what_an_agent_cannot_start() {
    let (_t, mut db, b) = root();
    card(&mut db, &b, "free", json!({}), 1);
    card(&mut db, &b, "urgent", json!({"priority": 1}), 1);
    card(&mut db, &b, "mine", json!({"priority": 2, "assignee": "agent:a1"}), 1);
    card(&mut db, &b, "person", json!({"assignee": "user"}), 1);
    card(&mut db, &b, "other", json!({"assignee": "agent:a2"}), 1);
    card(&mut db, &b, "blocked", json!({"blocked": "no key"}), 1);
    card(&mut db, &b, "started", json!({"started": true}), 1);
    card(&mut db, &b, "parent", json!({}), 1);
    card(&mut db, &b, "child", json!({"parent": "parent", "assignee": "user"}), 1);
    card(&mut db, &b, "held", json!({}), 1);
    b.claim(&mut db, "held", "a2", "2h", None, None).unwrap();
    card(&mut db, &b, "bare", json!({}), 0);
    assert_eq!(ready(&db, &b), (vec!["urgent".to_string(), "mine".into(), "free".into()], 1));
}

#[test]
fn an_answered_card_is_for_any_agent_unless_it_was_for_one() {
    let (_t, mut db, b) = root();
    card(&mut db, &b, "open", json!({}), 1);
    card(&mut db, &b, "named", json!({"assignee": "agent:a2"}), 1);
    for id in ["open", "named"] {
        b.claim(&mut db, id, "gone", "2h", None, None).unwrap();
        for text in ["Which color?", "Which font?"] {
            b.ask(&mut db, id, text, vec![], "gone", None).unwrap();
        }
        for n in [1, 2] {
            b.reply(&mut db, id, n, "Blue", "human", None).unwrap();
        }
    }
    assert!(ready(&db, &b).0.is_empty(), "who asked still holds them");
    for id in ["open", "named"] {
        b.finish(&mut db, id, "gone", &[], None, None, None).unwrap();
    }
    assert_eq!(ready(&db, &b).0, ["open"]);
    assert_eq!(b.view(&db.conn, "named").unwrap()["assignee"], "agent:a2");
}

#[test]
fn two_agents_never_take_the_same_card() {
    let (t, mut db, b) = root();
    for id in ["1", "2", "3"] {
        card(&mut db, &b, id, json!({}), 1);
    }
    drop(db);
    let runs: Vec<_> = (0..4)
        .map(|i| {
            let (home, b) = (t.path().to_path_buf(), b.clone());
            std::thread::spawn(move || {
                let mut db = Db::open_rw(&home).unwrap();
                b.claim_next(&mut db, &format!("a{i}"), Path::new("/work"), "2h", None).unwrap()
            })
        })
        .collect();
    let got: Vec<Map<String, Value>> = runs.into_iter().filter_map(|r| r.join().unwrap()).collect();
    let ids: HashSet<&str> = got.iter().map(|v| v["id"].as_str().unwrap()).collect();
    assert_eq!((got.len(), ids.len()), (3, 3), "{got:?}");
}

#[test]
fn handing_over_leaves_the_open_items_to_the_person() {
    let (_t, mut db, b) = root();
    card(&mut db, &b, "1", json!({"assignee": "agent:a1"}), 3);
    b.claim_item(&mut db, "1", "a1", "2h", None, 3, None).unwrap();
    assert!(b.hand_over(&mut db, "1", "a1", &[1], " ", None, None).unwrap_err().render().contains("say what to test"));
    b.claim_item(&mut db, "1", "a2", "2h", None, 1, None).unwrap();
    let v = b.hand_over(&mut db, "1", "a1", &[1, 2], " open the Meetings page ", None, None).unwrap();
    assert_eq!((&v["column"], &v["assignee"], &v["next"]), (&json!("final"), &json!("user"), &json!("open the Meetings page")));
    assert_eq!(v["checklist"], json!([3, 2]));
    assert_eq!(v["claimed_by"]["agent"], "a2", "who is there does not stop it and stays");
    b.release(&mut db, "1", "a2", None, None).unwrap();
    db.conn.execute("UPDATE events SET ts = '2026-01-01T10:00:00-03:00'", []).unwrap();
    assert!(b.view(&db.conn, "1").unwrap().get("stale").is_none(), "it waits for the person");
    b.set(&mut db, "1", Map::from_iter([("assignee".to_string(), json!("agent:a1"))]), None, "human", None, None).unwrap();
    db.conn.execute("UPDATE events SET ts = '2026-01-01T10:00:00-03:00'", []).unwrap();
    assert!(b.view(&db.conn, "1").unwrap().get("stale").is_some());
}

#[test]
fn a_blocked_or_done_card_is_not_handed_over() {
    let (_t, mut db, b) = root();
    card(&mut db, &b, "1", json!({"refs": ["page:http://127.0.0.1/a@http://127.0.0.1/b"]}), 2);
    b.claim(&mut db, "1", "a1", "2h", None, None).unwrap();
    assert!(b.hand_over(&mut db, "1", "a1", &[1], "open it", None, None).unwrap_err().render().contains("needs proof before final"));
    assert_eq!(b.view(&db.conn, "1").unwrap()["checklist"], json!([2, 0]), "nothing was written");
    card(&mut db, &b, "3", json!({"blocked": "no key"}), 1);
    b.claim(&mut db, "3", "a1", "2h", None, None).unwrap();
    assert!(b.hand_over(&mut db, "3", "a1", &[1], "open it", None, None).unwrap_err().render().contains("is blocked"));
    card(&mut db, &b, "2", json!({}), 1);
    b.claim(&mut db, "2", "a1", "2h", None, None).unwrap();
    db.person = true;
    b.set(&mut db, "2", Map::from_iter([("status".to_string(), json!("done"))]), None, "human", None, None).unwrap();
    db.person = false;
    assert!(b.hand_over(&mut db, "2", "a1", &[], "open it", None, None).unwrap_err().render().contains("is done"));
}
