use std::path::Path;
use std::process::Command;

/// Runs the devboard binary as agent `claude-t` with DEVBOARD_HOME = `home` and board `p`, notices and agent sessions off; returns (stdout, stderr, exit code).
fn dev(home: &Path, args: &[&str]) -> (String, String, i32) {
    let mut c = Command::new(env!("CARGO_BIN_EXE_devboard"));
    c.args(args).args(["--board", "p"]).env("DEVBOARD_HOME", home).env("DEVBOARD_NOTIFY", "0").env("DEVBOARD_AGENT", "claude-t");
    for k in ["DEVBOARD_ROLLOUTS", "DEVBOARD_LANG", "DEVBOARD_TEMPLATE", "BOARD_ACTOR", "DEVBOARD_NOW", "DEVBOARD_SESSION", "CLAUDE_CODE_HOST_SESSION_ID", "CLAUDE_CODE_REMOTE_SESSION_ID"] {
        c.env_remove(k);
    }
    let o = c.output().unwrap();
    (String::from_utf8_lossy(&o.stdout).into(), String::from_utf8_lossy(&o.stderr).into(), o.status.code().unwrap_or(-1))
}

/// Returns a home with board `p` holding card 1, made from the default template (no checklist item).
fn board() -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    let mut c = Command::new(env!("CARGO_BIN_EXE_devboard"));
    c.args(["init", "p", "--title", "P"]).env("DEVBOARD_HOME", t.path()).env("DEVBOARD_NOTIFY", "0").env_remove("DEVBOARD_TEMPLATE").env_remove("DEVBOARD_LANG");
    assert!(c.output().unwrap().status.success());
    assert_eq!(dev(t.path(), &["add", "1", "--title", "Login"]).2, 0);
    t
}

#[test]
fn claim_and_start_refuse_a_card_without_checklist_and_show_how_to_write_one() {
    let t = board();
    let h = t.path();
    let (_, err, code) = dev(h, &["claim", "1"]);
    assert_ne!(code, 0);
    assert!(err.contains("card 1 has no checklist") && err.contains("devboard set 1 --item") && err.contains("--sem-checklist"), "{err}");
    let (_, err, code) = dev(h, &["set", "1", "--start"]);
    assert_ne!(code, 0, "--start is refused too");
    assert!(err.contains("card 1 has no checklist"), "{err}");
    let (show, _, _) = dev(h, &["show", "1", "--json"]);
    assert!(show.contains("\"claimed_by\": null") && !show.contains("\"started\": true"), "nothing was written: {show}");
    let (out, err, code) = dev(h, &["set", "1", "--item", "login refuses a wrong password (cargo test --test login)", "--item", "page shows the error", "--start"]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("doing"), "{out}");
    let (out, err, code) = dev(h, &["claim", "1"]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("checklist:\n  1 [ ] login refuses a wrong password (cargo test --test login)\n  2 [ ] page shows the error"), "claim shows the checklist: {out}");
}

/// Runs the binary like `dev`, as session `who` and its agent `claude-<who>`.
fn by(home: &Path, who: &str, args: &[&str]) -> (String, String) {
    let mut c = Command::new(env!("CARGO_BIN_EXE_devboard"));
    c.args(args).args(["--board", "p"]).env("DEVBOARD_HOME", home).env("DEVBOARD_NOTIFY", "0").env("DEVBOARD_AGENT", format!("claude-{who}")).env("DEVBOARD_SESSION", who);
    let o = c.output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    (String::from_utf8_lossy(&o.stdout).into(), String::from_utf8_lossy(&o.stderr).into())
}

#[test]
fn a_whole_text_over_lines_nobody_read_tells_what_it_took_out() {
    let t = board();
    let h = t.path();
    by(h, "ana", &["text", "1", "--set", "# Login\n\n## Notes\n\nfrom ana\n"]);
    by(h, "bia", &["text", "1", "--section", "Notes", "--add", "from bia"]);
    let (_, err) = by(h, "ana", &["text", "1", "--set", "# Login\n\n## Notes\n\nfrom ana, again\n"]);
    assert!(err.contains("claude-bia wrote: from bia") && err.contains("bring it back:") && !err.contains("wrote: from ana"), "{err}");
    by(h, "bia", &["text", "1", "--section", "Notes", "--add", "from bia, later"]);
    by(h, "ana", &["text", "1"]);
    let (_, err) = by(h, "ana", &["text", "1", "--set", "# Login\n\n## Notes\n\nfrom ana\n"]);
    assert!(!err.contains("later"), "what one read and took out is no surprise: {err}");
}

#[test]
fn a_whole_text_over_lines_of_another_session_of_the_same_agent_tells_what_it_took_out() {
    let t = board();
    let h = t.path();
    let write = |session: Option<&str>, args: &[&str]| {
        let mut c = Command::new(env!("CARGO_BIN_EXE_devboard"));
        c.args(args).args(["--board", "p"]).env("DEVBOARD_HOME", h).env("DEVBOARD_NOTIFY", "0").env("DEVBOARD_AGENT", "claude").env_remove("DEVBOARD_LANG");
        for k in ["DEVBOARD_SESSION", "CLAUDE_CODE_HOST_SESSION_ID", "CLAUDE_CODE_REMOTE_SESSION_ID"] {
            c.env_remove(k);
        }
        let o = c.envs(session.map(|s| ("DEVBOARD_SESSION", s))).output().unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8_lossy(&o.stderr).into_owned()
    };
    write(Some("s1"), &["text", "1", "--set", "# Login\n\n## Notes\n\nfrom one\n"]);
    write(Some("s2"), &["text", "1", "--section", "Notes", "--add", "from two"]);
    let err = write(Some("s1"), &["text", "1", "--set", "# Login\n\n## Notes\n\nfrom one, again\n"]);
    assert!(err.contains("claude wrote: from two") && !err.contains("wrote: from one"), "{err}");
    write(None, &["text", "1", "--section", "Notes", "--add", "from nowhere"]);
    let err = write(Some("s1"), &["text", "1", "--set", "# Login\n\n## Notes\n\nfrom one, last\n"]);
    assert!(!err.contains("from nowhere") && !err.contains("wrote: from one"), "no session on one side, or its own lines: {err}");
}

#[test]
fn sem_checklist_lets_the_claim_through_and_logs_why() {
    let t = board();
    let h = t.path();
    let (_, err, code) = dev(h, &["claim", "1", "--sem-checklist", "only a rename"]);
    assert_eq!(code, 0, "{err}");
    let (hist, _, _) = dev(h, &["history"]);
    assert!(hist.contains("claude-t no_checklist only a rename"), "{hist}");
    assert_eq!(dev(h, &["release", "1"]).2, 0);
    assert_eq!(dev(h, &["claim", "1"]).2, 0, "the reason stays on the card");
}

#[test]
fn a_done_card_is_not_claimed_until_it_is_reopened() {
    let t = board();
    let h = t.path();
    assert_eq!(dev(h, &["set", "1", "--item", "the form opens (open /login)"]).2, 0);
    let (out, _, code) = dev(h, &["check", "1", "1"]);
    assert!(code == 0 && out.contains("column todo → final") && out.contains("not done") && out.contains("devboard move 1 done --board p"), "{out}");
    assert_eq!(dev(h, &["move", "1", "done"]).2, 0);
    for force in [&["claim", "1"][..], &["claim", "1", "--force"]] {
        let (_, err, code) = dev(h, force);
        assert!(code == 2 && err.contains("card 1 is done") && err.contains("devboard move 1 doing --board p"), "{code} {err}");
    }
    assert!(!dev(h, &["history"]).0.contains(" claim"), "nothing was written");
    assert_eq!(dev(h, &["move", "1", "doing"]).2, 0);
    let (out, err, code) = dev(h, &["claim", "1"]);
    assert!(code == 0 && out.contains("claimed: claude-t"), "{out}{err}");
}

#[test]
fn final_and_done_refuse_open_items_unless_a_divergence_names_them() {
    let t = board();
    let h = t.path();
    assert_eq!(dev(h, &["set", "1", "--item", "a", "--item", "b"]).2, 0);
    assert_eq!(dev(h, &["check", "1", "1"]).2, 0);
    let (_, err, code) = dev(h, &["move", "1", "final"]);
    assert_ne!(code, 0);
    assert!(err.contains("open checklist items before final: #2 b") && err.contains("devboard diverge 1 --item <n>"), "{err}");
    assert_ne!(dev(h, &["move", "1", "done"]).2, 0);
    assert_ne!(dev(h, &["diverge", "1", "b: out of scope", "--item", "3"]).2, 0, "an item that does not exist");
    assert_eq!(dev(h, &["diverge", "1", "b: out of scope", "--item", "2"]).2, 0);
    let (_, err, code) = dev(h, &["move", "1", "final"]);
    assert!(code != 0 && err.contains("divergence waiting for the person"), "the person answers first: {err}");
    let (out, _, code) = dev(h, &["reply", "1", "1", "ok", "--by", "human"]);
    assert!(code == 0 && out.contains("to confirm"), "{out}");
    assert_ne!(dev(h, &["move", "1", "final"]).2, 0, "nobody typed that");
    devboard::cli::heard::keep(h, "s1", "Pode entregar sem o item dois").unwrap();
    assert_eq!(dev(h, &["reply", "1", "1", "pode entregar sem o item dois"]).2, 0);
    let (_, err, code) = dev(h, &["move", "1", "final"]);
    assert_eq!(code, 0, "{err}");
}

#[test]
fn an_apply_batch_starts_a_card_only_with_a_checklist() {
    let t = board();
    let h = t.path();
    let ops = h.join("ops.json");
    std::fs::write(&ops, r#"{"board": "p", "ops": [{"op": "set", "card": "1", "changes": {"started": true}}]}"#).unwrap();
    let (_, err, code) = dev(h, &["apply", &ops.to_string_lossy()]);
    assert!(code != 0 && err.contains("has no checklist"), "{err}");
    std::fs::write(&ops, r#"{"board": "p", "ops": [{"op": "set", "card": "1", "items": ["a"], "changes": {"started": true}}]}"#).unwrap();
    let (_, err, code) = dev(h, &["apply", &ops.to_string_lossy()]);
    assert_eq!(code, 0, "{err}");
    let (show, _, _) = dev(h, &["show", "1", "--json"]);
    assert!(show.contains("- [ ] a") && show.contains("\"started\": true"), "{show}");
}

#[test]
fn add_start_refuses_a_card_without_checklist_unless_its_text_has_items_or_a_reason() {
    let t = board();
    let h = t.path();
    let (_, err, code) = dev(h, &["add", "2", "--title", "Logout", "--start"]);
    assert_ne!(code, 0);
    assert!(err.contains("card 2 has no checklist") && err.contains("--md-file") && err.contains("--sem-checklist"), "{err}");
    let (_, _, code) = dev(h, &["show", "2"]);
    assert_ne!(code, 0, "nothing was written");
    let md = h.join("card.md");
    std::fs::write(&md, "# Logout\n\n## Checklist\n\n- [ ] logout ends the session (cargo test --test logout)\n").unwrap();
    let (out, err, code) = dev(h, &["add", "2", "--title", "Logout", "--start", "--md-file", &md.to_string_lossy()]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("doing"), "{out}");
    let (_, err, code) = dev(h, &["add", "3", "--title", "Rename", "--start", "--sem-checklist", "only a rename"]);
    assert_eq!(code, 0, "{err}");
    let (hist, _, _) = dev(h, &["history"]);
    assert!(hist.contains("claude-t no_checklist only a rename"), "{hist}");
}

#[test]
fn an_apply_batch_adds_a_started_card_only_with_a_checklist() {
    let t = board();
    let h = t.path();
    let ops = h.join("ops.json");
    std::fs::write(&ops, r#"{"board": "p", "ops": [{"op": "add", "card": "2", "title": "Logout", "fields": {"started": true}}]}"#).unwrap();
    let (_, err, code) = dev(h, &["apply", &ops.to_string_lossy()]);
    assert!(code != 0 && err.contains("card \"2\" has no checklist"), "{err}");
    std::fs::write(&ops, r##"{"board": "p", "ops": [{"op": "add", "card": "2", "title": "Logout", "md": "# Logout\n\n## Checklist\n\n- [ ] a\n", "fields": {"started": true}}]}"##).unwrap();
    let (_, err, code) = dev(h, &["apply", &ops.to_string_lossy()]);
    assert_eq!(code, 0, "{err}");
    let (show, _, _) = dev(h, &["show", "2", "--json"]);
    assert!(show.contains("\"started\": true"), "{show}");
    std::fs::write(&ops, r#"{"board": "p", "ops": [{"op": "add", "card": "3", "title": "Rename", "fields": {"started": true}, "no_checklist": "only a rename"}]}"#).unwrap();
    let (_, err, code) = dev(h, &["apply", &ops.to_string_lossy()]);
    assert_eq!(code, 0, "{err}");
    let (hist, _, _) = dev(h, &["history"]);
    assert!(hist.contains("claude-t no_checklist only a rename"), "{hist}");
}

#[test]
fn a_bare_list_of_ops_runs_on_the_board_of_the_command() {
    let t = board();
    let h = t.path();
    let file = h.join("ops.json");
    let path = file.to_string_lossy().into_owned();
    std::fs::write(&file, r#"[{"op": "add", "card": "a", "title": "A"}]"#).unwrap();
    let (out, err, code) = dev(h, &["apply", &path]);
    assert!(code == 0 && out.starts_with("applied 1 op(s) to board p"), "{out}{err}");
    std::fs::write(&file, r#"{"board": "u", "ops": [{"op": "add", "card": "b", "title": "B"}]}"#).unwrap();
    let (_, err, code) = dev(h, &["apply", &path]);
    assert!(code == 2 && err.contains(r#"is for board "u" but --board says "p"; nothing was written"#), "{err}");
}

#[test]
fn a_batch_names_every_card_that_already_exists() {
    let t = board();
    let h = t.path();
    let file = h.join("ops.json");
    let add = |ids: &[&str]| {
        let ops: Vec<serde_json::Value> = ids.iter().map(|c| serde_json::json!({"op": "add", "card": c, "title": "X"})).collect();
        std::fs::write(&file, serde_json::Value::from(ops).to_string()).unwrap();
        dev(h, &["apply", &file.to_string_lossy()])
    };
    let (_, err, code) = add(&["n", "1", "n"]);
    assert!(code == 2 && err.contains(r#"op 2: card "1" already exists: "Login", in column todo (see it: devboard show 1 --board p"#), "{err}");
    assert!(err.contains(r#"op 3: card "n" is already added by op 1 of this batch"#) && err.contains("nothing was written: 2 cards"), "{err}");
    assert_ne!(dev(h, &["show", "n"]).2, 0);
    let (_, err, _) = add(&["n", "1"]);
    assert!(err.starts_with("nothing was written\nerror: op 2: card \"1\" already exists"), "{err}");
}

#[test]
fn an_item_text_is_corrected_by_command_and_by_apply_without_changing_its_tick() {
    let t = board();
    let h = t.path();
    assert_eq!(dev(h, &["set", "1", "--item", "opens in Exel", "--item", "keeps accents"]).2, 0);
    assert_eq!(dev(h, &["check", "1", "1"]).2, 0);
    let (_, err, code) = dev(h, &["set", "1", "--item-text", "1", "opens in Excel", "--item-text", "2", "keeps ç and ã"]);
    assert_eq!(code, 0, "{err}");
    let (show, _, _) = dev(h, &["show", "1", "--json"]);
    let show = show.replace("\\r", "");
    assert!(show.contains("- [x] opens in Excel\\n- [ ] keeps ç and ã"), "{show}");
    let (hist, _, _) = dev(h, &["history"]);
    assert!(hist.contains("claude-t items 1: opens in Exel → opens in Excel"), "{hist}");
    for bad in [&["set", "1", "--item-text", "1", "x", "--item-text", "9", "y"][..], &["set", "1", "--item-text", "one", "x"], &["set", "1", "--item-text", "1", " "]] {
        assert_ne!(dev(h, bad).2, 0, "{bad:?}");
    }
    let ops = h.join("ops.json");
    let apply = |v: &str| {
        std::fs::write(&ops, format!(r#"[{{"op": "set", "card": "1", "item_text": {v}}}]"#)).unwrap();
        dev(h, &["apply", &ops.to_string_lossy()])
    };
    for bad in [r#"{"3": "x"}"#, r#"{"a": "x"}"#, r#"{"1": 2}"#, r#"["x"]"#] {
        assert_ne!(apply(bad).2, 0, "{bad}");
    }
    assert!(dev(h, &["show", "1", "--json"]).0.contains("- [x] opens in Excel"), "nothing was written");
    let (_, err, code) = apply(r#"{"2": "keeps accents"}"#);
    assert_eq!(code, 0, "{err}");
    assert!(dev(h, &["show", "1", "--json"]).0.contains("- [ ] keeps accents"));
}

#[test]
fn an_item_is_taken_out_and_the_history_keeps_it() {
    let t = board();
    let h = t.path();
    assert_eq!(dev(h, &["item", "1", "a", "b", "c", "d", "e"]).2, 0);
    assert_eq!(dev(h, &["diverge", "1", "e: outra", "--item", "5"]).2, 0);
    devboard::cli::heard::keep(h, "s1", "aceito entregar sem isso").unwrap();
    assert_eq!(dev(h, &["reply", "1", "1", "aceito entregar sem isso"]).2, 0);
    assert_ne!(dev(h, &["item", "1", "--remove", "2", "9"]).2, 0);
    assert_ne!(dev(h, &["item", "1", "--remove", "1-5"]).2, 0, "a checklist never ends up empty");
    assert!(dev(h, &["show", "1", "--json"]).0.contains("- [ ] b"), "nothing was written");
    let (out, err, code) = dev(h, &["item", "1", "--remove", "2", "4"]);
    assert!(code == 0 && out.contains("removed item 2: b") && out.contains("removed item 4: d") && out.contains("3 item(s) left"), "{out}{err}");
    let show = dev(h, &["show", "1"]).0;
    assert!(show.contains("#1 a") && show.contains("#2 c") && show.contains("#3 e") && !show.contains("] #4"), "{show}");
    assert!(dev(h, &["history"]).0.contains("claude-t items - b"));
    let (_, err, code) = dev(h, &["check", "1", "1", "2"]);
    assert_eq!(code, 0, "{err}");
    let (_, err, code) = dev(h, &["move", "1", "done"]);
    assert_eq!(code, 0, "the accepted divergence follows its item: {err}");
}

#[test]
fn a_write_answers_with_what_changed() {
    let t = board();
    let h = t.path();
    assert_eq!(dev(h, &["set", "1", "--next", "ship", "--priority", "2"]).0, "saved · next: ship · priority: 2\n");
    assert_eq!(dev(h, &["set", "1", "--next", "ship"]).0, "nothing changed\n");
    assert_eq!(dev(h, &["set", "1", "--next", ""]).0, "saved · next: —\n");
    assert!(dev(h, &["item", "1", "a", "b"]).0.starts_with("saved · new item 1, 2"));
    let out = dev(h, &["check", "1", "1"]).0;
    assert!(out.starts_with("saved · column todo → doing · ticked 1 of 2 · next item 2: b"), "{out}");
    assert_eq!(dev(h, &["move", "1", "blocked"]).0, "saved · card 1 · column doing → blocked\n");
    assert!(dev(h, &["move", "1", "doing", "--json"]).0.contains("doing    50%"), "scripts get the card line");
}

#[test]
fn a_complete_card_whose_wait_ends_stays_in_final_and_keeps_its_next_step() {
    let t = board();
    let h = t.path();
    assert_eq!(dev(h, &["item", "1", "a"]).2, 0);
    assert_eq!(dev(h, &["check", "1", "1"]).2, 0);
    for (stop, go) in [("--wait", "--unwait"), ("--block", "--unblock")] {
        assert_eq!(dev(h, &["set", "1", stop, "ana"]).2, 0);
        assert!(dev(h, &["show", "1", "--json"]).0.contains("\"column\": \"blocked\""));
        let (_, err, code) = dev(h, &["set", "1", go, "--next", "ask for the review"]);
        assert_eq!(code, 0, "{err}");
        let show = dev(h, &["show", "1", "--json"]).0;
        assert!(show.contains("\"column\": \"final\"") && show.contains("\"next\": \"ask for the review\""), "{go}: {show}");
    }
    assert_eq!(dev(h, &["move", "1", "done"]).2, 0);
}

#[test]
fn show_keeps_items_out_of_the_events_and_lists_those_of_one_agent() {
    let t = board();
    let h = t.path();
    assert_eq!(dev(h, &["item", "1", "a", "b", "--by", "ana"]).2, 0);
    assert_eq!(dev(h, &["item", "1", "c"]).2, 0);
    assert_eq!(dev(h, &["check", "1", "2"]).2, 0);
    assert_eq!(dev(h, &["note", "1", "proof in the file"]).2, 0);
    let out = dev(h, &["show", "1"]).0;
    let events = out.split("--- events\n").nth(1).unwrap();
    assert!(events.contains("note proof in the file") && !events.contains(" check ") && !events.contains(" items ") && events.contains("3 event(s) left out"), "{out}");
    assert!(dev(h, &["show", "1", "--events", "0"]).0.contains(" check [x] b"));
    let out = dev(h, &["show", "1", "--mine"]).0;
    assert!(out.contains("2 of 3 item(s) yours") && out.contains("- [x] #2 b\n") && out.contains("- [ ] #3 c\n") && !out.contains("#1"), "{out}");
}

#[test]
fn a_note_is_corrected_and_the_history_keeps_both() {
    let t = board();
    let h = t.path();
    for n in ["porta 8080", "porta 9090", "pronto"] {
        assert_eq!(dev(h, &["note", "1", n]).2, 0);
    }
    assert_ne!(dev(h, &["note", "1", "x", "--instead=porta"]).2, 0, "two notes have it");
    assert_ne!(dev(h, &["note", "1", "x", "--instead", "--by", "ana"]).2, 0, "only your own");
    let (out, err, code) = dev(h, &["note", "1", "porta 8081", "--instead=8080"]);
    assert!(code == 0 && out.contains("note corrected, it was \"porta 8080\""), "{out}{err}");
    assert_eq!(dev(h, &["note", "1", "pronto e testado", "--instead"]).2, 0);
    let show = dev(h, &["show", "1"]).0;
    assert!(show.contains("note porta 8081") && !show.contains("8080") && show.contains("note pronto e testado"), "{show}");
    let hist = dev(h, &["history"]).0;
    assert!(hist.contains("note porta 8080") && hist.contains("note porta 8081 (corrects \"porta 8080\")"), "{hist}");
}

#[test]
fn check_and_attach_take_several_at_once_and_a_wrong_one_writes_none() {
    let t = board();
    let h = t.path();
    assert_eq!(dev(h, &["set", "1", "--item", "a", "--item", "b", "--item", "c", "--item", "d"]).2, 0);
    let (_, err, code) = dev(h, &["check", "1", "1", "2", "9"]);
    assert!(code != 0 && err.contains("got 9"), "{err}");
    assert!(!dev(h, &["show", "1", "--json"]).0.contains("[x]"), "nothing was written");
    let (out, err, code) = dev(h, &["check", "1", "1", "3"]);
    assert!(code == 0 && out.contains("ticked 1, 3 of 4 · next item 2: b"), "{out}{err}");
    let (out, _, _) = dev(h, &["check", "1", "3", "2"]);
    assert!(out.contains("ticked 2 of 4 · already ticked 3 of 4 · next item 4: d"), "{out}");
    for (dir, name) in [("x", "a.png"), ("y", "a.png"), ("x", "b.png")] {
        std::fs::create_dir_all(h.join(dir)).unwrap();
        std::fs::write(h.join(dir).join(name), name).unwrap();
    }
    let path = |p: &str| h.join(p).to_string_lossy().into_owned();
    let (a, a2, b, gone) = (path("x/a.png"), path("y/a.png"), path("x/b.png"), path("x/gone.png"));
    let (_, err, code) = dev(h, &["attach", "1", &a, &gone, &b]);
    assert!(code != 0 && err.contains("gone.png is not a file"), "{err}");
    assert_ne!(dev(h, &["attach", "1", "--link", &a, &a2]).2, 0, "two links of one name");
    assert!(dev(h, &["files", "1"]).0.contains("no attachments"), "nothing was attached");
    assert!(std::fs::read_dir(h.join("p/files/1")).map_or(true, |mut d| d.next().is_none()), "no copy stays behind");
    let (out, err, code) = dev(h, &["attach", "1", &a, &a2, &b]);
    assert!(code == 0 && out.contains("attached a.png (") && out.contains(", a-2.png (") && out.contains(", b.png ("), "{out}{err}");
    let left: Vec<String> = std::fs::read_dir(h.join("p/files/1")).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).filter(|n| n.ends_with(".tmp")).collect();
    assert!(left.is_empty(), "{left:?}");
}

#[test]
fn a_new_title_changes_the_heading_that_was_the_old_title() {
    let t = board();
    let h = t.path();
    assert_eq!(dev(h, &["set", "1", "--title", "Entrada"]).2, 0);
    let (show, _, _) = dev(h, &["show", "1", "--json"]);
    let show = show.replace("\\r", "");
    assert!(show.contains("\"title\": \"Entrada\"") && show.contains("\"md\": \"# Entrada\\n"), "{show}");
    let ops = h.join("ops.json");
    std::fs::write(&ops, r##"[{"op": "text", "card": "1", "md": "# Meu texto\n"}, {"op": "set", "card": "1", "changes": {"title": "Porta"}}]"##).unwrap();
    assert_eq!(dev(h, &["apply", &ops.to_string_lossy()]).2, 0);
    assert!(dev(h, &["show", "1", "--json"]).0.contains("\"md\": \"# Meu texto\\n"), "a heading of its own stays");
}

#[test]
fn a_tick_past_ninety_percent_leaves_the_last_item_open() {
    let t = board();
    let h = t.path();
    let items: Vec<String> = (1..=12).map(|n| format!("item {n}")).collect();
    assert_eq!(dev(h, &items.iter().fold(vec!["set", "1"], |mut a, i| { a.extend(["--item", i]); a })).2, 0);
    let first: Vec<String> = (1..=10).map(|n| n.to_string()).collect();
    assert_eq!(dev(h, &[vec!["check", "1"], first.iter().map(String::as_str).collect()].concat()).2, 0);
    let (out, err, code) = dev(h, &["check", "1", "11"]);
    assert!(code == 0 && out.contains("ticked 11"), "{out}{err}");
    assert!(dev(h, &["move", "1", "done"]).1.contains("open checklist items before done: #12"));
    assert_eq!(dev(h, &["diverge", "1", "cor: outra"]).2, 0);
    let (_, err, code) = dev(h, &["check", "1", "12"]);
    assert!(code != 0 && err.contains("divergence"), "the last tick is still checked: {err}");
}

#[test]
fn releasing_a_free_card_is_no_error() {
    let t = board();
    let h = t.path();
    let (out, err, code) = dev(h, &["release", "1", "--note", "done: X"]);
    assert!(code == 0 && out.contains("already free; note saved"), "{out}{err}");
    assert!(dev(h, &["history"]).0.contains("note done: X"));
    assert_eq!(dev(h, &["claim", "1", "--sem-checklist", "test", "--as", "codex-1"]).2, 0);
    dev(h, &["release", "1", "--as", "codex-2"]);
    assert!(dev(h, &["who"]).0.contains("codex-1"), "someone else's claim is not dropped");
}

#[test]
fn an_item_named_by_text_a_test_with_a_next_step_and_a_repeated_board() {
    let t = board();
    let h = t.path();
    assert_eq!(dev(h, &["item", "1", "opens in Excel", "opens in Word", "keeps accents"]).2, 0);
    let (_, err, code) = dev(h, &["check", "1", "opens in"]);
    assert!(code == 2 && err.contains("1. opens in Excel; 2. opens in Word"), "{err}");
    assert_eq!(dev(h, &["check", "1", "opens in excel", "--board", "p"]).2, 0);
    assert_eq!(dev(h, &["claim", "1", "--as", "ana"]).2, 0);
    let (out, err, code) = dev(h, &["finish", "1", "--as", "ana", "--did", "opens in Word", "--test", "open the sheet", "--next", "ship it"]);
    assert!(code == 0 && out.contains("ticked: 2") && out.contains("after the test: ship it"), "{out}{err}");
    let card = dev(h, &["show", "1", "--json"]).0;
    assert!(card.contains("\"next\": \"open the sheet\"") && card.contains("next, after the test: ship it"), "{card}");
}

#[test]
fn a_release_after_writing_with_no_tick_says_so() {
    let t = board();
    let h = t.path();
    assert_eq!(dev(h, &["set", "1", "--item", "a", "--item", "b"]).2, 0);
    let round = |step: &[&str]| {
        assert_eq!(dev(h, &["claim", "1"]).2, 0);
        assert_eq!(dev(h, step).2, 0, "{step:?}");
        dev(h, &["release", "1"]).0
    };
    let out = round(&["text", "1", "--section", "Decisions", "--add", "comma, because Excel"]);
    assert!(out.contains("0 of 2 items ticked, none since you took it; what is done: check 1 <n> <n>"), "{out}");
    assert!(!round(&["note", "1", "looked at it"]).contains("none since"));
    assert!(!round(&["check", "1", "1"]).contains("none since"));
}

#[test]
fn a_large_card_is_told_and_its_old_section_moves_to_an_archived_card() {
    let t = board();
    let h = t.path();
    let long = "an old line of the report\n".repeat(1300);
    std::fs::write(h.join("p/cards/1.md"), format!("# Login\n\n## Goal\n\n- [ ] a\n\n## Report\n\n{long}")).unwrap();
    let (out, err, code) = dev(h, &["text", "1", "--section", "Goal", "--add", "one more, because it is asked"]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("--section Report --move-to 1-old"), "{out}");
    assert!(out.contains("add \"1-<front>\" --title \"<front>\" --parent 1 --board p"), "{out}");
    let (_, err, code) = dev(h, &["text", "1", "--section", "Goal", "--move-to", "1-old"]);
    assert!(code != 0 && err.contains("checklist items"), "{err}");
    let (out, err, code) = dev(h, &["text", "1", "--section", "Report", "--move-to", "1-old"]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("p:1-old"), "{out}");
    assert!(dev(h, &["text", "1", "--section", "Report"]).0.contains("Moved to p:1-old"));
    assert_eq!(dev(h, &["text", "1-old", "--section", "Report"]).0.trim(), long.trim());
    assert!(!dev(h, &["list"]).0.contains("1-old"));
}

#[test]
fn approvals_open_lists_only_what_was_approved_and_is_not_delivered() {
    let t = board();
    let h = t.path();
    assert_eq!(dev(h, &["add", "2", "--title", "Export"]).2, 0);
    for c in ["1", "2"] {
        assert_eq!(dev(h, &["approve", c, "--quote", "go", "--covers", "all"]).2, 0);
    }
    assert_eq!(dev(h, &["move", "2", "done"]).2, 0);
    let out = dev(h, &["approvals", "--open"]).0;
    assert!(out.contains("1 · Login") && !out.contains("Export") && out.contains("to confirm"), "{out}");
}

#[test]
fn next_and_claim_say_that_the_card_needs_a_yes_before_it_starts() {
    let t = board();
    let h = t.path();
    assert_eq!(dev(h, &["item", "1", "a", "b"]).2, 0);
    assert!(!dev(h, &["next"]).0.contains("before you start it"));
    assert_eq!(dev(h, &["column", "doing", "--approval"]).2, 0);
    for args in [&["next"][..], &["next", "--claim"], &["claim", "1"]] {
        let (out, err, code) = dev(h, args);
        assert!(code == 0 && out.contains("before you start it needs the person's yes") && out.contains("approve 1 --quote"), "{args:?}: {out}{err}");
    }
    assert_ne!(dev(h, &["check", "1", "1"]).2, 0);
}

#[test]
fn an_approval_column_does_not_open_with_words_an_agent_brings() {
    let t = board();
    let h = t.path();
    assert_eq!(dev(h, &["item", "1", "a"]).2, 0);
    assert_eq!(dev(h, &["column", "todo", "--approval"]).2, 0);
    for args in [&["claim", "1"][..], &["set", "1", "--start"], &["move", "1", "doing"]] {
        let (_, err, code) = dev(h, args);
        assert!(code != 0 && err.contains("waits for the person's yes"), "{args:?}: {err}");
    }
    let yes = ["approve", "1", "--quote", "pode fazer o login agora", "--covers", "all"];
    let (out, _, code) = dev(h, &yes);
    assert!(code == 0 && out.contains("to confirm") && out.contains("#1 tells them") && out.contains("Approve button"), "{out}");
    assert_ne!(dev(h, &["claim", "1"]).2, 0);
    devboard::cli::heard::keep(h, "s1", "Gostei. Pode fazer o login agora!").unwrap();
    let (out, _, code) = dev(h, &yes);
    assert!(code == 0 && out.contains("to confirm") && out.contains("in the AnyBoard app"), "{out}");
    let (out, _, code) = dev(h, &["reply", "1", "2", "pode fazer o login agora"]);
    assert!(code == 0 && out.contains("It stays open"), "{out}");
    let (_, err, code) = dev(h, &["reword", "1", "2", "Azul ou verde?"]);
    assert!(code != 0 && err.contains("ask again with devboard approve 1"), "{err}");
    assert_ne!(dev(h, &["claim", "1"]).2, 0);
    for off in ["--no-approval", "--remove"] {
        assert_ne!(dev(h, &["column", "todo", off]).2, 0, "{off}");
    }
    let open = dev(h, &["requests"]).0;
    assert!(open.contains("1#2 ") && !open.contains("1#1 "), "the question it replaces is closed: {open}");
}

#[test]
fn a_decision_that_replaces_another_is_told_to_take_the_earlier_one_out() {
    let t = board();
    let h = t.path();
    let add = |s: &str| dev(h, &["text", "1", "--section", "Decisions", "--add", s]).0;
    assert!(!add("sign in with Google, because clients ask").contains("--replace"));
    assert!(!add("one account each, because of the audit").contains("--replace"));
    let out = add("substitui a do Google: entrar por e-mail, porque o cliente pediu");
    assert!(out.contains("text 1 --replace"), "{out}");
    let (_, err, code) = dev(h, &["text", "1", "--replace", "sign in with Google, because clients ask", "--with", ""]);
    assert_eq!(code, 0, "{err}");
    let text = dev(h, &["text", "1", "--section", "Decisions"]).0;
    assert!(!text.contains("Google, because") && text.contains("por e-mail"), "{text}");
}
