# Every command, batch files, columns and data

To install: in Claude Code, `/plugin marketplace add mindtec-victorf/anyboard`, then `/plugin install devboard@devboard`;
for Codex, Gemini, Cursor or Copilot,
`curl -fsSL https://raw.githubusercontent.com/mindtec-victorf/anyboard/main/install.sh | sh`
(the newest published version; `DEVBOARD_VERSION=<x.y.z>` before `sh` picks one).

## How to run it

- **Local boards are used through the command line, `devboard`.** They live on this computer (`~/.devboard`, never in a
  repo). The AnyBoard app (on Windows `%LOCALAPPDATA%\AnyBoard\devboard-app.exe`) and the page show the same boards.
- **Agents never use AnyBoard Cloud directly.** The person connects the app once and it syncs (see [cloud.md](cloud.md)).
  A board missing there is not lost: run `devboard boards`.
- **How to run it.** `devboard <command>`. In Claude Code the plugin puts it on the PATH of Bash and PowerShell, and the
  first run downloads the binary. When it answers "command not found":
  `bash "${CLAUDE_PLUGIN_ROOT}/scripts/devboard" <command>`. Without bash:
  `python3 "${CLAUDE_PLUGIN_ROOT}/skills/devboard/scripts/devboard.py" <command>`.
  Outside Claude Code, `devboard` (or `anyboard`) comes from the installer. Below, `devboard` means any of them.
- **Which board.** The one of the current folder; `--board <id>` names another, and so does `<board>:<card>` in place of a card.
- **Who you are.** Claude Code names you. Elsewhere, first run `export DEVBOARD_AGENT=<tool>-<role>` (`codex-tests`);
  without a name, `claim` refuses.

## Reference

| Command | Use |
|---|---|
| `init <id> --title T --repo <folder>` | new board (`--template stages`) |
| `add <card> --title T [--priority N --tag T --estimate T --due D --next T --for WHO --md-file F --start --sem-checklist WHY]` | new card (`--start` needs a checklist in the text, or `--sem-checklist`) |
| `add <card> --title T --kind divider` · `--kind link --url URL` | a divider (a title that splits the column) or a link card (opens `http(s)://…` or `#/b/<board>[/c/<card>]`); neither counts in the column or the progress |
| `text <card> [--section H] [--add T\|- [--after X / --before X] / --find W / --set T\|- / --replace OLD --with NEW] [--next T] [--summary [T]]` · `text <card> --section H --move-to <card>` (takes an old section out of a large card, to an archived one, and leaves the link) · `text <card> --tree` | the card text, its handoff: print it whole or one section, and with `--next` save the next step in the same write; `--summary` writes the up to 600 characters read first · the card and every open one under it in one read, briefs and numbered items included · add lines at the end or by the line that has X (`--add`, as you work), find the lines with W, write all of it, one section (created when missing) or a sentence; it never erases the checklist |
| `item <card> T...` or `set <card> --item T [--item T ...]` · `set <card> --item-text N T` · `item <card> --remove N...` | add checklist items (what delivery means and how to check each) · correct one · take some out (`2 5-7`), the rest numbered again; the history keeps the old text |
| `set <card> [--progress N --start --block T/--unblock --wait T/--unwait --for WHO/--unassign --next T --situation T --estimate T --spent T --status S --color #RRGGBB] [--note T]` | change fields (color: stripe on the board card) |
| `note <card> T [--instead[=WORDS]]` · `check <card> [<n>...] [--undo] [--note T] [--next T] [--proof T] [--unproven T] [--proves N]` | milestone, or a correction of your last note, or of the one with WORDS · tick item n, by number or by a text only it has; what proves the step, what nobody proved, and which of those points the proof covers |
| `move <card>... <column> [--rank N]` · `move --under <card> <column>` | pin the column of one or more cards (and the place of one) · of every subcard of a card, except the archived ones |
| `move <card>... --to <board> [--dry-run]` | move cards to another board with their subcards, text, history and attachments; an id already used there changes · `--dry-run` only shows it · in `apply`: `{"op": "move_board", "card": "3", "to": "site"}` |
| `me <name>` · `me` | whose computer this is; the first sync with the Cloud sets it to the account: on a shared board, others see `<name>'s agent`, and only the owner can open its chat |
| `approve <card> --quote "<words>" --covers "..." [--not "..."]` · `approve <card> --quote "<words>" --withdraw` · `approvals [--open]` (`--open`: approved and not delivered yet) | record the person's yes, word for word as they typed it (else it is to confirm and opens nothing); on a board with an approval column it tells them on the card, and only its Approve button gives the yes · that they took it back · every yes of the board and whether it still holds |
| `column <key> --approval` · `--no-approval` | the cards of the column are candidates: an agent starts one only after who manages the board presses Approve on it; on a column of To do or Doing this holds for every card of the board · not any more |
| `ask <card> "text" --to <agent>` | you stopped and need another agent: it is told, even off the card, and `today` shows the wait until someone answers |
| `add`/`set <card> --parent <card>` · `--no-parent` · `search parent:<card>` | subtask (any depth): the parent shows its subtask tree and its progress is the mean of its checklist items and subtasks (a done subtask counts 100; a subtask's own progress climbs from its subtasks) |
| `timeline` | cards with a due date as bars from when each started (or was created) to the due date; the page reads `GET /api/b/<board>/timeline` |
| `where [--as NAME]` | your board and cards, those your session claimed with another name last (`--as`: the cards that name holds, in any session), what is around it and the commands to go on; without a card, what is free |
| `list <column or card> [--page N --column/--card]` | the cards of a column, or the subcards of a card counted by column and situation, each with its last note (`--column`/`--card` when the name is both) |
| `search --deep <words> [--page N]` | also looks in messages and replies, events and attachment names; each card says where it was found (title, content, message, event, file) |
| `archive --card <card>` · `archive --column <key>` · `restore --card <card>` / `--column <key>` · `search is:archived` | archive a card, or a column with its cards: they leave the board, summary and searches and keep their history · bring them back · find them |
| `columns` · `column <key> [--title T --status S/--free --default --after C/--first --next C --when T --color #RRGGBB --later/--no-later --remove]` · `advance <card>` | the board's columns · create or change one · move a card to the next column (`show` gives where and on what condition, under `advance`) |
| `tags` · `tag <tag> --color #RRGGBB` | the board's tags with their colors · set a tag's color (empty: the automatic one, from its name); give cards tags with `set --tag/--untag` |
| `templates` · `template <name> [--from B --title T]` · `template <name> --save <column> [--content]` | the column templates of every board · add a column with its cards from one at the end of the board (existing cards stay put) · save a column as one (`--content`: with each card's text and attachments) |
| `claim <card> [--item N --as NAME --ttl 2h --note T --sem-checklist WHY]` · `release <card> [--note T]` · `who` | says you are on it, beside whoever is there (refused on a card without checklist unless `--sem-checklist`) · leave it, under the name your session holds it with when you give none (exit 0 when you were not on it, the note is saved) |
| `diverge <card> "<item>: <why>" [--item N]` | declare a gap with the brief; with `--item`, Final and Done accept item N open once the person says yes; a no holds the card until a yes to it or to a new `diverge` on the same item |
| `time add <card> 1h30 [--day D --note T]` · `time import <file.jsonl>` | add typed time · import time other programs recorded, one `{board, card, day, seconds, how: measured\|typed, source, id, note?}` per line |
| `inbox` · `reply <card> <n> "text" [--ask "question"]` | messages from people · answer and close one; `--ask` when your answer asks them something, so it waits for them |
| `ask <card> "text" [--option T]... [--suggest N] [--meanwhile T] [--instead N]` · `requests [--all]` | ask the person (card becomes `--for user` until they answer; `--option` gives an answer to pick, `--suggest` the recommended one, `--meanwhile` what holds until then; `--instead` takes back your open question N) · what waits for them |
| `finish [<card>] --did 1-4,6 --next T [--proof T] [--unproven T] [--proves N] [--note T] [--then <card>]` or `--test T [--next T]` · `next [--claim]` | tick, save the next step, release, see the column with its reason and the next card under the same parent; `--test` hands it to the person to test, its open items waiting for their ok, and `--next` goes in the note · the next card ready, and take it |
| `watch [--once]` | one line per new comment on the cards you hold · wait for the next one and stop |
| `open [<card>\|hoje]` | open the app on that card or on Today |
| `today [--json]` | how things are going on every board: waiting for the person, in progress, behind, finished today; a column with `--later` (ideas and future) stays out |
| `activity [<person>] [--since 7d] [--board B] [--json]` | what each person and their agents did, board by board and card by card, on the boards you open: to audit, or to line up two people's work. The person is their Cloud account name; a name changed later with `devboard me` counts as another person |
| `attach <card> <file>... [--link]` · `files <card>` · `detach <card> <name>` | attachments; `remote` ones live on the platform of their address: `reference/cloud.md` says how to read them |
| `summary [--all]` · `show [<board>] <card>... [--full]` · `history` · `pending` · `boards [--all]` | read: the cards in progress, or every one · a card in about 1,500 characters, or whole (`--json` for scripts; `show <card> --mine`: only the items of this session). A write answers with what changed; with `--json`, with the card line |
| `apply <ops.json> [--dry-run]` · `validate` · `audit` | batch · health · history vs files |
| `link-card <board/card>...` · `unlink-card <board/card>...` | show cards of other boards on this one (writes go to the source board) · stop showing |
| `bookmarks` · `bookmarks --add <url> [--name T --icon drive/figma/globe/chat/doc/link --pin]` | the board's links (a folder, a design file, a chat group; favorites show on top of the board) · add one (http/https only) |
| `archive` · `unarchive` · `link-rollout <STATUS.json>` | board housekeeping · rollout ledgers |
| `serve [--port 8765]` · `hint` · `setup-agent <agent>` | the page · session-start line · instructions for other agents |
| `sync [--cloud URL] [--every N]` · `sync --status` | meet the board's copy on AnyBoard Cloud (offline work waits; the newer write wins a field both changed, logged as a `conflict` event) · events still waiting to go out; an archived board the Cloud does not have is skipped (`--include-archived` sends it) |

Exit codes: 0 ok · 1 findings (`validate`/`audit`) · 2 usage error · 3 conflict (stale write).

Batch file for `apply`:

```json
{"board": "checkout", "ops": [
  {"op": "add", "card": "3", "title": "Fraud checks", "fields": {"priority": 1, "next": "wire the score API"}},
  {"op": "set", "card": "3", "items": ["score API wired (cargo test --test score)", "hold queue in staging"], "changes": {"started": true}, "note": "phase 1 merged"},
  {"op": "check", "card": "3", "item": 2},
  {"op": "note", "card": "3", "text": "threshold agreed with the risk team"},
  {"op": "text", "card": "3", "section": "Decisions", "add": "- threshold 0.7, agreed with the risk team"},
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
