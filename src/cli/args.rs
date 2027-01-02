use clap::{Args, CommandFactory, Parser, Subcommand};

pub const STACK: usize = 32 << 20;

pub const ABOUT: &str = "devboard — local project board (cards + checklist + history) for agents and humans.

Data: $DEVBOARD_HOME/<board>/ (default ~/.devboard). Never inside a repo.
The board is found from --board, or from the current folder (board.json \"repos\").
Exit codes: 0 ok · 1 findings (validate/audit) · 2 usage error · 3 conflict.
Run `devboard <command> --help` for the flags of each command.";

const HELP: &str = "devboard — local project board (cards + checklist + history) for agents and humans.

Start here
  today --board <board>     how things stand, and what waits for the user
  requests --all            everything that waits for the user, card by card
  where                     your card and its next step; without one, what is free
  next --claim              take the next card that is ready
Find and read
  search <words>            cards on every board
  list                      the whole board at a glance, column by column
  list <column or card>     the cards of a column, or the subcards of a card
  show <card>               a card in full
  inbox                     what people wrote to the agents
Work
  claim <card>              tell others you are on it (needs a checklist: set <card> --item \"...\")
  item <card> \"...\"         add a checklist item
  check <card> <n> --note \"...\"
                            tick checklist item n, and say what you decided on the way and why
  set <card> --next \"...\"   change fields
  text <card> --section \"Decisions\" --add \"...\"
                            your notes while you work: decisions, rules and values, each with its why; --add appends a line
                            a decision changed: edit its line (--replace \"old\" --with \"new\"), the history keeps the old one
  text <card>               its whole text; --find \"word\" only the lines that have it
  note <card> \"...\"         what happened, in the history
  ask <card> \"...\"          ask the user for something
  todo \"...\"                leave something for the user that has no board; no need to ask first
  finish <card>             tick, save the next step and release, in one step

The board is found from --board, or from the current folder. Most commands take --json.
Exit codes: 0 ok · 1 findings · 2 usage error · 3 conflict.
Flags of a command: devboard <command> --help · every command: devboard commands
";

/// Returns every command with what it does, one line each as `  <name>  <about>`, after what devboard is and where its data lives.
pub fn every_command() -> String {
    let cli = Cli::command();
    let wide = cli.get_subcommands().map(|c| c.get_name().len()).max().unwrap_or(0);
    let list: String = cli.get_subcommands().filter(|c| !c.is_hide_set()).map(|c| format!("  {:<wide$}  {}\n", c.get_name(), c.get_about().map(ToString::to_string).unwrap_or_default())).collect();
    format!("{ABOUT}\n\n{list}")
}

#[derive(Parser, Debug, Clone)]
#[command(name = "devboard", about = ABOUT, override_help = HELP, version = env!("CARGO_PKG_VERSION"), bin_name = "devboard")]
pub struct Cli {
    #[command(subcommand)]
    pub cmd: Cmd,
}

#[derive(Args, Debug, Clone)]
pub struct Common {
    #[arg(long, help = "board id (default: found from the current folder)")]
    pub board: Option<String>,
    #[arg(long, help = "who writes (default: $DEVBOARD_AGENT, else agent)")]
    pub by: Option<String>,
    #[arg(long, help = "machine-readable output")]
    pub json: bool,
}

#[derive(Args, Debug, Clone, Default)]
pub struct Fields {
    #[arg(long, help = "0-100 (refused when the card has a checklist)", allow_negative_numbers = true)]
    pub progress: Option<i64>,
    #[arg(long, help = "mark as started")]
    pub start: bool,
    #[arg(long, value_name = "TEXT", conflicts_with = "unblock")]
    pub block: Option<String>,
    #[arg(long)]
    pub unblock: bool,
    #[arg(long, alias = "waiting", value_name = "TEXT", help = "waiting on a third party", conflicts_with = "unwait")]
    pub wait: Option<String>,
    #[arg(long)]
    pub unwait: bool,
    #[arg(long = "for", aliases = ["para", "assignee"], value_name = "WHO", conflicts_with = "unassign",
          help = "who the card is for: user, agent, agent:<name>, agent@<repo>, agent:<name>@<repo>")]
    pub assignee: Option<String>,
    #[arg(long, help = "the card is for nobody in particular")]
    pub unassign: bool,
    #[arg(long, conflicts_with = "no_priority", allow_negative_numbers = true)]
    pub priority: Option<i64>,
    #[arg(long)]
    pub no_priority: bool,
    #[arg(long)]
    pub tag: Vec<String>,
    #[arg(long)]
    pub untag: Vec<String>,
    #[arg(long, help = "the card's brief: what delivery means and the points that matter (agents read it when they take the card; about 800 characters)")]
    pub brief: Option<String>,
    #[arg(long = "ref", value_name = "REF", help = "add an approved screen the real page must match before Final or Done: <kind>:<approved screen>@<url> (repeatable)")]
    pub add_ref: Vec<String>,
    #[arg(long = "unref", value_name = "REF", help = "remove a delivery reference (repeatable)")]
    pub unref: Vec<String>,
    #[arg(long)]
    pub estimate: Option<String>,
    #[arg(long, help = "time spent so far, such as 12h37 or 3d")]
    pub spent: Option<String>,
    #[arg(long, help = "YYYY-MM-DD, or YYYY-MM-DDTHH:MM for a local time; a date alone lasts to the end of the day")]
    pub due: Option<String>,
    #[arg(long)]
    pub situation: Option<String>,
    #[arg(long, help = "the next action (what makes the card delegable)")]
    pub next: Option<String>,
    #[arg(long, help = "pin the column: todo, blocked, doing, final, done or a column of the board (auto = derived again)")]
    pub status: Option<String>,
    #[arg(long, value_name = "CARD", conflicts_with = "no_parent", help = "make the card a subtask of CARD (subtasks nest to any depth; progress climbs the tree)")]
    pub parent: Option<String>,
    #[arg(long, help = "the card is no longer a subtask")]
    pub no_parent: bool,
    #[arg(long, value_name = "#RRGGBB", help = "color stripe of the card on the board (empty clears)")]
    pub color: Option<String>,
    #[arg(long, value_name = "KIND", help = "divider (a title that splits the column into sections) or link (opens --url); empty makes a regular card again")]
    pub kind: Option<String>,
    #[arg(long, value_name = "URL", help = "where a link card points: http(s)://... or a board or card of the page (#/b/<board>, #/b/<board>/c/<card>); empty clears")]
    pub url: Option<String>,
}

#[derive(Subcommand, Debug, Clone)]
pub enum TimeCmd {
    #[command(about = "add time to a card, such as 1h30, 45m or 2h; it always counts, on top of what was measured")]
    Add {
        #[command(flatten)] c: Common,
        card: String,
        length: String,
        #[arg(long, value_name = "YYYY-MM-DD", help = "the day it was spent (default: today)")] day: Option<String>,
        #[arg(long)] note: Option<String>,
    },
    #[command(about = "import time entries from a file with one JSON object per line: {board, card, day, seconds, how: measured or typed, source, id, note?}; the same source and id replaces the entry")]
    Import { #[command(flatten)] c: Common, file: String },
}

#[derive(Subcommand, Debug, Clone)]
pub enum Cmd {
    #[command(about = "list boards, rollouts included (archived ones with --all)")]
    Boards { #[command(flatten)] c: Common, #[arg(long, help = "include archived boards")] all: bool },
    #[command(about = "hide a board, a card (--card) or a column with its cards (--column) from the page, listings and searches (data and history stay)")]
    Archive {
        #[command(flatten)] c: Common,
        #[arg(required_unless_present_any = ["card", "column"], help = "board to archive")] id: Option<String>,
        #[arg(long, conflicts_with_all = ["id", "column"], help = "archive this card of --board")] card: Option<String>,
        #[arg(long, conflicts_with = "id", help = "archive this column of --board and the cards in it")] column: Option<String>,
    },
    #[command(about = "bring back an archived card (--card) or column with its cards (--column); a board with unarchive")]
    Restore {
        #[command(flatten)] c: Common,
        #[arg(long, conflicts_with = "column", required_unless_present = "column", help = "restore this card of --board")] card: Option<String>,
        #[arg(long, help = "restore this column of --board and the cards in it")] column: Option<String>,
    },
    #[command(about = "bring an archived board back")]
    Unarchive { #[command(flatten)] c: Common, id: String },
    #[command(about = "create a board")]
    Init {
        #[command(flatten)] c: Common,
        id: String,
        #[arg(long)] title: String,
        #[arg(long, help = "folder linked to the board (repeatable)")] repo: Vec<String>,
        #[arg(long, help = "board template from templates/boards/ (default: stages)")] template: Option<String>,
    },
    #[command(about = "create a card", aliases = ["create", "new"])]
    Add {
        #[command(flatten)] c: Common,
        card: String,
        #[arg(hide = true, value_name = "TITLE", conflicts_with = "title")] said: Option<String>,
        #[arg(long, required_unless_present = "said")] title: Option<String>,
        #[arg(long, help = "initial .md (default: the board's card template)")] md_file: Option<String>,
        #[arg(long = "item", value_name = "TEXT", help = "a checklist item: what delivery means and how to check it (repeatable)")] items: Vec<String>,
        #[arg(long = "sem-checklist", visible_alias = "no-checklist", value_name = "REASON", help = "create a started card with no checklist, logging why it needs none")] no_checklist: Option<String>,
        #[command(flatten)] f: Fields,
    },
    #[command(about = "change card fields", visible_aliases = ["update", "edit"])]
    Set {
        #[command(flatten)] c: Common,
        card: String,
        #[arg(long)] title: Option<String>,
        #[arg(long)] note: Option<String>,
        #[arg(long = "item", value_name = "TEXT", help = "add a checklist item: what delivery means and how to check it (repeatable)")] items: Vec<String>,
        #[arg(long = "item-text", num_args = 2, value_names = ["N", "TEXT"], allow_hyphen_values = true, help = "correct the text of checklist item N (1-based); its tick stays and the history keeps both texts (repeatable)")] item_text: Vec<String>,
        #[arg(long = "sem-checklist", visible_alias = "no-checklist", value_name = "REASON", help = "start a card that has no checklist, logging why it needs none")] no_checklist: Option<String>,
        #[arg(long, help = "the summary of its text, up to 600 characters, like text --summary")] summary: Option<String>,
        #[command(flatten)] f: Fields,
    },
    #[command(about = "add checklist items to a card, like set --item, or take some out with --remove; the history keeps their text", visible_alias = "add-item", alias = "items")]
    Item {
        #[command(flatten)] c: Common,
        card: String,
        #[arg(required_unless_present = "remove", value_name = "TEXT", help = "what delivery means and how to check it; one or more")] items: Vec<String>,
        #[arg(long, value_name = "N", num_args = 1.., conflicts_with = "items", help = "take these items out: numbers and ranges, such as 2 5-7")] remove: Vec<String>,
    },
    #[command(about = "leave something for the user that has no board: it goes to the inbox board, made on first use, and the user files it later; no need to ask first")]
    Todo { #[arg(long, hide = true)] board: Option<String>, #[arg(long, help = "who writes (default: $DEVBOARD_AGENT, else agent)")] by: Option<String>, #[arg(long, help = "machine-readable output")] json: bool, #[arg(help = "what it is, in one line; the user reads only this")] text: String, #[arg(long, help = "the details, in Markdown")] note: Option<String> },
    #[command(about = "log a milestone on a card, or correct a note of yours with --instead; the history keeps the old one", alias = "comment")]
    Note { #[command(flatten)] c: Common, card: String, #[arg(long, value_name = "WORDS", num_args = 0..=1, require_equals = true, default_missing_value = "", help = "the text takes the place of your last note, or of the one that has WORDS in it (--instead=\"words\")")] instead: Option<String>, #[arg(required_unless_present = "said")] text: Option<String>, #[arg(long = "text", short = 'm', alias = "message", id = "said", value_name = "TEXT", conflicts_with = "text", help = "the note, as a flag")] said: Option<String> },
    #[command(about = "record a step without leaving the card: tick checklist items (1-based), all of them or none, with --proof, --unproven, --note (what was decided and why) and --next; the last item takes the card to Final, and `move <card> done` closes it")]
    Check {
        #[command(flatten)] c: Common,
        card: String,
        #[arg(required_unless_present_any = ["proof", "unproven", "proves"], value_name = "ITEM", allow_negative_numbers = true, help = "numbers and ranges: 1 3 5-7, or a text only that item has")] items: Vec<String>,
        #[arg(long, conflicts_with_all = ["proof", "unproven", "proves"], help = "untick instead")] undo: bool,
        #[arg(long, help = "the next step now, saved with the ticks")] next: Option<String>,
        #[arg(long, help = "a note in the same call: what was decided on the way and why")] note: Option<String>,
        #[arg(long, value_name = "TEXT|FILE", help = "what proves the step: a command and its result, a commit, or a file, which is attached; repeat it")] proof: Vec<String>,
        #[arg(long, value_name = "TEXT", help = "what nobody proved; it shows on the card until --proves; repeat it")] unproven: Vec<String>,
        #[arg(long, value_name = "N,N", help = "with --proof: the points not proven yet that it covers, by the number show gives")] proves: Option<String>,
    },
    #[command(about = "the cards in progress, one line each, and how many are in the other columns", alias = "status")]
    Summary { #[command(flatten)] c: Common, #[arg(long, help = "every card of this column")] column: Option<String>, #[arg(long, help = "every card of the board")] all: bool, #[arg(long)] watch: bool },
    #[command(about = "a card in about 1,500 characters: whole when it fits, else its goal, decisions and limits, open items, what is not proven, open questions, next step and the sections by size; the last line says what is out", aliases = ["card", "get", "view"])]
    Show {
        #[command(flatten)] c: Common,
        #[arg(value_name = "CARD", num_args = 1.., required = true, help = "one or more card ids; the board id may come before them")] at: Vec<String>,
        #[arg(long, allow_negative_numbers = true, help = "how many events, 0 = all, with those of the checklist (default 5; all with --json)")] events: Option<i64>,
        #[arg(long, help = "the whole card, however long")] full: bool,
        #[arg(long, conflicts_with_all = ["json", "full", "events"], help = "only the checklist items this session holds, added, corrected or ticked")] mine: bool,
    },
    #[command(about = "board timeline, newest first", alias = "log")]
    History { #[command(flatten)] c: Common, #[arg(help = "only the events of this card")] card: Option<String>, #[arg(long, default_value_t = 30, allow_negative_numbers = true)] limit: i64 },
    #[command(about = "cards with a due date as Timeline bars: from when each started (or was created) to its due date")]
    Timeline { #[command(flatten)] c: Common },
    #[command(about = "read the briefs an agent works from (the board's, the parents' and the card's), or write one: --set a whole brief, --replace a part --with its new text; no card = the board's brief")]
    Brief {
        #[command(flatten)] c: Common,
        card: Option<String>,
        #[arg(long, conflicts_with = "replace")] set: Option<String>,
        #[arg(long, requires = "with")] replace: Option<String>,
        #[arg(long, requires = "replace")] with: Option<String>,
    },
    #[command(about = "the card's text, its handoff: print it whole, or write it: --add lines at its end, or at the end of one --section, as you work; a decision that changed is edited in its place, the history keeps the old one; --find the lines with a word; --set all of it, or of one --section (- reads stdin); --replace a part --with its new text; --tree prints the open cards under it too, to take up a whole package in one read")]
    Text {
        #[command(flatten)] c: Common,
        card: String,
        #[arg(long, allow_hyphen_values = true, conflicts_with = "replace", help = "the new text; - reads it from stdin")] set: Option<String>,
        #[arg(long, alias = "append", allow_hyphen_values = true, conflicts_with_all = ["set", "replace"], help = "lines for the end of the text or of --section, each rule with its why; what is there stays; - reads them from stdin")] add: Option<String>,
        #[arg(long, allow_hyphen_values = true, value_name = "EXCERPT", requires = "add", conflicts_with = "before", help = "put --add on the line after the one that has this text")] after: Option<String>,
        #[arg(long, allow_hyphen_values = true, value_name = "EXCERPT", requires = "add", help = "put --add on the line before the one that has this text")] before: Option<String>,
        #[arg(long, value_name = "WORDS", conflicts_with_all = ["set", "add", "replace", "summary", "next", "tree"], help = "print only the lines that have these words, with their number in the file and their section")] find: Option<String>,
        #[arg(long, num_args = 0..=1, default_missing_value = "", help = "the summary, up to 600 characters: what a session that takes up the card reads first, whole; without a text, prints it")] summary: Option<String>,
        #[arg(long, help = "read, search or write only what is under the heading ## NAME, created when missing by --set and --add")] section: Option<String>,
        #[arg(long, value_name = "CARD", requires = "section", conflicts_with_all = ["set", "add", "replace", "summary", "next", "tree", "find"], help = "move --section to this card, created and archived when there is none, and leave a link in its place: for a card that got too large")] move_to: Option<String>,
        #[arg(long, allow_hyphen_values = true, requires = "with", help = "a part of the text, exactly as it is and found only once, to change for the text of --with")] replace: Option<String>,
        #[arg(long, allow_hyphen_values = true, requires = "replace", help = "what takes the place of the --replace part; empty removes it")] with: Option<String>,
        #[arg(long, allow_hyphen_values = true, help = "with a new text, set the card's next step in the same call")] next: Option<String>,
        #[arg(long, conflicts_with_all = ["set", "add", "section", "replace", "next"], help = "also the brief and text of every open card under it, with the items numbered")] tree: bool,
    },
    #[command(about = "declare where the delivery differs from the brief or a reference (\"<item>: <why>\"); it asks the person, and the card cannot enter Final or Done until they answer")]
    Diverge { #[command(flatten)] c: Common, card: String, text: String, #[arg(long, help = "the checklist item (1-based) the delivery leaves open; Final and Done then accept it open")] item: Option<i64> },
    #[command(about = "record that you compared the card's pages with their approved screens, in the tool you chose, with the result as proof; it runs nothing")]
    Verify {
        #[command(flatten)] c: Common,
        card: String,
        #[arg(long, value_name = "FILE", help = "the image or report of your comparison, attached to the card (repeatable)")] proof: Vec<String>,
        #[arg(long, value_name = "TOOL", help = "the tool you compared them with")] with: Option<String>,
        #[arg(long, help = "a page differs from its screen: the card stays out of Final and Done (exit 1)")] failed: bool,
    },
    #[command(about = "blocked and waiting cards")]
    Pending { #[command(flatten)] c: Common },
    #[command(about = "check files and schema (exit 1 on problems)")]
    Validate { #[command(flatten)] c: Common },
    #[command(about = "replay history vs files (exit 1 on drift)")]
    Audit { #[command(flatten)] c: Common },
    #[command(about = "run a batch of ops from a JSON file: all of them or none", after_help = "The file is {\"board\": \"<id>\", \"ops\": [...]}, or only the list of ops when --board or the current folder gives the board:\n  [{\"op\": \"add\", \"card\": \"login\", \"title\": \"Login page\"},\n   {\"op\": \"set\", \"card\": \"login\", \"changes\": {\"next\": \"draw the form\"}, \"note\": \"scope agreed\"}]\nOps: add, set, move (with status, the column), note, check, ask, relate, unrelate, text.", alias = "batch")]
    Apply { #[command(flatten)] c: Common, file: String, #[arg(long)] dry_run: bool },
    #[command(about = "import columns and cards from a JSON file {columns, cards}, or the findings of a table in a .md file, one card per row, into the board; all checked before anything is written", after_help = "A table needs a column with a code (Ficha, Código or ID). Importing the file again updates the cards by their code. Owner, severity and type become tags: search tag:dono:kernel tag:gravidade:grave")]
    Import {
        #[command(flatten)] c: Common,
        file: String,
        #[arg(long, value_name = "CARD", help = "put the imported cards under CARD")] parent: Option<String>,
        #[arg(long, value_name = "HEADING", help = "of a .md file: every table under HEADING; a smaller heading inside it names the owner (default: the first table)")] section: Option<String>,
        #[arg(long, value_name = "COLUMN", help = "of a .md file: the column new cards go to")] column: Option<String>,
    },
    #[command(about = "tell other agents you are working on a card (renew by claiming again)")]
    Claim {
        #[command(flatten)] c: Common,
        card: String,
        #[arg(long = "as", help = "your agent name (default: $DEVBOARD_AGENT)")] as_: Option<String>,
        #[arg(long, default_value = "2h", help = "how long the claim lasts: 30m, 2h, 1d (default 2h)")] ttl: String,
        #[arg(long, help = "what you are doing, for the others")] note: Option<String>,
        #[arg(long, hide = true, help = "accepted and without effect: a claim never needs it")] force: bool,
        #[arg(long, value_name = "N", help = "take only checklist item N (1-based), so other agents can take the rest of the card")] item: Option<i64>,
        #[arg(long = "sem-checklist", visible_alias = "no-checklist", value_name = "REASON", help = "claim a card that has no checklist, logging why it needs none")] no_checklist: Option<String>,
    },
    #[command(about = "time spent on a card besides what claims measure: add what you typed, or import what other programs recorded")]
    Time { #[command(subcommand)] what: TimeCmd },
    #[command(about = "drop your claim on a card")]
    Release {
        #[command(flatten)] c: Common,
        card: String,
        #[arg(long = "as", help = "your agent name (default: $DEVBOARD_AGENT, else the name this session holds the card with)")] as_: Option<String>,
        #[arg(long, help = "handoff note for whoever picks it up")] note: Option<String>,
    },
    #[command(about = "end your work on a card in one step, all or nothing: tick the items done, save the proof, what is not proven and the next step, drop the claim; prints the column it is in and why, what is still open and the next ready card under the same parent")]
    Finish {
        #[command(flatten)] c: Common,
        #[arg(help = "default: the only card you hold")] card: Option<String>,
        #[arg(long, value_name = "N,N", help = "checklist items done (1-based), such as 1-4,6, or a text only that item has")] did: Option<String>,
        #[arg(long, value_name = "TEXT", help = "the next step of the card")] next: Option<String>,
        #[arg(long, value_name = "TEXT", help = "hand the card to the person to test: TEXT says what to test and shows as the next step until their ok, the open items wait for it, and --next goes in the note of whoever goes on after")] test: Option<String>,
        #[arg(long, value_name = "TEXT|FILE", help = "what proves the step: a command and its result, a commit, or a file, which is attached; repeat it")] proof: Vec<String>,
        #[arg(long, value_name = "TEXT", help = "what nobody proved; it shows on the card until --proves; repeat it")] unproven: Vec<String>,
        #[arg(long, value_name = "N,N", help = "with --proof: the points not proven yet that it covers, by the number show gives")] proves: Option<String>,
        #[arg(long, help = "handoff note for whoever picks it up")] note: Option<String>,
        #[arg(long, value_name = "CARD", help = "then take CARD of the same board: claim it, start it and show its checklist; when it cannot be taken, nothing changes")] then: Option<String>,
        #[arg(long = "as", help = "your agent name (default: $DEVBOARD_AGENT)")] as_: Option<String>,
        #[arg(long, hide = true, help = "take every --proof as text, reading no file")] as_text: bool,
    },
    #[command(about = "the next card ready to start: in to do with a checklist, free, not blocked, not for the person and not an idea for later")]
    Next {
        #[command(flatten)] c: Common,
        #[arg(long, help = "take it for 2h; two agents never get the same card")] claim: bool,
        #[arg(long = "as", help = "your agent name (default: $DEVBOARD_AGENT)")] as_: Option<String>,
    },
    #[command(about = "print one line per new comment others leave on the cards you hold, on every board, until your session ends (the Claude Code plugin starts it)")]
    Watch {
        #[command(flatten)] c: Common,
        #[arg(long, help = "wait for the next comment, print it and exit")] once: bool,
        #[arg(long, value_name = "SECONDS", default_value_t = 3600, requires = "once", help = "with --once: give up after this long")] timeout: u64,
        #[arg(long = "as", help = "watch the cards this agent holds (default: your session, else $DEVBOARD_AGENT)")] as_: Option<String>,
    },
    #[command(about = "active claims: which agent works on which card")]
    Who { #[command(flatten)] c: Common },
    #[command(about = "move cards to a column (leaving blocked clears the reason): move <card>... <column>, or move --under <card> <column> for every subcard of a card; to another board: move <card>... --to <board>", override_usage = "devboard move [OPTIONS] <CARD>... <COLUMN>\n       devboard move [OPTIONS] --under <CARD> <COLUMN>\n       devboard move [OPTIONS] <CARD>... --to <BOARD> [--dry-run]")]
    Move {
        #[command(flatten)] c: Common,
        #[arg(long, value_name = "BOARD", conflicts_with_all = ["under", "rank"], help = "move the cards to this board, with their subcards, text, history and attachments; the ones here are archived and what named them names the new ones")] to: Option<String>,
        #[arg(long, requires = "to", help = "with --to: only say what would move and under which ids")] dry_run: bool,
        #[arg(value_name = "CARD... COLUMN", num_args = 1.., required = true, help = "one or more cards, then the column: todo, blocked, doing, final, done or a column of the board")] at: Vec<String>,
        #[arg(long, value_name = "CARD", help = "move the subcards of this card instead, those neither archived nor in the column yet")] under: Option<String>,
        #[arg(long, allow_negative_numbers = true, help = "place in the column (lower goes first); in the same column only the place changes")] rank: Option<f64>,
    },
    #[command(about = "move a card to the next column of its column (devboard columns shows the flow and its conditions)")]
    Advance { #[command(flatten)] c: Common, card: String },
    #[command(about = "the board's columns in order: status each stands for, default, next column and condition")]
    Columns { #[command(flatten)] c: Common },
    #[command(about = "the board's links (addresses the team keeps on the board; favorites show on top), or add one with --add")]
    Bookmarks {
        #[command(flatten)] c: Common,
        #[arg(long, value_name = "URL", help = "add a link (http:// or https://); adding one the board has changes it")] add: Option<String>,
        #[arg(long, requires = "add", help = "the name shown (default: the site)")] name: Option<String>,
        #[arg(long, requires = "add", help = "drive, figma, globe, chat, doc or link (default: from the site)")] icon: Option<String>,
        #[arg(long, requires = "add", help = "make it a favorite, shown on top of the board")] pin: bool,
    },
    #[command(about = "create, change or remove a column of the board")]
    Column {
        #[command(flatten)] c: Common,
        key: String,
        #[arg(long, help = "name shown on the page (empty = the standard name)")] title: Option<String>,
        #[arg(long, value_parser = ["todo", "blocked", "doing", "final", "done"], conflicts_with = "free", help = "the status the column stands for")] status: Option<String>,
        #[arg(long, help = "the column stands for no status (cards only enter it when moved)")] free: bool,
        #[arg(long, conflicts_with = "no_default", help = "cards of its status land here on their own instead of the base column")] default: bool,
        #[arg(long)] no_default: bool,
        #[arg(long, value_name = "COLUMN", conflicts_with = "first", help = "place it after COLUMN")] after: Option<String>,
        #[arg(long, help = "place it first")] first: bool,
        #[arg(long, value_name = "COLUMN", conflicts_with = "no_next", help = "where advance takes a card from this column")] next: Option<String>,
        #[arg(long)] no_next: bool,
        #[arg(long, value_name = "TEXT", help = "condition to advance a card from this column (empty clears)")] when: Option<String>,
        #[arg(long, value_name = "#RRGGBB", help = "color line on top of the column (empty = the color of its status)")] color: Option<String>,
        #[arg(long, conflicts_with_all = ["no_later", "remove"], help = "ideas and future: the cards of the column stay out of today")] later: bool,
        #[arg(long, conflicts_with = "remove", help = "the cards of the column show in today again")] no_later: bool,
        #[arg(long, conflicts_with_all = ["no_approval", "remove"], help = "the cards of the column are candidates: next offers one only after the person presses Approve on it, and on a column for todo or doing agents start no card of the board without that")] approval: bool,
        #[arg(long, conflicts_with = "remove", help = "the cards of the column need no approval again")] no_approval: bool,
        #[arg(long, help = "remove the column (it must be empty; a base column only when another column is default for its status)")] remove: bool,
    },
    #[command(about = "the board's tags with their color (chosen, or auto: derived from the name) and how many cards carry each")]
    Tags { #[command(flatten)] c: Common },
    #[command(about = "set the color of a tag on the board")]
    Tag {
        #[command(flatten)] c: Common,
        tag: String,
        #[arg(long, value_name = "#RRGGBB", help = "color of the tag's pill (empty = the automatic color, derived from the name)")] color: String,
    },
    #[command(about = "column templates of every board: a column with its cards, saved on one board and offered on all")]
    Templates { #[command(flatten)] c: Common },
    #[command(about = "add a column with its cards from a column template at the end of the board (existing cards stay put), or save a column as a template with --save")]
    Template {
        #[command(flatten)] c: Common,
        name: String,
        #[arg(long, value_name = "BOARD", conflicts_with = "save", help = "board the template was saved on (default: this board, else the only board that has it)")] from: Option<String>,
        #[arg(long, conflicts_with = "save", help = "name of the new column (default: the template's name)")] title: Option<String>,
        #[arg(long, value_name = "COLUMN", help = "save COLUMN of this board as template NAME (replaces a template of that name on this board)")] save: Option<String>,
        #[arg(long, requires = "save", help = "with --save: also keep each card's text and attachments")] content: bool,
    },
    #[command(about = "messages the humans left for the agent (read at the start of a round)")]
    Inbox { #[command(flatten)] c: Common, #[arg(long)] watch: bool },
    #[command(about = "find cards across boards, the most likely first, 10 a page; when nothing matches, similar ones (for:user is:blocked tag:x p:1 col:doing claimed:<agent> board:<id> has:files re:<regex>, plus free text)", alias = "find")]
    Search {
        #[command(flatten)] c: Common,
        #[arg(required = true, num_args = 1..)] query: Vec<String>,
        #[arg(long, help = "also look in messages and replies, events and attachment names, and say where each card was found")] deep: bool,
        #[arg(long, default_value_t = 1, help = "page of the results (--json has them all)")] page: usize,
    },
    #[command(about = "where you are: your board and card, its parent and siblings, the next step and the commands to go on; without a card of yours, what is free to take; with a card named, what is around it: its parent, subcards, related cards, the others of its column and every column", alias = "context")]
    Where {
        #[command(flatten)] c: Common,
        #[arg(help = "a card, to see what is around it")] card: Option<String>,
        #[arg(long = "as", help = "the cards this agent name holds, in any session (default: those of this session)")] as_: Option<String>,
    },
    #[command(about = "the whole board at a glance, column by column; with a name, the cards of a column, or the subcards of a card counted by column and situation, each with its last note, 20 a page")]
    List {
        #[command(flatten)] c: Common,
        #[arg(value_name = "COLUMN|CARD", help = "column key, column title or card id (without it, every column)")] what: Option<String>,
        #[arg(long, conflicts_with = "card", help = "the name is a column (when a card has it too)")] column: bool,
        #[arg(long, help = "the name is a card (when a column has it too)")] card: bool,
        #[arg(long, default_value_t = 1, help = "page of the list (--json has every card)")] page: usize,
    },
    #[command(about = "record that the person approved a card, in their words; a later change of its title, brief, link, references, checklist items, attachments or approved text ends the approval, and the yes to a card covers its subcards; the quote is checked against what the person typed on this computer, and one not found there is to confirm and opens nothing; on a board with an approval column only the Approve button of the card gives the yes, and this tells them there; it answers no open question, and lists those with the command that records each answer")]
    Approve { #[command(flatten)] c: Common, card: String, #[arg(long, value_name = "WORDS", allow_hyphen_values = true, help = "what the person typed, word for word; under 4 words, their whole last message, for one card")] quote: String, #[arg(long, value_name = "TEXT", required_unless_present = "withdraw", allow_hyphen_values = true, help = "what the yes covers")] covers: Option<String>, #[arg(long = "not", value_name = "TEXT", allow_hyphen_values = true, help = "what it does not cover")] not: Option<String>, #[arg(long, conflicts_with_all = ["covers", "not"], help = "the person took the approval back")] withdraw: bool },
    #[command(about = "whose computer this is: every record made here carries the name, so other people see <name>'s agent; without a name, prints it")]
    Me { #[command(flatten)] c: Common, name: Option<String> },
    #[command(about = "what the person approved: each card with their words, what the yes covers and whether it still holds")]
    Approvals { #[command(flatten)] c: Common, #[arg(long, help = "only what the person approved and is not delivered yet, the one waiting longest first")] open: bool },
    #[command(about = "ask the user for something; the card is for the user until they answer; with --to, ask another agent, which is told at once")]
    Ask { #[command(flatten)] c: Common, card: String, text: String, #[arg(long, value_name = "AGENT", conflicts_with_all = ["instead", "options", "suggest", "meanwhile"], help = "you stopped and need this agent: it is told even when it is not on the card, and today shows the wait until someone answers")] to: Option<String>, #[arg(long, value_name = "N", help = "take back your open question N, which this one corrects")] instead: Option<i64>, #[arg(long = "option", value_name = "TEXT", allow_hyphen_values = true, help = "an answer the person can pick with one click (repeatable)")] options: Vec<String>, #[arg(long, value_name = "N", requires = "options", help = "the option you recommend (1 = the first)")] suggest: Option<i64>, #[arg(long, value_name = "TEXT", allow_hyphen_values = true, help = "what holds until they answer")] meanwhile: Option<String> },
    #[command(about = "what waits for the user: the requests the agents left and the cards assigned to them (--all: every board)")]
    Requests { #[command(flatten)] c: Common, #[arg(long, help = "across all boards (the automatic 'user' board)")] all: bool },
    #[command(about = "today across every board, or on one with --board: what waits for the user, is in progress, fell behind and was finished today (at most 2,000 characters; --json has every card)")]
    Today { #[command(flatten)] c: Common },
    #[command(about = "what each person and their agents did, board by board, on the boards you open; with a name, only that person")]
    Activity {
        #[command(flatten)] c: Common,
        #[arg(help = "only this person and their agents (default: everyone)")] who: Option<String>,
        #[arg(long, default_value = "7d", help = "from when: a length back from now (2h, 7d) or a date (2026-12-20)")] since: String,
    },
    #[command(about = "open a place for the person: today, a card or a board, in the AnyBoard app (without it, in the browser)")]
    Open {
        #[command(flatten)] c: Common,
        #[arg(help = "a card (<card> or <board>:<card>) or hoje; without it, the board of --board, else hoje")] what: Option<String>,
        #[arg(long, default_value_t = 8765, help = "port of the page when the app is not installed")] port: u16,
    },
    #[command(about = "answer message N of a card (the first answer closes it; later ones continue its thread)")]
    Reply { #[command(flatten)] c: Common, card: String, #[arg(allow_negative_numbers = true)] n: i64, #[arg(required_unless_present = "ask")] text: Option<String>, #[arg(long, value_name = "QUESTION", num_args = 0..=1, default_missing_value = "", allow_hyphen_values = true, help = "your answer asks the person something: the card waits for them (alone, the answer is the question)")] ask: Option<String> },
    #[command(about = "correct the text of a comment you wrote; the history keeps the old one")]
    Reword { #[command(flatten)] c: Common, card: String, n: i64, text: String, #[arg(long, value_name = "K", help = "the K-th answer to message N (1 = the first), instead of the message itself")] answer: Option<usize> },
    #[command(about = "attach files to a card, all of them or none (copied; --link keeps them in place)")]
    Attach {
        #[command(flatten)] c: Common,
        card: String,
        #[arg(required = true, value_name = "PATH")] paths: Vec<String>,
        #[arg(long, help = "reference the file in place (live PRD, big video)")] link: bool,
    },
    #[command(about = "remove an attachment")]
    Detach { #[command(flatten)] c: Common, card: String, name: String },
    #[command(about = "list a card's attachments")]
    Files { #[command(flatten)] c: Common, card: String },
    #[command(name = "link-card", about = "show cards of other boards on this one (a delivery board); writes go to the source")]
    LinkCard { #[command(flatten)] c: Common, #[arg(required = true, value_name = "BOARD/CARD")] refs: Vec<String> },
    #[command(name = "unlink-card", about = "stop showing a linked card (the source card stays)")]
    UnlinkCard { #[command(flatten)] c: Common, #[arg(required = true, value_name = "BOARD/CARD")] refs: Vec<String> },
    #[command(about = "relate a card to cards of any board; the page shows the relation on both cards")]
    Relate { #[command(flatten)] c: Common, card: String, #[arg(required = true, value_name = "BOARD/CARD")] refs: Vec<String> },
    #[command(about = "remove a relation from a card")]
    Unrelate { #[command(flatten)] c: Common, card: String, #[arg(required = true, value_name = "BOARD/CARD")] refs: Vec<String> },
    #[command(name = "link-rollout", about = "show a STATUS.json outside the rollout folders ($DEVBOARD_ROLLOUTS)")]
    LinkRollout { #[command(flatten)] c: Common, path: String },
    #[command(about = "import a devboard 0.x data folder into the database (runs on its own when needed)")]
    Migrate { #[command(flatten)] c: Common, #[arg(long, help = "show what would be imported, write nothing")] dry_run: bool },
    #[command(about = "write the boards as devboard 0.7 files (to go back to 0.7, or for a backup)")]
    Export {
        #[command(flatten)] c: Common,
        #[arg(long, value_parser = ["files"], default_value = "files")] format: String,
        #[arg(long, help = "folder to write into (default: the data folder itself, which moves the database aside)")] to: Option<String>,
        #[arg(long, help = "do not ask before writing into the data folder")] yes: bool,
    },
    #[command(about = "back up every board as text into a git folder (--to sets it, --off stops; the page and the app keep it current)")]
    Backup {
        #[command(flatten)] c: Common,
        #[arg(long, help = "git folder to back up into (created and git-initialised when needed)")] to: Option<String>,
        #[arg(long, help = "stop backing up")] off: bool,
    },
    #[command(about = "recompute messages, claims and attachments from the history")]
    Rebuild { #[command(flatten)] c: Common },
    #[command(about = "every command with what it does (--help shows the everyday ones)")]
    Commands { #[command(flatten)] c: Common },
    #[command(about = "print the devboard version")]
    Version { #[command(flatten)] c: Common },
    #[command(about = "serve the page on 127.0.0.1")]
    Serve {
        #[command(flatten)]
        c: Common,
        #[arg(long, default_value_t = 8765)]
        port: u16,
        #[arg(long, help = "open the browser")]
        open: bool,
        #[arg(long, help = "serve only an AnyBoard Cloud in front: every request needs Authorization: Bearer $DEVBOARD_BEHIND_TOKEN and the X-AnyBoard-User, -Role and -Boards headers")]
        behind: bool,
    },
    #[command(about = "sign in to AnyBoard Cloud in the browser (OAuth with PKCE); the app and sync then use this login")]
    Login {
        #[command(flatten)]
        c: Common,
        #[arg(long, help = "AnyBoard Cloud address (default: $DEVBOARD_CLOUD_URL, else https://anyboard.ocerne.org)")]
        cloud: Option<String>,
        #[arg(long, help = "show the saved login without reaching the Cloud")]
        status: bool,
    },
    #[command(about = "forget the AnyBoard Cloud login of this machine")]
    Logout { #[command(flatten)] c: Common },
    #[command(about = "sync boards with AnyBoard Cloud: --cloud (else $DEVBOARD_CLOUD_URL, else the devboard login), signed with the devboard login, the board of --board or the folder, else every board of $DEVBOARD_CLOUD_BOARDS")]
    Sync {
        #[command(flatten)]
        c: Common,
        #[arg(long, help = "AnyBoard Cloud address (default: $DEVBOARD_CLOUD_URL, else the devboard login)")]
        cloud: Option<String>,
        #[arg(long, hide = true)]
        key: Option<String>,
        #[arg(long, help = "show how many local events wait to go out, without reaching the Cloud")]
        status: bool,
        #[arg(long, help = "keep syncing every N seconds, also while offline")]
        every: Option<u64>,
        #[arg(long, help = "send what waits on the synced boards once, as the one sender of this data folder, then exit (does nothing while the app, the page server or the MCP server sends)")]
        drain: bool,
        #[arg(long = "include-archived", help = "with --board, send an archived board the Cloud does not have yet (skipped otherwise)")]
        include_archived: bool,
    },
    #[command(about = "MCP server on stdin/stdout: the board commands as tools for agents and apps")]
    Mcp { #[command(flatten)] c: Common },
    #[command(about = "SessionStart hook entry point (reads the hook JSON on stdin)")]
    Hook { #[command(flatten)] c: Common, #[arg(long, help = "for the Stop hook in the background: wait for a comment on a card the session holds, print it and exit 2")] wait: bool },
    #[command(about = "one line about the board of this folder (prints nothing when there is none)")]
    Hint { #[command(flatten)] c: Common, #[arg(long, help = "folder to check (default: the current one)")] cwd: Option<String> },
    #[command(name = "setup-agent", about = "write devboard instructions for another agent (idempotent)")]
    SetupAgent {
        #[command(flatten)] c: Common,
        #[arg(value_parser = ["agents", "codex", "copilot", "cursor", "gemini"])] agent: String,
        #[arg(long, help = "project folder for cursor, copilot and agents (default: current folder)")] project: Option<String>,
        #[arg(long, help = "print the block instead of writing it")] print: bool,
    },
}

/// Returns `args` with every text that starts with `-` and has a space joined to the long option before it (`--note`, `- done` becomes `--note=- done`), so it is read as the value of that option and not as another one; one with no option before it goes to the end, after `--`, as the text of the command. An argument that is an option with its value (`--note=two words`) and everything from a `--` on stay as they are.
fn dashed(args: impl Iterator<Item = String>) -> Vec<String> {
    let option = |a: &str| a.strip_prefix("--").and_then(|a| a.split_once('=')).is_some_and(|(k, _)| !k.is_empty() && k.chars().all(|c| c.is_ascii_lowercase() || c == '-'));
    let (mut out, mut loose): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
    for a in args {
        if loose.first().is_some_and(|l| l == "--") {
            loose.push(a);
            continue;
        }
        match out.last_mut() {
            _ if a == "--" => loose.insert(0, a),
            _ if option(&a) => out.push(a),
            Some(flag) if a.starts_with('-') && a.contains(char::is_whitespace) && flag.starts_with("--") && flag.len() > 2 && !flag.contains(['=', ' ']) => flag.push_str(&format!("={a}")),
            _ if a.starts_with('-') && a.contains(char::is_whitespace) => loose.push(a),
            _ => out.push(a),
        }
    }
    if loose.first().is_some_and(|l| l != "--") {
        out.push("--".into());
    }
    out.extend(loose);
    out
}

/// Returns the item numbers `said` names, in order and without repeats: numbers and ranges separated by commas or spaces (`1-4,6`). Fails with `not an item number or range: <part>` for anything else and for a range that goes down or has more than 500 items.
pub fn numbers<S: AsRef<str>>(said: &[S]) -> crate::error::Result<Vec<i64>> {
    let mut out: Vec<i64> = Vec::new();
    for part in said.iter().flat_map(|s| s.as_ref().split([',', ' '])).filter(|p| !p.is_empty()) {
        let range = part.split_once('-').and_then(|(a, b)| Some((a.parse::<i64>().ok()?, b.parse::<i64>().ok()?))).filter(|(a, b)| a <= b && b - a < 500);
        let (a, b) = part.parse().map(|n| (n, n)).ok().or(range).ok_or_else(|| crate::error::BoardError::Usage(format!("not an item number or range: {part} (such as 2 or 5-7)")))?;
        out.extend(a..=b);
    }
    let mut met = std::collections::HashSet::new();
    out.retain(|n| met.insert(*n));
    Ok(out)
}

/// Returns `args` with `--board`, also abbreviated or as `--board=<id>`, left once when it comes again with the same board; what follows a `--` stays as it is. Fails with both boards when they differ.
fn one_board(args: Vec<String>) -> crate::error::Result<Vec<String>> {
    let (mut out, mut named, mut args): (Vec<String>, Option<String>, _) = (Vec::new(), None, args.into_iter());
    while let Some(a) = args.next() {
        if a == "--" {
            out.push(a);
            break;
        }
        let (flag, joined) = a.split_once('=').map_or((a.as_str(), None), |(f, v)| (f, Some(v.to_string())));
        if flag.len() < 4 || !"--board".starts_with(flag) {
            out.push(a);
            continue;
        }
        let Some(board) = joined.or_else(|| args.next()) else {
            out.push(a);
            break;
        };
        match &named {
            Some(first) if *first != board => return Err(crate::error::BoardError::Usage(format!("two boards named: --board {first} and --board {board}; give one"))),
            Some(_) => {}
            None => {
                out.push(format!("--board={board}"));
                named = Some(board);
            }
        }
    }
    out.extend(args);
    Ok(out)
}

/// Returns `args`, the program name first, in the form the commands take: a `--board=<id>` that comes before the command goes to the end, or before a `--`; `done <card>...` is `move <card>... done`; and `--card <id>`, or `check --item <n>`, is the bare value in a command that has no such option.
fn usual(mut args: Vec<String>, cmd: &clap::Command) -> Vec<String> {
    let end = |args: &[String]| args.iter().position(|a| a == "--").unwrap_or(args.len());
    if args.get(1).is_some_and(|a| a.starts_with("--board=")) {
        let board = args.remove(1);
        args.insert(end(&args), board);
    }
    let Some(name) = args.get(1).cloned() else { return args };
    if name == "done" {
        args[1] = "move".into();
        let at = args.iter().skip(2).position(|a| a.starts_with('-')).map_or(args.len(), |i| i + 2);
        args.insert(at, "done".into());
    }
    let has = cmd.find_subcommand(&name).is_none_or(|c| c.has_subcommands() || c.get_arguments().any(|a| a.get_long() == Some("card")));
    if let Some(i) = args[..end(&args)].iter().position(|a| a == "--card").filter(|_| !has) {
        args.remove(i);
    }
    while let Some(i) = args[..end(&args)].iter().position(|a| a == "--item").filter(|_| name == "check") {
        args.remove(i);
    }
    args
}

/// Parses the process arguments with long options accepted by unique prefix on every subcommand (`--prio` for `--priority`); prints help and exits 0 for `-h`/`--help`, prints `devboard <version>` and exits 0 for `-V`/`--version`, prints the error and exits 2 on a usage error.
pub fn parse() -> Cli {
    use clap::{CommandFactory, FromArgMatches};
    let cmd = Cli::command().infer_long_args(true).mut_subcommands(|s| s.infer_long_args(true));
    let args = one_board(dashed(std::env::args_os().map(|a| a.to_string_lossy().into_owned()))).unwrap_or_else(|e| {
        eprintln!("{}", crate::cli::fmt::error_text(&e));
        std::process::exit(e.exit_code())
    });
    let args = usual(args, &cmd);
    let matches = cmd.try_get_matches_from(args);
    matches.and_then(|m| Cli::from_arg_matches(&m)).unwrap_or_else(|e| {
        if !e.use_stderr() {
            e.exit()
        }
        let text = e.to_string();
        eprintln!("{}", crate::cli::fmt::either(crate::error::headline_last(&text), text.trim_end().replacen("error: ", "erro: ", 1)));
        std::process::exit(e.exit_code())
    })
}

/// Parses `args` (without the program name) as the command line would be, with the same abbreviated long flags; help and usage errors come back as `BoardError::Usage` with clap's text instead of exiting.
pub fn parse_from(args: &[String]) -> crate::error::Result<Cli> {
    use clap::{CommandFactory, FromArgMatches};
    let cmd = Cli::command().infer_long_args(true).mut_subcommands(|s| s.infer_long_args(true));
    let args = usual(one_board(dashed(std::iter::once("devboard".to_string()).chain(args.iter().cloned())))?, &cmd);
    let m = cmd.try_get_matches_from(args).map_err(|e| crate::error::BoardError::Usage(e.to_string().trim().to_string()))?;
    Cli::from_arg_matches(&m).map_err(|e| crate::error::BoardError::Usage(e.to_string().trim().to_string()))
}

/// Returns the default writer name: `DEVBOARD_AGENT` when non-empty, else `BOARD_ACTOR` when non-empty, else `agent`.
pub fn default_by() -> String {
    ["DEVBOARD_AGENT", "BOARD_ACTOR"]
        .iter()
        .find_map(|k| std::env::var(k).ok().filter(|a| !a.is_empty()))
        .unwrap_or_else(|| "agent".into())
}

#[cfg(test)]
mod tests {
    use super::{dashed, one_board, parse_from, usual, Cli, HELP, STACK};
    use clap::CommandFactory;

    #[test]
    fn the_same_board_twice_counts_once_and_two_boards_are_refused() {
        let of = |l: &str| one_board(l.split(' ').map(str::to_string).collect()).map(|a| a.join(" ")).map_err(|e| e.message());
        assert_eq!(of("note 1 x --board p --board=p --bo p --json").unwrap(), "note 1 x --board=p --json");
        assert_eq!(of("note 1 --board p -- --board q").unwrap(), "note 1 --board=p -- --board q");
        assert_eq!(of("set 1 --brief a --by b --board").unwrap(), "set 1 --brief a --by b --board");
        assert_eq!(of("note 1 x --board p --board q").unwrap_err(), "two boards named: --board p and --board q; give one");
    }

    #[test]
    fn the_help_and_the_skill_teach_only_what_the_commands_take() {
        std::thread::Builder::new().stack_size(STACK).spawn(teach_only_what_exists).unwrap().join().unwrap();
    }

    /// Checks every command and option the help and the skill name against the clap tree, which needs the stack the program runs with (`STACK`).
    fn teach_only_what_exists() {
        let mut cli = Cli::command();
        cli.build();
        let docs = [include_str!("../../skills/devboard/SKILL.md"), include_str!("../../skills/devboard/reference/operator.md"), include_str!("../../skills/devboard/reference/orchestrator.md"), include_str!("../../skills/organize/SKILL.md"), include_str!("../../skills/devboard/reference/working.md"), include_str!("../../skills/devboard/reference/commands.md")];
        let taught = docs.iter().flat_map(|d| d.split('\n').flat_map(|l| l.split('`').skip(1).step_by(2)));
        let helped = HELP.lines().filter_map(|l| l.strip_prefix("  "));
        for line in taught.chain(helped) {
            let mut words = line.trim_start_matches("devboard ").split_whitespace();
            let name = words.next().unwrap_or("");
            let Some(sub) = cli.find_subcommand(name) else {
                assert!(!line.starts_with("devboard ") || name.starts_with(['<', '-']), "no command {name}: {line}");
                continue;
            };
            let nested: Vec<&clap::Command> = std::iter::once(sub).chain(sub.get_subcommands()).collect();
            let own: String = line.split('"').step_by(2).collect();
            for flag in own.split(|c: char| !(c.is_ascii_lowercase() || c == '-')).filter_map(|w| w.strip_prefix("--")).filter(|w| !w.is_empty()) {
                assert!(nested.iter().any(|c| c.get_arguments().any(|a| a.get_long() == Some(flag))), "{name} has no --{flag}: {line}");
            }
        }
    }

    #[test]
    fn the_usual_wrong_forms_are_understood() {
        std::thread::Builder::new().stack_size(STACK).spawn(|| {
            let of = |l: &[&str]| usual(l.iter().map(|s| s.to_string()).collect(), &Cli::command()).join(" ");
            assert_eq!(of(&["devboard", "--board=p", "note", "1", "--", "- x"]), "devboard note 1 --board=p -- - x");
            assert_eq!(of(&["devboard", "done", "1", "2", "--board=p"]), "devboard move 1 2 done --board=p");
            assert_eq!(of(&["devboard", "note", "--card", "1", "x"]), "devboard note 1 x");
            assert_eq!(of(&["devboard", "archive", "--card", "1"]), "devboard archive --card 1");
            for l in ["--board p show 1", "create 1 Login --assignee agent:ana", "items 1 a", "log", "status", "find login", "context", "batch a.json", "set 1 --waiting ana", "finish 1", "done 1", "add 1 Login --item a --item b", "check 1 --item 1", "note 1 -m x", "comment 1 x", "get p:1", "view p/1", "text 1 --append x", "history 1"] {
                let args: Vec<String> = l.split(' ').map(str::to_string).collect();
                assert!(parse_from(&args).is_ok(), "{l}");
            }
        }).unwrap().join().unwrap();
    }

    #[test]
    fn a_text_with_a_dash_is_not_an_option() {
        let of = |a: &[&str]| dashed(a.iter().map(|s| s.to_string())).join("|");
        assert_eq!(of(&["finish", "a", "--note", "- done it", "--then", "b"]), "finish|a|--note=- done it|--then|b");
        assert_eq!(of(&["note", "a", "- done it", "--board", "p"]), "note|a|--board|p|--|- done it");
        assert_eq!(of(&["set", "a", "--json", "--next=two words", "--item=-- x"]), "set|a|--json|--next=two words|--item=-- x");
        assert_eq!(of(&["note", "a", "--", "- done it", "--board"]), "note|a|--|- done it|--board");
        assert_eq!(of(&["check", "a", "3", "--undo"]), "check|a|3|--undo");
    }
}
