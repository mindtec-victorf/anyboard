use crate::cli::{args, commands, fmt};
use serde_json::{json, Map, Value};
use std::io::{BufRead, Write};

const GUIDE: &str = concat!(
    include_str!("../skills/devboard/SKILL.md"),
    "\n",
    include_str!("../skills/devboard/reference/operator.md"),
    "\n",
    include_str!("../skills/devboard/reference/orchestrator.md"),
    "\n",
    include_str!("../skills/devboard/reference/working.md"),
    "\n",
    include_str!("../skills/devboard/reference/agents.md"),
    "\n",
    include_str!("../skills/devboard/reference/organizing.md"),
    "\n",
    include_str!("../skills/devboard/reference/commands.md"),
    "\n",
    include_str!("../skills/devboard/reference/cloud.md"),
    "\n",
    include_str!("../skills/devboard/reference/wsl.md"),
    "\n",
    include_str!("../skills/devboard/reference/import.md"),
);
const PROTOCOL: &str = "2025-06-18";
const READS: &[&str] = &["boards", "summary", "show", "where", "list", "search", "inbox", "requests", "today", "activity", "brief", "columns", "tags", "bookmarks", "column_templates"];
const INSTRUCTIONS: &str = "AnyBoard keeps one Kanban board per project for agents and people. The tools read, one call each: start a round with `where` (your card, or the cards free to take) and `inbox` (messages people left you); `today` answers how things stand and `requests` lists, card by card, everything that waits for the person. To find a card: `search`, `list` (the whole board, a column or the subcards of a card), `show`. Every write goes through `run`, in one call: steps in order, such as `next` (the next card ready; with claim, takes it), `claim` (say you are on a card), `update` (ops: add, set, note, check, ask, ...), `ask` (ask the person), `finish` (tick the items done, save the next step and let the card go); a step can use what an earlier step returned with {\"$ref\": n, \"path\": \"/json/pointer\"}. A typical round is two calls: `where`, then `run` [claim, update note, finish]. The full guide is the resource anyboard://guide.";

#[derive(Default)]
pub struct Session {
    by: Option<String>,
    pub web: bool,
    pub remote: Option<Remote>,
}

pub struct Remote {
    pub by: String,
    pub person: String,
    pub boards: Vec<String>,
    pub edit: bool,
    pub talk: bool,
}

/// Returns the ids of the boards of this server that remote caller `r` may open, in name order, without For you; empty when the data root cannot be read.
fn open_boards(r: &Remote) -> Vec<String> {
    let db = crate::store::db::Db::open_ro(&crate::store::db::home()).ok().flatten();
    let all = crate::store::home::list_boards(db.as_ref()).unwrap_or_default();
    all.into_iter().map(|(b, _)| b).filter(|b| r.boards.contains(b)).collect()
}

/// Returns the refusal for board `b`, which the caller cannot open here: the first 10 of `open`, the boards it can, how many more there are, and where a board that exists only on a computer is reached. It says the same for a board that does not exist and for one the caller may not see.
fn unknown_board(b: &str, open: &[String]) -> String {
    let more = if open.len() > 10 { format!(" and {} more (`boards` lists them)", open.len() - 10) } else { String::new() };
    let names = if open.is_empty() { "none".to_string() } else { open.iter().take(10).cloned().collect::<Vec<_>>().join(", ") };
    format!("unknown board {b}; the boards you can open on this server: {names}{more}. A board kept only on a computer is not here: use the devboard command line on that computer")
}

/// Checks that a remote caller may run tool `name` with arguments `a`: no `watch` (it follows the agents of the machine that serves the board), `create_board` only for an editor whose board list already names the new id and without `repo` (a folder of the caller's machine), no `verify` (it attaches files of the caller's machine), a board it may open (named in the `board` argument; `search`, `requests`, `where` and `run` need one and a search query may not name boards; For you, `user`, only when it may open every board For you reads, see `whole`), and the role the tool needs. Returns the refusal message otherwise.
fn allowed(name: &str, a: &Map<String, Value>, r: &Remote) -> Result<(), String> {
    if name == "create_board" {
        if !(r.edit && text(a, "board").is_some_and(|b| r.boards.contains(&b))) {
            return Err("this connection cannot create boards".into());
        }
        if a.contains_key("repo") {
            return Err("leave repo out: it names a folder on your machine".into());
        }
    }
    if name == "verify" {
        return Err("verify attaches the files of your comparison, so it only works on your own machine".into());
    }
    if name == "watch" {
        return Err("watch waits for the cards of an agent of this machine; read inbox instead".into());
    }
    if name == "search" && text(a, "query").is_some_and(|q| q.contains("board:")) {
        return Err("name the board with the board argument".into());
    }
    match text(a, "board") {
        Some(b) if !r.boards.contains(&b) || (b == crate::store::board::USER_BOARD && !whole(r)) => return Err(unknown_board(&b, &open_boards(r))),
        None if matches!(name, "search" | "requests" | "where" | "run") => return Err("missing argument board".into()),
        _ => {}
    }
    if text(a, "from").is_some_and(|b| !r.boards.contains(&b)) {
        return Err(unknown_board(&text(a, "from").unwrap_or_default(), &open_boards(r)));
    }
    let writes_brief = name == "brief" && (a.contains_key("set") || a.contains_key("replace"));
    let takes = name == "next" && a.get("claim") == Some(&json!(true));
    let edit = writes_brief || takes || (name == "bookmarks" && a.contains_key("add")) || matches!(name, "update" | "claim" | "release" | "finish" | "column" | "tag" | "advance" | "archive" | "restore" | "import" | "column_template");
    let talk = matches!(name, "ask" | "reply" | "diverge");
    if (edit && !r.edit) || (talk && !r.talk) {
        return Err("your role cannot do this on this board".into());
    }
    Ok(())
}

/// Returns whether a remote caller may open every board For you reads (see `userboard::sources`); false when the data root cannot be read.
fn whole(r: &Remote) -> bool {
    let home = crate::store::db::home();
    let all = crate::store::db::Db::open_ro(&home).and_then(|db| db.map(|db| crate::special::userboard::sources(&db)).transpose());
    all.is_ok_and(|s| s.unwrap_or_default().iter().all(|b| r.boards.contains(&b.id)))
}

/// Returns the `boards` tool result for a remote caller: the board rows of the data root (as `GET /api/boards` gives them, in JSON) limited to the boards it may open, For you counting only their cards.
fn remote_boards(r: &Remote) -> Value {
    let home = crate::store::db::home();
    let opened = crate::store::db::Db::open_ro(&home).map(|db| db.map(|mut db| {
        db.only = Some(r.boards.clone());
        db
    }));
    match opened.and_then(|db| crate::store::admin::overview(db.as_ref())) {
        Ok(rows) => {
            let seen: Vec<Value> = rows.into_iter().filter(|x| x.get("id").and_then(Value::as_str).is_some_and(|id| r.boards.iter().any(|b| b == id))).map(Value::Object).collect();
            json!({"content": [{"type": "text", "text": Value::Array(seen).to_string()}], "isError": false})
        }
        Err(e) => json!({"content": [{"type": "text", "text": e.render()}], "isError": true}),
    }
}

/// Returns the write steps of `run`: name, description and JSON Schema of the arguments of every tool that writes, which runs only as a step of `run` (see `top`). `brief` and `bookmarks` also read as tools of their own.
fn writes() -> Vec<Value> {
    let board = json!({"type": "string", "description": "board id, as `boards` lists it (default: the board of the run)"});
    let card = json!({"type": ["string", "integer"], "description": "card id"});
    let by = json!({"type": "string", "description": "who writes (default: DEVBOARD_AGENT, else the MCP client's name)"});
    let tool = |name: &str, desc: &str, props: Value, req: &[&str]| json!({"name": name, "description": desc, "inputSchema": {"type": "object", "properties": props, "required": req.iter().filter(|k| **k != "board").collect::<Vec<_>>()}});
    vec![
        tool("update", "Write to a board in one batch: all ops apply or none do. Ops: {op:add, card, title, fields, md?, no_checklist?}, {op:set, card, changes, note?, items?, item_text?, no_checklist?}, {op:move, card, status}, {op:note, card, text}, {op:check, card, item (1-based)}, {op:ask, card, text}, {op:relate, card, to: <board>/<card>} and {op:unrelate, card, to} (relate the card to a card of any board, or undo it), {op:text, card, add, section?, after? or before?} (add lines at the end of the card text, or of that section, created when missing, or by the line that has the text of after or before: decisions, rules and values go there as you work, each with why) or {op:text, card, md} (replace the whole text; the history keeps the old one). Ticking the last item takes the card to Final, where it keeps next and your claim: add the proof, then close it with set of status done, or with finish. Fields (in add, and as changes in set): status (todo, blocked, doing, final, done or a column of the board; moves the card), progress, priority (1-4), next, situation, due (YYYY-MM-DD), estimate, spent, tags, started, blocked, waiting, assignee, color (#rrggbb stripe of the card on the board; empty clears), kind (divider: a title that splits the column into sections, no text; link: a card that opens url; empty: a regular card; neither counts in the column or the progress), url (where a link card points: http(s)://... or #/b/<board> or #/b/<board>/c/<card>), parent (makes the card a subtask of that card; a subtask can have subtasks of its own, at any depth, but never one of its ancestors; progress climbs the tree), brief (what delivery means and the points that matter, about 800 characters; give every new card one). items (in set) adds checklist items, each saying what delivery means and how to check it; item_text (in set) corrects the text of items by their number from 1, such as {\"2\": \"new text\"}, keeping their tick, with both texts in the history; starting a card (started, in add or set) with no checklist is refused (in add, give md with - [ ] items; no_checklist gives the reason a card needs none), and Final or Done is refused while an item is open unless diverge names it. refs (list of <kind>:<approved screen>@<url>, the approved screens the real pages must match before Final or Done).", json!({"board": board, "ops": {"type": "array", "items": {"type": "object", "properties": {"fields": {"type": "object", "properties": {"color": {"type": "string", "description": "#rrggbb stripe of the card; empty clears"}, "kind": {"type": "string", "enum": ["divider", "link", ""], "description": "divider or link; empty = a regular card"}, "url": {"type": "string", "description": "where a link card points: http(s)://... or #/b/<board>[/c/<card>]"}}}, "changes": {"type": "object", "properties": {"color": {"type": "string", "description": "#rrggbb stripe of the card; empty clears"}}}}}}, "by": by}), &["board", "ops"]),
        tool("claim", "Tell the other agents you are working on a card for the next 2 hours; claim again to renew. With item, take one checklist item and leave the others free; a refusal lists the free items. Refused on a card that is done (to reopen it: update, op set with status doing) and on one with no checklist: first write what delivery means as items (update, op set with items), or pass no_checklist with why the card needs none. Returns the briefs of the board, the parents and the card, and its checklist: read them before you work.", json!({"board": board, "card": card, "item": {"type": "integer", "description": "take only this checklist item (1-based), so other agents can take the others"}, "note": {"type": "string"}, "no_checklist": {"type": "string", "description": "why this card needs no checklist (logged)"}, "by": by}), &["board", "card"]),
        tool("release", "Drop your claim on a card, with a note on what is done and what is next.", json!({"board": board, "card": card, "note": {"type": "string"}, "by": by}), &["board", "card"]),
        tool("finish", "End your work on a card in one step, all or nothing: tick the checklist items done, save the next step and drop your claim. When did leaves every item ticked, the card is Done if it has a proof (here or already on it), else it waits in Final. Give did, next or both. Returns the column the card is in and why, what is still open and the next card ready under the same parent.", json!({"board": board, "card": card, "did": {"type": "array", "items": {"type": "integer"}, "description": "checklist items done (1-based)"}, "proof": {"type": "array", "items": {"type": "string"}, "description": "what proves the step: a command and its result, or a commit"}, "unproven": {"type": "array", "items": {"type": "string"}, "description": "what nobody proved; it shows on the card until a proof covers it"}, "proves": {"type": "array", "items": {"type": "integer"}, "description": "with proof: the numbers of the points not proven yet that it covers"}, "next": {"type": "string", "description": "the next step of the card"}, "note": {"type": "string", "description": "handoff note for whoever picks it up"}, "by": by}), &["board", "card"]),
        tool("next", "The next card ready to start: in to do with a checklist, free, not blocked and not for the person. With claim, takes it for 2 hours, and two agents never get the same card.", json!({"board": board, "claim": {"type": "boolean", "description": "take it"}, "by": by}), &["board"]),
        tool("ask", "Ask the person something on a card; the card waits for them until they answer. The result ends with 'Repeat in the chat: <question>': end your chat answer with that question too, because a question only on the card does not reach the person.", json!({"board": board, "card": card, "text": {"type": "string"}, "options": {"type": "array", "items": {"type": "string"}, "description": "answers the person can pick with one click"}, "suggest": {"type": "integer", "description": "the option you recommend (1 = the first)"}, "meanwhile": {"type": "string", "description": "what holds until they answer"}, "to": {"type": "string", "description": "another agent, by its name, instead of the person: you stopped and need it; it is told at once"}, "by": by}), &["board", "card", "text"]),
        tool("reply", "Answer message number n of a card: the first answer closes it, later answers continue its thread.", json!({"board": board, "card": card, "n": {"type": "integer"}, "text": {"type": "string"}, "by": by}), &["board", "card", "n", "text"]),
        tool("diverge", "Declare one point where the delivery differs from the brief or a reference, as '<item>: <why>'. It asks the person to accept or refuse it, and the card cannot enter Final or Done until they answer. With item, the checklist item it leaves open: Final and Done then accept that item open.", json!({"board": board, "card": card, "text": {"type": "string"}, "item": {"type": "integer", "description": "checklist item (1-based) the delivery leaves open"}, "by": by}), &["board", "card", "text"]),
        tool("brief", "Read the briefs to work from (the board's, the parents' and the card's), or write one: set = a whole brief, replace + with = change only that part (it must occur once). No card = the board's brief.", json!({"board": board, "card": card, "set": {"type": "string"}, "replace": {"type": "string"}, "with": {"type": "string"}, "by": by}), &["board"]),
        tool("bookmarks", "The board's links: addresses the team keeps on the board (a folder, a design file, a chat group), favorites first on the page. With add, adds one (or changes it when the board has it).", json!({"board": board, "add": {"type": "string", "description": "http:// or https:// address to add"}, "name": {"type": "string", "description": "name shown (default: the site)"}, "icon": {"type": "string", "enum": ["drive", "figma", "globe", "chat", "doc", "link"], "description": "default: from the site"}, "pin": {"type": "boolean", "description": "favorite, shown on top of the board"}, "by": by}), &["board"]),
        tool("column", "Create, change or remove a column. A column stands for a status (todo, blocked, doing, final, done) or for none (free). The default column of a status gets the cards of that status on their own (a rename); other columns only get cards moved there. next and when say where advance takes a card and on what condition.", json!({"board": board, "key": {"type": "string", "description": "column id (lowercase letters, digits and -)"}, "title": {"type": "string", "description": "name shown on the page; empty = the standard name"}, "status": {"type": ["string", "null"], "description": "todo, blocked, doing, final or done; null = free"}, "default": {"type": "boolean"}, "after": {"type": ["string", "null"], "description": "place after this column; null = first"}, "next": {"type": ["string", "null"], "description": "where advance takes a card; null clears"}, "when": {"type": "string", "description": "condition to advance; empty clears"}, "color": {"type": "string", "description": "#rrggbb line on top of the column; empty = the color of its status"}, "later": {"type": "boolean", "description": "ideas and future: true keeps the cards of the column out of today"}, "remove": {"type": "boolean"}, "by": by}), &["board", "key"]),
        tool("advance", "Move a card to the next column of its column and return the condition written on that column. Check the condition (show gives it under advance) before advancing.", json!({"board": board, "card": card, "by": by}), &["board", "card"]),
        tool("tag", "Set the color of a tag on the board: every card carrying it shows it as a pill of that color on the page. Give a card its tags with update (set of tags).", json!({"board": board, "tag": {"type": "string"}, "color": {"type": "string", "description": "#rrggbb; empty = the automatic color, derived from the name"}, "by": by}), &["board", "tag", "color"]),
        tool("archive", "Archive a card, or a column with every card in it: they leave the board, summary and searches (search is:archived finds them) and keep their whole history. restore brings them back.", json!({"board": board, "card": card, "column": {"type": "string", "description": "column key; give card or column"}, "by": by}), &["board"]),
        tool("restore", "Bring back an archived card, or an archived column with its cards.", json!({"board": board, "card": card, "column": {"type": "string", "description": "column key; give card or column"}, "by": by}), &["board"]),
        tool("column_template", "Add a column at the end of the board from a column template: a new column with one new card per template card (with text and attachments when the template kept them); existing cards stay where they are. With save, keep column `save` of the board as template `name` instead (content: also each card's text and attachments).", json!({"board": board, "name": {"type": "string", "description": "template name, as column_templates lists it"}, "from": {"type": "string", "description": "board the template was saved on (default: this board, else the only board that has it)"}, "title": {"type": "string", "description": "name of the new column (default: the template's name)"}, "save": {"type": "string", "description": "column key to save as template name"}, "content": {"type": "boolean"}, "by": by}), &["board", "name"]),
        tool("import", "Import columns and cards from another tool (Unidade, Trello) into an existing board in one checked batch; nothing is written when one entry is wrong. data: {columns: [{key?, title, status?, color?}], cards: [{title, content?, due?, tags?, column?, comments?: [{by?, ts?, text}], subcards?: [cards]}]}. The guide (anyboard://guide, section Importing a board) says how to read Unidade or Trello and build it.", json!({"board": board, "data": {"type": "object", "properties": {"columns": {"type": "array", "items": {"type": "object"}}, "cards": {"type": "array", "items": {"type": "object"}}}}, "by": by}), &["board", "data"]),
        tool("verify", "Record that you compared each real page of the card (refs) with its approved screen, in the tool you chose, with the image or report as proof; it runs nothing. Final and Done need a passing record since the card's last change. Returns the briefs to deliver against.", json!({"board": board, "card": card, "proof": {"type": "array", "items": {"type": "string"}, "description": "paths of the images or reports of the comparison"}, "with": {"type": "string", "description": "the tool you used"}, "failed": {"type": "boolean", "description": "true when a page differs"}, "by": by}), &["board", "card"]),
    ]
}

const RUN: &str = "Every write, in one call: steps run in order, each {tool, arguments}. A step argument written {\"$ref\": n, \"path\": \"/json/pointer\"} takes the value step n (0-based) returned: reads answer in JSON inside run (whole lists, never a page: summary {board, cards: [...]}, list {board, column or card, cards: [...]}, show the card with every event, search [{board, card}], with deep also found), writes answer with their text. It stops at the first step that fails, says which and how many did not run; the steps before stay done. board, when given, is the board of every step (required over a remote connection). A typical round: summary, then run [claim, update note, update set status done]. The resource anyboard://guide, section Steps of run, says what each step does and what each argument takes; a step that fails for its arguments answers with its shape.";

const FIELDS: &str = " fields and changes take status, progress, priority, next, situation, due, estimate, tags, started, blocked, waiting, assignee, parent, brief, color, kind, url and refs.";

/// Returns the shape of write step `w` (see `writes`) in one line: `<name>(<arguments>): <first sentence of its description>`, the required arguments first and `?` after each of the others, `board` and `by` left out as the run gives them; `update` has the shape of its ops and the names of the fields.
fn shape(w: &Value) -> String {
    let (name, desc) = (w["name"].as_str().unwrap_or(""), w["description"].as_str().unwrap_or(""));
    let needed: Vec<&str> = w["inputSchema"]["required"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let more = w["inputSchema"]["properties"].as_object().into_iter().flat_map(|p| p.keys()).filter(|k| !matches!(k.as_str(), "board" | "by") && !needed.contains(&k.as_str())).map(|k| format!("{k}?"));
    let args = needed.iter().map(|k| k.to_string()).chain(more).collect::<Vec<_>>().join(", ");
    let (end, fields) = if name == "update" { (desc.find(" Ticking the last item"), FIELDS) } else { (desc.find(". ").map(|i| i + 1), "") };
    format!("{name}({args}): {}{fields}", &desc[..end.unwrap_or(desc.len())])
}

/// Returns what a write step got wrong in its arguments, `why`, with its shape (see `shape`) when `name` is one of `writes`, or the names of the steps when it is no tool at all.
fn taught(name: &str, why: &str) -> String {
    let all = writes();
    match all.iter().find(|w| w["name"] == name) {
        Some(w) => format!("{why}. The step is {}", shape(w)),
        None if why.starts_with("unknown tool") => format!("{why}; the write steps are {}, and every read is one too", all.iter().filter_map(|w| w["name"].as_str()).collect::<Vec<_>>().join(", ")),
        None => why.to_string(),
    }
}

/// Returns the names of the arguments in `a` that write step `name` does not take (see `writes`), in quotes and joined by commas; None when it takes them all or is no write step.
fn strange(name: &str, a: &Map<String, Value>) -> Option<String> {
    let all = writes();
    let takes = all.iter().find(|w| w["name"] == name)?["inputSchema"]["properties"].as_object()?;
    let odd: Vec<String> = a.keys().filter(|k| !takes.contains_key(*k)).map(|k| format!("{k:?}")).collect();
    (!odd.is_empty()).then(|| odd.join(", "))
}

/// Returns the agent guide with a section at its end on the steps of `run`: what each one does and what each argument takes, from `writes`.
fn guide() -> String {
    let mut s = format!("{GUIDE}\n## Steps of run\n\nEach step is `{{\"tool\": <name>, \"arguments\": {{...}}}}`; `board` and `by` come from the run.\n");
    for w in writes() {
        s.push_str(&format!("\n### {}\n\n{}\n\n", w["name"].as_str().unwrap_or(""), w["description"].as_str().unwrap_or("")));
        let needed = w["inputSchema"]["required"].as_array().cloned().unwrap_or_default();
        for (k, p) in w["inputSchema"]["properties"].as_object().into_iter().flatten().filter(|(k, _)| !matches!(k.as_str(), "board" | "by")) {
            let kind = p["type"].as_str().map(str::to_string).unwrap_or_else(|| p["type"].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(" or "));
            let one = p["enum"].as_array().map(|l| format!("one of {}. ", l.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", "))).unwrap_or_default();
            let must = if needed.contains(&json!(k)) { ", required" } else { "" };
            s.push_str(format!("- `{k}` ({kind}{must}): {one}{}", p["description"].as_str().unwrap_or("")).trim_end_matches([' ', ':']));
            s.push('\n');
        }
    }
    s
}

/// Returns the tool list: the reads (one call each, they never write), `run` (every write, as steps; its description has the `shape` of each write step of `writes`, and its `steps` schema their names and those of the reads, so the list stays short: `guide` has the rest) and `create_board`.
fn tools() -> Value {
    let board = json!({"type": "string", "description": "board id, as `boards` lists it"});
    let card = json!({"type": ["string", "integer"], "description": "card id"});
    let by = json!({"type": "string", "description": "who writes (default: DEVBOARD_AGENT, else the MCP client's name)"});
    let tool = |name: &str, desc: &str, props: Value, req: &[&str]| json!({"name": name, "description": desc, "inputSchema": {"type": "object", "properties": props, "required": req}});
    let steps: Vec<Value> = writes().iter().map(|w| w["name"].clone()).chain(READS.iter().map(|r| json!(r)).filter(|r| !matches!(r.as_str(), Some("brief" | "bookmarks")))).collect();
    let runs = format!("{RUN} The steps (? marks an optional argument):\n{}", writes().iter().map(|w| format!("- {}", shape(w))).collect::<Vec<_>>().join("\n"));
    json!([
        tool("boards", "List the boards: id, title, card counts and who is working where.", json!({"all": {"type": "boolean", "description": "include archived boards"}}), &[]),
        tool("summary", "The cards in progress on a board, one line each (id, column, priority, title and next action), and how many are in the other columns; all gives every card.", json!({"board": board, "all": {"type": "boolean", "description": "every card of the board"}, "column": {"type": "string", "description": "only this column: one of the board's columns, or a status (todo, blocked, doing, final, done) for every column that stands for it"}}), &["board"]),
        tool("show", "A card in about 1,500 characters: whole when it fits, else its goal, decisions and limits, open items, what is not proven, open questions, next step and its sections by size, the last line saying what is out; full gives all of it; what an agent session wrote ends with (back: <link or command>), the way back to that session.", json!({"board": board, "card": card, "events": {"type": "integer", "description": "how many events, 0 = all (default 5; all as a step of run). Each comes cut to one line; as a step of run they come whole"}, "full": {"type": "boolean", "description": "the whole card, however long"}}), &["board", "card"]),
        tool("where", "Where you are: your board and card, its parent and siblings, the next step and the commands to go on. Without a card of yours, the board and the cards free to take.", json!({"board": {"type": "string", "description": "board id (default: the board of your card, else the one of the folder; required over a remote connection)"}}), &[]),
        tool("list", "The whole board at a glance, column by column, as a person sees it; with `what`, the cards of a column or the subcards of a card, 20 a page with the total. Archived cards are left out.", json!({"board": board, "what": {"type": ["string", "integer"], "description": "column key, column title or card id"}, "as": {"type": "string", "enum": ["column", "card"], "description": "which one, when a column and a card have the same name"}, "page": {"type": "integer", "description": "from 1"}}), &["board"]),
        tool("search", "Find cards across boards, the most likely first (id, title, then the rest), 10 a page, each saying where it was found; when nothing matches, similar cards. Query words: for:user is:blocked is:archived is:late due:<YYYY-MM-DD[THH:MM] tag:x p:1 col:doing claimed:<agent> board:<id> has:files has:due re:<regex> (case-insensitive, at most 200 characters), plus free text. With deep, free text is also looked up in messages and replies, events and attachment names, and each card says where it was found (title, content, message, event or file).", json!({"query": {"type": "string"}, "board": board, "deep": {"type": "boolean", "description": "also search messages, events and attachment names"}, "page": {"type": "integer", "description": "from 1"}}), &["query"]),
        tool("inbox", "Messages people left for the agents on a board, unanswered first. Read it at the start of a round.", json!({"board": board}), &["board"]),
        tool("watch", "Wait for the next comment another person or agent leaves on the cards you hold, and return it with the command that answers it (or answer with the reply step of run); each comment is told once. Returns 'no new comment on your cards' when the time runs out: call it again to keep waiting. Other calls wait while it runs.", json!({"timeout": {"type": "integer", "description": "seconds to wait, 0 to 300 (default 50)"}, "by": by}), &[]),
        tool("requests", "Everything that waits for the person, card by card, on one board or on every board: the questions agents left and the cards assigned to them, with the last news of each.", json!({"board": board}), &[]),
        tool("today", "Today across every board, or on `board` alone, in at most 2,000 characters: what waits for the person, what is in progress, what fell behind and what was finished today. Read it to answer how things are going.", json!({"board": board}), &[]),
        tool("activity", "What each person and their agents did on the boards you open, board by board and card by card, with who wrote and the last change. Read it to follow or audit someone's work, or to line up what two people are doing.", json!({"who": {"type": "string", "description": "only this person and their agents (default: everyone)"}, "since": {"type": "string", "description": "from when: 2h, 7d (default) or a date, 2026-12-20"}, "board": board}), &[]),
        tool("columns", "The board's columns in order: the status each stands for (or free), which one is the default of its status, where advance takes a card and the condition to advance.", json!({"board": board}), &["board"]),
        tool("brief", "Read the briefs to work from: the board's, the parents' and the card's. No card = the board's brief. Write one with the brief step of run.", json!({"board": board, "card": card}), &["board"]),
        tool("tags", "The board's tags in name order, each with its color (#rrggbb: the one chosen for the board, or auto, derived from the name) and how many cards carry it.", json!({"board": board}), &["board"]),
        tool("bookmarks", "The board's links: addresses the team keeps on the board (a folder, a design file, a chat group), favorites first on the page. Add one with the bookmarks step of run.", json!({"board": board}), &["board"]),
        tool("column_templates", "The column templates of every board: a column with its cards, saved on one board and offered on all. Each shows its name, the board that keeps it and its card titles.", json!({}), &[]),
        tool("run", &runs, json!({"board": board, "steps": {"type": "array", "minItems": 1, "maxItems": 50, "items": {"type": "object", "properties": {"tool": {"type": "string", "enum": steps}, "arguments": {"type": "object"}}, "required": ["tool"]}}, "by": by}), &["steps"]),
        tool("create_board", "Create a board.", json!({"board": {"type": "string", "description": "new board id (letters, digits, - and _)"}, "title": {"type": "string"}, "repo": {"type": "array", "items": {"type": "string"}, "description": "folders linked to the board"}, "template": {"type": "string", "description": "board template (default: stages)"}, "by": by}), &["board", "title"]),
    ])
}

/// Returns argument `k` as text: a string as is, a number in decimal; None when absent or of another type.
fn text(a: &Map<String, Value>, k: &str) -> Option<String> {
    match a.get(k)? {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// Returns argument `k` as non-empty text, or the error `missing argument <k>`.
fn need(a: &Map<String, Value>, k: &str) -> Result<String, String> {
    text(a, k).filter(|s| !s.is_empty()).ok_or_else(|| format!("missing argument {k}"))
}

struct Line {
    opts: Vec<String>,
    rest: Vec<String>,
}

impl Line {
    /// Starts the line of command `name`.
    fn new(name: &str) -> Line {
        Line { opts: vec![name.into()], rest: Vec::new() }
    }

    /// Adds the switch `--<name>` when `on`.
    fn flag(mut self, name: &str, on: bool) -> Line {
        if on {
            self.opts.push(format!("--{name}"));
        }
        self
    }

    /// Adds option `name` with each of `values`, as `--<name>=<value>`, so a value is never read as an option whatever it starts with.
    fn opt(mut self, name: &str, values: impl IntoIterator<Item = String>) -> Line {
        self.opts.extend(values.into_iter().map(|v| format!("--{name}={v}")));
        self
    }

    /// Adds the positional values `values`, in order.
    fn put(mut self, values: impl IntoIterator<Item = String>) -> Line {
        self.rest.extend(values);
        self
    }

    /// Returns the arguments: the command, its options, then `--` and the positional values when there is any.
    fn done(mut self) -> Vec<String> {
        if !self.rest.is_empty() {
            self.opts.push("--".into());
            self.opts.append(&mut self.rest);
        }
        self.opts
    }
}

/// Returns the texts of list argument `k`, none when it is absent; fails with `<k> must be a list of texts` for anything else.
fn texts(a: &Map<String, Value>, k: &str) -> Result<Vec<String>, String> {
    let Some(list) = a.get(k).filter(|l| !l.is_null()) else { return Ok(Vec::new()) };
    let read: Option<Vec<String>> = list.as_array().and_then(|l| l.iter().map(|t| t.as_str().map(str::to_string)).collect());
    read.ok_or(format!("{k} must be a list of texts"))
}

/// Writes `v` as JSON to a file of its own in the temporary folder, whose name starts with `devboard-<kind>-`, and returns its path.
fn handed(kind: &str, v: &Value) -> Result<std::path::PathBuf, String> {
    let path = std::env::temp_dir().join(format!("devboard-{kind}-{}-{:?}.json", std::process::id(), std::thread::current().id()).replace(['(', ')'], ""));
    std::fs::write(&path, v.to_string()).map_err(|e| e.to_string())?;
    Ok(path)
}

/// Returns the refusal of tool `name` for a caller that came over HTTP (see `Session::web`), which never has a file of this computer read: only `verify`, which attaches files.
fn unreadable(name: &str) -> Option<&'static str> {
    (name == "verify").then_some("verify attaches files, and over HTTP no file of this computer is read. Run `devboard verify <card> --proof <file>` on the command line, or connect over stdio (`devboard mcp`)")
}

/// Returns what `finish` with arguments `a` says to a caller that came over HTTP when a proof looks like the path of a file: it stayed as text, and how to attach the file; empty otherwise.
fn left_as_text(a: &Map<String, Value>) -> &'static str {
    let path = |p: &str| p.contains(['/', '\\']) && !p.contains("://");
    if texts(a, "proof").unwrap_or_default().iter().any(|p| path(p)) {
        "the proof stayed as text: over HTTP no file of this computer is read. To attach the file, run `devboard attach <card> <file>` on the command line, or drop it on the card in the page\n"
    } else {
        ""
    }
}

/// Returns the CLI command line of tool `name` with arguments `a`, writing as `by` (who also claims, finishes and releases when it is a valid agent name), with `--json` when `json` and the tool is one of `READS`; `update` and `import` also return the file they wrote, which the caller removes. No argument becomes an option of the command, whatever its text (see `Line`). Fails with a message for an unknown tool or a missing argument.
fn command(name: &str, a: &Map<String, Value>, by: &str, json: bool) -> Result<(Vec<String>, Option<std::path::PathBuf>), String> {
    let on = |k: &str| a.get(k) == Some(&json!(true));
    let some = |k: &str| a.get(k).and_then(Value::as_str).map(str::trim).filter(|v| !v.is_empty()).map(str::to_string);
    let line = || Line::new(name);
    let board = || Ok::<_, String>(line().opt("board", [need(a, "board")?]));
    let card = || Ok::<_, String>(board()?.put([need(a, "card")?]));
    let as_ = || Some(by.to_string()).filter(|b| crate::model::ids::is_agent_name(b));
    let mut file = None;
    let cmd = match name {
        "boards" => line().flag("all", on("all")),
        "summary" => board()?.opt("column", text(a, "column")).flag("all", on("all")),
        "show" => card()?.flag("full", on("full")).opt("events", text(a, "events")),
        "search" => line().flag("deep", on("deep")).opt("board", text(a, "board")).opt("page", text(a, "page")).put([need(a, "query")?]),
        "where" => line().opt("board", text(a, "board")),
        "list" => {
            let as_what = text(a, "as");
            if as_what.as_deref().is_some_and(|k| k != "column" && k != "card") {
                return Err("as must be column or card".into());
            }
            board()?.flag("column", as_what.as_deref() == Some("column")).flag("card", as_what.as_deref() == Some("card")).opt("page", text(a, "page")).put(text(a, "what"))
        }
        "requests" => line().flag("all", text(a, "board").is_none()).opt("board", text(a, "board")),
        "ask" => {
            let suggest = a.get("suggest").filter(|n| !n.is_null()).map(|n| n.as_i64().map(|n| n.to_string()).ok_or("suggest must be the number of an option")).transpose()?;
            let options = texts(a, "options").map_err(|_| "options must be a list of texts")?;
            card()?.put([need(a, "text")?]).opt("option", options).opt("suggest", suggest).opt("meanwhile", text(a, "meanwhile")).opt("to", text(a, "to"))
        }
        "brief" => {
            let v = board()?.put(text(a, "card"));
            match (text(a, "set"), text(a, "replace")) {
                (Some(t), _) => v.opt("set", [t]),
                (None, Some(t)) => v.opt("replace", [t]).opt("with", [text(a, "with").unwrap_or_default()]),
                (None, None) => v,
            }
        }
        "diverge" => card()?.put([need(a, "text")?]).opt("item", text(a, "item")),
        "verify" => card()?.opt("proof", texts(a, "proof")?).opt("with", text(a, "with")).flag("failed", on("failed")),
        "reply" => card()?.put([need(a, "n")?, need(a, "text")?]),
        "claim" => card()?.opt("as", as_()).opt("note", text(a, "note")).opt("item", text(a, "item")).opt("sem-checklist", text(a, "no_checklist")),
        "release" => card()?.opt("as", as_()).opt("note", text(a, "note")),
        "finish" => {
            let did: Option<Vec<String>> = a.get("did").filter(|d| !d.is_null()).map_or(Some(Vec::new()), |d| d.as_array()?.iter().map(|n| n.as_i64().map(|n| n.to_string())).collect());
            let did = did.ok_or("did must be a list of checklist item numbers")?;
            let proves = a.get("proves").and_then(Value::as_array).map(|l| l.iter().map(Value::to_string).collect::<Vec<_>>().join(",")).filter(|l| !l.is_empty());
            card()?
                .opt("did", Some(did.join(",")).filter(|d| !d.is_empty()))
                .opt("next", text(a, "next"))
                .opt("note", text(a, "note"))
                .opt("proof", texts(a, "proof")?)
                .opt("unproven", texts(a, "unproven")?)
                .opt("proves", proves)
                .opt("as", as_())
        }
        "next" => board()?.flag("claim", on("claim")).opt("as", as_()),
        "update" => {
            let ops = a.get("ops").filter(|o| o.is_array()).ok_or("ops must be a list of ops")?;
            let path = handed("mcp", &json!({"board": need(a, "board")?, "ops": ops}))?;
            file = Some(path.clone());
            Line::new("apply").opt("board", [need(a, "board")?]).put([path.to_string_lossy().into_owned()])
        }
        "import" => {
            let data = a.get("data").filter(|d| d.is_object()).ok_or("data must be an object {columns, cards}")?;
            let v = board()?;
            let path = handed("mcp-import", data)?;
            file = Some(path.clone());
            v.put([path.to_string_lossy().into_owned()])
        }
        "today" => line().opt("board", text(a, "board").filter(|b| !b.is_empty())),
        "activity" => line().opt("since", some("since")).opt("board", text(a, "board").filter(|b| !b.is_empty())).put(some("who")),
        "watch" => {
            let secs = a.get("timeout").and_then(Value::as_u64).unwrap_or(50).min(300).to_string();
            line().flag("once", true).opt("timeout", [secs]).opt("as", [by.to_string()])
        }
        "inbox" | "columns" | "tags" => board()?,
        "bookmarks" => {
            let v = board()?;
            match text(a, "add") {
                Some(u) => v.opt("add", [u]).opt("name", text(a, "name")).opt("icon", text(a, "icon")).flag("pin", on("pin")),
                None => v,
            }
        }
        "tag" => board()?.opt("color", [text(a, "color").unwrap_or_default()]).put([need(a, "tag")?]),
        "column_templates" => Line::new("templates"),
        "column_template" => Line::new("template")
            .opt("board", [need(a, "board")?])
            .opt("from", text(a, "from"))
            .opt("title", text(a, "title"))
            .opt("save", text(a, "save"))
            .flag("content", on("content"))
            .put([need(a, "name")?]),
        "advance" => card()?,
        "archive" | "restore" => match (text(a, "card"), text(a, "column")) {
            (Some(c), _) => board()?.opt("card", [c]),
            (None, Some(k)) => board()?.opt("column", [k]),
            (None, None) => return Err("give card or column".into()),
        },
        "column" => {
            let is = |k: &str, v: bool| a.get(k) == Some(&json!(v));
            let null = |k: &str| a.get(k).is_some_and(Value::is_null);
            let given = |k: &str| a.get(k).and_then(Value::as_str).map(str::to_string);
            board()?
                .opt("title", text(a, "title"))
                .opt("when", text(a, "when"))
                .opt("color", text(a, "color"))
                .flag("free", null("status"))
                .opt("status", given("status"))
                .flag("first", null("after"))
                .opt("after", given("after"))
                .flag("no-next", null("next"))
                .opt("next", given("next"))
                .flag("default", is("default", true))
                .flag("no-default", is("default", false))
                .flag("later", is("later", true))
                .flag("no-later", is("later", false))
                .flag("remove", is("remove", true))
                .put([need(a, "key")?])
        }
        "create_board" => Line::new("init").opt("title", [need(a, "title")?]).opt("repo", texts(a, "repo")?).opt("template", text(a, "template")).put([need(a, "board")?]),
        _ => return Err(format!("unknown tool {name}")),
    };
    Ok((cmd.opt("by", [by.to_string()]).flag("json", json && READS.contains(&name)).done(), file))
}

/// Returns an MCP tool result holding `text`, an error when `failed`.
fn result(text: String, failed: bool) -> Value {
    json!({"content": [{"type": "text", "text": text}], "isError": failed})
}

/// Returns `v` with every object `{"$ref": n, "path": p}` in it replaced by the value at JSON pointer `p` (default: the whole value) of `done[n]`, the result of step n. Fails with a message when n is not a step that already ran or nothing is at `p`.
fn resolve(v: &Value, done: &[Value]) -> Result<Value, String> {
    match v {
        Value::Object(o) if o.contains_key("$ref") => {
            let n = o["$ref"].as_u64().ok_or("$ref must be the number of an earlier step")? as usize;
            let path = o.get("path").and_then(Value::as_str).unwrap_or("");
            let step = done.get(n).ok_or_else(|| format!("$ref {n}: no step {n} ran before this one"))?;
            step.pointer(path).cloned().ok_or_else(|| format!("$ref {n}: step {n} has nothing at {path}"))
        }
        Value::Object(o) => o.iter().map(|(k, x)| Ok((k.clone(), resolve(x, done)?))).collect::<Result<Map<_, _>, String>>().map(Value::Object),
        Value::Array(xs) => xs.iter().map(|x| resolve(x, done)).collect::<Result<Vec<_>, String>>().map(Value::Array),
        _ => Ok(v.clone()),
    }
}

/// Runs the `steps` of a `run` in order and returns one result with each answer under `[i] <tool>` (i from 0). Each step's arguments first have their `$ref`s replaced (see `resolve`) by what the steps before returned: a read (one of `READS`) returns its JSON, any other tool its text (as a JSON string when it is not JSON). The `board` and `by` of the run replace those of every step. Every step runs as `call` runs a tool, so a remote caller is checked on each one. An argument a write step does not take is ignored and named in the answer (see `strange`). Stops at the first step that fails, saying `stopped at step <i> (<tool>): <k> step(s) not run`, with `isError` set; the steps before it stay done. Refuses `run` and `create_board` as steps, arguments that are not an object (absent ones count as empty), and a list that is empty or has more than 50 steps.
fn run(a: &Map<String, Value>, session: &Session) -> Value {
    let steps = a.get("steps").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    if steps.is_empty() || steps.len() > 50 {
        return result("board: steps must be a list of 1 to 50 {tool, arguments}".into(), true);
    }
    let mut out = String::new();
    let mut done = Vec::new();
    for (i, st) in steps.iter().enumerate() {
        let name = st["tool"].as_str().unwrap_or("");
        let given = st.get("arguments").filter(|v| !v.is_null()).cloned().unwrap_or_else(|| json!({}));
        let odd = given.as_object().and_then(|g| strange(name, g));
        let r = match (name, resolve(&given, &done)) {
            ("run" | "create_board", _) => result(format!("board: {name} cannot be a step of run"), true),
            (_, Err(m)) => result(format!("board: {m}"), true),
            (_, Ok(Value::Object(mut args))) => {
                args.extend(["board", "by"].iter().filter_map(|k| Some((k.to_string(), a.get(*k)?.clone()))));
                call_as(name, &args, session, true)
            }
            (_, Ok(_)) => result("board: arguments must be an object".into(), true),
        };
        let text = r["content"][0]["text"].as_str().unwrap_or("").trim_end().to_string();
        out.push_str(&format!("[{i}] {name}\n{text}\n"));
        if let Some(odd) = odd {
            out.push_str(&format!("ignored, as {name} does not take it: {odd}\n"));
        }
        if r["isError"] == true {
            out.push_str(&format!("stopped at step {i} ({name}): {} step(s) not run\n", steps.len() - i - 1));
            return result(out, true);
        }
        done.push(serde_json::from_str(&text).unwrap_or(Value::String(text)));
    }
    result(out, false)
}

/// Checks that tool `name`, called with arguments `a` as a tool of its own and not as a step of `run`, is one the list offers: a write step of `run` (see `writes`) or `batch` gets `unknown tool <name>: writes go through run, ...` with the call to make instead, and `brief` with set or replace, or `bookmarks` with add, gets the same pointer to `run`. Any other name passes (an unknown one fails later as `unknown tool <name>`).
fn top(name: &str, a: &Map<String, Value>) -> Result<(), String> {
    let step = format!("{{\"board\": …, \"steps\": [{{\"tool\": \"{name}\", \"arguments\": {{…}}}}]}}");
    match name {
        "batch" => Err("unknown tool batch: writes go through run, which takes the calls as steps: {\"board\": …, \"steps\": [{\"tool\", \"arguments\"}, …]}".into()),
        "brief" if a.contains_key("set") || a.contains_key("replace") => Err(format!("brief only reads here: writes go through run, as {step}")),
        "bookmarks" if a.contains_key("add") => Err(format!("bookmarks only reads here: writes go through run, as {step}")),
        "brief" | "bookmarks" => Ok(()),
        _ if writes().iter().any(|w| w["name"] == name) => Err(format!("unknown tool {name}: writes go through run, as {step}")),
        _ => Ok(()),
    }
}

/// Runs tool `name` as `call_as` does, with the human text of every tool.
fn call(name: &str, a: &Map<String, Value>, session: &Session) -> Value {
    call_as(name, a, session, false)
}

/// Runs tool `name` as the matching CLI command on a thread of this process and returns its MCP result: the command's text (for `create_board`, `board <id> created` without the folder), with `isError` set and the error line appended when the command failed. The writer is the `by` argument, else `DEVBOARD_AGENT`, else the session's client name, else `agent`. A remote caller (see `Remote`) writes as its own user whatever `by` says, sees only its boards (the command runs with `Db::only`, so searches and linked cards of other boards stay out too) and is refused what `allowed` refuses. A caller over HTTP (see `Session::web`) has no file read: `verify` is refused (see `unreadable`) and the proofs of `finish` stay as text (see `left_as_text`). With `json`, a read (one of `READS`) answers in JSON, as `run` needs for `$ref`.
fn call_as(name: &str, a: &Map<String, Value>, session: &Session, json: bool) -> Value {
    if let Some(r) = &session.remote {
        if let Err(m) = allowed(name, a, r) {
            return json!({"content": [{"type": "text", "text": format!("board: {m}")}], "isError": true});
        }
    }
    if name == "run" {
        return run(a, session);
    }
    if let Some(m) = session.web.then(|| unreadable(name)).flatten() {
        return result(format!("board: {m}"), true);
    }
    if let (Some(r), "boards") = (&session.remote, name) {
        return remote_boards(r);
    }
    if let (Some(r), "column_template", None, None) = (&session.remote, name, text(a, "from"), text(a, "save")) {
        let sees = |b: &str| r.boards.iter().any(|x| x == b);
        let found = crate::store::db::Db::open_ro(&crate::store::db::home()).and_then(|db| {
            let db = db.ok_or_else(|| crate::error::BoardError::Usage(format!("no template {}; devboard templates lists them", crate::model::text::quoted(&text(a, "name").unwrap_or_default()))))?;
            crate::cli::column_templates::owner(&db, &text(a, "board").unwrap_or_default(), &text(a, "name").unwrap_or_default(), &sees)
        });
        return match found {
            Ok(fb) => {
                let mut a = a.clone();
                a.insert("from".into(), json!(fb));
                call(name, &a, session)
            }
            Err(e) => result(e.render(), true),
        };
    }
    if let (Some(r), "column_templates") = (&session.remote, name) {
        let home = crate::store::db::home();
        let sees = |b: &str| r.boards.iter().any(|x| x == b);
        return match crate::store::db::Db::open_ro(&home).and_then(|db| db.map_or(Ok(Vec::new()), |db| crate::cli::column_templates::list(&db, &sees))) {
            Ok(list) => result(crate::cli::column_templates::text(&list), false),
            Err(e) => result(e.render(), true),
        };
    }
    let by = session.remote.as_ref().map(|r| r.by.clone()).or_else(|| text(a, "by"))
        .or_else(|| std::env::var("DEVBOARD_AGENT").ok().filter(|v| !v.is_empty()))
        .or_else(|| session.by.clone())
        .unwrap_or_else(|| "agent".into());
    let only = session.remote.as_ref().map(|r| crate::store::owner::Caller { person: r.person.clone(), boards: r.boards.clone(), manages: Vec::new(), agent: true });
    let (r, mut out) = match command(name, a, &by, json) {
        Ok((mut cmd, file)) => {
            if session.web && name == "finish" {
                cmd.insert(1, "--as-text".into());
            }
            let ran = std::thread::Builder::new()
                .stack_size(args::STACK)
                .spawn(move || fmt::capture(|| args::parse_from(&cmd).and_then(|c| commands::run_as(c, only))))
                .map_err(|e| e.to_string())
                .and_then(|t| t.join().map_err(|_| "the command crashed".to_string()))
                .unwrap_or_else(|m| (Err(crate::error::BoardError::Io(m)), String::new()));
            if let Some(f) = file {
                let _ = std::fs::remove_file(f);
            }
            ran
        }
        Err(m) => (Err(crate::error::BoardError::Usage(taught(name, &m))), String::new()),
    };
    let failed = match r {
        Ok(()) | Err(crate::error::BoardError::Findings) => false,
        Err(e) => {
            out.push_str(&e.render());
            true
        }
    };
    let out = match out.split_once(" created at ") {
        Some((head, _)) if name == "create_board" => format!("{head} created\n"),
        _ => out,
    };
    let out = if out.trim().is_empty() { "ok".to_string() } else { out };
    let out = if session.web && name == "finish" && !failed { out + left_as_text(a) } else { out };
    json!({"content": [{"type": "text", "text": out}], "isError": failed})
}

/// Returns the client's name as a writer name: lowercase, every character outside letters, digits, `.`, `_` and `-` turned into `-`, trimmed to start and end on a letter or digit, at most 40 characters; None when nothing valid is left.
fn agent_name(client: &str) -> Option<String> {
    let s: String = client.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') { c } else { '-' }).collect();
    let s: String = s.trim_matches(|c: char| !c.is_ascii_alphanumeric()).chars().take(40).collect();
    Some(s).filter(|s| crate::model::ids::is_agent_name(s))
}

/// Answers one JSON-RPC message of an MCP connection: `initialize` (remembers the client's name in `session` as the default writer), `ping`, `tools/list`, `tools/call` (a write only as a step of `run`, see `top`), `resources/list` and `resources/read` (the agent guide at anyboard://guide); any other method gets error -32601. A notification (no `id`) gets no answer.
pub fn handle(msg: &Value, session: &mut Session) -> Option<Value> {
    let id = msg.get("id")?.clone();
    let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
    let p = msg.get("params").and_then(Value::as_object).cloned().unwrap_or_default();
    let result = match method {
        "initialize" => {
            session.by = p.get("clientInfo").and_then(|c| c.get("name")).and_then(Value::as_str).and_then(agent_name);
            let version = p.get("protocolVersion").and_then(Value::as_str).unwrap_or(PROTOCOL);
            json!({"protocolVersion": version, "capabilities": {"tools": {}, "resources": {}}, "serverInfo": {"name": "anyboard", "title": "AnyBoard", "version": env!("CARGO_PKG_VERSION")}, "instructions": INSTRUCTIONS})
        }
        "ping" => json!({}),
        "tools/list" => json!({"tools": tools()}),
        "tools/call" => {
            let name = p.get("name").and_then(Value::as_str).unwrap_or("");
            let a = p.get("arguments").and_then(Value::as_object).cloned().unwrap_or_default();
            match top(name, &a) {
                Ok(()) => call(name, &a, session),
                Err(m) => result(format!("board: {m}"), true),
            }
        }
        "resources/list" => json!({"resources": [{"uri": "anyboard://guide", "name": "guide", "title": "How agents use AnyBoard", "mimeType": "text/markdown"}]}),
        "resources/read" if p.get("uri").and_then(Value::as_str) == Some("anyboard://guide") => json!({"contents": [{"uri": "anyboard://guide", "mimeType": "text/markdown", "text": guide()}]}),
        "resources/read" => return Some(json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32602, "message": "unknown resource"}})),
        _ => return Some(json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": format!("method not found: {method}")}})),
    };
    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

/// Serves MCP over stdio: one JSON-RPC message per line on stdin, one answer per line on stdout, until stdin closes. While it runs, it is the one sender of the data folder when no other process is (see `sync::pump`), and when stdin closes it hands what still waits to a detached sender (see `sync::nudge`). A line that is not JSON gets error -32700.
pub fn stdio() -> crate::error::Result<()> {
    let mut session = Session::default();
    crate::sync::pump(crate::store::db::home());
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let answer = match serde_json::from_str::<Value>(&line) {
            Ok(m) => handle(&m, &mut session),
            Err(_) => Some(json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": "parse error"}})),
        };
        if let Some(a) = answer {
            let mut o = std::io::stdout().lock();
            let _ = writeln!(o, "{a}");
            let _ = o.flush();
        }
    }
    crate::sync::nudge(&crate::store::db::home());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unknown_board_comes_with_the_ones_to_choose_from() {
        let ids: Vec<String> = (10..22).map(|i| format!("b{i}")).collect();
        let s = unknown_board("local", &ids);
        assert!(s.starts_with("unknown board local; ") && s.contains(": b10, b11,") && s.contains("b19 and 2 more (`boards` lists them)") && !s.contains("b20"), "{s}");
        assert!(s.contains("devboard command line on that computer") && unknown_board("local", &[]).contains("this server: none."), "{s}");
    }

    #[test]
    fn finish_and_next_become_their_commands() {
        let cmd = |name: &str, a: Value| command(name, a.as_object().unwrap(), "claude-m", false).map(|c| c.0.join(" "));
        assert_eq!(cmd("finish", json!({"board": "p", "card": 3, "did": [2, 3], "next": "- deploy"})).unwrap(), "finish --board=p --did=2,3 --next=- deploy --as=claude-m --by=claude-m -- 3");
        assert_eq!(cmd("ask", json!({"board": "p", "card": 3, "text": "Swap?", "options": ["Yes", "-no"], "suggest": 1, "meanwhile": "as is"})).unwrap(), "ask --board=p --option=Yes --option=-no --suggest=1 --meanwhile=as is --by=claude-m -- 3 Swap?");
        assert!(cmd("ask", json!({"board": "p", "card": 3, "text": "Swap?", "options": "Yes"})).unwrap_err().contains("options must be a list"));
        assert!(cmd("finish", json!({"board": "p", "card": 3, "did": "2"})).unwrap_err().contains("did must be a list"));
        assert_eq!(cmd("next", json!({"board": "p"})).unwrap(), "next --board=p --as=claude-m --by=claude-m");
        assert_eq!(cmd("next", json!({"board": "p", "claim": true})).unwrap(), "next --board=p --claim --as=claude-m --by=claude-m");
    }

    #[test]
    fn no_argument_becomes_an_option_and_a_text_that_starts_with_a_dash_stays_whole() {
        std::thread::Builder::new().stack_size(crate::cli::args::STACK).spawn(|| {
            use crate::cli::args::{parse_from, Cmd};
            let line = |name: &str, a: Value| parse_from(&command(name, a.as_object().unwrap(), "ana", true).unwrap().0).unwrap().cmd;
            for odd in ["--set=x", "--set", "-h", "--", "--board=q", "- item"] {
                assert!(matches!(line("brief", json!({"board": "p", "card": odd})), Cmd::Brief { c, card: Some(card), set: None, replace: None, .. } if card == odd && c.board.as_deref() == Some("p")), "{odd}");
                assert!(matches!(line("brief", json!({"board": "p", "set": odd})), Cmd::Brief { card: None, set: Some(t), .. } if t == odd), "{odd}");
                assert!(matches!(line("ask", json!({"board": "p", "card": 3, "text": odd})), Cmd::Ask { card, text, .. } if card == "3" && text == odd), "{odd}");
                assert!(matches!(line("reply", json!({"board": "p", "card": 3, "n": 1, "text": odd})), Cmd::Reply { n: 1, text: Some(t), .. } if t == odd), "{odd}");
                assert!(matches!(line("release", json!({"board": "p", "card": 3, "note": odd})), Cmd::Release { note: Some(t), .. } if t == odd), "{odd}");
                assert!(matches!(line("activity", json!({"board": "p", "who": odd})), Cmd::Activity { who: Some(w), .. } if w == odd), "{odd}");
            }
            assert!(matches!(line("tag", json!({"board": "p", "tag": "bug"})), Cmd::Tag { color, .. } if color.is_empty()));
        }).unwrap().join().unwrap();
    }

    #[test]
    fn over_http_no_file_is_read_and_the_answer_says_what_to_do() {
        assert!(unreadable("verify").unwrap().contains("command line") && unreadable("finish").is_none());
        let told = |p: &str| !left_as_text(json!({"proof": [p]}).as_object().unwrap()).is_empty();
        assert!(told("C:\\x\\a.png") && told("/tmp/a.png") && !told("cargo test: 12 passed") && !told("https://x.test/a"));
    }

    #[test]
    fn who_only_reads_sees_the_next_card_and_does_not_take_or_finish_one() {
        let r = Remote { by: "ana".into(), person: "ana".into(), boards: vec!["p".into()], edit: false, talk: true };
        let may = |name: &str, a: Value| allowed(name, a.as_object().unwrap(), &r).is_ok();
        assert!(may("next", json!({"board": "p"})));
        assert!(!may("next", json!({"board": "p", "claim": true})) && !may("finish", json!({"board": "p", "card": "1"})));
    }
}
