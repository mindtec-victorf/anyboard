use std::path::Path;
use std::process::Command;

/// Runs the devboard binary with DEVBOARD_HOME = `home` and board `p`, notices off; returns (stdout, stderr, exit code).
fn dev(home: &Path, args: &[&str]) -> (String, String, i32) {
    let mut c = Command::new(env!("CARGO_BIN_EXE_devboard"));
    c.args(args).args(["--board", "p"]).env("DEVBOARD_HOME", home).env("DEVBOARD_NOTIFY", "0");
    for k in ["DEVBOARD_ROLLOUTS", "DEVBOARD_LANG", "DEVBOARD_TEMPLATE", "BOARD_ACTOR", "DEVBOARD_AGENT", "DEVBOARD_NOW", "DEVBOARD_SESSION"] {
        c.env_remove(k);
    }
    let o = c.output().unwrap();
    (String::from_utf8_lossy(&o.stdout).into(), String::from_utf8_lossy(&o.stderr).into(), o.status.code().unwrap_or(-1))
}

/// Returns a home with board `p` holding cards 1 and 2.
fn board() -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    let mut c = Command::new(env!("CARGO_BIN_EXE_devboard"));
    c.args(["init", "p", "--title", "P"]).env("DEVBOARD_HOME", t.path()).env("DEVBOARD_NOTIFY", "0").env_remove("DEVBOARD_TEMPLATE").env_remove("DEVBOARD_LANG");
    assert!(c.output().unwrap().status.success());
    assert_eq!(dev(t.path(), &["add", "1", "--title", "Login"]).2, 0);
    assert_eq!(dev(t.path(), &["add", "2", "--title", "Free"]).2, 0);
    t
}

#[test]
fn a_card_is_born_with_a_brief_edited_by_parts() {
    let t = board();
    let h = t.path();
    assert_eq!(dev(h, &["add", "3", "--title", "Banner", "--brief", "Entrega: banner azul no topo. Ponto: sem sombra."]).2, 0);
    let (out, _, code) = dev(h, &["brief", "3", "--replace", "azul", "--with", "verde"]);
    assert_eq!(code, 0, "{out}");
    let (out, _, _) = dev(h, &["brief", "3"]);
    assert!(out.contains("banner verde no topo"), "{out}");
    assert_ne!(dev(h, &["brief", "3", "--replace", "roxo", "--with", "x"]).2, 0, "a part that is not there is refused");
    let long = "x".repeat(900);
    let (_, err, code) = dev(h, &["brief", "3", "--set", &long]);
    assert_eq!(code, 0);
    assert!(err.contains("800"), "{err}");
}

#[test]
fn the_board_brief_is_edited_by_parts_too() {
    let t = board();
    let h = t.path();
    assert_eq!(dev(h, &["brief", "--set", "Quadro: site azul"]).2, 0);
    let (out, err, code) = dev(h, &["brief", "--replace", "azul", "--with", "verde"]);
    assert!(code == 0 && out.contains("board brief saved"), "{out} {err}");
    assert_eq!(dev(h, &["brief"]).0, "Quadro: site verde\n");
    let (_, err, code) = dev(h, &["brief", "--replace", "roxo", "--with", "x"]);
    assert!(code == 2 && err.contains("the brief of board p has 0 copies"), "{err}");
    assert_eq!(dev(h, &["brief"]).0, "Quadro: site verde\n");
}

#[test]
fn an_approval_lists_the_questions_it_leaves_open() {
    let t = board();
    let h = t.path();
    let yes = ["approve", "1", "--quote", "pode fazer", "--covers", "tudo"];
    assert!(!dev(h, &yes).0.contains("still open"));
    assert_eq!(dev(h, &["ask", "1", "Azul ou verde?"]).2, 0);
    let (out, err, code) = dev(h, &yes);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("#1 Azul ou verde?") && out.contains("devboard reply 1 1 \"<their answer>\" --board p"), "{out}");
    assert_eq!(dev(h, &["reply", "1", "1", "verde"]).2, 0);
    assert!(!dev(h, &yes).0.contains("still open"));
}

#[test]
fn a_release_without_a_name_finds_the_claim_of_the_session() {
    let t = board();
    let h = t.path();
    for var in ["DEVBOARD_SESSION", "CLAUDE_CODE_SESSION_ID"] {
        let at = |args: &[&str], envs: &[(&str, &str)]| {
            let mut c = Command::new(env!("CARGO_BIN_EXE_devboard"));
            c.args(args).args(["--board", "p"]).env("DEVBOARD_HOME", h).env("DEVBOARD_NOTIFY", "0");
            for k in ["DEVBOARD_LANG", "BOARD_ACTOR", "DEVBOARD_AGENT", "DEVBOARD_SESSION", "CLAUDE_CODE_SESSION_ID"] {
                c.env_remove(k);
            }
            let o = c.envs(envs.iter().copied()).output().unwrap();
            (String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned(), o.status.code().unwrap_or(-1))
        };
        assert_eq!(at(&["claim", "1", "--as", "codex-1", "--sem-checklist", "test"], &[("DEVBOARD_SESSION", "s1")]).2, 0);
        for session in ["", "s2"] {
            let (_, err, code) = at(&["release", "1"], &[(var, session)]);
            assert!(code == 2 && err.contains("say who you are"), "{var}: {err}");
        }
        let (out, err, code) = at(&["release", "1"], &[(var, "s1")]);
        assert!(code == 0 && out.contains("released"), "{var}: {out} {err}");
    }
}

#[test]
fn the_agent_reads_the_briefs_of_the_board_the_parents_and_the_card() {
    let t = board();
    let h = t.path();
    assert_eq!(dev(h, &["brief", "--set", "Quadro: site novo da padaria"]).2, 0);
    assert_eq!(dev(h, &["set", "1", "--brief", "Pai: login por passkey"]).2, 0);
    assert_eq!(dev(h, &["add", "3", "--title", "Tela", "--parent", "1", "--brief", "Filho: tela de entrar"]).2, 0);
    let (out, _, _) = dev(h, &["brief", "3"]);
    let (q, p, f) = (out.find("site novo").unwrap(), out.find("passkey").unwrap(), out.find("tela de entrar").unwrap());
    assert!(q < p && p < f, "{out}");
    let (out, err, code) = dev(h, &["claim", "3", "--as", "codex-1", "--sem-checklist", "test"]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("tela de entrar") && out.contains("passkey"), "{out}");
}

#[test]
fn the_card_text_is_the_handoff_and_claim_gives_it_whole() {
    let t = board();
    let h = t.path();
    assert_eq!(dev(h, &["set", "1", "--item", "entra (abrir a tela)"]).2, 0);
    let (out, _, _) = dev(h, &["claim", "1", "--as", "codex-1"]);
    assert!(!out.contains("handoff:"), "an untouched text has nothing to hand over: {out}");
    assert!(out.contains("first write the rules the task gives you, whole, ") && !out.contains("write decisions, rules") && out.contains(". The card is this file, to edit: ") && out.contains(" text 1 --section \"Decisions\" --add \"<rule>, because <why>\" --board p"), "{out}");
    let (_, err, code) = dev(h, &["text", "1", "--section", "Decisions", "--add", "- passkey, porque a senha vaza"]);
    assert_eq!(code, 0, "{err}");
    let (out, _, _) = dev(h, &["text", "1"]);
    assert!(out.contains("## Decisions\n\n- passkey, porque a senha vaza") && out.contains("- [ ] entra"), "{out}");
    assert_eq!(dev(h, &["text", "1", "--section", "decisions"]).0, "- passkey, porque a senha vaza\n");
    assert_eq!(dev(h, &["text", "1", "--replace", "vaza", "--with", "se perde"]).2, 0);
    assert_ne!(dev(h, &["text", "1", "--set", "sem lista"]).2, 0, "the checklist is never erased");
    let (out, _, _) = dev(h, &["claim", "1", "--as", "codex-1"]);
    assert!(out.contains("the card, whole:\n") && out.contains("- passkey, porque a senha se perde") && out.contains("- [ ] #1 entra"), "{out}");
    let (out, _, _) = dev(h, &["where", "--as", "codex-1"]);
    assert!(out.contains("  its handoff text 1") && out.contains("read it whole"), "{out}");
}

#[test]
fn ticking_keeps_the_next_step_and_the_last_tick_gives_the_card_whole() {
    let t = board();
    let h = t.path();
    assert_eq!(dev(h, &["set", "1", "--item", "um", "--item", "dois", "--item", "tres", "--next", "fazer o um"]).2, 0);
    assert_eq!(dev(h, &["text", "1", "--section", "Rules", "--set", "Nunca apagar."]).2, 0);
    let (out, _, _) = dev(h, &["check", "1", "1"]);
    assert!(out.contains("next step is still \"fazer o um\"") && !out.contains("Nunca apagar"), "{out}");
    let (out, _, _) = dev(h, &["check", "1", "2", "--next", "fazer o tres"]);
    assert!(out.contains("next: fazer o tres") && !out.contains("still"), "{out}");
    let (out, _, _) = dev(h, &["check", "1", "3"]);
    assert!(out.contains("compare what you did with the card, whole:") && out.contains("Nunca apagar.") && out.contains("- [x] #3 tres"), "{out}");
}

#[test]
fn where_with_a_card_shows_what_is_around_it() {
    let t = board();
    let h = t.path();
    for a in [["add", "3", "--title", "Child", "--parent", "1"], ["set", "3", "--due", "2027-01-05", "--priority", "3"], ["set", "2", "--due", "2027-02-01", "--priority", "1"]] {
        assert_eq!(dev(h, &a).2, 0, "{a:?}");
    }
    assert_eq!(dev(h, &["relate", "1", "p:2"]).2, 0);
    let (out, err, code) = dev(h, &["where", "1"]);
    assert_eq!(code, 0, "{err}");
    assert!(out.starts_with("1 · Login · todo\n"), "{out}");
    assert!(out.contains("subcards (1):\n  3 · Child · todo · P3 · due 2027-01-05\n"), "{out}");
    assert!(out.contains("related (1):\n  p:2 · Free · P1 · todo · due 2027-02-01\n"), "{out}");
    assert!(out.contains("same column (1):\n  2 · Free") && out.contains("todo 3 · ") && out.contains("whole card: show 1 --board p"), "{out}");
    assert!(dev(h, &["where", "3"]).0.contains("parent:\n  1 · Login"));
    let (out, _, _) = dev(h, &["text", "1", "--summary"]);
    assert!(out.starts_with("no summary yet") && out.contains("\nwhole text: ") && out.contains(" text 1 --board p"), "{out}");
}

#[test]
fn show_takes_several_cards() {
    let t = board();
    let h = t.path();
    assert_eq!(dev(h, &["add", "3", "--title", "Third"]).2, 0);
    let (out, err, code) = dev(h, &["show", "1", "2", "3"]);
    assert_eq!(code, 0, "{err}");
    let each: String = ["1", "2", "3"].iter().map(|c| dev(h, &["show", c]).0).collect();
    assert_eq!(out, each);
    assert_eq!(dev(h, &["show", "p", "1", "2"]).0, dev(h, &["show", "1", "2"]).0);
}

#[test]
fn todo_keeps_one_card_for_the_user_in_the_inbox() {
    let t = board();
    let run = |args: &[&str]| {
        let mut c = Command::new(env!("CARGO_BIN_EXE_devboard"));
        c.args(args).current_dir(t.path()).env("DEVBOARD_HOME", t.path()).env("DEVBOARD_NOTIFY", "0").env("DEVBOARD_AGENT", "codex-1").env_remove("DEVBOARD_LANG").env_remove("DEVBOARD_SESSION").env_remove("DEVBOARD_TEMPLATE");
        let o = c.output().unwrap();
        (String::from_utf8_lossy(&o.stdout).to_string(), o.status.code())
    };
    for _ in 0..2 {
        let (said, code) = run(&["todo", "Settle the bills with Ana", "--note", "two are late"]);
        assert!(code == Some(0) && said.starts_with("in the inbox of the user as inbox:1; see it all: ") && said.ends_with(" list --board inbox\n"), "{said}");
    }
    assert!(run(&["todo", "Clean the old boards", "--board", "p"]).0.starts_with("in the inbox of the user as inbox:2;"));
    assert!(!run(&["todo", "--help"]).0.contains("--board") && run(&["list", "--board", "inbox"]).0.contains("Settle the bills with Ana"));
    let shown = run(&["show", "1", "--board", "inbox"]).0;
    assert!(shown.contains("for: user") && shown.contains("two are late"), "{shown}");
    assert_eq!(run(&["archive", "inbox"]).1, Some(0));
    assert!(run(&["todo", "Third"]).0.starts_with("in the inbox of the user as inbox:3;"));
    assert!(run(&["boards"]).0.contains("inbox"));
    assert_eq!(run(&["todo", " "]).1, Some(2));
}

#[test]
fn item_and_update_work_like_set() {
    let t = board();
    let h = t.path();
    let (out, err, code) = dev(h, &["add-item", "1", "abre (ver a tela)", "salva (recarregar)"]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("new item 1, 2"), "{out}");
    let (out, err, code) = dev(h, &["update", "1", "--next", "testar"]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("next: testar") && !out.contains("new item"), "{out}");
}

#[test]
fn a_divergence_waits_for_the_person_before_done() {
    let t = board();
    let h = t.path();
    let (out, err, code) = dev(h, &["diverge", "1", "cor: usei verde porque o azul some no fundo"]);
    assert_eq!(code, 0, "{out}{err}");
    let (_, err, code) = dev(h, &["move", "1", "done"]);
    assert_ne!(code, 0);
    assert!(err.contains("divergence"), "{err}");
    devboard::cli::heard::keep(h, "s1", "aceito assim, pode seguir").unwrap();
    assert_eq!(dev(h, &["reply", "1", "1", "aceito assim, pode seguir"]).2, 0);
    let (_, err, code) = dev(h, &["move", "1", "done"]);
    assert_eq!(code, 0, "{err}");
}

#[test]
fn one_read_takes_up_a_card_and_the_open_ones_under_it() {
    let t = board();
    let h = t.path();
    assert_eq!(dev(h, &["set", "1", "--brief", "Pai: login por passkey"]).2, 0);
    let (out, _, _) = dev(h, &["text", "1"]);
    assert!(out.starts_with("brief: Pai: login por passkey") && !out.contains("## "), "{out}");
    for (id, title) in [("3", "Tela"), ("4", "Fechado")] {
        assert_eq!(dev(h, &["add", id, "--title", title, "--parent", "1", "--brief", &format!("resumo de {title}")]).2, 0);
    }
    assert_eq!(dev(h, &["set", "3", "--item", "abre", "--item", "fecha"]).2, 0);
    assert_eq!(dev(h, &["move", "4", "done"]).2, 0);
    let (out, err, code) = dev(h, &["text", "1", "--tree"]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("Pai: login") && out.contains("resumo de Tela") && out.contains("- [ ] #2 fecha"), "{out}");
    assert!(!out.contains("resumo de Fechado"), "{out}");
    let (out, _, _) = dev(h, &["show", "3"]);
    assert!(out.contains("- [ ] #2 fecha") && !out.contains("items here") && !out.contains("## Goal"), "{out}");
    assert!(dev(h, &["set", "3", "--item-text", "2", "fecha com Esc"]).0.contains("item 2 changed"));
    assert!(dev(h, &["show", "3"]).0.contains("- [ ] #2 fecha com Esc"));
    assert_ne!(dev(h, &["text", "3", "--next", "x"]).2, 0);
}

#[test]
fn an_agent_corrects_its_open_question() {
    let t = board();
    let h = t.path();
    assert_eq!(dev(h, &["ask", "1", "Azul?"]).2, 0);
    assert_ne!(dev(h, &["ask", "1", "Verde?", "--instead", "1", "--as", "codex-2"]).2, 0, "another agent's question");
    let (_, err, code) = dev(h, &["ask", "1", "Azul escuro ou claro?", "--instead", "1"]);
    assert_eq!(code, 0, "{err}");
    let (out, _, _) = dev(h, &["requests"]);
    assert!(out.contains("Azul escuro ou claro?") && !out.contains("Azul?"), "{out}");
    assert_ne!(dev(h, &["ask", "1", "De novo?", "--instead", "1"]).2, 0, "already taken back");
}

#[test]
fn where_leads_to_the_whole_package_and_it_tells_the_open_questions() {
    let t = board();
    let h = t.path();
    assert_eq!(dev(h, &["add", "3", "--title", "Tela", "--parent", "1"]).2, 0);
    assert_eq!(dev(h, &["claim", "3", "--as", "codex-1", "--sem-checklist", "test"]).2, 0);
    assert!(!dev(h, &["where", "--as", "codex-1"]).0.contains("--tree"), "the parent has no text yet");
    assert_eq!(dev(h, &["text", "1", "--section", "Context", "--set", "tudo em src/login.rs"]).2, 0);
    let (out, _, _) = dev(h, &["where", "--as", "codex-1"]);
    assert!(out.contains("the package  text 1 --tree"), "{out}");
    assert_eq!(dev(h, &["note", "3", "duas opções prontas"]).2, 0);
    assert_eq!(dev(h, &["ask", "3", "Qual cor?"]).2, 0);
    let (out, _, _) = dev(h, &["text", "1", "--tree"]);
    assert!(out.contains("question to the person #1 from ") && out.contains(": Qual cor?"), "{out}");
    let (out, _, _) = dev(h, &["requests"]);
    assert!(out.contains("duas opções prontas") && out.matches("Qual cor?").count() == 1, "{out}");
}

#[test]
fn reading_the_text_says_the_parent_has_decisions_and_leaves_the_text_clean() {
    let t = board();
    let h = t.path();
    for a in [&["add", "3", "--title", "Child", "--parent", "1"][..], &["text", "3", "--section", "Decisions", "--set", "- the deadline is 60 days"]] {
        assert_eq!(dev(h, a).2, 0, "{a:?}");
    }
    let reads = [&["text", "3"][..], &["text", "3", "--section", "Decisions"], &["text", "3", "--find", "deadline"]];
    for a in reads {
        let (out, err, _) = dev(h, a);
        assert!(!(out + &err).contains("parent card"), "a parent without decisions: {a:?}");
    }
    assert_eq!(dev(h, &["text", "1", "--section", "Decisions", "--set", "- the deadline is 79 days"]).2, 0);
    let told = "the parent card 1 has 1 decision(s) and rule(s) that hold here too; read them before you do anything:";
    for a in reads {
        let (out, err, code) = dev(h, a);
        assert!(code == 0 && err.contains(told) && err.contains(" text 1 --board p") && !out.contains("parent card"), "{a:?}: {out}{err}");
    }
    for a in [&["where", "3"][..], &["show", "3"]] {
        assert!(dev(h, a).0.contains("parent card 1"), "{a:?}");
    }
    assert!(!dev(h, &["text", "3", "--json"]).1.contains("parent card"));
    assert!(!dev(h, &["text", "3", "--add", "x", "--section", "Notes"]).1.contains("parent card"), "a write");
    let saved = dev(h, &["text", "3"]).0;
    assert_eq!(dev(h, &["text", "3", "--set", &saved]).2, 0);
    assert_eq!(dev(h, &["text", "3"]).0, saved);
}

#[test]
fn a_card_comes_with_the_decisions_of_its_parent() {
    let t = board();
    let h = t.path();
    for a in [&["add", "3", "--title", "Child", "--parent", "1"][..], &["set", "3", "--item", "one"], &["text", "1", "--section", "Decisions", "--set", "- the deadline is 79 days"]] {
        assert_eq!(dev(h, a).2, 0, "{a:?}");
    }
    let told = "decisions of the parent card 1, which hold here too:\n- the deadline is 79 days\n";
    for a in [&["show", "3"][..], &["claim", "3", "--as", "codex-1"]] {
        assert!(dev(h, a).0.contains(told), "{a:?}: {}", dev(h, &["show", "3"]).0);
    }
    assert!(!dev(h, &["show", "2"]).0.contains("parent card"));
    assert_eq!(dev(h, &["text", "1", "--section", "Decisions", "--set", &"- the deadline is 79 days\n".repeat(60)]).2, 0);
    let (out, _, _) = dev(h, &["show", "3"]);
    assert!(out.contains("the parent card 1 has 60 decision(s) and rule(s) that hold here too;") && !out.contains("79 days"), "{out}");
}
