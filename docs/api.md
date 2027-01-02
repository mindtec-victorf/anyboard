# Connecting other tools: MCP and HTTP API

AnyBoard speaks to other programs in two ways. Both run on your machine and read the same data
(`~/.devboard`), so a card written by one shows up everywhere at once.

| You have | Use |
|---|---|
| An AI agent or chat app that takes MCP servers (Claude Code, Claude Desktop, Cursor, Codex, your own) | **MCP**, below |
| A script, a service or a dashboard | **HTTP API**, further down |
| A shell | the `devboard` CLI (`devboard help`) |

## MCP

The tools that read answer in one call each and never write. Every write goes through `run`, whose
steps are named after the CLI commands they run, so rules, history and claims behave exactly as on the
command line.

| Tool | What it does |
|---|---|
| `boards` | List the boards (`all: true` includes archived ones) |
| `summary` | One line per card of a board |
| `show` | A card in full: fields, text, messages, latest events (`events`: how many, 0 = all, default 5) |
| `where` | Where the session is: its board and card, the parent and siblings, the next step and the commands to go on; without a card, the board and the cards free to take. Over AnyBoard Cloud it needs `board` and always gives the board view |
| `list` | The cards of a column or the subcards of a card (`what`), 20 a page (`page`); `as: column` or `card` when a name is both |
| `search` | Find cards across boards, the most likely first (id, title, then the rest), 10 a page (`page`), each saying where it was found, with similar cards when nothing matches (`for:user is:blocked is:late tag:x p:1 col:doing claimed:<agent> board:<id> due:<YYYY-MM-DD[THH:MM]>`, free text) |
| `inbox` | Messages people left for the agents on a board |
| `watch` | Waits up to `timeout` seconds (0 to 300, default 50) for the next comment someone else leaves on the cards `by` holds; each comment is told once. Not over a remote connection |
| `requests` | Everything that waits for the person, card by card: the questions agents left and the cards assigned to them (one board, or all) |
| `today` | How things are going on every board, in at most 2,000 characters: waiting for the person, in progress, behind, finished today, and how many cards others block |
| `activity` | What each person and their agents did since `since` (`7d` when absent) on the boards you open, by board and card, with who wrote and the last change; `who` keeps one person |
| `brief` | The briefs to work from: the board's, the parents' and the card's |
| `columns` · `tags` · `bookmarks` · `column_templates` | The board's columns, tags with their colors, links, and the column templates of every board |
| `run` | Every write, in one call: `{board?, by?, steps: [{tool, arguments}]}`, in order, stopping at the first that fails |
| `create_board` | Create a board |

Steps of `run`:

| Step | What it does |
|---|---|
| `update` | Write a batch of ops; all apply or none do |
| `claim` · `release` | Say you are on a card for 2 h (refused on a card that is done) · let it go with a note |
| `finish` (`card`, with `did`, `next` and `note`) · `next` (`claim: true` takes it) | Tick the items done, save the next step and let the card go, all or nothing · the next card ready to start |
| `ask` · `reply` · `diverge` | Ask the person on a card · answer message *n* · declare a gap with the brief |
| `brief` (`set` or `replace`) · `bookmarks` (`add`, with `name`, `icon`, `pin`) | Write a brief · add a link |
| `column` · `advance` · `tag` | Create or change a column · move a card to the next column · set the color of a tag |
| `archive` · `restore` · `import` · `column_template` · `verify` | Archive or bring back a card or column · import from another tool · add a column from a template · record a comparison of the card's pages with their approved screens |
| any read above | `summary`, `show`, `where`, `list`, `search`, `inbox`, `requests`, `today`, `activity`, `columns`, `tags`, `bookmarks` and `boards` answer in JSON inside `run`, whole lists and never a page (`search` gives `[{board, card}]`, with `found` when `deep`); `show` has every event unless `events` says how many; `requests` ends with the cards assigned to the person with no question, as `{card, title, next, updated, assigned: true}`; `brief` answers with its text |

A step argument `{"$ref": n, "path": "/json/pointer"}` takes the value step *n* (from 0) returned, so a
read can feed a write in the same call:

```json
{"board": "p", "steps": [
  {"tool": "search", "arguments": {"query": "is:open p:1", "deep": true}},
  {"tool": "claim", "arguments": {"card": {"$ref": 0, "path": "/0/card/id"}, "note": "on it"}}
]}
```

A typical round is two calls: `summary`, then `run` with `claim`, `update` (a note) and `finish`. A write called as a tool of its own answers `unknown tool <name>: writes go through run`.
`board` of the run is the board of every step; over AnyBoard Cloud it is required.

The agent guide is the resource `anyboard://guide`. Writes are signed with the `by` argument, else
`DEVBOARD_AGENT`, else the MCP client's name (`CERNE Bot` writes as `cerne-bot`).

### Over stdio (one process per client)

Claude Code:

```bash
claude mcp add anyboard -- devboard mcp
```

Any client with a JSON config (Claude Desktop, Cursor and others):

```json
{"mcpServers": {"anyboard": {"command": "devboard", "args": ["mcp"]}}}
```

With the plugin and no `devboard` on the PATH, point `command` at the launcher:
`bash <plugin folder>/scripts/devboard mcp`.

### Over HTTP (the page or the desktop app is already running)

`devboard serve` and the desktop app answer MCP at `http://127.0.0.1:8765/mcp`
(Streamable HTTP, one JSON answer per request, no session):

```bash
claude mcp add --transport http anyboard http://127.0.0.1:8765/mcp
```

```bash
curl -s http://127.0.0.1:8765/mcp -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"summary","arguments":{"board":"anyboard"}}}'
```

The server listens on 127.0.0.1 only, refuses programs of other accounts of this computer on Windows and Linux (403), and refuses requests from web pages of other sites or of other ports of this computer
(an `Origin` that is not its own) and bodies that are not `application/json`.

## HTTP API

Served by `devboard serve` (port 8765 by default) and by the desktop app. Answers are JSON.

### Read

| Request | Answer |
|---|---|
| `GET /api/boards` | Every board with counts, claims and what waits for the person |
| `GET /api/today` | Today, across every board that is not archived: `{date, waiting, doing, behind, finished, blocked, due, late}` (`due`: open cards with a due date; `late`: those past it). Each group lists rows, newest update first: `{board, board_title, id, title, more, updated, progress?, next?, who?, agents?, ask?, stale?, finished?, under?: [{id, title, next?, ask?}], parent?: {id, title}}`; cards under the same top card are one row, standing for the `more` others that `under` lists, and `agents` names every agent on them, each once. In `doing`, each card being worked on is a row of its own, the last worked on first, and a card that only stands for those under it has none. `blocked` counts the blocked cards that wait for someone else. Dividers, links and the cards of a `later` column stay out |
| `GET /api/b/<board>` | `{board, kind, readonly, rev, cards: [...]}` |
| `GET /api/b/<board>/cards/<card>?events=N` | One card in full (0 = every event) |
| `GET /api/b/<board>/changes?since=<seq>` | For another platform: the cards with news since then, each as it is now, and the `seq` for next time (see [integrations.md](integrations.md)) |
| `GET /api/b/<board>/history?limit=N` | The board's timeline, newest first, without the texts of its `text` events (`GET /api/b/<board>/cards/<card>` has them) |
| `GET /api/b/<board>/pending` | Blocked and waiting cards |
| `GET /api/b/<board>/timeline` | Cards with a due date as Timeline rows: `{id, title, column, start, end, started, color}` (start: when the card started, or was created when `started` is false; end: its due date, `YYYY-MM-DD` or `YYYY-MM-DDTHH:MM`) |
| `GET /api/b/<board>/archived` | What the board archived: `{columns: [...], cards: [...]}`, the archived columns as stored and the archived cards, those of archived columns included |
| `GET /api/b/<board>/inbox` · `/requests` · `/claims` | Messages for agents · for the person · active claims |
| `GET /setup` | Markdown instructions for Claude Code: install the plugin and add this server's MCP (`<origin>/mcp`, the origin of the request's Host) |
| `GET /api/board-templates` | The board templates of this machine (never synced; 404 behind AnyBoard Cloud): `[{name, board, keep: none\|titles\|full, columns: [{key, title, status?, color?}], cards: [{title, column, md?, card?, files?}], meta, card_md, bg_file?}]` |
| `GET /api/templates` | The column templates of every board: `[{board, name, status?, color?, content, cards: [{title, md?, card?, files?}]}]` |
| `GET /api/search?q=<query>` | `[{board, card}]`, same query words as `search` |
| `GET /api/search?q=<query>&deep=1` | `[{board, card, found}]`, the deep search of `search --deep`: also messages and replies, events and attachment names; `found` says where, as `[{in: title\|content\|message\|event\|file, text, by?, field?}]`: `by` is who wrote the message or event, `field` the card field the event changed |
| `GET /api/rev?board=<board>` | `{rev}`, a number that changes whenever the board changes (cheap polling) |
| `GET /api/events?since=<seq>` | Server-Sent Events: one event per change, from `since` on |

The board metadata (`board` in `GET /api/b/<board>`) carries `tag_colors`, `{"<tag>": "#rrggbb"}`: the color chosen
for each tag on that board, which the page uses for the tag's pill. A tag left out has its automatic color, one of the
six board colors picked by its name: the FNV-1a hash (32 bits) of its UTF-8 bytes modulo 6, in the order `#e0a526`,
`#d9534f`, `#7b61ff`, `#2f9e8f`, `#3aa55d`, `#8a8f98`. The CLI shows them with `devboard tags` and sets one with
`devboard tag <tag> --color '#rrggbb'` (an empty color goes back to the automatic one); MCP has the tool `tags` and the `run` step `tag`.

An event, message or answer an agent wrote from an agent session carries `session`, `host` (the app's id of it, when
known) and `back`, the way back to that session: `claude://code/continue?session=<host>` (Claude desktop app),
`https://claude.ai/code/<host>` (claude.ai/code) or the command that resumes it in a terminal
(`claude --resume <session>`, `codex resume <session>`). Writes from the page carry none. `owner` is the person whose
computer wrote it (`devboard me <name>`). What someone else's agent wrote has `theirs: true` and no `session`, `host` nor `back`;
what another person wrote is signed `user:<name>`.

### Write

Every `POST` under `/api/` needs two headers: `X-Board: 1` and `X-Board-Key`, with the `key` that `GET /api/config` of the same
server gives. The key is new each time the server starts: on a 403 with `"code": "key"`, read it again and repeat. An `Origin`
that is not the server's own page is refused. This keeps out web pages of other sites and programs that post without reading.
It does not keep out a program running as you, which can read the key, use `/mcp` or open the database. Behind AnyBoard Cloud
the sign-in takes the place of the key.

On a board with an approval column, what opens a card that waits for the person (`approve`, starting the card, turning the approval off) and the answer to a question
that only they settle is taken only from the window of the app or from AnyBoard Cloud: any
other caller gets 400 with `"code": "window"`. `{"op": "column", "key": "next", "approval": true|false}` turns the approval of a column on or off.

`POST /api/ops` runs a batch. Its answer has
`warnings` when a write passed with a notice, such as a card moved to Final or Done with open checklist items:

```bash
KEY=$(curl -s http://127.0.0.1:8765/api/config | sed -n 's/.*"key": *"\([^"]*\)".*/\1/p')
curl -s http://127.0.0.1:8765/api/ops -H 'X-Board: 1' -H "X-Board-Key: $KEY" -H 'Content-Type: application/json' -d '{
  "board": "anyboard", "by": "cerne",
  "ops": [
    {"op": "add", "card": "30", "title": "Weekly report", "fields": {"priority": 2}},
    {"op": "note", "card": "30", "text": "draft sent"},
    {"op": "move", "card": "30", "status": "doing"}
  ]}'
```

All ops apply or none do. The answer is `{applied, seq, cards: {<id>: <card>}}`; errors are 400
(`op <n>: ...`), 409 (the card changed, or an agent holds it: send `"force": true` on a `move` to
`done`) and 405 (read-only board). The ops are those of the `update` step of the MCP `run`, plus an optional `etag` on
each to refuse writing over a newer card.

`{"op": "set", "card": "30", "item_text": {"2": "new text"}}` corrects the text of checklist item 2 (from 1) without
changing its tick; the history gets an `items` event with `item` and `text: [old, new]`.

`message` and `reply` take an optional `eid`, `page-` and letters, digits or hyphens: sent again with the same one, the comment is
written once. `person` with it is the `me` of `GET /api/config`; when the server writes as someone else it answers 409 `person`. A
`reply` with an `eid` to a question to the person answers 409 `question`.

The page also sends `message`, `reply`, `unsay`, `resay`, `move`, `detach`, `reattach`, `react`, `free`, `type_time`, `fix_time` and `use_time`. `{"op": "react", "card": "30", "n": 2,
"emoji": "👍"}` turns the writer's reaction on message 2 on, or off when it was on (`"reply_by"` and `"reply_ts"`, the `by` and `ts` of an
answer, aim at that answer);
the card's `messages` (and their `replies`) then list `reactions: [{emoji, by: [writers]}]`. A message or answer
mentions someone with `@[label](user:<name>)`, `@[label](agent:<name>)` or `@[label](board:<id>)`; one an agent
writes that mentions a person shows the person a desktop notice.

A card that waits for a yes, or needs one to start, read by a person who manages the board, has `approval_request: {state: new|changed, covers:
[{kind: text|items|link|ref|file, label, from?, to?}], by?, approved_at?, etag, n?}`: what the yes covers or, when `changed`,
what changed since the last one and who changed it; `n` is the open message that tells them about an approval; an answer to it approves nothing. The page answers with
`{"op": "approve", "card": "30", "yes": true, "etag": "...", "text"?}`, the `etag` being the one of the request: 409 with code
`stale` when anything it names changed. `"yes": false` holds the card until a yes. The op is refused to agents, to who does not
manage the board (code `admin`), in `devboard apply` and in MCP.

A card one agent holds whole has it in `claimed_by` (`{agent, since, until, note, session?, host?}`). When several agents are
on the card, or one holds a checklist item, the card also has `claims`: one entry per agent with the same fields plus `item`
(the item's text), `n` (its number, missing once the text left the checklist) or `presence: true` for an agent that wrote on the
card and holds nothing; `claimed_by` is then the first of them. `{"op": "free", "card": "30", "agent": "codex-1"}` ends one agent's claim.

A card with a minute or more of work has `time: {measured, typed}`, in seconds. The card in full also has `times`, its lines, newest day
first: `{source, id, day, seconds, how: measured|typed|corrected, by, note, was?, off?, agents?, each?, from?, to?}`. Claims are measured
as source `agents`, one line a day, and agents working at once count once (`each` is the sum of what each did). On a day another
program measured, its measure counts and the other stays with `off: true`. The page writes them with
`{"op": "type_time", "card", "day", "seconds", "id"?, "note"?}` (0 seconds removes entry `id`),
`{"op": "fix_time", "card", "source", "id", "seconds", "note"?}` (corrects a measure and keeps the original in `was`; `null` undoes it) and
`{"op": "use_time", "card", "day", "source"}` (which measure counts that day).

Other programs send time through `devboard time import <file>`, one JSON object per line:
`{"board": "anyboard", "card": "30", "day": "2026-12-22", "seconds": 5400, "how": "measured", "source": "my-tracker", "id": "e-1", "note": "review"}`.
`source` and `id` name the entry: sending it again replaces it, and 0 seconds removes it.

Deleting a message (`unsay`) or detaching a file (`detach`) can be undone. The card then lists `unsaid` (the deleted
messages as they stood, each with `unsaid: {ts, by}`) and `detached` (the detached files that can come back, each with
`detached: {ts, by}`; a copied file's bytes are kept in `<board>/archived-files/<card>`). `{"op": "resay", "card": "30",
"n": 2}` brings message 2 back with its thread; `{"op": "reattach", "card": "30", "name": "spec.pdf"}` brings the file back
under its name, which must be free.

A card can also be a divider or a link: `{"op": "add", "card": "31", "title": "Visual identity", "fields": {"kind": "divider"}}`
splits its column into sections with a title and no text; `"fields": {"kind": "link", "url": "https://drive.google.com/..."}`
opens the address (`http://`, `https://`, or a board or card of the page as `#/b/<board>` or `#/b/<board>/c/<card>`). Neither
counts in a column's card count, in the board's counts and progress on the home page, or as a subtask. On the command line:
`devboard add 31 --title "Visual identity" --kind divider` and `devboard add 32 --title Folder --kind link --url https://...`;
`set --kind ""` makes it a regular card again.

A card's `due` is a date `"2026-12-20"` or a local date and time `"2026-12-20T18:00"`; any other text is refused with
`due must be a date YYYY-MM-DD or a local date and time YYYY-MM-DDTHH:MM`. A date alone lasts to the end of that day, so it
sorts after every time of its day. In search, `due:<2026-12-20` compares days and `due:<2026-12-20T18:00` compares
moments; `is:late` finds the cards whose due moment has passed. On the command line: `devboard set 30 --due 2026-12-20T18:00`.

Two kinds of ops change a card beyond its fields:

- `{"op": "relate", "card": "30", "to": "site/12"}` relates card 30 to card 12 of board `site` (any board, `<board>/<card>`
  or `<board>:<card>`); `{"op": "unrelate", "card": "30", "to": "site/12"}` removes it. The card keeps the list in its
  `related` field (`["site:12"]`), written as a `set` event, so it syncs like any field. On the command line:
  `devboard relate 30 site/12 --board anyboard` and `devboard unrelate 30 site/12 --board anyboard`.
- `{"op": "text", "card": "30", "md": "# Weekly report\n..."}` replaces the card text (`cards/<id>.md`) and logs a `text`
  event carrying the new text as `md` and the replaced one as `was`. Writing an older `was` back is how the page sets a
  previous version as the description.

`{"op": "move_board", "card": "30", "to": "site"}` moves card 30 and its subcards to board `site`, each with its id when no card of
`site` ever had it, else under the next free number. The new card takes the fields (the column only when `site` has it, the
parent only when it moved too), the text, the whole history (comments,
replies, reactions and attachments, with their bytes) and links to its attachments pointing at the new card; card 30
is then archived on its board with the note `moved to site/<id>`, and the `related` lists and links that named it name the new one. A guest behind a gateway gets 403.

`GET /api/b/<board>/cards/<card>` then adds `related_cards`, when there are any: first the cards this one names
(`dir: "out"`), then the cards that name it (`dir: "in"`), each as `{ref, dir, board, board_title, id, title, column}`;
a named card that is gone is `{ref, dir, missing: true}`.

The links of a board (team bookmarks, not the cards of other boards in `links`) are in its metadata as
`bookmarks: [{url, name, icon, pinned}]`. `{"op": "bookmark", "url": "https://drive.google.com/...", "name": "Campaign folder", "icon": "drive", "pinned": true}`
adds a link, or changes the one with that `url`: a blank `name` keeps the current one (the site for a new link), a missing
`icon` keeps the current one or takes the one the site suggests (`drive`, `figma`, `globe`, `chat`, `doc` or `link`, picked
from the domain alone, nothing is fetched), and a missing `pinned` keeps it. A pinned link is a favorite, shown on top of
the board. `{"op": "unbookmark", "url": "..."}` removes it. Only `http://` and `https://` addresses are taken. Each write logs
a `bookmark` or `unbookmark` board event, so the links sync with the board. On the command line: `devboard bookmarks` lists
them and `devboard bookmarks --add <url> [--name <name>] [--icon <icon>] [--pin]` adds one.

The page also sends the board op `{"op": "tag_color", "tag": "bug", "color": "#d9534f"}` (an empty or null color
goes back to the automatic one). It writes `tag_colors` and logs a `tag_color` board event `{tag, color}`, so the sync
carries it like any other board change.

The page op `{"op": "column", "key": "<column>", "later": true}` marks a column as "ideas and future": its cards stay out of
Today (`false` clears it). It is stored as `later` in the column, only when true, like `devboard column <key> --later`.

Two page ops work with column templates (a column with its cards, saved on one board and offered on all,
kept under `column_templates` in the board metadata and logged as a `columns` event, so they sync like any column):
`{"op": "save_template", "key": "<column>", "name": "<template>", "content": true}` keeps that column as the
template (replacing one of the same name on the board): its status, color and the titles of its cards, and with
`content` also each card's text and attachments. `{"op": "new_column", "title": "<name>", "from": {"board": "<board>",
"template": "<template>"}}` adds a column at the end of the board with one new card per template card (next free
numeric ids); without `from` it adds an empty free column named `title`. Existing cards and columns stay as they are.

Board templates are personal and stay on this machine (the `board_templates` entry of the home `meta` table, never
synced). `{"op": "save_board_template", "name": "<template>", "cards": "titles", "background": true}` keeps the board as
one (replacing one of the same name): its columns and tag colors always; `cards` is `none`, `titles` (the default: each
card's title and column, the cards get the board's default text) or `full` (also each card's text and attachments);
`background` keeps the background too, and on a board with no background chosen `"auto_background": "<id>"` names the
built-in photo the page shows for it, which the template then keeps as the background. `POST /api/boards` with `{"id", "title", "template": "<template>"}` creates a
board from it with those columns and one new card per template card (ids 1, 2…).

`POST /api/boards/<board>/group` (same headers) with `{"group": "Clients"}` puts the board in that group on the home
page; `{"group": ""}` returns it to the automatic group (its repository folder).

`POST /api/b/<board>/cards/<card>/agent` (same headers, no body) opens a new terminal in the board's
repository folder running the agent (`DEVBOARD_AGENT_CMD`, default `claude`) with the card as its request.
It answers 202 `{dir, prompt}`, 409 when the board has no repository folder on this machine and 404 for an
unknown card.

## Behind a gateway (`serve --behind`)

`devboard serve --behind` serves the same page and HTTP API to people signed in on a gateway, such as AnyBoard Cloud.
It starts only with `DEVBOARD_BEHIND_TOKEN` set to a secret of 24 characters or more, read from the environment so it
stays out of the process list. Every request then needs these headers, set by the gateway:

| Header | Value |
|---|---|
| `Authorization` | `Bearer <DEVBOARD_BEHIND_TOKEN>` (401 when missing or wrong) |
| `X-AnyBoard-User` | Who is acting; writes are signed with it (400 when missing) |
| `X-AnyBoard-Role` | `viewer`, `commenter` or `editor` on the board of the request (400 otherwise) |
| `X-AnyBoard-Boards` | Comma list of the boards this person may open |
| `X-AnyBoard-Manages` | Comma list of the boards this person manages, where they may approve cards on the page; without it, none |

A board outside the list answers 404, and `/api/boards`, `/api/today`, search and `/api/events` leave it out. For you (`user`) is
open to every guest and built only from the boards of the list; a For you card of another board answers 404, and a
guest writes on the card's own board, never through `user` (403). A viewer only reads. `GET /api/b/<board>` answers
`readonly: true` to a viewer, so the page offers no writes; a commenter keeps the full page and gets 403 on other writes.
A commenter reads and leaves card messages, replies and reactions, also through `/api/ops`. An editor does everything on the

A board outside the list answers 404, and `/api/boards`, `/api/today`, `/api/templates`, search and `/api/events` leave it out; a `new_column` op whose template comes from such a board also answers 404. A viewer only reads.
A commenter reads and leaves card messages and replies, also through `/api/ops`. An editor does everything on the
board. Nothing a guest sends runs or reads anything else on the server's machine: the agent terminal answers 403, an
attachment is served only when its bytes are stored in the data root (a linked file answers 404), and a sync push keeps
no link to a board the guest cannot open. In `related_cards`, a card of a board outside the list is only
`{ref, dir: "out", hidden: true}` (no title, column or text), and a card of such a board that names this one is left out.

`/mcp` serves the gateway's agents under the same headers: tools write as `X-AnyBoard-User` whatever `by` says,
`boards` lists only the allowed boards, `user` opens only for whoever may open every board, `search`, `requests`, `where` and `run` need a `board` (the board of every step of the run), a search query may not name boards, and
`create_board` works when the gateway grants it, by sending the editor role and listing the new id in
`X-AnyBoard-Boards` (without `repo`), and `verify`, which attaches files of your machine, is refused: run it on your own
machine and let the sync carry the result. The role decides the rest, checked on every step of `run`: a viewer only reads, a
commenter also uses the steps `ask` and `reply`, an editor also uses `update`, `claim`,
`release`, `finish`, `next` with `claim`, `column` and `advance`. A
refused call is a tool result with `isError` set. AnyBoard Cloud does not serve `/mcp`: agents use the boards of the
computer, and the app syncs them.

A board that shows cards of other boards (`devboard link-card`) shows a guest only the linked cards of the boards in
`X-AnyBoard-Boards`, in the page and in `/mcp` alike: the others are left out of its cards, `links`, counts, history,
inbox, requests, claims, Timeline and change token, and a write or read of one of them through the board fails (4xx,
nothing written). Search, in `/api/search` and in the `search` tool, only looks at the boards of the list, and the
`board` argument of the `search` tool keeps the results on that board.

## Sync with AnyBoard Cloud

A board kept on this machine works offline and meets its copy on AnyBoard Cloud when the connection is back. The person
installs the app, connects it once (**Conectar à Nuvem**, or `devboard login`), and it syncs; agents only use the local
board.

```bash
devboard login                        # opens the browser; --cloud https://<cloud> for another Cloud
devboard login --status               # which Cloud, until when the access token is good, no network
devboard logout                       # forgets the login on this machine
devboard sync --board site            # once; offline it exits 1 and keeps the work for the next run
devboard sync --board site --every 30 # keeps going, also through the time offline
devboard sync --board site --status   # events written here that have not gone out yet, no network
devboard sync --board old --include-archived  # an archived board the Cloud does not have yet; skipped without the flag
```

Archiving or restoring a board travels both ways: the newest of the two rules on every machine, and archived rules in
the same second. Changes to the cards never bring an archived board back.

`login` and `sync` trust the certificates of the operating system, so they work behind an antivirus or a company proxy
that inspects TLS once its certificate is installed there; the Cloud's certificate is always validated. On Linux,
`SSL_CERT_FILE` and `SSL_CERT_DIR` are honoured, and a machine without CA files uses the Mozilla list built into
devboard.

`login` is OAuth 2.1 with a loopback redirect and PKCE (S256): it reads the Cloud's
`/.well-known/oauth-authorization-server`, registers devboard as a public client whose redirect is
`http://127.0.0.1:<free port>/callback`, opens the Cloud's consent page and trades the code for an access token
(`ab_oat_…`, one hour) and a refresh token (`ab_ort_…`, 90 days, replaced on each use). Both stay in the data root, in
`cloud.json`, readable only by you (mode 0600; on Windows only your user has access), never in a repository or in the
backup. `sync`, `serve` and the app renew the access token on their own before it expires, and once more when the Cloud
refuses it; a refused refresh token asks for `devboard login` again. The Cloud comes from `--cloud`, else `DEVBOARD_CLOUD_URL`, else the login. `logout` only forgets
the login here: to end it on the Cloud as well, revoke devboard in Minha conta > Computadores e plataformas.

The page and the desktop app do the same without a terminal: the gear at the top right opens the Cloud settings, where
**Conectar à Nuvem** runs this same sign-in (same data root, same `cloud.json`), each board can be switched into the
automatic sync and **Desconectar** forgets the login. The indicator next to the search shows whether everything went out.
They use these routes of the local server, which never answer behind a gateway and never carry a token:

| Request | Answer |
|---|---|
| `GET /api/cloud` | `{cloud, signed, connecting, start, error, failed, boards: [{id, title, on, pending, at, error}]}` (`failed` and `at` in epoch seconds, 0 for never; `error` is why the last sync of the board failed: `login`, `access`, `certificate`, `offline`, `server` or `local`, null once it syncs) |
| `POST /api/cloud/login` | Starts the sign-in in the browser (`DEVBOARD_CLOUD_URL`, else https://anyboard.ocerne.org); 202 with the status, whose `connecting`, `start` and `error` follow it |
| `POST /api/cloud/logout` | Forgets the login; the status |
| `POST /api/cloud/sync` | Sends what waits and brings what changed, for every board in the automatic sync; the status |
| `POST /api/cloud/boards/<board>` with `{"on": true}` or `{"on": false}` | Syncs the board now and keeps it syncing, or takes it out; the status |

The POST routes need the headers of every write (see [Write](#write)).

A board that has synced once keeps syncing on its own with that same address, signed in the same way (`DEVBOARD_CLOUD_BOARDS=site,app`
names the boards instead):

- **With `devboard serve` or the desktop app running**, every minute the boards with something to send go out, and
  every fifth minute they also bring what changed on the Cloud. A failure is retried in 30 seconds.
- **Without them**, what an agent writes goes out right after the command or the MCP call, which also brings what
  changed there. A failure is not retried for 30 seconds, and the next write after that carries everything.

Each sync is one request that sends what changed here since the last sync and brings back what
changed there since the last answer. History lines are merged without repeats. A card merges field by field: the copy with
the newer `updated` wins, with its text (a text or checklist only the other copy changed stays); a field only the other copy changed since the last sync keeps that change; a
field both changed to different values keeps the newer one and leaves a `conflict` event by `sync` with
`{"fields": {"<field>": {"kept": …, "lost": …}}}`, logged once by the side that merges first. The board's settings (columns, brief, tag colors, links, background) merge key by key in the same way:
a key only one side changed stays, and one both sides changed keeps the newer value and leaves a `conflict` event on the board. The last synced event
numbers stay in the data root's `meta` table (`sync.<board>.local`, `sync.<board>.remote`), with a mark of the Cloud address and account they were kept with (`sync.<board>.with`), the time of the last sync (`sync.<board>.at`) and why the last one failed (`sync.<board>.error`, gone once it syncs), whom "sync everything" is on for (`sync.all_with`), and that of the last failed round (`sync.failed`). An account that may only read the board brings the changes back without sending any; what was written here stays pending (`sync.<board>.unsent`) and goes once the account may edit.
When the Cloud answers with a `seq` before the one already received (it was restored from a backup), the whole history goes and comes again; what the other side already has is not repeated. A push with `again`: true says the sender does this, so a Cloud behind its `since` leaves that push out and merges the whole history that follows.
A board last synced with another account or another Cloud neither goes nor comes on its own: it waits, with `held: true` in `GET /api/cloud`, until the person asks for it with
`devboard sync --board <board>` or switches it on in the page, and then all of it goes. The account is the `space` and `account.id` of `GET /api/sync`, so a new sign-in to the same account goes on from where it was; with a Cloud that does not say them, a new sign-in counts as another account.
A data folder last synced by a version that kept no such mark goes on: its boards, and "sync everything", take the account connected at the first sync, once, and go on from where they were.
Turning "sync everything" on records the account with it, and fails with nothing changed when the Cloud cannot be asked who it is.
An attachment that links a path (`attach --link`), or whose name is not a plain file name, stays on the machine that
wrote it. The image of an uploaded background goes apart, once, after the board: `GET` and `POST /api/b/<board>/background`.

The app only syncs with AnyBoard Cloud or with the Cloud the person connected in its window (kept as `cloud.trusted` in `meta`); any other address,
from `--cloud`, `DEVBOARD_CLOUD_URL` or a login, is refused before anything goes out. That sign-in also makes a key for the window (Windows only, in the Credential Manager):
its public half goes to the consent page as `window_key`, and what the person does there that opens work, and every message, answer and note of theirs, carries `proof`, a signature of the event with its board and card. The Cloud keeps
as `to_confirm` an approval that comes without a valid one, and keeps the approval columns and the cards that wait as they were. A message, an answer or a note that could pass for the person's and comes without one gets `unproven: true` (`unsworn: true` on a note whose `unproven` lists points), which the page shows beside its author.

The server side, which AnyBoard Cloud reaches through `serve --behind`, is as follows. Without `--behind` both `POST` routes answer 403:

| Request | Answer |
|---|---|
| `GET /api/sync` | `{contract, boards: [{id, title, archived}]}`: the boards the caller may sync |
| `GET /api/sync/<board>?since=<seq>` | `{contract, seq, board, board_events, cards: [{id, card, md, events}]}` for the cards with events after `seq`, about 4 MB of history at a time: with `more: true`, ask again from the `seq` received. Behind AnyBoard Cloud also `account` (who asks) and, beside the lines, the account each came in through or null: `from` in a card, `board_from` for the board |
| `POST /api/sync/<board>` with that shape plus `since` | Merges it (creating the board when missing), then answers like the GET from `since`. A line equal to one already there is ignored; `contract` other than 1 answers 409 and writes nothing. When both sides changed the same field, the newest stays and the card gets a `conflict` event with `fields: {<field>: {kept, lost, by, ts}}`; for the text, `md: {lost, by, ts}` |

An event line of kind `text` holds the lines that changed, not the text: the first one of a card has the whole text (`md`) and `undo`, the cut that gives the text before it; the others have `base` and `sum`, the first 16 hex
digits of the SHA-1 of the text they start from and of the one they leave, `cut`, and `gap`, a cut to apply before `cut` when the text changed in between without a `text` event. A cut is `[line, lines out, text in]` over the text split at `\n`,
with `null` when no line comes in. Lines written by versions before 1.21 have `md` and `was` whole. The current text of a card is always whole in `md` of the card; keep the lines as they came, and send them back equal.
