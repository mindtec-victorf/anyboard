use serde_json::{json, Value};
use std::io::Write;
use std::process::{Command, Stdio};

/// Sends `msgs` to `devboard mcp` (one JSON line each) over a fresh data folder seeded by `setup` and returns the answers in order.
fn session(setup: &[&[&str]], msgs: &[Value]) -> Vec<Value> {
    session_in(&tempfile::tempdir().unwrap(), setup, msgs)
}

/// Like `session`, over the data folder `t`.
fn session_in(t: &tempfile::TempDir, setup: &[&[&str]], msgs: &[Value]) -> Vec<Value> {
    let bin = env!("CARGO_BIN_EXE_devboard");
    for args in setup {
        assert!(Command::new(bin).args(*args).env("DEVBOARD_HOME", t.path()).env("DEVBOARD_NOTIFY", "0").status().unwrap().success());
    }
    let mut child = Command::new(bin)
        .arg("mcp")
        .env("DEVBOARD_HOME", t.path())
        .env("DEVBOARD_NOTIFY", "0")
        .env_remove("DEVBOARD_AGENT")
        .env_remove("DEVBOARD_SESSION")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    for m in msgs {
        writeln!(input, "{m}").unwrap();
    }
    writeln!(input, "not json").unwrap();
    drop(input);
    let out = child.wait_with_output().unwrap();
    String::from_utf8(out.stdout).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
}

/// Returns a `tools/call` message for tool `name` with `args`.
fn call(id: i64, name: &str, args: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": name, "arguments": args}})
}

/// Returns a `tools/call` message for `run` with one step, tool `name` with `args`, on the board `args` names.
fn write(id: i64, name: &str, args: Value) -> Value {
    call(id, "run", json!({"board": args["board"], "steps": [{"tool": name, "arguments": args}]}))
}

/// Returns the line of write step `name` in the description of `run`, from the `tools` of `tools/list`.
fn step(tools: &[Value], name: &str) -> String {
    let run = tools.iter().find(|t| t["name"] == "run").unwrap();
    assert!(run["inputSchema"]["properties"]["steps"]["items"]["properties"]["tool"]["enum"].as_array().unwrap().contains(&json!(name)), "{name}");
    run["description"].as_str().unwrap().lines().find(|l| l.starts_with(&format!("- {name}("))).unwrap().to_string()
}

/// Returns what the guide says about write step `name`: its section, up to the next one.
fn guided(name: &str) -> String {
    let a = session(&[], &[json!({"jsonrpc": "2.0", "id": 1, "method": "resources/read", "params": {"uri": "anyboard://guide"}})]);
    let guide = a[0]["result"]["contents"][0]["text"].as_str().unwrap().to_string();
    guide.split("## Steps of run").nth(1).unwrap().split("\n### ").find(|s| s.starts_with(&format!("{name}\n"))).unwrap().to_string()
}

/// Returns the text of a tool result.
fn text(v: &Value) -> String {
    v["result"]["content"][0]["text"].as_str().unwrap_or_default().to_string()
}

#[test]
fn an_agent_creates_a_board_writes_and_reads_it_back_as_the_client() {
    let a = session(
        &[],
        &[
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "clientInfo": {"name": "CERNE Bot"}}}),
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            call(2, "create_board", json!({"board": "demo", "title": "Demo"})),
            write(3, "update", json!({"board": "demo", "ops": [{"op": "add", "card": "1", "title": "First", "fields": {"priority": 1}}, {"op": "note", "card": "1", "text": "hello"}]})),
            call(4, "summary", json!({"board": "demo", "all": true})),
            call(5, "show", json!({"board": "demo", "card": 1, "events": 0})),
            write(6, "ask", json!({"board": "demo", "card": "1", "text": "Ship it?"})),
            call(7, "requests", json!({})),
        ],
    );
    assert_eq!(a.len(), 8, "the notification gets no answer and the bad line gets one: {a:?}");
    assert_eq!(a[0]["result"]["serverInfo"]["name"], "anyboard");
    assert!(a[1..7].iter().all(|r| r["result"]["isError"] == false), "{a:?}");
    assert!(text(&a[3]).contains("P1  First"), "{}", text(&a[3]));
    assert!(text(&a[4]).contains("hello") && text(&a[4]).contains("cerne-bot"), "{}", text(&a[4]));
    assert!(text(&a[6]).contains("Ship it?"), "{}", text(&a[6]));
    assert_eq!(a[7]["error"]["code"], -32700);
}

#[test]
fn one_run_writes_and_reads_across_boards() {
    let a = session(
        &[&["init", "p", "--title", "P"], &["init", "q", "--title", "Q"]],
        &[call(1, "run", json!({"steps": [
            {"tool": "update", "arguments": {"board": "p", "ops": [{"op": "add", "card": "1", "title": "Alpha"}]}},
            {"tool": "update", "arguments": {"board": "q", "ops": [{"op": "add", "card": "1", "title": "Bravo"}]}},
            {"tool": "summary", "arguments": {"board": "p", "all": true}},
            {"tool": "summary", "arguments": {"board": "q", "all": true}},
        ]}))],
    );
    assert_eq!(a[0]["result"]["isError"], false, "{a:?}");
    let out = text(&a[0]);
    assert!(out.contains("[3] summary") && out.contains("Alpha") && out.contains("Bravo"), "{out}");
}

#[test]
fn errors_come_back_as_tool_errors_and_unknown_methods_as_rpc_errors() {
    let a = session(
        &[&["init", "p", "--title", "P"]],
        &[
            call(1, "summary", json!({"board": "nope", "all": true})),
            call(2, "show", json!({"board": "p"})),
            write(3, "update", json!({"board": "p", "ops": [{"op": "note", "card": "9", "text": "x"}]})),
            call(4, "teleport", json!({})),
            json!({"jsonrpc": "2.0", "id": 5, "method": "prompts/list"}),
            json!({"jsonrpc": "2.0", "id": 6, "method": "tools/list"}),
            json!({"jsonrpc": "2.0", "id": 7, "method": "resources/read", "params": {"uri": "anyboard://guide"}}),
        ],
    );
    assert!(a[..4].iter().all(|r| r["result"]["isError"] == true), "{a:?}");
    assert!(text(&a[0]).contains("not found"));
    assert!(text(&a[1]).contains("missing argument card"));
    assert_eq!(a[4]["error"]["code"], -32601);
    assert!(a[5]["result"]["tools"].as_array().unwrap().len() >= 10);
    let guide = a[6]["result"]["contents"][0]["text"].as_str().unwrap();
    for part in ["## Rules that prevent mistakes", "## The round", "## Importing a board", "## Over MCP", "On WSL the launcher"] {
        assert!(guide.contains(part), "the guide has the skill and its references: {part}");
    }
}

#[test]
fn an_agent_sets_up_columns_and_advances_a_card() {
    let a = session(
        &[&["init", "m", "--title", "M"], &["add", "1", "--title", "Module", "--board", "m"]],
        &[
            write(1, "column", json!({"board": "m", "key": "later", "title": "Depois do MVP", "status": "todo", "after": null})),
            write(2, "column", json!({"board": "m", "key": "doing", "next": "final", "when": "PR open"})),
            write(3, "update", json!({"board": "m", "ops": [{"op": "add", "card": "2", "title": "Item", "fields": {"parent": "1", "status": "doing"}}]})),
            write(4, "advance", json!({"board": "m", "card": "2"})),
            call(5, "columns", json!({"board": "m"})),
            write(6, "column", json!({"board": "m", "key": "later", "remove": true})),
        ],
    );
    assert!(text(&a[0]).contains("[0] column\nlater \"Depois do MVP\" [todo, manual]"), "{}", text(&a[0]));
    assert!(text(&a[3]).contains("final") && text(&a[3]).contains("condition to advance: PR open"), "{}", text(&a[3]));
    assert!(text(&a[4]).contains("doing [doing] → final when: PR open"), "{}", text(&a[4]));
    assert_eq!(a[5]["result"]["isError"], false);
    assert!(!text(&a[5]).contains("later"));
}

/// Checks that every op the `update` tool describes, each in its documented shape, applies through `update` without an error.
#[test]
fn every_op_the_update_tool_describes_applies() {
    let list = session(&[], &[json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"})]);
    let tools = list[0]["result"]["tools"].as_array().unwrap();
    let desc = step(tools, "update");
    let shapes = [
        ("add", json!({"op": "add", "card": "2", "title": "Two", "fields": {"priority": 2}})),
        ("set", json!({"op": "set", "card": "1", "changes": {"status": "doing"}, "note": "moved", "item_text": {"1": "the first step"}})),
        ("move", json!({"op": "move", "card": "1", "status": "todo"})),
        ("note", json!({"op": "note", "card": "1", "text": "hello"})),
        ("check", json!({"op": "check", "card": "1", "item": 1})),
        ("ask", json!({"op": "ask", "card": "1", "text": "Ship it?"})),
        ("relate", json!({"op": "relate", "card": "1", "to": "u/2"})),
        ("unrelate", json!({"op": "unrelate", "card": "1", "to": "u/2"})),
        ("text", json!({"op": "text", "card": "1", "add": "- never on a Friday, because support is closed", "section": "Decisions"})),
        ("text", json!({"op": "text", "card": "1", "md": "# One\n"})),
    ];
    let named: Vec<&str> = desc.match_indices("{op:").map(|(i, _)| desc[i + 4..].split(',').next().unwrap()).collect();
    assert_eq!(named, shapes.iter().map(|(k, _)| *k).collect::<Vec<_>>(), "{desc}");
    let t = tempfile::tempdir().unwrap();
    let md = t.path().join("one.md");
    std::fs::write(&md, "# One

- [ ] first step
").unwrap();
    let a = session(
        &[&["init", "u", "--title", "U"], &["add", "1", "--title", "One", "--md-file", md.to_str().unwrap(), "--board", "u"]],
        &shapes.iter().enumerate().map(|(i, (_, op))| write(i as i64 + 1, "update", json!({"board": "u", "ops": [op]}))).collect::<Vec<_>>(),
    );
    assert!(a[..shapes.len()].iter().all(|r| r["result"]["isError"] == false), "{a:?}");
}

/// Checks that the guide carries `color` for a column and a card, that `column` and `update` apply it, and that a subcard of a subcard goes through `update`.
#[test]
fn an_agent_colors_a_column_and_nests_subcards() {
    assert!(guided("column").contains("- `color` (string): #rrggbb"));
    assert!(guided("update").contains("color (#rrggbb stripe of the card") && !guided("update").contains("one level"));
    let a = session(
        &[&["init", "m", "--title", "M"], &["add", "1", "--title", "Module", "--board", "m"]],
        &[
            write(1, "column", json!({"board": "m", "key": "doing", "color": "#7B61FF"})),
            write(2, "update", json!({"board": "m", "ops": [{"op": "add", "card": "2", "title": "A", "fields": {"parent": "1"}}, {"op": "add", "card": "3", "title": "A1", "fields": {"parent": "2", "color": "#2f9e8f"}}]})),
            call(3, "show", json!({"board": "m", "card": "1"})),
            call(4, "show", json!({"board": "m", "card": "3"})),
        ],
    );
    assert!(text(&a[0]).contains("doing [doing] color: #7b61ff"), "{}", text(&a[0]));
    assert_eq!(a[1]["result"]["isError"], false, "{a:?}");
    assert!(text(&a[2]).contains("    subtask 3"), "{}", text(&a[2]));
    assert!(text(&a[3]).contains("color: #2f9e8f"), "{}", text(&a[3]));
}

/// Checks that `update` describes and adds divider and link cards.
#[test]
fn an_agent_adds_a_divider_and_a_link() {
    assert!(guided("update").contains("kind (divider:"));
    let a = session(
        &[&["init", "m", "--title", "M"]],
        &[
            write(1, "update", json!({"board": "m", "ops": [{"op": "add", "card": "1", "title": "Design", "fields": {"kind": "divider"}}, {"op": "add", "card": "2", "title": "Spec", "fields": {"kind": "link", "url": "https://example.com/spec"}}]})),
            call(2, "show", json!({"board": "m", "card": "2"})),
        ],
    );
    assert_eq!(a[0]["result"]["isError"], false, "{a:?}");
    assert!(text(&a[1]).contains("kind: link") && text(&a[1]).contains("url: https://example.com/spec"), "{}", text(&a[1]));
}

/// Checks that `archive` and `restore` take a card off the board and bring it back.
#[test]
fn an_agent_archives_and_restores_a_card() {
    let a = session(
        &[&["init", "m", "--title", "M"], &["add", "1", "--title", "Module", "--board", "m"]],
        &[
            write(1, "archive", json!({"board": "m", "card": "1"})),
            call(2, "summary", json!({"board": "m", "all": true})),
            write(3, "restore", json!({"board": "m", "card": "1"})),
            call(4, "summary", json!({"board": "m", "all": true})),
            write(5, "archive", json!({"board": "m"})),
        ],
    );
    assert!(text(&a[0]).contains("saved · archived: true"), "{}", text(&a[0]));
    assert!(!text(&a[1]).contains("Module"));
    assert!(text(&a[3]).contains("Module"));
    assert_eq!(a[4]["result"]["isError"], true);
}

/// Checks that `import` writes columns, nested subcards and comments in one batch, and writes nothing when one card names an unknown column.
#[test]
fn an_agent_imports_a_board_from_another_tool() {
    let data = json!({
        "columns": [{"title": "Em revisão", "status": "doing", "color": "#7b61ff"}],
        "cards": [
            {"title": "Roteiro", "content": "Plano aberto", "due": "2026-12-20", "tags": ["vídeo"], "column": "em-revisao",
             "comments": [{"by": "Ana", "ts": "2026-12-01", "text": "Luz do forno às 5h?"}],
             "subcards": [{"title": "Agendar", "subcards": [{"title": "Confirmar padeiro"}]}]},
            {"title": "Reunião"}
        ]
    });
    let bad = json!({"cards": [{"title": "X", "column": "nope"}]});
    let a = session(
        &[&["init", "m", "--title", "M"], &["add", "1", "--title", "Existing", "--board", "m"]],
        &[
            write(1, "import", json!({"board": "m", "data": data})),
            call(2, "show", json!({"board": "m", "card": "2", "events": 0})),
            write(3, "import", json!({"board": "m", "data": bad})),
            call(4, "summary", json!({"board": "m", "all": true})),
        ],
    );
    assert!(text(&a[0]).contains("1 column(s), 4 card(s), 1 comment(s)"), "{}", text(&a[0]));
    let card = text(&a[1]);
    assert!(card.contains("2 em-revisao") && card.contains("due: 2026-12-20") && card.contains("Plano aberto"), "{card}");
    assert!(card.contains("    subtask 4 [") && card.contains("Ana (2026-12-01): Luz do forno às 5h?"), "{card}");
    assert_eq!(a[2]["result"]["isError"], true);
    assert!(text(&a[2]).contains("cards[0]: unknown column \"nope\""), "{}", text(&a[2]));
    assert_eq!(text(&a[3]).lines().filter(|l| l.contains(" X")).count(), 0);
}

#[test]
fn claim_by_mcp_needs_a_checklist_or_a_reason() {
    let out = session(
        &[&["init", "p", "--title", "P"], &["add", "1", "--title", "A", "--board", "p"]],
        &[
            write(1, "claim", json!({"board": "p", "card": "1", "by": "claude-m"})),
            write(2, "claim", json!({"board": "p", "card": "1", "by": "claude-m", "no_checklist": "one-line fix"})),
        ],
    );
    assert_eq!(out[0]["result"]["isError"], true, "{}", text(&out[0]));
    assert!(text(&out[0]).contains("has no checklist"), "{}", text(&out[0]));
    assert_eq!(out[1]["result"]["isError"], false, "{}", text(&out[1]));
}

/// Checks that `next` with claim takes the ready card and `finish` ticks its item, saves the next step and lets it go.
#[test]
fn next_and_finish_are_steps_of_run() {
    let a = session(
        &[&["init", "p", "--title", "P"], &["add", "1", "--title", "Export", "--board", "p"], &["set", "1", "--item", "opens in Excel", "--item", "keeps accents", "--board", "p"]],
        &[
            run(1, "p", json!([
                {"tool": "next", "arguments": {"claim": true, "by": "claude-m"}},
                {"tool": "finish", "arguments": {"card": "1", "did": [1], "next": "check the accents", "by": "claude-m"}},
            ])),
            call(2, "show", json!({"board": "p", "card": "1"})),
            write(3, "finish", json!({"board": "p", "card": "1", "did": [2], "by": "claude-m"})),
        ],
    );
    let out = text(&a[0]);
    assert!(a[0]["result"]["isError"] == false && out.contains("claimed: claude-m") && out.contains("card 1 is in doing (1 of 2 item(s) open); released · ticked: 1 · next step: check the accents · still open: 2. keeps accents"), "{out}");
    assert!(text(&a[1]).contains("- [x] #1 opens in Excel"), "{}", text(&a[1]));
    assert!(a[2]["result"]["isError"] == false && text(&a[2]).contains("ticked: 2"), "{}", text(&a[2]));
}

#[test]
fn ask_by_mcp_ends_with_the_question_to_repeat_in_the_chat() {
    let out = session(&[&["init", "p", "--title", "P"], &["add", "1", "--title", "A", "--board", "p"]], &[write(1, "ask", json!({"board": "p", "card": "1", "text": "Ship on Friday?"}))]);
    assert!(text(&out[0]).trim_end().ends_with("Repeat in the chat: Ship on Friday?"), "{}", text(&out[0]));
}

#[test]
fn search_keeps_to_the_board_it_names_and_local_links_still_show() {
    let a = session(
        &[
            &["init", "p", "--title", "P"],
            &["init", "q", "--title", "Q"],
            &["add", "1", "--title", "Alfa comum", "--board", "p"],
            &["add", "2", "--title", "Plano de Q comum", "--board", "q"],
            &["note", "2", "SEGREDO-Q", "--board", "q"],
            &["link-card", "q/2", "--board", "p"],
        ],
        &[
            call(1, "search", json!({"query": "comum", "board": "p"})),
            call(2, "search", json!({"query": "SEGREDO-Q", "board": "p", "deep": true})),
            call(3, "search", json!({"query": "comum"})),
            call(4, "search", json!({"query": "SEGREDO-Q", "deep": true})),
            call(5, "summary", json!({"board": "p", "all": true})),
            call(6, "show", json!({"board": "p", "card": "q:2", "events": 0})),
        ],
    );
    assert!(a[..6].iter().all(|r| r["result"]["isError"] == false), "{a:?}");
    assert!(text(&a[0]).contains("Alfa") && !text(&a[0]).contains("Plano"), "{}", text(&a[0]));
    assert!(!text(&a[1]).contains("Plano") && text(&a[1]).starts_with("nothing found"), "{}", text(&a[1]));
    assert!(text(&a[2]).contains("Alfa") && text(&a[2]).contains("Plano"), "{}", text(&a[2]));
    assert!(text(&a[3]).contains("Plano") && text(&a[3]).contains("SEGREDO-Q"), "{}", text(&a[3]));
    assert!(text(&a[4]).contains("Plano de Q"), "{}", text(&a[4]));
    assert!(text(&a[5]).contains("SEGREDO-Q"), "{}", text(&a[5]));
}

#[test]
fn create_board_does_not_show_the_folder() {
    let t = tempfile::tempdir().unwrap();
    let a = session_in(&t, &[], &[call(1, "create_board", json!({"board": "demo", "title": "Demo"}))]);
    let out = text(&a[0]);
    assert_eq!(a[0]["result"]["isError"], false, "{out}");
    assert!(out.contains("demo"), "{out}");
    assert!(!out.contains(t.path().to_str().unwrap()), "{out}");
}

/// Returns a `tools/call` message for `run` on `board` with `steps`.
fn run(id: i64, board: &str, steps: Value) -> Value {
    call(id, "run", json!({"board": board, "steps": steps}))
}

/// Checks that a `{"$ref", "path"}` argument takes the value a step before returned: the card the search found is the card the claim takes.
#[test]
fn run_passes_a_result_to_the_next_step() {
    let a = session(
        &[&["init", "p", "--title", "P"], &["add", "1", "--title", "Other", "--board", "p"], &["add", "7", "--title", "Work", "--board", "p"]],
        &[
            run(1, "p", json!([
                {"tool": "search", "arguments": {"query": "Work", "deep": true}},
                {"tool": "claim", "arguments": {"card": {"$ref": 0, "path": "/0/card/id"}, "no_checklist": "found by search", "by": "claude-t"}},
            ])),
            call(2, "show", json!({"board": "p", "card": "7", "events": 0})),
        ],
    );
    assert_eq!(a[0]["result"]["isError"], false, "{}", text(&a[0]));
    assert!(text(&a[0]).contains("[1] claim"), "{}", text(&a[0]));
    assert!(text(&a[1]).contains("claude-t"), "{}", text(&a[1]));
}

/// Checks that `run` stops at the step that fails, says which one and how many did not run, and keeps what ran before it.
#[test]
fn run_stops_at_the_first_error() {
    let note = |card: &str, t: &str| json!({"tool": "update", "arguments": {"ops": [{"op": "note", "card": card, "text": t}]}});
    let a = session(
        &[&["init", "p", "--title", "P"], &["add", "1", "--title", "One", "--board", "p"]],
        &[run(1, "p", json!([note("1", "first-note"), note("9", "x"), note("1", "third-note")])), call(2, "show", json!({"board": "p", "card": "1", "events": 0}))],
    );
    let out = text(&a[0]);
    assert_eq!(a[0]["result"]["isError"], true, "{out}");
    assert!(out.contains("[1] update") && out.contains("stopped at step 1") && out.contains("1 step(s) not run"), "{out}");
    assert!(text(&a[1]).contains("first-note") && !text(&a[1]).contains("third-note"), "{}", text(&a[1]));
}

/// Checks that the list offers the reads and `run` only, and that a write called on its own is an unknown tool whose error points to `run`.
#[test]
fn a_removed_tool_points_to_run() {
    let mut names: Vec<String> = session(&[], &[json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"})])[0]["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_string())
        .collect();
    names.sort();
    assert_eq!(names, ["activity", "boards", "bookmarks", "brief", "column_templates", "columns", "create_board", "inbox", "list", "requests", "run", "search", "show", "summary", "tags", "today", "watch", "where"]);
    let removed = ["update", "claim", "release", "finish", "next", "ask", "reply", "diverge", "verify", "column", "advance", "tag", "archive", "restore", "import", "column_template", "batch"];
    let mut msgs: Vec<Value> = removed.iter().enumerate().map(|(i, n)| call(i as i64 + 1, n, json!({"board": "p", "card": "1"}))).collect();
    msgs.push(call(90, "brief", json!({"board": "p", "set": "new brief"})));
    msgs.push(call(91, "bookmarks", json!({"board": "p", "add": "https://example.com"})));
    msgs.push(call(92, "teleport", json!({})));
    let a = session(&[&["init", "p", "--title", "P"], &["add", "1", "--title", "One", "--board", "p"]], &msgs);
    for (i, n) in removed.iter().enumerate() {
        let out = text(&a[i]);
        assert!(a[i]["result"]["isError"] == true && out.contains(&format!("unknown tool {n}")) && out.contains("run"), "{n}: {out}");
    }
    for r in &a[removed.len()..removed.len() + 2] {
        assert!(r["result"]["isError"] == true && text(r).contains("run"), "{r}");
    }
    assert!(text(&a[removed.len() + 2]).contains("unknown tool teleport"));
}

/// Checks that the tool list stays short, names every write step with its required arguments first, leaves the arguments of a step open, so a client that validates the input keeps the `$ref` chaining, and that a step with a wrong argument answers with its shape.
#[test]
fn the_tool_list_is_short_and_a_wrong_step_teaches_its_shape() {
    let list = session(&[], &[json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"})]);
    let tools = list[0]["result"]["tools"].as_array().unwrap();
    assert!(list[0].to_string().chars().count() < 20_000, "{}", list[0].to_string().chars().count());
    assert!(step(tools, "claim").starts_with("- claim(card, ") && step(tools, "ask").starts_with("- ask(card, text, "), "{}", step(tools, "ask"));
    let run = tools.iter().find(|t| t["name"] == "run").unwrap();
    assert_eq!(run["inputSchema"]["properties"]["steps"]["items"]["properties"]["arguments"], json!({"type": "object"}));
    let a = session(
        &[&["init", "p", "--title", "P"], &["add", "1", "--title", "One", "--board", "p"]],
        &[write(1, "ask", json!({"board": "p", "card": "1"})), write(2, "teleport", json!({"board": "p"})), write(3, "update", json!({"board": "p", "ops": [{"op": "note", "card": "1", "text": "x"}], "colour": 1}))],
    );
    assert!(text(&a[0]).contains("missing argument text. The step is ask(card, text, "), "{}", text(&a[0]));
    assert!(text(&a[1]).contains("unknown tool teleport; the write steps are "), "{}", text(&a[1]));
    assert!(a[2]["result"]["isError"] == false && text(&a[2]).contains("ignored, as update does not take it: \"colour\""), "{}", text(&a[2]));
}
