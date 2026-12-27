use devboard::cli::fmt::line;
use devboard::cli::track::on_event;
use devboard::store::board::{insert_event, Board};
use devboard::store::db::Db;
use serde_json::{json, Map, Value};
use std::path::Path;

const OLD: &str = "2020-01-01T10:00:00-03:00";

/// Returns the JSON object `v` as a map.
fn obj(v: Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap()
}

/// Returns a data root with board `p` holding the started cards 1 and 2, without a checklist.
fn root() -> (tempfile::TempDir, Db, Board) {
    let t = tempfile::tempdir().unwrap();
    let mut db = Db::open_rw(t.path()).unwrap();
    let b = Board::init(&mut db, "p", "P", &[], None, t.path()).unwrap();
    for id in ["1", "2"] {
        b.add(&mut db, id, "Card", obj(json!({"started": true})), Some(String::new()), "ana", None).unwrap();
    }
    (t, db, b)
}

/// Returns the payload of a Bash call that ran `command` and printed `stdout`.
fn bash(command: &str, stdout: &str) -> Value {
    json!({"tool_name": "Bash", "tool_input": {"command": command}, "tool_response": {"stdout": stdout, "stderr": "", "interrupted": false, "isImage": false}})
}

/// Reports commit `sha` made by session `s1`.
fn commit(home: &Path, sha: &str) {
    on_event(home, "PostToolUse", &bash("git commit -m x", &format!("[main {sha}] work\n 1 file changed\n")), "s1").unwrap();
}

/// Returns the entries devboard wrote on its own (commits and subagents) of card `cid`.
fn autos(db: &Db, b: &Board, cid: &str) -> Vec<Map<String, Value>> {
    b.events(&db.conn, cid).unwrap().into_iter().filter(|e| e.get("auto").is_some_and(Value::is_string)).collect()
}

/// Returns the value of `next` stored on card `cid`.
fn next_of(db: &Db, b: &Board, cid: &str) -> Option<Value> {
    b.read_card(&db.conn, cid).unwrap().0.get("next").cloned()
}

/// Stores card `cid` as started, with events of the given (kind, auto) all written in 2020.
fn old_card(db: &mut Db, b: &Board, cid: &str, evs: &[(&str, Option<&str>)]) {
    db.write(|ctx| {
        b.store_card(ctx, &obj(json!({"id": cid, "title": "Old", "started": true, "updated": OLD})))?;
        for (kind, auto) in evs {
            let mut ev = obj(json!({"ts": OLD, "by": "ana", "kind": kind}));
            if let Some(a) = auto {
                ev.insert("auto".into(), json!(a));
            }
            insert_event(&ctx.tx, "p", cid, &ev, None)?;
        }
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_commit_is_recorded_once_on_the_held_card() {
    let (t, mut db, b) = root();
    b.hold(&mut db, "1", "claude-s1", "s1").unwrap();
    let before = b.view(&db.conn, "1").unwrap();
    commit(t.path(), "1a2b3c4");
    commit(t.path(), "1a2b3c4");
    commit(t.path(), "1a2b3c4d5");
    let evs = autos(&db, &b, "1");
    assert_eq!(evs.len(), 1, "{evs:?}");
    let e = &evs[0];
    assert_eq!((&e["kind"], &e["note"], &e["auto"], &e["sha"], &e["by"], &e["session"]), (&json!("note"), &json!("commit 1a2b3c4: work"), &json!("commit"), &json!("1a2b3c4"), &json!("claude-s1"), &json!("s1")));
    let after = b.view(&db.conn, "1").unwrap();
    for k in ["etag", "updated", "column", "progress", "claimed_by"] {
        assert_eq!(before[k], after[k], "{k}");
    }
    assert!(autos(&db, &b, "2").is_empty());
}

#[test]
fn a_commit_that_names_a_card_updates_its_situation() {
    let (t, mut db, b) = root();
    for (id, title) in [("1-m03", "M03 = U08 · Two tabs make two meetings"), ("1-l02", "L02 · A secret in the log"), ("a-f31", "F31 · one"), ("b-f31", "F31 · other")] {
        b.add(&mut db, id, title, obj(json!({"next": "fix it"})), Some(String::new()), "ana", None).unwrap();
    }
    let say = |session: &str, sha: &str, subject: &str| on_event(t.path(), "PostToolUse", &bash("git commit -m x", &format!("[main {sha}] {subject}\n")), session).unwrap();
    say("s1", "1111111", "fix M03");
    assert!(autos(&db, &b, "1-m03").is_empty(), "a code alone needs a board the session works on");
    say("s1-long-name", "2222222", "fix p:1-l02");
    assert_eq!((&autos(&db, &b, "1-l02")[0]["by"], &b.view(&db.conn, "1-l02").unwrap()["situation"]), (&json!("claude-s1-long-"), &json!("commit 2222222: fix p:1-l02")));
    b.hold(&mut db, "1", "claude-s1", "s1").unwrap();
    say("s1", "3333333", "fix(meetings): U08 and F31");
    say("s1", "3333333", "fix(meetings): U08 and F31");
    let v = b.view(&db.conn, "1-m03").unwrap();
    assert_eq!((&v["situation"], &v["next"], &v["column"]), (&json!("commit 3333333: fix(meetings): U08 and F31"), &json!("fix it"), &json!("todo")));
    assert_eq!((autos(&db, &b, "1-m03").len(), autos(&db, &b, "1").len()), (1, 1));
    assert!(autos(&db, &b, "a-f31").is_empty() && autos(&db, &b, "b-f31").is_empty(), "a code of two open cards names none");
}

#[test]
fn several_commits_and_git_dash_c_are_recorded() {
    let (t, mut db, b) = root();
    b.hold(&mut db, "1", "claude-s1", "s1").unwrap();
    on_event(t.path(), "PostToolUse", &bash("git -C /other/repo commit -m a && git -C /other/repo commit -m b", "[main 1111111] a\n[main 2222222] b\n"), "s1").unwrap();
    let notes: Vec<Value> = autos(&db, &b, "1").iter().map(|e| e["note"].clone()).collect();
    assert_eq!(notes, [json!("commit 1111111: a"), json!("commit 2222222: b")]);
}

#[test]
fn a_failed_commit_and_a_session_without_a_card_record_nothing() {
    let (t, mut db, b) = root();
    commit(t.path(), "1a2b3c4");
    b.hold(&mut db, "1", "claude-s2", "s2").unwrap();
    commit(t.path(), "1a2b3c4");
    on_event(t.path(), "PostToolUse", &bash("git commit -m x", "nothing to commit, working tree clean"), "s2").unwrap();
    on_event(t.path(), "PostToolUse", &bash("git commit -m x", "[main 1a2b3c4] x"), "").unwrap();
    on_event(t.path(), "Stop", &bash("git commit -m x", "[main 1a2b3c4] x"), "s2").unwrap();
    assert!(autos(&db, &b, "1").is_empty());
    let empty = tempfile::tempdir().unwrap();
    commit(empty.path(), "1a2b3c4");
    assert!(!empty.path().join("devboard.db").exists());
}

#[test]
fn with_several_held_cards_the_last_one_the_session_worked_on_gets_the_entry() {
    let (t, mut db, b) = root();
    b.hold(&mut db, "1", "claude-s1", "s1").unwrap();
    b.hold(&mut db, "2", "claude-s1", "s1").unwrap();
    commit(t.path(), "1111111");
    assert_eq!((autos(&db, &b, "1").len(), autos(&db, &b, "2").len()), (0, 1));
    db.write(|ctx| b.append_event(ctx, "1", "claude-s1", "note", None, Some("back here"), vec![("session", json!("s1"))], None)).unwrap();
    commit(t.path(), "2222222");
    assert_eq!((autos(&db, &b, "1").len(), autos(&db, &b, "2").len()), (0, 2), "a note is not work");
    db.write(|ctx| b.append_event(ctx, "1", "claude-s1", "set", None, None, vec![("session", json!("s1"))], None)).unwrap();
    commit(t.path(), "3333333");
    commit(t.path(), "4444444");
    assert_eq!((autos(&db, &b, "1").len(), autos(&db, &b, "2").len()), (2, 2));
}

#[test]
fn a_finished_subagent_leaves_one_short_line() {
    let (t, mut db, b) = root();
    b.hold(&mut db, "1", "claude-s1", "s1").unwrap();
    let long = format!("{}\nsecond line", "x".repeat(400));
    on_event(t.path(), "SubagentStop", &json!({"agent_type": "Explore", "last_assistant_message": long}), "s1").unwrap();
    let evs = autos(&db, &b, "1");
    assert_eq!(evs.len(), 1);
    let note = evs[0]["note"].as_str().unwrap();
    assert!(note.starts_with("subagent Explore: xxx") && !note.contains('\n'), "{note}");
    assert_eq!(note.chars().count(), 200);
    assert_eq!(evs[0]["auto"], "subagent");
    assert!(!evs[0].contains_key("sha"));
}

#[test]
fn a_subagent_without_a_type_writes_nothing() {
    let (t, mut db, b) = root();
    b.hold(&mut db, "1", "claude-s1", "s1").unwrap();
    for p in [json!({"last_assistant_message": "Aprovado, pode lançar"}), json!({"agent_type": "", "last_assistant_message": "<summary>"}), json!({"agent_type": "  "})] {
        on_event(t.path(), "SubagentStop", &p, "s1").unwrap();
    }
    let n: i64 = db.conn.query_row("SELECT count(*) FROM events WHERE instr(line, 'subagent') > 0", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 0);
}

#[test]
fn stored_words_of_a_subagent_without_a_type_are_never_read() {
    let (_t, mut db, b) = root();
    db.write(|ctx| {
        for (note, auto) in [("subagent: publica agora", Some("subagent")), ("subagent", Some("subagent")), ("subagent Explore: achei", Some("subagent")), ("subagent: dito por mim", None)] {
            let extra = auto.map(|a| ("auto", json!(a))).into_iter().collect();
            b.append_event(ctx, "1", "claude-s1", "note", None, Some(note), extra, None)?;
        }
        Ok(())
    })
    .unwrap();
    let notes = |evs: Vec<Map<String, Value>>| {
        let mut n: Vec<String> = evs.iter().filter(|e| e["kind"] == "note").map(|e| e["note"].as_str().unwrap().to_string()).collect();
        n.sort();
        n
    };
    let real = ["subagent Explore: achei", "subagent: dito por mim"];
    assert_eq!(notes(b.events(&db.conn, "1").unwrap()), real);
    assert_eq!(notes(b.history(&db.conn, 0).unwrap()), real);
    let shown = b.detail(&db.conn, "1", 0).unwrap()["events"].to_string();
    assert!(!shown.contains("publica agora") && shown.contains("achei"), "{shown}");
    let found = devboard::query::search_deep(&db, &devboard::query::parse("publica").unwrap()).unwrap();
    assert!(found.is_empty());
    let kept: i64 = db.conn.query_row("SELECT count(*) FROM events WHERE kind = 'note'", [], |r| r.get(0)).unwrap();
    assert_eq!(kept, 4, "the history keeps every row");
}

#[test]
fn three_commits_make_the_card_stale_until_a_deliberate_note() {
    let (t, mut db, b) = root();
    b.hold(&mut db, "1", "claude-s1", "s1").unwrap();
    commit(t.path(), "1111111");
    commit(t.path(), "2222222");
    assert!(!b.view(&db.conn, "1").unwrap().contains_key("stale"));
    commit(t.path(), "3333333");
    let v = b.view(&db.conn, "1").unwrap();
    assert_eq!((&v["stale"]["why"], &v["stale"]["commits"]), (&json!("commits"), &json!(3)));
    assert!(v["stale"]["since"].is_string());
    assert!(line(&v).ends_with(" | stale") || line(&v).contains(" | stale |"), "{}", line(&v));
    let all = b.cards(&db.conn).unwrap();
    assert_eq!(all[0]["stale"], v["stale"]);
    assert!(!all[1].contains_key("stale"));
    assert_eq!(b.detail(&db.conn, "1", 0).unwrap()["stale"], v["stale"]);
    b.note(&mut db, "1", "where it stands", "ana", None).unwrap();
    let v = b.view(&db.conn, "1").unwrap();
    assert!(!v.contains_key("stale"));
    assert!(!line(&v).contains("stale"));
}

#[test]
fn a_note_is_the_last_update_of_its_card() {
    let (_t, mut db, b) = root();
    for cid in ["3", "4"] {
        old_card(&mut db, &b, cid, &[("create", None)]);
        assert_eq!(b.view(&db.conn, cid).unwrap()["updated"], OLD);
    }
    b.note(&mut db, "3", "where it stands", "ana", None).unwrap();
    b.set(&mut db, "4", Map::new(), Some("where it stands"), "ana", None, None).unwrap();
    for cid in ["3", "4"] {
        assert_ne!(b.view(&db.conn, cid).unwrap()["updated"], OLD, "{cid}");
    }
}

#[test]
fn a_quiet_card_is_stale_only_while_open_and_a_claim_does_not_count() {
    let (_t, mut db, b) = root();
    old_card(&mut db, &b, "3", &[("create", None)]);
    b.hold(&mut db, "3", "claude-s1", "s1").unwrap();
    assert_eq!(b.view(&db.conn, "3").unwrap()["stale"], json!({"why": "silent", "since": OLD}));
    old_card(&mut db, &b, "4", &[("create", None), ("note", Some("commit")), ("note", Some("commit")), ("note", Some("commit"))]);
    assert_eq!(b.view(&db.conn, "4").unwrap()["stale"], json!({"why": "commits", "commits": 3, "since": OLD}));
    db.write(|ctx| {
        b.store_card(ctx, &obj(json!({"id": "3", "title": "Old", "updated": OLD})))?;
        b.store_card(ctx, &obj(json!({"id": "4", "title": "Old", "status": "done", "updated": OLD})))
    })
    .unwrap();
    assert!(!b.view(&db.conn, "3").unwrap().contains_key("stale"), "a card to do is never stale");
    assert!(!b.view(&db.conn, "4").unwrap().contains_key("stale"), "a done card is never stale");
}

#[test]
fn closing_a_card_clears_its_next_on_every_path() {
    let (_t, mut db, b) = root();
    let ready = |db: &mut Db, id: &str, md: &str| {
        b.add(db, id, "Card", obj(json!({"started": true, "next": "ship it"})), Some(md.to_string()), "ana", None).unwrap();
    };
    for id in ["10", "11", "12"] {
        ready(&mut db, id, "");
    }
    b.set(&mut db, "10", obj(json!({"status": "done"})), None, "ana", None, None).unwrap();
    b.move_(&mut db, "11", "done", "ana", None, None, Some(json!(1))).unwrap();
    b.set(&mut db, "12", obj(json!({"progress": 100})), None, "ana", None, None).unwrap();
    db.person = true;
    ready(&mut db, "13", "- [ ] a\n");
    ready(&mut db, "14", "- [ ] a\n");
    b.check(&mut db, "13", 1, true, "ana", None, None).unwrap();
    b.rewrite(&mut db, "14", "- [x] a\n", "ana", None).unwrap();
    for id in ["10", "11", "12", "13", "14"] {
        assert_eq!(next_of(&db, &b, id), None, "{id}");
        let last = b.events(&db.conn, id).unwrap().pop().unwrap();
        assert_eq!((&last["kind"], &last["changes"]["next"]), (&json!("set"), &json!(["ship it", null])), "{id}");
    }
    assert!(b.audit(&db.conn).unwrap().is_empty(), "the history still explains every field");
}

#[test]
fn a_write_that_does_not_finish_the_card_keeps_next_and_old_done_cards_only_hide_it() {
    let (_t, mut db, b) = root();
    b.set(&mut db, "1", obj(json!({"next": "ship it", "progress": 50})), None, "ana", None, None).unwrap();
    b.move_(&mut db, "1", "final", "ana", None, None, None).unwrap();
    assert_eq!(next_of(&db, &b, "1"), Some(json!("ship it")));
    assert!(line(&b.view(&db.conn, "1").unwrap()).contains("next: ship it"));
    db.write(|ctx| b.store_card(ctx, &obj(json!({"id": "2", "title": "Old", "status": "done", "next": "ship it"})))).unwrap();
    let v = b.view(&db.conn, "2").unwrap();
    assert_eq!(v["next"], "ship it");
    assert!(!line(&v).contains("next:"), "{}", line(&v));
}

#[test]
fn automatic_entries_travel_through_the_sync_and_stale_does_not() {
    let (t, mut db, b) = root();
    b.hold(&mut db, "1", "claude-s1", "s1").unwrap();
    for sha in ["1111111", "2222222", "3333333"] {
        commit(t.path(), sha);
    }
    let sent = devboard::sync::changes(&db, "p", 0, &mut { devboard::sync::ROOM }).unwrap();
    assert!(sent["cards"].as_array().unwrap().iter().all(|c| c["card"].get("stale").is_none()));
    let other = tempfile::tempdir().unwrap();
    let mut db2 = Db::open_rw(other.path()).unwrap();
    devboard::sync::merge(&mut db2, "p", &sent, 0).unwrap();
    let b2 = Board::open(&db2.conn, other.path(), "p").unwrap();
    assert_eq!(autos(&db2, &b2, "1"), autos(&db, &b, "1"));
    let (v, v2) = (b.view(&db.conn, "1").unwrap(), b2.view(&db2.conn, "1").unwrap());
    assert_eq!((&v["etag"], &v["stale"]), (&v2["etag"], &v2["stale"]));
    assert_eq!(v2["stale"]["commits"], 3);
}
