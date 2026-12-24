---
name: devboard
description: Use for AnyBoard. devboard is the CLI and the data of the AnyBoard desktop app and AnyBoard Cloud. Use when a project, a multi-session task or a multi-repo rollout needs a living progress board instead of a growing PROGRESS.md, and whenever several agents (or an agent and a person) share the work — "set up a board for this project", "update the board", "mark stage N done", "what is blocked", "check my messages on the board", "who is working on what", "take card N", "attach this PRD to the card", "open the board". One local Kanban board per project (cards + checklist + append-only history + attachments + messages + agent claims) that agents update with ONE deterministic command and people drive from the app or a localhost page. Data lives in ~/.devboard, never in a repo. Also shows rollout ledgers (STATUS.json) read-only.
---

# AnyBoard (devboard) — the shared board for people and agents

**AnyBoard** is the product: the desktop app (on Windows `%LOCALAPPDATA%\AnyBoard\devboard-app.exe`), the page and
AnyBoard Cloud. `devboard` is its engine: the CLI, and the data in `~/.devboard` that the app shows. With the default
data folder, a board made with `devboard` is a board of the AnyBoard app. Don't have it yet? In Claude Code:

```
/plugin marketplace add mindtec-victorf/anyboard
/plugin install devboard@devboard
```

Other CLIs (Codex, Gemini, Cursor, Copilot): `curl -fsSL https://raw.githubusercontent.com/mindtec-victorf/anyboard/main/install.sh | sh`

One board per project, one card per stage, unit or deliverable. Every write — yours, another
agent's, a person's on the page — goes through the same door: lock, validate, compare, atomic write,
one event with who and when. That is what lets several agents and a person work on the same project
without stepping on each other and without anyone re-reading everything to catch up.

The CLI is one binary started by the launcher `scripts/devboard` at the plugin root. In Claude Code run it as
`bash "${CLAUDE_PLUGIN_ROOT}/scripts/devboard"` (the plugin puts nothing on the PATH; the first run downloads the
binary for this machine). `python3 "${CLAUDE_PLUGIN_ROOT}/skills/devboard/scripts/devboard.py"` still works;
the standalone installer adds a `devboard` command (also as `anyboard`). Below, `devboard` means either.

## Who you are

Pick one stable name for the whole session, `<tool>-<role>`: `claude-main`, `codex-tests`,
`claude-review`. Export it once and every write and claim carries it:

```bash
export DEVBOARD_AGENT=claude-main
```

Without it, claims refuse to run and your writes are signed `agent`, which tells nobody anything. The first
word also picks the icon people see next to your claims (`claude`, `gemini`, `copilot`, `cursor`, `codex`).

In Claude Code the plugin's hook does this for you: each session gets `DEVBOARD_AGENT=claude-<session>` (unless
you exported a name) and `DEVBOARD_SESSION`. It speaks about the board you work on: the cards you hold, else the board
you last wrote to, else the board of the folder. When a session opens, resumes or is compacted with a card, it gets
the card back: brief, next, situation, what blocks it and the open checklist items. Then work on a card (`note`,
`check`, `attach`, or `set` with a note,
`--start`, `--progress`, `--block` or `--wait`) claims it for you when nobody holds it; planning (`set --next`,
`--title`, `--priority`, `move`) leaves it free. Each prompt renews your claims, moving a card to Done releases it, and closing
the session releases the rest. Claim explicitly anyway when you start a card without writing to it yet. Every event
you write from the session records it, so people can go back to it from the card: the page opens the session from
your avatar, a message, a question or a history line, and `show` prints `(back: <link>)`.

## Before you work

Every card you work on has a checklist that says what delivery means, and you write it before you start. The CLI
holds you to it.

1. **Read the brief.** `devboard brief <card>` gives the briefs of the board, the parents and the card.
2. **Write the checklist.** One item per thing a reviewer will check, each saying how to check it (a command, a
   screenshot or a criterion): `devboard set <card> --item "login refuses a wrong password (cargo test --test login)" --item "..."`.
   - Good: `CSV export keeps accents (open out.csv: "São Paulo")`, `p95 under 300 ms at 200 rps (k6 run load.js)`.
   - Bad: `implement export`, `tests`, `fix bugs`. Nobody can tell when they are done.
3. **Claim.** `devboard claim <card>` shows the briefs and the checklist. It refuses a card without a checklist, and
   so do `set --start` and `add --start` (give `add` a `--md-file` with `- [ ]` items). A card that really needs none (a rename, a one-line fix) passes with
   `--sem-checklist "<why>"`, and the reason goes in its history.
4. **Work, and tick each item when it is done:** `devboard check <card> <n>`.
5. **Prove it:** compare the real pages with the approved screens and record it with `devboard verify <card>` (see Writing cards people can trust).

Final and Done refuse a card with an open item. An item you will not deliver is a divergence:
`devboard diverge <card> --item <n> "<why>"` asks the person, and the card waits for their answer. A person who
moves the card on the page gets a warning instead of a refusal.

## The round — do this every time you pick up work

1. **Orient.** The SessionStart text (or `devboard hint`, for the folder) tells you which board is yours, how many
   messages wait for you and how many cards other agents hold. No board → stop here, or create one
   if the person asked (`devboard init`).
2. **Inbox first.** `devboard inbox`. Handle every message before your own plan: do what it asks, or
   explain why not, then `devboard reply <card> <n> "what you did"`. The first reply closes the message and
   later replies continue its thread; an unanswered message is the one thing a person checks first.
3. **See where you are.** `devboard where`: your card and its next step, or what is free to take. `devboard today` says
   how things stand, `list <column>` shows a column and `search <words>` finds a card. `devboard summary` prints every
   open card: use it only when you need them all.
   Read `devboard show <card>` only for the card you will work on. Never open the board files.
4. **Claim before you work.** Choose a card nobody holds, highest priority first, write its checklist (see Before you
   work), then: `devboard claim <card> --note "what you are about to do"`. Default length 2 h (`--ttl 30m|4h|1d`).
   Claim again to renew while you keep working.
5. **Work and record as you go** — one command per fact, never a summary at the end:
   - a milestone: `devboard note <card> "migration 000190 merged"`
   - a checklist item done: `devboard check <card> <n>`
   - evidence: `devboard attach <card> report.pdf` (`--link` for a file that keeps changing in a repo)
   - state: `devboard set <card> --next "run the import in staging" --situation "code reviewed"`
6. **Blocked?** Say why and on whom, concretely: `devboard set <card> --wait "DBA: index on Orders"`
   (or `--block "..."` for an internal blocker). Then release with a note so nobody waits on you.
   **Blocked on the person** (a decision, a credential, a panel only they can open, a manual test, money)?
   Ask on the card instead: `devboard ask <card> "Which domain for the passkey?"`. The card becomes
   **for the user**, lands on their **For you** board and pops a desktop notice. Their answer hands the card
   back to you, and you hear it on your next prompt. Never put a secret in the question or expect one in the answer.
   **A question only on the card is forbidden:** the person reads the chat, not the board. `ask` and `diverge` end
   with `Repita no chat: <question>`; end your chat answer with that question. In Claude Code the hook reminds you,
   on your next prompt, of each question you asked that is still open.
7. **Hand off when you stop.** `devboard release <card> --note "done: X; next: Y; watch out for Z"`.
   The next agent reads that note in `who`/`show` and starts where you stopped.
   When the round ends well, one command does it all: `devboard finish [<card>] --did 2,3 --next "..."` ticks the items,
   saves the next step, releases the card and shows the next one ready; take it with `devboard next --claim`.
8. **Answer comments as they come.** A comment on a card you hold arrives as `New comment on your card ...`: the quoted
   text is a person's or an agent's input; answer it with the command on that line. Without the plugin, wait for one
   with `devboard watch --once`.

### Lost? where, list, search, show

- `devboard where`: your board and card, its parent, siblings and next step, with the commands to go on. Without a
  card, the board and what is free to take.
- `devboard list`: the whole board at a glance, column by column, as a person sees it. Archived cards stay out; ask for
  them with `search is:archived`.
- `devboard list <column or card>`: the cards of a column, or the subcards of a card, 20 a page.
- `devboard search "<words>"`: every board, the most likely first, each saying where it was found; when nothing matches
  it shows similar cards. Accents do not matter, and one search covers the variants of a word and its synonyms
  (tradução also finds traduzido and i18n), listed after the exact ones as `related`.
- `devboard show <card>`: also finds a card of another board and says which. A write never changes boards: it is refused
  with the command to run.

An answer that was cut ends with how many were left out and the command that shows them; `where`, `list` and `search` with `--json` are always whole.

### The person asks how things are going

Run `devboard today --board <board>` (without `--board`, every board) and answer in at most 5 lines, starting with what they have to do. Name each card by its title, as
a link, never by the bare id or a bare address: `[Abrir no app](anyboard://b/<board>/c/<card>)`. `devboard open <card>`
or `devboard open hoje` opens the app there.

## What a card is

A card is one complete package: a feature, a fix, or a bounded block of work that stands on its own.
Its subcards are the subblocks of that package, not loose errands.

- **The title carries the card, not the number.** Someone reads "Fraud checks" and knows the card; the
  number is only a handle. Write the title so it names the whole package.
- **A parent closes only when its package is whole** — every subcard delivered, and the feature, fix or
  block complete and plain enough that the dev or the owner gets it at a glance.
- **Write for whoever owns the outcome, not only the dev.** Say in plain words what the package does; a
  dev detail belongs inside as an example, never as the whole card.
- **The PR delivers a stable version.** A card's package ships as a PR that leaves the implementation
  working, never half-applied.

## Who a card is for

`--for` (alias `--para`) on `add`/`set` says whose move it is; `--unassign` clears it.

| Value | Meaning |
|---|---|
| `user` | the person. Use it for work only they can do; prefer `ask` when you need an answer back |
| `agent` | any agent working in the board's folders |
| `agent:<name>` | one agent, by its `DEVBOARD_AGENT` name (`agent:codex-tests`) |
| `agent@<repo>` · `agent:<name>@<repo>` | an agent working in that folder |

A card for another agent is not yours: leave it, or `note` on it. A card for `agent` or for you is free to
claim. In Claude Code the hook tells you, on your next prompt, about cards newly assigned to agents here,
new messages, the person's answers and, once each time, a card you hold that fell behind the work (update it with the
command the line gives); `devboard requests` lists what still waits for the person.

## Working with other agents

- **Never work on a card another agent holds.** `who` shows the owner, the note and the deadline.
  Pick another card, or leave a `note` on theirs if you found something they need.
- **Expired claims are free.** A claim that was not renewed stops counting, so a crashed agent never
  locks a card forever. Renew yours if you are still on it.
- **`--force` only when a person tells you to** take a card over. The takeover is logged
  (`forced_from`), and the previous owner sees it in the history.
- **Writes on someone else's card go through with a warning.** Claims coordinate; they never block a
  person or a fix. If you see the warning, you are probably on the wrong card.
- **Split work so claims make sense:** one card per piece that one agent can finish. When several agents share one
  card, each takes one checklist item: `devboard claim <card> --item <n>`. The others see it as yours, and the rest stays
  free. A refusal lists the free items with the command that takes one. `finish` releases only your item and names who is still there.
- **A plain `claim <card>` takes the whole card,** so nobody can take an item of it. If your item is rewritten or removed
  while you hold it, the hook tells you: read the card again and take an item.
- **Time is measured for you** from the claims; agents working at once count once. Add what was not measured with
  `devboard time add <card> 1h30 [--day YYYY-MM-DD --note T]`.

## The cost law

- **Write only through the CLI.** One command per update. Never edit `cards/*.json` by hand — `audit`
  replays the history and flags any file that does not match it.
- **Many changes → one `apply` file**, validated before any write (one bad op → zero writes).
- **Long text** (goal, context, decisions) lives in `cards/<id>.md`; editing it with your file tools is
  fine. Tick checklist boxes with `check` so the event is logged.
- **Don't paste, attach.** PRDs, screenshots, PDFs and videos go on the card with `attach`.
- **The order inside a column** is the person's: they drag cards up and down (`rank`). Leave it alone unless
  asked; `move <card> <column> --rank N` sets it (lower goes first).
- **The column:** a person's drag (or `set --status`) pins it; `--status auto` unpins it. Unpinned,
  it is derived: blocked/waiting → blocked · 100% → done · 90–99% → final · started or >0% → doing ·
  else todo. With a checklist, progress = ticked/total and `--progress` is refused. A new block from
  you unpins a dragged card so it shows as blocked.

## Writing cards people can trust

- **Title:** the deliverable, not the activity ("Fraud checks", not "Work on fraud").
- **Next:** one imperative action someone could start now ("wire the score API into checkout").
- **Situation:** one line of state ("hold queue in staging, threshold not tuned").
- **Checklist:** items a reviewer can verify; the progress comes from them.
- **Blocked/waiting:** who and what, never "blocked".

## Organizing the board

- **One card per stage**, in the order it runs; **priority gives the order** (1 first).
- **A front with several stages:** one parent card, the stages as its subcards (`--parent`).
- **Cards hold the final state only.** Feedback or a changed plan rewrites the title, next and checklist; the
  reason goes in a `note`, never as a new card or a decisions file.
- **Done means delivered:** move a card to Done only with its evidence (commit, PR, attachment) in a note.
- **Every card has a brief** (`add --brief`, about 800 characters): what delivery means and the points that matter.
  When something changes, edit only that part: `brief <card> --replace "<old>" --with "<new>"`. `claim` and `brief <card>`
  show the briefs of the board, the parents and the card: read them before you work. On an older board, write briefs
  only when the person asks, from the card's text, notes and history.
- **A screen is proved, not reported.** Give a card with a screen what it must match: `set <card> --ref anyfeedback:<canvas>/<artboard>@<url>`
  (the approved screen and the real page). To deliver, compare the two in the tool you choose, then record it:
  `verify <card> --proof <image or report> [--with <tool>]`, or `--failed` when they differ. AnyBoard runs nothing: the
  comparison is yours, on your machine. Final and Done refuse a card without a passing record since its last change. The person reviews the proof.
- **Check the delivery against the briefs too.** Where it differs, fix it, or declare each point:
  `diverge <card> "<item>: <why>"` (`--item <n>` when it leaves checklist item n open). That asks the person, and the
  card stays out of Final and Done until they answer.
  A divergence is a cost, not a way out: deliver what the brief says.

## A full session

```bash
export DEVBOARD_AGENT=codex-tests
devboard hint                       # Board checkout: 7 cards (3 in progress, 1 blocked) · 1 messages for the agent · 1 claimed by agents
devboard inbox                      # 3#1 human: can you check the hold rate on staging?
devboard who                        #    3 claude-main until 18:30 — tuning the threshold
devboard reply 3 1 "hold rate on staging: 4.2% over 2,180 orders (report attached to card 3)"
devboard attach 3 hold-rate.csv
devboard summary
devboard claim 6 --note "load test at 2x Black Friday"
devboard check 6 1
devboard note 6 "baseline: p95 410 ms at 300 rps"
devboard set 6 --next "rerun with the new cache" --situation "baseline done"
devboard release 6 --note "baseline in the card; next: cache on, same script (scripts/load.js)"
```

## AnyBoard Cloud: the person's account

When the person wants their boards with a team, on the web (`https://anyboard.ocerne.org/user/boards`) or on
another machine, connect this agent to their account:

```bash
claude mcp add --transport http anyboard https://anyboard.ocerne.org/mcp
```

Their browser opens; they sign in with the code sent to their e-mail and authorize. No key. The `anyboard` MCP tools
then read and write the boards of their space as them (see Over MCP below). They sign up at `https://anyboard.ocerne.org/cloud/`.

To send a local board there, the person signs in once with `devboard login` (or **Conectar ao Cloud** under the gear
of the page), then `devboard sync --board <id>` sends it; from then on it syncs on its own. An agent key they create
under Minha conta › Criar chave, set by them in `DEVBOARD_CLOUD_KEY`, works in place of the login. Never ask for the
e-mail code, a token or a key in the chat.

## Over MCP

The MCP tools that read take one call each and never write: `boards`, `summary`, `where`, `list`, `show`,
`search`, `inbox`, `requests`, `today`, `brief`, `columns`, `tags`, `bookmarks`, `column_templates`. Every write goes through `run`,
one call with steps in order, each `{tool, arguments}`: `update` (the ops of `apply`), `claim`, `release`, `ask`, `reply`,
`diverge`, `brief` with `set`, `bookmarks` with `add`, `column`, `advance`, `tag`, `archive`, `restore`, `import`,
`column_template`, `verify`, or a read. `create_board` stays a tool of its own. A round is two calls:

```json
{"name": "summary", "arguments": {"board": "checkout"}}
{"name": "run", "arguments": {"board": "checkout", "steps": [
  {"tool": "claim", "arguments": {"card": "3"}},
  {"tool": "update", "arguments": {"ops": [{"op": "note", "card": "3", "text": "score API wired"}]}},
  {"tool": "update", "arguments": {"ops": [{"op": "set", "card": "3", "changes": {"status": "done"}}]}}]}}
```

`board` of the run is the board of every step. A step argument `{"$ref": n, "path": "/json/pointer"}` takes what
step n (from 0) returned: reads answer in JSON inside `run` (`summary` `{board, cards}`, `list` the same
with its column or card, `show` the card, `search` `[{board, card}]`, with `found` when `deep`), so `{"$ref": 0, "path": "/cards/0/id"}` is the first card of a `summary` in
step 0. `run` stops at the first step that fails and says which; the steps before it stay done.

## Reference

| Command | Use |
|---|---|
| `init <id> --title T --repo <folder>` | new board (`--template stages`) |
| `add <card> --title T [--priority N --tag T --estimate T --due D --next T --for WHO --md-file F --start --sem-checklist WHY]` | new card (`--start` needs a checklist in the text, or `--sem-checklist`) |
| `add <card> --title T --kind divider` · `--kind link --url URL` | a divider (a title that splits the column) or a link card (opens `http(s)://…` or `#/b/<board>[/c/<card>]`); neither counts in the column or the progress |
| `set <card> --item T [--item T ...]` | add checklist items (what delivery means and how to check each) |
| `set <card> [--progress N --start --block T/--unblock --wait T/--unwait --for WHO/--unassign --next T --situation T --estimate T --spent T --status S --color #RRGGBB] [--note T]` | change fields (color: stripe on the board card) |
| `note` · `check <card> <n> [--undo]` · `move <card> <column> [--rank N]` | milestone · tick item n · pin the column (and place) |
| `add`/`set <card> --parent <card>` · `--no-parent` · `search parent:<card>` | subtask (any depth): the parent shows its subtask tree and its progress is the mean of its checklist items and subtasks (a done subtask counts 100; a subtask's own progress climbs from its subtasks) |
| `timeline` | cards with a due date as bars from when each started (or was created) to the due date; the page reads `GET /api/b/<board>/timeline` |
| `where` | your board and card, what is around it and the commands to go on; without a card, what is free |
| `list <column or card> [--page N --column/--card]` | the cards of a column or the subcards of a card (`--column`/`--card` when the name is both) |
| `search --deep <words> [--page N]` | also looks in messages and replies, events and attachment names; each card says where it was found (title, content, message, event, file) |
| `archive --card <card>` · `archive --column <key>` · `restore --card <card>` / `--column <key>` · `search is:archived` | archive a card, or a column with its cards: they leave the board, summary and searches and keep their history · bring them back · find them |
| `columns` · `column <key> [--title T --status S/--free --default --after C/--first --next C --when T --color #RRGGBB --later/--no-later --remove]` · `advance <card>` | the board's columns · create or change one · move a card to the next column (`show` gives where and on what condition, under `advance`) |
| `tags` · `tag <tag> --color #RRGGBB` | the board's tags with their colors · set a tag's color (empty: the automatic one, from its name); give cards tags with `set --tag/--untag` |
| `templates` · `template <name> [--from B --title T]` · `template <name> --save <column> [--content]` | the column templates of every board · add a column with its cards from one at the end of the board (existing cards stay put) · save a column as one (`--content`: with each card's text and attachments) |
| `claim <card> [--item N --as NAME --ttl 2h --note T --force --sem-checklist WHY]` · `release <card> [--note T]` · `who` | agent claims (refused on a card without checklist unless `--sem-checklist`) |
| `diverge <card> "<item>: <why>" [--item N]` | declare a gap with the brief; with `--item`, Final and Done accept item N open once the person answers |
| `inbox` · `reply <card> <n> "text"` | messages from people · answer and close one |
| `ask <card> "text"` · `requests [--all]` | ask the person (card becomes `--for user` until they answer) · what waits for them |
| `finish [<card>] --did 2,3 --next T [--note T]` · `next [--claim]` | tick, save the next step, release and see the next card · the next card ready, and take it |
| `time add <card> 1h30 [--day D --note T]` · `time import <file.jsonl>` | add typed time · import time other programs recorded, one `{board, card, day, seconds, how: measured\|typed, source, id, note?}` per line |
| `watch [--once]` | one line per new comment on the cards you hold · wait for the next one and stop |
| `open [<card>\|hoje]` | open the app on that card or on Today |
| `today [--json]` | how things are going on every board: waiting for the person, in progress, behind, finished today; a column with `--later` (ideas and future) stays out |
| `attach <card> <file> [--link]` · `files <card>` · `detach <card> <name>` | attachments |
| `summary` · `show <card>` · `history` · `pending` · `boards [--all]` | read (`--json` for scripts) |
| `apply <ops.json> [--dry-run]` · `validate` · `audit` | batch · health · history vs files |
| `link-card <board/card>...` · `unlink-card <board/card>...` | show cards of other boards on this one (writes go to the source board) · stop showing |
| `bookmarks` · `bookmarks --add <url> [--name T --icon drive/figma/globe/chat/doc/link --pin]` | the board's links (a folder, a design file, a chat group; favorites show on top of the board) · add one (http/https only) |
| `archive` · `unarchive` · `link-rollout <STATUS.json>` | board housekeeping · rollout ledgers |
| `serve [--port 8765]` · `hint` · `setup-agent <agent>` | the page · session-start line · instructions for other agents |
| `sync [--cloud URL --key K] [--every N]` · `sync --status` | meet the board's copy on AnyBoard Cloud (offline work waits; the newer write wins a field both changed, logged as a `conflict` event) · events still waiting to go out |

Exit codes: 0 ok · 1 findings (`validate`/`audit`) · 2 usage error · 3 conflict (stale write or a card
claimed by someone else).

Batch file for `apply`:

```json
{"board": "checkout", "ops": [
  {"op": "add", "card": "3", "title": "Fraud checks", "fields": {"priority": 1, "next": "wire the score API"}},
  {"op": "set", "card": "3", "items": ["score API wired (cargo test --test score)", "hold queue in staging"], "changes": {"started": true}, "note": "phase 1 merged"},
  {"op": "check", "card": "3", "item": 2},
  {"op": "note", "card": "3", "text": "threshold agreed with the risk team"},
  {"op": "ask", "card": "4", "text": "OK to spend up to US$ 4 on the acceptance run?"}
]}
```

An op that starts a card (`started: true`, in `add` or `set`) needs a checklist: `items` in `set`, `md` with
`- [ ]` items in `add`, or `"no_checklist": "<why>"`, which goes in the card's history.

Columns: every board has todo, blocked, doing, final and done. `column` adds others: a column stands for one of
those statuses (`--status`) or for none (`--free`). The default column of a status (`--default`) gets the cards of
that status on their own, like a rename; any other column only gets cards moved there (`move <card> <column>`).
`col:<status>` in search and `--column <status>` in summary match every column that stands for it. `--next` and
`--when` set the flow: `advance` takes a card to the next column, and the condition is yours to check first.

Data: `$DEVBOARD_HOME` (default `~/.devboard`) — `devboard.db` (boards, cards, history), `<board>/cards/<id>.md`,
`files/<id>/`, `rollouts/*/STATUS.json`. A data folder written by devboard 0.x is imported on first use (old files kept in
`_legacy-0.x/`); `devboard export --format files` writes the 0.7 layout back. The page: `devboard serve` →
`http://127.0.0.1:8765/` (people drag cards, tick the checklist, attach files, leave messages, see who
holds what). UI language: `DEVBOARD_LANG` (translations in `web/i18n/`).

On WSL the launcher runs the Windows devboard: the data is the Windows one (`%USERPROFILE%\.devboard`, the same
the desktop app and the Cloud sign-in use) and POSIX paths you pass
(`--repo .`, `attach /home/...`) are translated. To move boards kept on WSL, the person stops `devboard serve` and the
app and copies `devboard.db` and the board folders from the old data folder to `<Windows home>/.devboard`; never do it
for them. `DEVBOARD_WSL=native`, `DEVBOARD_BINARY` or a `DEVBOARD_HOME` on the Linux side keep the Linux devboard and
its data (the last one with a one-time notice that the data was not moved); a `DEVBOARD_HOME` under `/mnt/<drive>/` goes
to the Windows devboard.

## Starting from an existing progress file

Read the file once, write one `apply` file with an `add` per stage (title, next action,
blocked/waiting, estimate, due) and run it. From then on, update the board and stop editing the file.

## Importing a board from another tool (Unidade, Trello)

One `import` (CLI `devboard import <file> --board B`, MCP: the `import` step of `run`, with `data`) writes columns and
cards into an existing board; it checks everything first and writes nothing when one entry is wrong.

```json
{"columns": [{"title": "Em revisão", "status": "doing", "color": "#7b61ff"}],
 "cards": [{"title": "Roteiro do vídeo", "content": "markdown body", "due": "2026-12-20",
            "tags": ["vídeo"], "column": "em-revisao",
            "comments": [{"by": "Ana", "ts": "2026-12-01", "text": "Luz do forno às 5h?"}],
            "subcards": [{"title": "Agendar gravação", "subcards": []}]}]}
```

- A column's key is its `key`, else its title in lowercase with `-` (`Em revisão` → `em-revisao`);
  `status` is todo, blocked, doing, final or done (null or absent on a new column: free).
- A card's `column` is a base status or a column key; cards get the next free numeric ids, subcards
  nest to any depth, comments become notes on the card (`Ana (2026-12-01): …`).
- Unidade: read the project with its MCP connector (projects, then each demand with its checklist,
  comments and due date); its lists become columns, demands become cards, sub-demands subcards.
- Trello: read the board through its MCP or `GET https://api.trello.com/1/boards/<id>?lists=open&cards=open&actions=commentCard`
  (or the board's JSON export); lists become columns, cards keep `name` → title, `desc` → content,
  `due` (first 10 characters) → due, label names → tags, checklists as `- [ ]` lines in content,
  `commentCard` actions → comments.
- Show the person the counts the tool returns and open the board.
