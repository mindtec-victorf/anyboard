use devboard::query::{matches, parse};
use serde_json::{json, Map, Value};
use std::path::Path;
use std::process::Command;

/// Returns a card view built from JSON.
fn card(v: Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap()
}

/// Returns the ids of the cards (board p, text "") that match `q`.
fn hits(q: &str, cards: &[Map<String, Value>]) -> Vec<String> {
    let q = parse(q).unwrap();
    cards.iter().filter(|c| matches(&q, "p", c, "")).map(|c| c["id"].as_str().unwrap().to_string()).collect()
}

/// Returns a fixture with one card per case.
fn fixture() -> Vec<Map<String, Value>> {
    vec![
        card(json!({"id": "1", "title": "Ação no login", "column": "blocked", "blocked": "DBA", "priority": 1, "tags": ["Fase 0"], "assignee": "user", "requests_open": 0, "files_count": 2, "messages_open": 0})),
        card(json!({"id": "2", "title": "Deploy", "column": "doing", "waiting": "ops", "priority": 3, "assignee": "agent:codex-tests", "claimed_by": {"agent": "claude-main"}, "due": "2026-12-20", "messages_open": 1, "files_count": 0, "requests_open": 0})),
        card(json!({"id": "3", "title": "Docs", "column": "done", "priority": 7, "files_count": 0, "messages_open": 0, "requests_open": 0})),
        card(json!({"id": "4", "title": "Search", "column": "todo", "next": "write the parser", "requests_open": 1, "files_count": 0, "messages_open": 0})),
    ]
}

#[test]
fn query_terms() {
    let f = fixture();
    let cases: [(&str, &[&str]); 19] = [
        ("for:user", &["1", "4"]),
        ("for:agent", &["2"]),
        ("for:agent:codex-tests", &["2"]),
        ("is:blocked", &["1", "2"]),
        ("is:waiting", &["2"]),
        ("is:open", &["1", "2", "4"]),
        ("is:claimed", &["2"]),
        ("is:done", &["3"]),
        ("col:doing", &["2"]),
        ("tag:\"fase 0\"", &["1"]),
        ("p:1", &["1"]),
        ("p:<=3", &["1", "2"]),
        ("due:<2026-12-31", &["2"]),
        ("claimed:claude-main", &["2"]),
        ("board:p", &["1", "2", "4"]),
        ("has:files", &["1"]),
        ("has:messages", &["2", "4"]),
        ("-has:due", &["1", "4"]),
        ("parser", &["4"]),
    ];
    for (q, want) in cases {
        assert_eq!(hits(q, &f), want, "{q}");
    }
    assert_eq!(hits("-is:blocked for:user", &f), ["4"]);
    assert!(hits("board:other", &f).is_empty());
}

#[test]
fn query_quotes_accents_unknown_key() {
    let f = fixture();
    assert_eq!(hits("tag:\"Fase 0\"", &f), ["1"]);
    assert_eq!(hits("acao", &f), ["1"]);
    assert_eq!(hits("AÇÃO login", &f), ["1"]);
    assert_eq!(parse("foo:bar").err().unwrap().message(), "unknown filter 'foo' (for, is, col, tag, p, due, claimed, parent, board, has, re)");
    assert!(parse("is:sleeping").is_err());
}

#[test]
fn query_regex_is_case_insensitive_bounded_and_checked() {
    let f = fixture();
    assert_eq!(hits("re:\"^(deploy|search)$\"", &f), ["2", "4"]);
    assert_eq!(hits("re:PARSE.?", &f), ["4"]);
    assert_eq!(hits("-re:login", &f), ["2", "4"]);
    assert_eq!(parse(&format!("re:{}", "a".repeat(201))).err().unwrap().message(), "regex longer than 200 characters");
    assert!(parse(&format!("re:{}", "a".repeat(200))).is_ok());
    assert!(parse("re:(").err().unwrap().message().starts_with("invalid regex"));
    assert!(parse("re:\"(a{1000}){1000}\"").err().unwrap().message().starts_with("invalid regex"));
    let slow = parse("re:\"(a|aa)+$\"").unwrap();
    let long = card(json!({"id": "9", "title": format!("{}b", "a".repeat(100_000))}));
    let t = std::time::Instant::now();
    assert!(!matches(&slow, "p", &long, ""));
    assert!(t.elapsed().as_secs() < 2);
}

#[test]
fn query_aliases() {
    let f = fixture();
    assert_eq!(hits("for:me", &f), hits("for:user", &f));
    assert_eq!(hits("p:high", &f), ["1"]);
    assert_eq!(hits("p:low is:done", &f), ["3"]);
    assert_eq!(hits("p:low", &f), ["2"]);
}

/// Runs the devboard CLI against a data root and returns (stdout, stderr, exit code).
fn dev(home: &Path, args: &[&str]) -> (String, String, i32) {
    let o = Command::new(env!("CARGO_BIN_EXE_devboard")).args(args).env_remove("DEVBOARD_ROLLOUTS").env_remove("DEVBOARD_AGENT").env("DEVBOARD_HOME", home).env("DEVBOARD_NOTIFY", "0").output().unwrap();
    (String::from_utf8_lossy(&o.stdout).into(), String::from_utf8_lossy(&o.stderr).into(), o.status.code().unwrap_or(-1))
}

#[test]
fn search_cli_line() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    dev(&home, &["init", "p", "--title", "P"]);
    dev(&home, &["init", "q", "--title", "Q"]);
    dev(&home, &["add", "1", "--title", "Login", "--board", "p"]);
    dev(&home, &["add", "2", "--title", "Deploy", "--board", "p", "--block", "DBA"]);
    dev(&home, &["add", "1", "--title", "Other", "--board", "q", "--block", "x"]);
    let (out, _, code) = dev(&home, &["search", "is:blocked"]);
    assert_eq!(code, 0);
    assert_eq!(out, " 1 2 · Deploy\n    p · blocked\n    blocked: DBA\n 2 1 · Other\n    q · blocked\n    blocked: x\n");
    let (out, err, code) = dev(&home, &["search", "nothing-matches-this"]);
    assert!(out.starts_with("nothing found") && err.is_empty() && code == 0, "{out}{err}");
    let (out, _, _) = dev(&home, &["search", "depoly", "--board", "p"]);
    assert!(out.starts_with("nothing found") && !out.contains("Login"), "{out}");
    assert!(dev(&home, &["search", "Deplou", "--board", "p"]).0.contains("similar cards:\n 1 2 · Deploy\n"));
    let all: Value = serde_json::from_str(&dev(&home, &["search", "is:blocked", "--json"]).0).unwrap();
    assert_eq!((all[0]["board"].as_str(), all[1]["card"]["title"].as_str()), (Some("p"), Some("Other")));
    let (_, err, code) = dev(&home, &["search", "foo:bar"]);
    assert_eq!(code, 2);
    assert!(err.contains("unknown filter 'foo'"), "{err}");
    dev(&home, &["archive", "q"]);
    assert_eq!(dev(&home, &["search", "is:blocked"]).0.matches("· blocked\n").count(), 1);
    assert_eq!(dev(&home, &["search", "is:blocked board:q"]).0.matches("· blocked\n").count(), 1);
}

/// Checks that a move to the column where the card already is says so, and that a real move and a change of place do not.
#[test]
fn a_move_to_the_same_column_says_the_card_did_not_move() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    dev(&home, &["init", "p", "--title", "P"]);
    dev(&home, &["add", "1", "--title", "Card", "--board", "p"]);
    let said = |args: &[&str]| dev(&home, &[args, &["--board", "p"]].concat()).1;
    assert!(!said(&["move", "1", "doing"]).contains("did not move"));
    assert!(said(&["move", "1", "doing"]).contains("card 1 was already in doing; it did not move"));
    assert!(!said(&["move", "1", "doing", "--rank", "2"]).contains("did not move"));
}

/// Checks that `--version`, `-V` and `version` print the version that runs, and that help and usage errors say `devboard` whatever the file is called; the copy is started again while the system still holds it open for writing (another test starting a program at that moment).
#[test]
fn the_version_is_told_and_the_help_says_devboard() {
    let t = tempfile::tempdir().unwrap();
    for a in ["--version", "-V", "version"] {
        let (out, err, code) = dev(t.path(), &[a]);
        assert_eq!((out.as_str(), code), (concat!("devboard ", env!("CARGO_PKG_VERSION"), "\n"), 0), "{a}: {err}");
    }
    let named = t.path().join(format!("devboard-9.9.9{}", std::env::consts::EXE_SUFFIX));
    std::fs::copy(env!("CARGO_BIN_EXE_devboard"), &named).unwrap();
    let run = |args: &[&str]| {
        let start = || Command::new(&named).args(args).env("DEVBOARD_HOME", t.path()).output();
        let o = (0..50).find_map(|_| match start() {
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                std::thread::sleep(std::time::Duration::from_millis(20));
                None
            }
            done => Some(done.unwrap()),
        }).expect("the copy stays busy");
        String::from_utf8_lossy(&[o.stdout, o.stderr].concat()).to_string()
    };
    for a in [&["show", "--help"][..], &["show", "--nada"], &["--nada"]] {
        let said = run(a);
        assert!(said.contains("Usage: devboard") && !said.contains("9.9.9"), "{a:?}: {said}");
    }
}

/// Checks that a search in text puts the id and title first, cuts at 10 with the total and the next command, and counts the done cards it leaves out.
#[test]
fn search_ranks_pages_and_counts_what_it_leaves_out() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    dev(&home, &["init", "p", "--title", "P"]);
    for i in 1..=11 {
        dev(&home, &["add", &i.to_string(), "--title", &format!("Card {i}"), "--next", "medir o limite", "--board", "p"]);
    }
    dev(&home, &["add", "limite", "--title", "Uso", "--board", "p"]);
    dev(&home, &["add", "fim", "--title", "Limite antigo", "--status", "done", "--board", "p"]);
    let (out, _, _) = dev(&home, &["search", "limite", "--board", "p"]);
    assert!(out.starts_with(" 1 limite · Uso\n    p · todo\n    in id\n 2 1 · Card 1\n    p · todo\n    in next: medir o limite\n"), "{out}");
    assert!(out.contains("10 of 12 · more: search limite --board p --page 2\n"), "{out}");
    assert!(out.ends_with("done: fim · Limite antigo\n1 done card(s) left out: search \"limite is:done\" --board p\n"), "{out}");
    let (out, _, _) = dev(&home, &["search", "limite", "--board", "p", "--page", "2"]);
    assert!(out.starts_with("11 10 · Card 10\n") && out.contains("11-12 of 12\n"), "{out}");
    assert!(dev(&home, &["search", "1", "--board", "p"]).0.starts_with(" 1 1 · Card 1\n    p · todo\n    in id\n"));
}

/// Checks that, among cards that answer a search equally well, those in progress come first and the final and done ones last, and that a better answer still wins.
#[test]
fn search_puts_cards_in_progress_before_final_and_done_ones() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    dev(&home, &["init", "p", "--title", "P"]);
    for (id, title, column) in [("a", "Limite", "done"), ("b", "Limite", "final"), ("c", "Limite", "todo"), ("d", "Limite", "doing"), ("e", "Outro", "doing")] {
        dev(&home, &["add", id, "--title", title, "--next", "ver o limite", "--status", column, "--board", "p"]);
    }
    let order = |q: &str| {
        let (out, _, _) = dev(&home, &["search", q, "--board", "p"]);
        out.lines().filter(|l| l.contains(" · Limite") || l.contains(" · Outro")).filter_map(|l| l.split(" · ").next()?.split_whitespace().last().map(str::to_string)).collect::<Vec<_>>()
    };
    assert_eq!(order("limite")[..4], ["d", "c", "b", "e"]);
    assert_eq!(order("limite is:done")[0], "a");
}

/// Checks that `list` shows the cards of a column and the subcards of a card, and says how to choose when the name is both.
#[test]
fn list_shows_a_column_or_the_subcards_of_a_card() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    dev(&home, &["init", "p", "--title", "P"]);
    dev(&home, &["add", "pai", "--title", "Pacote", "--board", "p"]);
    dev(&home, &["add", "a", "--title", "Tela", "--parent", "pai", "--board", "p"]);
    dev(&home, &["add", "b", "--title", "Hook", "--parent", "pai", "--status", "done", "--board", "p"]);
    let (out, _, code) = dev(&home, &["list", "pai", "--board", "p"]);
    assert!(code == 0 && out.starts_with("pai · Pacote · 2 subcard(s), 1 done\n") && out.contains("Tela · todo\n"), "{out}");
    let (out, _, _) = dev(&home, &["list", "done", "--board", "p"]);
    assert!(out.starts_with("done · 1 card(s)\n  b "), "{out}");
    let all: Value = serde_json::from_str(&dev(&home, &["list", "pai", "--board", "p", "--json"]).0).unwrap();
    assert_eq!((all["card"]["id"].as_str(), all["cards"].as_array().unwrap().len()), (Some("pai"), 2));
    assert!(dev(&home, &["list", "nada", "--board", "p"]).1.contains("\"nada\" is not a column or a card of board \"p\"; columns: todo, "));
    dev(&home, &["add", "todo", "--title", "Homônimo", "--board", "p"]);
    let (_, err, code) = dev(&home, &["list", "todo", "--board", "p"]);
    assert!(code == 2 && err.contains("list todo --column --board p") && err.contains("list todo --card --board p"), "{err}");
}

/// Checks that the list of a card counts its subcards by column and by situation and shows the last note of each, that `move` takes several cards or `--under`, and that a refused card does not stop the others.
#[test]
fn a_package_is_read_and_closed_at_once() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    let p = |args: &[&str]| dev(&home, &[args, &["--board", "p"]].concat());
    dev(&home, &["init", "p", "--title", "P"]);
    p(&["add", "pai", "--title", "Pacote"]);
    for (id, s) in [("a", "Corrigida: tela"), ("b", "corrigida, falta ver"), ("c", "commit 1a2b3c4: fix"), ("d", ""), ("e", "")] {
        p(&["add", id, "--title", id, "--parent", "pai", "--situation", s]);
    }
    p(&["note", "a", "primeira"]);
    p(&["note", "a", "visto no Excel"]);
    p(&["archive", "--card", "e"]);
    let (out, _, _) = p(&["list", "pai"]);
    assert!(out.contains("  columns: todo 4\n") && out.contains("  situations: Corrigida 2 · commit 1 · no situation 1\n"), "{out}");
    assert!(out.contains(": visto no Excel\n") && !out.contains("primeira"), "{out}");
    let (out, err, code) = p(&["move", "a", "nada", "b", "done"]);
    assert!(code == 2 && out.contains("card a · column todo → done") && out.contains("card b · column todo → done"), "{out}{err}");
    assert!(err.contains("card nada not moved") && err.contains("1 of 3 card(s) not moved"), "{err}");
    let (out, err, code) = p(&["move", "--under", "pai", "done"]);
    assert!(code == 0 && out.lines().count() == 2 && out.contains("card c ") && out.contains("card d "), "{out}{err}");
    assert!(p(&["move", "--under", "pai", "done"]).0.starts_with("no subcard of pai to move"));
    for bad in [&["move", "a"][..], &["move", "a", "done", "--under", "pai"], &["move", "a", "b", "done", "--rank", "1"]] {
        assert_eq!(p(bad).2, 2, "{bad:?}");
    }
}

/// Checks that a read finds a card of another board and says which, and that a write there is refused with the command to run and leaves the card as it was.
#[test]
fn a_card_of_another_board_is_read_there_but_never_written() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    let here = std::env::current_dir().unwrap();
    dev(&home, &["init", "p", "--title", "P", "--repo", here.to_str().unwrap()]);
    dev(&home, &["init", "q", "--title", "Q"]);
    dev(&home, &["add", "pacote", "--title", "Pacote 2", "--board", "q"]);
    let (out, _, code) = dev(&home, &["show", "pacote"]);
    assert!(code == 0 && out.starts_with("on another board: q\n") && out.contains("Pacote 2"), "{out}");
    let (out, _, code) = dev(&home, &["note", "pacote", "oi"]);
    assert!(code == 0 && out.starts_with("on another board: q\n"), "{out}");
    assert!(dev(&home, &["show", "pacote", "--board", "q", "--events", "0"]).0.contains("note oi"));
    dev(&home, &["add", "7", "--title", "Sete", "--board", "q"]);
    let (_, err, code) = dev(&home, &["note", "7", "oi"]);
    assert!(code == 2 && err.contains("nothing was written; it is on another board:") && err.contains("note 7 ... --board q"), "{err}");
    assert!(dev(&home, &["show", "pacote", "--board", "p"]).1.contains("show pacote --board q"));
    dev(&home, &["init", "r", "--title", "R"]);
    dev(&home, &["add", "pacote", "--title", "Outro", "--board", "r"]);
    let (_, err, code) = dev(&home, &["show", "pacote"]);
    assert!(code == 2 && err.contains("it is on 2 other boards; choose one:"), "{err}");
    assert_eq!(dev(&home, &["note", "pacote", "oi"]).2, 2);
}

/// Checks that `where` shows the card the agent session holds with what is around it, and what is free to a session without one.
#[test]
fn where_shows_the_card_of_the_session_or_what_is_free() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    let as_session = |args: &[&str]| {
        let o = Command::new(env!("CARGO_BIN_EXE_devboard")).args(args).env("DEVBOARD_HOME", &home).env("DEVBOARD_NOTIFY", "0").env("DEVBOARD_AGENT", "claude-t").env("DEVBOARD_SESSION", "s1").output().unwrap();
        String::from_utf8_lossy(&o.stdout).to_string()
    };
    dev(&home, &["init", "p", "--title", "P"]);
    dev(&home, &["add", "pai", "--title", "Pacote", "--board", "p"]);
    dev(&home, &["add", "a", "--title", "Tela", "--parent", "pai", "--next", "a página", "--board", "p"]);
    dev(&home, &["add", "b", "--title", "Hook", "--parent", "pai", "--board", "p"]);
    let free = as_session(&["where", "--board", "p"]);
    assert!(free.starts_with("Board p · P\nNo card of yours\nFree to take (3)\n"), "{free}");
    as_session(&["claim", "a", "--sem-checklist", "teste", "--board", "p"]);
    let mine = as_session(&["where"]);
    assert!(mine.contains("Card a · Tela · ") && mine.contains("In pai · Pacote\nBeside b\nNext a página\n") && mine.contains("show a --board p\n"), "{mine}");
    as_session(&["release", "a", "--board", "p"]);
    as_session(&["claim", "b", "--as", "codex-1", "--sem-checklist", "teste", "--board", "p"]);
    let other = as_session(&["where", "--board", "p"]);
    assert!(other.contains("Card b · Hook · ") && other.contains(" · as codex-1 · to free it: release b --as codex-1"), "the session holds it with another name: {other}");
    as_session(&["claim", "a", "--sem-checklist", "teste", "--board", "p"]);
    let both = as_session(&["where"]);
    assert!(both.starts_with("2 cards of this session\n") && both.contains("\nCard a · Tela\n") && both.find("  a · Tela").unwrap() < both.find("  b · Hook").unwrap(), "{both}");
    let named = dev(&home, &["where", "--as", "codex-1", "--board", "p"]).0;
    assert!(named.contains("Card b · Hook · ") && !named.contains("to free it") && !named.contains("Tela"), "{named}");
    assert!(dev(&home, &["where", "--as", "ninguem", "--board", "p"]).0.contains("No card of yours\n"));
}

/// Checks that every read that leaves something out says how much and the command that shows it, and that the same read in JSON is whole.
#[test]
fn a_cut_read_says_what_is_missing_and_json_is_whole() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    let p = |args: &[&str]| {
        let (out, err, code) = dev(&home, &[args, &["--board", "p"]].concat());
        assert_eq!(code, 0, "{args:?}: {err}");
        out
    };
    let json = |args: &[&str]| serde_json::from_str::<Value>(&p(&[args, &["--json"]].concat())).unwrap();
    dev(&home, &["init", "p", "--title", "P"]);
    p(&["add", "pai", "--title", "Pacote"]);
    for i in 1..=9 {
        p(&["add", &format!("s{i}"), "--title", "Parte", "--parent", "pai"]);
    }
    p(&["move", "s1", "done"]);
    assert!(p(&["show", "pai"]).contains("  +1 subtask(s) done: list pai --board p\n"));
    assert!(p(&["list"]).contains("· 1: list done --board p\n"));

    for i in 1..=6 {
        p(&["note", "s2", &format!("n{i}")]);
    }
    p(&["claim", "s2", "--as", "codex-1", "--sem-checklist", "teste"]);
    let all = json(&["show", "s2"])["events"].as_array().unwrap().len();
    let text = p(&["show", "s2"]);
    let shown = text.split("--- events\n").nth(1).unwrap().lines().filter(|l| !l.contains("left out")).count();
    assert!(all > 5 && text.contains(&format!("  {} event(s) left out: show s2 --events 0 --board p\n", all - shown)), "{text}");

    p(&["add", "u", "--title", "Escolher o nome", "--for", "user"]);
    p(&["ask", "s3", "Pode?", "--by", "codex-1"]);
    let waits = json(&["requests"]);
    let waits: Vec<(&str, bool)> = waits.as_array().unwrap().iter().map(|w| (w["card"].as_str().unwrap(), w["assigned"] == true)).collect();
    assert_eq!(waits, [("s3", false), ("u", true)]);

    p(&["ask", "s4", "Qual cor?", "--by", "codex-1"]);
    p(&["reply", "s4", "1", "azul", "--by", "human"]);
    p(&["reply", "s4", "1", "ou verde", "--by", "human"]);
    let inbox = p(&["inbox"]);
    assert!(inbox.contains("ou verde  (Parte)  +2 before it: show s4 --events 0 --board p\n"), "{inbox}");
    assert!(!p(&["requests"]).contains("before it"), "a question without answers has nothing before it");
}

/// Checks that `where` lists every card the session holds, however many.
#[test]
fn where_lists_every_held_card() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    let as_session = |args: &[&str]| {
        let o = Command::new(env!("CARGO_BIN_EXE_devboard")).args(args).env("DEVBOARD_HOME", &home).env("DEVBOARD_NOTIFY", "0").env("DEVBOARD_AGENT", "claude-t").env("DEVBOARD_SESSION", "s1").output().unwrap();
        String::from_utf8_lossy(&o.stdout).to_string()
    };
    dev(&home, &["init", "p", "--title", "P"]);
    for i in 1..=5 {
        let id = i.to_string();
        dev(&home, &["add", &id, "--title", "Card", "--board", "p"]);
        as_session(&["claim", &id, "--sem-checklist", "teste", "--board", "p"]);
    }
    let text = as_session(&["where"]);
    assert!(text.starts_with("5 cards of yours\nBoard p\n") && text.matches(" · Card · ").count() == 5 && text.matches("\nGo to (").count() == 1, "{text}");
    let whole: Value = serde_json::from_str(&as_session(&["where", "--json"])).unwrap();
    assert_eq!(whole["cards"].as_array().unwrap().len(), 5);
}

#[test]
fn deep_search_looks_in_messages_events_and_files_and_says_where() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    let pdf = t.path().join("referencias-panetone.pdf");
    std::fs::write(&pdf, "x").unwrap();
    dev(&home, &["init", "p", "--title", "P"]);
    dev(&home, &["add", "1", "--title", "Roteiro do vídeo do Panetone", "--board", "p"]);
    dev(&home, &["add", "2", "--title", "Reunião", "--board", "p"]);
    dev(&home, &["ask", "2", "O plano aberto do panetone precisa da luz do forno?", "--board", "p"]);
    dev(&home, &["add", "3", "--title", "Cardápio", "--board", "p"]);
    dev(&home, &["note", "3", "peça do panetone trufado", "--board", "p"]);
    dev(&home, &["add", "4", "--title", "Identidade", "--board", "p"]);
    dev(&home, &["attach", "4", pdf.to_str().unwrap(), "--board", "p"]);
    dev(&home, &["add", "5", "--title", "Nada aqui", "--board", "p"]);
    assert_eq!(dev(&home, &["search", "panet"]).0.matches("    p · ").count(), 1);
    let (out, _, code) = dev(&home, &["search", "panet", "--deep", "--json"]);
    assert_eq!(code, 0, "{out}");
    let hits: Value = serde_json::from_str(&out).unwrap();
    let got: Vec<(String, String)> = hits.as_array().unwrap().iter().map(|h| (h["card"]["id"].as_str().unwrap().to_string(), h["found"][0]["in"].as_str().unwrap().to_string())).collect();
    let want: Vec<(String, String)> = [("1", "title"), ("2", "message"), ("3", "event"), ("4", "file")].iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
    assert_eq!(got, want);
    assert!(hits[1]["found"][0]["text"].as_str().unwrap().contains("plano aberto do panetone"));
    let (out, _, _) = dev(&home, &["search", "panet", "--deep"]);
    assert!(out.contains("    in file: referencias-panetone.pdf\n"), "{out}");
    assert_eq!(dev(&home, &["search", "panet trufado", "--deep"]).0.matches("    p · ").count(), 1);
}

/// Checks that finishing a card tells who waited for it, by id or `<board>:<card>`, with the command that releases them, that nothing is released on its own, and that `next` repeats what is left.
#[test]
fn finishing_a_card_names_the_cards_that_waited_for_it() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    for b in ["p", "q"] {
        dev(&home, &["init", b, "--title", b]);
    }
    for (b, id, wait) in [("p", "pay", ""), ("p", "tax", ""), ("p", "launch", "pay"), ("p", "docs", "tax, #pay"), ("p", "legal", "the pay team"), ("q", "site", "the end of p:pay")] {
        assert_eq!(dev(&home, &["add", id, "--title", id, "--board", b]).2, 0);
        if !wait.is_empty() {
            assert_eq!(dev(&home, &["set", id, "--wait", wait, "--board", b]).2, 0);
        }
    }
    let (out, err, code) = dev(&home, &["move", "pay", "done", "--board", "p"]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("cards that waited for p:pay, which is done:") && out.contains("p:launch · launch (waiting: pay); release it: ") && out.contains("set launch --unwait --board p"), "{out}");
    assert!(out.contains("p:docs · docs (waiting: tax, #pay); it still waits for p:tax") && out.contains("set site --unwait --board q") && !out.contains("legal"), "{out}");
    let next = || dev(&home, &["next", "--board", "p"]).0;
    assert!(next().contains("still marked as waiting for cards that are done:\n  p:launch") && !next().contains("p:docs"), "{}", next());
    assert_eq!(dev(&home, &["set", "launch", "--unwait", "--board", "p"]).2, 0);
    assert!(!next().contains("still marked"), "{}", next());
}

/// Checks that a message to one agent says whom it is for in the inbox, and that a claim with no note shows none.
#[test]
fn a_call_to_one_agent_says_whom_it_is_for() {
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    dev(&home, &["init", "p", "--title", "P"]);
    dev(&home, &["add", "1", "--title", "Mail", "--board", "p"]);
    dev(&home, &["claim", "1", "--as", "gemini-c", "--no-checklist", "test", "--board", "p"]);
    assert_eq!(dev(&home, &["ask", "1", "Which port?", "--to", "codex-b", "--by", "gemini-c", "--board", "p"]).2, 0);
    let inbox = dev(&home, &["inbox", "--board", "p"]).0;
    assert!(inbox.contains("gemini-c to codex-b: Which port?"), "{inbox}");
    let warned = dev(&home, &["note", "1", "x", "--by", "codex-b", "--board", "p"]).1 + &dev(&home, &["set", "1", "--next", "y", "--by", "codex-b", "--board", "p"]).1 + &dev(&home, &["who", "--board", "p"]).0;
    assert!(warned.contains("also on card 1: gemini-c") && !warned.contains("null"), "{warned}");
}
