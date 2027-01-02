<p align="center">
  <img src="docs/media/logo.svg" width="112" alt="AnyBoard logo">
</p>

<h1 align="center">AnyBoard</h1>

<p align="center"><strong>A local Kanban board that your AI agents keep up to date.</strong></p>
<p align="center">They track the work. You see it at a glance, drag cards and leave them messages.</p>

<p align="center">
  <a href="https://github.com/mindtec-victorf/anyboard/actions/workflows/tests.yml"><img src="https://github.com/mindtec-victorf/anyboard/actions/workflows/tests.yml/badge.svg" alt="tests"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-AGPL--3.0-blue.svg" alt="License: AGPL-3.0"></a>
  <img src="https://img.shields.io/badge/platform-Linux%20%7C%20Windows-lightgrey" alt="Linux, Windows">
  <img src="https://img.shields.io/badge/single%20binary-Rust-orange" alt="Single binary, written in Rust">
</p>

![AnyBoard: a board with glass columns over a landscape, cards with status pills and the agent working on one](docs/screenshots/board.png)

---

> **AnyBoard** (the `devboard` command) gives every project a board of cards with checklists, history, attachments and
> messages. Agents update it from the command line; you use it in the browser.

## Why

Long projects with AI agents lose track of themselves. Each new session starts by re-reading a
growing progress file or by you explaining, again, where things stand.

devboard replaces that with a board:

- **Agents resume in seconds.** One command prints one line per card instead of a page of notes.
- **You talk to them without being in the chat.** Leave a message on a card; the agent answers it at
  the start of its next session.
- **Several agents can share a project.** Each one claims the card it works on, so the others pick
  something else.

## Features

- 🤖 **Works with Claude Code, Codex, Gemini CLI, Cursor, GitHub Copilot** and any agent that reads `AGENTS.md`
- 🗂️ **Kanban in the browser.** Drag cards between columns and up or down inside one, tick checklists, switch to a sortable table, pick a background for each board
- ⌨️ **Keyboard first.** `Ctrl K` jumps to any board or card and runs actions; `j`/`k`/`h`/`l` move, `1`–`5` move a card, `?` lists the keys
- 🔎 **One query language** for the filter, `devboard search` and the API: `for:me is:blocked tag:x p:high col:doing claimed:<agent> board:<id> has:files re:<regex>` plus any words
- ⚡ **Live.** The page updates as agents write, without reloading
- 💬 **Messages both ways.** You leave messages for your agents; they ask you for decisions, credentials or tests with `devboard ask`
- 👤 **Who a card is for.** `--for user` or `--for agent[:<name>][@<repo>]`; everything that is for you lands on an automatic **For you** board, across all projects
- 🔔 **Notices.** A desktop notification when an agent hands you something; agents hear about new messages and answers on their next prompt
- 🙋 **Claims.** An agent marks the card it is working on, with its tool's icon (Claude, Gemini, Copilot, Cursor…); claims expire on their own
- 📎 **Attachments.** PRDs, screenshots, PDFs and videos, with previews
- 🧾 **Full history.** Every change records who made it and when; `devboard audit` checks nothing was edited by hand
- 🏠 **All your projects on one screen,** grouped by repository, with archiving
- 🔒 **Local and private.** One SQLite file plus plain card texts in `~/.devboard`, a page on `127.0.0.1`, no account; AnyBoard Cloud is optional. The only thing the page downloads is the background photo you pick, from Pexels or the address you give
- 🌍 **In your language:** English and Portuguese in full; the main words also in Spanish, French, German, Italian, Japanese and Simplified Chinese
- 🪶 **One binary.** Written in Rust, no runtime to install; data in one SQLite file

## Getting started

### 1. Install

**Claude Code** (recommended, includes the session-start reminder):

```
/plugin marketplace add mindtec-victorf/anyboard
/plugin install devboard@devboard
```

**Codex, Gemini CLI, Cursor, Copilot and others:**

```bash
# Linux
curl -fsSL https://raw.githubusercontent.com/mindtec-victorf/anyboard/main/install.sh | sh
```

```powershell
# Windows (PowerShell)
irm https://raw.githubusercontent.com/mindtec-victorf/anyboard/main/install.ps1 | iex
```

The installer puts a `devboard` command (and its short name, `anyboard`) on your `PATH` and sets up the agents it finds. It installs
the newest published version and checks the binary against the `SHA256SUMS` of that release; `DEVBOARD_VERSION=1.22.1` before
`sh` (or `$env:DEVBOARD_VERSION = "1.22.1"`) picks one. Releases ship binaries for Linux and Windows. In Claude Code on Windows, the hooks need Git Bash, which comes with Git for Windows.

On a Mac, the Linux line works when the release has a Mac binary. Otherwise it says so and installs nothing; build it, then run the line again:

```bash
cargo install --git https://github.com/mindtec-victorf/anyboard devboard
export DEVBOARD_BINARY="$HOME/.cargo/bin/devboard"   # put this line in your shell profile too
```

[Details per agent](#supported-agents). Claude Code users can run it too, to get the `devboard`
command in their own terminal.

### 2. Create a board

Ask your agent: *"Create a devboard for this project, one card per stage."*

Or do it yourself, from the project folder:

```bash
devboard init checkout --title "Checkout v2" --repo .
devboard add 1 --title "Payments API" --next "write the refund endpoint"
devboard add 2 --title "Fraud checks" --priority 1
devboard item 2 "a stolen card is refused (run the payment tests)"
```

### 3. Open it

Ask your agent to *"open the devboard"*, or run:

```bash
devboard serve
```

Then go to <http://127.0.0.1:8765>.

### Or use the desktop app

The release page has installers for Windows (`.msi`, `-setup.exe`) and Linux (`.AppImage`, `.deb`).
The app shows the same boards in its own window, reading the same data folder the CLI writes, so your agents keep
working as before. It lives in the tray: closing the window keeps it there, a click on the icon brings it back, and
its menu turns *Start with the system* on or off. Notices from agents still come from the CLI, as desktop notifications.

The installers are not signed yet: Windows SmartScreen asks you to confirm the first run (*More info → Run anyway*).

## Working with AI agents

The skill teaches every agent the same routine:

1. **Pick a name** for the session: `export DEVBOARD_AGENT=claude-main`. The first word picks the icon on the page
   (`claude`, `gemini`, `copilot`, `cursor`, `codex`; anything else gets a generic one).
2. **Read your messages first:** `devboard inbox`, then `devboard reply <card> <n> "what I did"`.
3. **Look at the board:** `devboard summary --all` and `devboard who`.
4. **Claim a free card:** `devboard claim <card> --note "what I'm about to do"`. The card needs a checklist first: what
   delivery means, one `devboard item <card> "..."` per thing to check.
5. **Record progress as it happens:** `devboard note`, `devboard check`, `devboard attach`, `devboard set --next`.
6. **Hand off when done:** `devboard release <card> --note "done / next / watch out"`.

In Claude Code, the plugin reminds the agent at the start of each session that a board exists and how
many messages are waiting. After that, each prompt brings only what is new since the agent last heard:
a message from you, a card assigned to it, your answer to its request.

### Handing work to the person

When only you can do something (decide, sign in to a panel, pay, test by hand), the agent asks on the card:

```console
$ devboard ask 4 "Which domain should the passkey use?"
4#1 asked the user; the card is assigned to user until they answer
```

The card is now **for you**: it shows on the **For you** board and your desktop shows a notice. You answer
on the card page; the card goes back to the agents, and the one that asked reads your answer on its next
prompt. Without a question, `devboard set 4 --for user --note "needs the Render card"` hands the card over.

Who a card is for:

| `--for` | Meaning |
|---|---|
| `user` | the person driving the board |
| `agent` | any agent working in the board's folders |
| `agent:<name>` | one agent, by its `DEVBOARD_AGENT` name |
| `agent@<repo>` · `agent:<name>@<repo>` | an agent working in that folder |

`--para` is an alias of `--for`; `--unassign` clears it.

### Several agents at once

```console
$ devboard who
   3 claude-main until 18:30 — tuning the fraud threshold  (Fraud checks)
   6 codex-tests until 17:55 — load test at 2x Black Friday  (Load testing)

$ DEVBOARD_AGENT=claude-review devboard claim 3
   3 doing    60% P1  Fraud checks | claimed: claude-main, claude-review
```

A claim lasts 2 hours unless the agent renews it, so an agent that crashes never blocks a card.
Claims say who is there; they don't lock anything. Several agents can work on one card, and every edit is kept and signed.

## Working in the browser

| Board | Card |
|---|---|
| ![Board](docs/screenshots/board.png) | ![Card](docs/screenshots/card.png) |

- **Drag** a card to change its column, or up and down to reorder it. Long columns scroll on their own.
- **Tick** checklist items; the progress bar follows.
- **Drop files** on a card to attach them, or paste a screenshot into an answer.
- **Leave a message** for the agent; you'll see its reply on the card.
- **See who** is working on a card, until when, and why, and **who it is for**; change it from the card.
- **Answer the agents' requests** right on the card. **Today**, first on the home screen, gathers what waits for you,
  from all your boards; its **For you** filter shows those cards as a list, a board, a table or a timeline.

The home screen lists every board you have, grouped by repository:

![Home screen](docs/screenshots/home.png)

## Supported agents

| Agent | Setup |
|---|---|
| Claude Code | The plugin ([install](#1-install)). Nothing else to do. |
| OpenAI Codex | The installer adds the skill to `~/.codex/skills` and instructions to `~/.codex/AGENTS.md`. |
| Gemini CLI | The installer adds instructions to `~/.gemini/GEMINI.md`. |
| GitHub Copilot | The installer adds the skill to `~/.copilot/skills`. In each project: `devboard setup-agent copilot`. |
| Cursor | In each project: `devboard setup-agent cursor`. |
| Anything else | In each project: `devboard setup-agent agents` writes `AGENTS.md`. `--print` shows the text to paste elsewhere. |

Running `setup-agent` again updates the instructions in place.

### MCP and HTTP API

Any app that takes MCP servers gets the board as tools that read (`summary`, `show`, `inbox`, ...) and one `run` that
writes, step by step (`claim`, `update`, `ask`, ...), in a single call:

```bash
claude mcp add anyboard -- devboard mcp                                    # stdio
claude mcp add --transport http anyboard http://127.0.0.1:8765/mcp         # while the page or the app runs
```

Scripts and services use the HTTP API: `GET /api/boards`, `GET /api/b/<board>`, `POST /api/ops` and a live
`GET /api/events` stream. Both are described in [docs/api.md](docs/api.md).

## Reference

<details>
<summary><strong>Commands</strong></summary>

| Command | What it does |
|---|---|
| `init <id> --title T --repo <folder>` | Create a board linked to a folder |
| `add <card> --title T` | Add a card (`--priority`, `--tag`, `--estimate`, `--due`, `--next`, `--for`) |
| `set <card> ...` | Change a card (`--progress`, `--block`, `--wait`, `--next`, `--spent`, `--status`, `--for`/`--unassign`, `--note`) |
| `note <card> "text"` | Record a milestone (`--instead` corrects your last one) |
| `check <card> <n>` | Tick checklist item *n* (`--undo` to untick); `--proof "text"` and `--unproven "text"` say what is proven and what is not |
| `item <card> "text"` | Add a checklist item (`--remove <n>` takes it out; the history keeps it) |
| `move <card>... <column>` | Move one or more cards, or every subcard of one with `--under <card>`: `todo`, `blocked`, `doing`, `final`, `done` (`--rank` sets its place; lower goes first) |
| `claim <card>` · `release <card>` · `who` | Claim a card, release it, list claims |
| `finish [<card>] --did 2,3 --next "text"` | End your work in one step: tick items, save the next step, release the card; shows the column with its reason, what is open and the next ready card under the same parent. `--test "text"` instead of `--next` hands it to the person to test |
| `claim <card> --item <n>` | Take one checklist item, so several agents share the card |
| `time add <card> 1h30` · `time import <file.jsonl>` | Add time you typed · import time other programs recorded |
| `next` | Show the next card ready to start (`--claim` takes it) |
| `watch` | Print each new comment on the cards you hold until your session ends (`--once` waits for one). In Claude Code the plugin does it for you: a comment wakes a session that stopped with the card |
| `inbox` · `reply <card> <n> "text"` | Read messages · answer one (`inbox --watch` keeps printing as messages arrive) |
| `ask <card> "text"` · `requests` | Ask the person for something (`--option` gives answers to pick, `--suggest` the recommended one, `--meanwhile` what holds until then) · list what waits for them (`--all`: every board) |
| `attach <card> <file>` · `files <card>` · `detach <card> <name>` | Attachments (`--link` keeps the file where it is) |
| `summary` · `show <card>` · `history` · `pending` | Read the board (`--json` for scripts; `summary --watch` reprints on every change) |
| `where` · `list <column or card>` | Your board and card with what is around it, or what is free to take · the cards of a column, or the subcards of a card with their count by column and situation, a page at a time |
| `search "<query>"` | Find cards across boards, the most likely first, with similar cards when nothing matches: `for:me is:blocked tag:x p:high col:doing claimed:<agent> board:<id> has:files re:<regex>` and free text |
| `boards` · `archive <id>` · `unarchive <id>` | Manage boards |
| `apply <file.json>` | Run many changes at once; nothing is written if one is invalid |
| `validate` · `audit` | Check the files · check the history matches them |
| `open [<card>\|hoje]` | Open today, a card or a board (`--board`) in the desktop app, or in the browser without it. Links like `anyboard://b/<board>/c/<card>` and `anyboard://hoje` open the app there |
| `serve` | Start the page (`--port`, default 8765) |
| `hint` · `setup-agent <agent>` | One-line status for this folder · instructions for an agent |

Every command has `--help`. Exit codes: `0` ok, `1` problems found, `2` usage error, `3` conflict.

</details>

<details>
<summary><strong>Configuration</strong></summary>

| Variable | Default | What it sets |
|---|---|---|
| `DEVBOARD_HOME` | `~/.devboard` | Where boards are stored. On WSL a Linux folder keeps the Linux devboard (see [WSL](#storage-upgrades-and-going-back)); a `/mnt/<drive>/...` folder is handed to the Windows devboard |
| `DEVBOARD_WSL` | — | `native` keeps the Linux devboard and its own data on WSL instead of the Windows one |
| `DEVBOARD_AGENT` | — | The agent's name, used for claims and to sign changes |
| `DEVBOARD_AGENT_CMD` | `claude` | The agent the card's robot button opens in a new terminal, in the board's repository folder, with the card as its request (`codex`, `claude --model opus`…) |
| `DEVBOARD_LANG` | `en` | Language of the page: `en`, `pt-BR`, `es`, `fr`, `de`, `it`, `ja`, `zh-CN`. With `pt`, the command line also gives its errors and the answers of common commands in Portuguese, except with `--json` and over MCP. Each file in `skills/devboard/web/i18n/` is a language; to add one, copy `en.json` and translate it |
| `DEVBOARD_TEMPLATE` | `stages` | Template used by `init` |
| `DEVBOARD_ROLLOUTS` | `~/.devboard/rollouts` | Folders scanned for rollout ledgers |
| `DEVBOARD_NOTIFY` | `1` | `0` turns off the desktop notice when an agent hands you something |
| `DEVBOARD_APP` | `%LOCALAPPDATA%\AnyBoard\devboard-app.exe` | Windows: the desktop app that shows the notice and opens the card when it is clicked |
| `DEVBOARD_NOTIFY_CMD` | — | A shell command to run instead of the desktop notice (phone push, chat webhook…); it gets `DEVBOARD_NOTIFY_TITLE` and `DEVBOARD_NOTIFY_BODY` |

In Claude Code you can set them in `settings.json`, under `"env"`.

</details>

<details>
<summary><strong>Where the data lives</strong></summary>

Everything is plain files under `~/.devboard`, never inside your repositories:

```
~/.devboard/devboard.db                boards, cards and their append-only history (SQLite)
~/.devboard/<board>/cards/<id>.md      long text: goal, context, checklist, decisions
~/.devboard/<board>/files/<id>/        attachments
```

Back it up by copying the folder, or keep a readable copy with `devboard export --format files --to <folder>`.

</details>

<details>
<summary><strong>Security</strong></summary>

devboard is a local tool for one person's machine.

- The page only listens on `127.0.0.1` and rejects requests for any other host name.
- On Windows and Linux, programs of other accounts of the same computer are refused (see [Security](SECURITY.md)).
- Writing through the page's server needs a key it makes at each start and gives to its own page. This stops other sites and programs that post blindly, not a program running as you: that one can read the key, or the database itself.
- Changes from the page need a header that other websites cannot send.
- Attachments open in a sandbox, so an attached HTML file can't act on the board.
- Attachment names are cleaned of paths and unsafe characters.

There are no user accounts. Don't run `devboard serve` on a shared server.

</details>

<details>
<summary><strong>Linked cards (delivery board)</strong></summary>

A board can show cards of other boards next to its own, for example a delivery board that follows work
done in several projects:

```bash
devboard link-card billing/12 api:7 --board delivery   # board/card or board:card
devboard unlink-card billing/12 --board delivery       # the source card stays
```

- Linked cards show as `<board>:<card>`, after the board's own cards, in the order you linked them.
- Nothing is copied: every write on a linked card (set, check, note, message, move) goes to the source board, and its history stays there. Moving a linked card never changes the source board's order.
- You can link only existing cards of another regular board, not the same board, `user` or a rollout. Linking twice does nothing.
- If the source card is deleted, the link shows in Blocked and `validate` reports it until you unlink it.

</details>

<details>
<summary><strong>Rollout ledgers</strong></summary>

If you apply one change across many repositories or tickets, a `STATUS.json` ledger shows up as a
read-only board, one card per unit and one column per phase:

```json
{"meta": {"project": "Upgrade logging", "phases": ["read", "apply", "done"]},
 "units": {"billing-api": {"phase": "apply", "status": "in_progress", "blockers": [], "result": {"tests": "41/41"}}}}
```

Put it in `~/.devboard/rollouts/<name>/STATUS.json`, or run `devboard link-rollout <path>`.

</details>

## Storage, upgrades and going back

- **Where:** `~/.devboard/devboard.db` (SQLite) holds boards, cards and history. Card texts stay in
  `<board>/cards/<card>.md`, so editing them with any editor still works, and attachments stay in
  `<board>/files/`. Set `DEVBOARD_HOME` to use another folder.
- **Upgrading from 0.x:** the first command imports the old files and moves them to `_legacy-0.x/`. Nothing
  is deleted. `devboard migrate --dry-run` shows what would be imported.
- **Updating 1.x:** boards stay where they are; only the program changes.
  - Claude Code: `/plugin marketplace update devboard`, then `/plugin update devboard@devboard` and a new session.
  - Installer: run the same install line again, then close and open the page.
  - Desktop app: download the newest installer from the [release page](https://github.com/mindtec-victorf/anyboard/releases) and run it over the old one.
  - The desktop app looks once a day for a new version and shows it in the menu of its tray icon. It sends nothing about
    you or your boards; `DEVBOARD_NO_UPDATE=1` turns it off.
  - Files of the releases after 1.22 carry a signed record of where they were built. To check one:
    `gh attestation verify <file> --repo mindtec-victorf/anyboard`.
- **Going back to 0.7:** `devboard export --format files` writes the 0.7 files back into the data folder and
  moves the database aside. `--to <folder>` writes a copy somewhere else instead, which also works as a backup.
- **Backup in git:** `devboard backup --to <folder>` writes every board as text into a git folder (created and
  initialised when needed) and commits; with a remote, it also pushes. While the page or the desktop app runs,
  it backs up again within a minute of any change. `devboard backup` runs it now, `--off` stops it.
- **WSL:** on WSL the launcher runs the Windows devboard (`devboard.exe` in `%USERPROFILE%\.devboard\bin`), so the
  CLI, the desktop app and the sign-in to the Cloud share one data folder, `%USERPROFILE%\.devboard`. Paths you pass
  from WSL (`--repo .`, `attach /home/...`) are translated to their Windows form. Without Windows interop the launcher
  says so in one line and keeps the Linux data. `DEVBOARD_WSL=native` keeps the Linux devboard on purpose, and so
  does `DEVBOARD_BINARY`. A `DEVBOARD_HOME` on the Linux side also keeps the Linux devboard and its data, with a
  one-time notice until you move them; a `DEVBOARD_HOME` under `/mnt/<drive>/` is passed to the Windows devboard.
  The launcher hands `DEVBOARD_LAUNCHER` across `WSLENV` untranslated (no `/p`), so the command the hook prints
  (`bash /home/.../scripts/devboard`) still runs inside WSL. In Claude Code it also hands over the session and the
  agent name (`claude-` and the first 8 characters of the session) when you set none. When WSL fails to start the
  Windows program (`accept4 failed`), the launcher tries up to 3 times, 2 seconds apart, except for hooks and for
  commands that keep running or ask you something.
  **Moving your WSL boards to Windows:** stop `devboard serve` and the app, then copy `devboard.db` and the board
  folders from the old data folder to the Windows one and unset `DEVBOARD_HOME`, for example
  `cp -r ~/.devboard/. "$(wslpath -u "$(cmd.exe /c 'echo %USERPROFILE%' | tr -d '\r')")/.devboard/"`.
- **Shared folders:** a data folder on a network share, a synced folder, or used from both Windows and WSL
  (`/mnt/c/...`) works: devboard detects it and switches to a slower, lock-protected mode. Force it with
  `DEVBOARD_SHARED=1` (or off with `0`).
- **Offline machines:** set `DEVBOARD_BINARY` to a downloaded devboard binary; the launcher then never
  goes online.

## Development

```bash
git clone https://github.com/mindtec-victorf/anyboard && cd anyboard
cargo test                                # unit, golden, migration, hook, launcher (Unix) and server tests
GOLDEN=<case> GOLDEN_BLESS=1 cargo test --test golden  # record a golden case from the current binary
cargo run --manifest-path app/Cargo.toml  # the desktop app (Tauri 2; on Linux it needs libwebkit2gtk-4.1-dev)
cargo test --manifest-path page/Cargo.toml  # unit tests of the page
cargo run --example build_page          # rebuild the page after changing page/src (needs the wasm32-unknown-unknown target and wasm-bindgen-cli 0.2.130)
npm ci && npx playwright install chromium  # once, for the browser tests
npx anye2e run --all                      # the page in Chromium (AnyE2E specs in e2e/specs)
node docs/make-screenshots.mjs            # rebuild docs/screenshots from the demo boards
```

The page is Rust too: `page/` compiles to WebAssembly in `skills/devboard/web/pkg/`, which is committed, so
`cargo build` needs no WebAssembly tools. CI checks that `pkg/source.sha` matches `page/`.

Tests run on Linux and Windows on every push.

## Credits

The idea and the design come from **Rogério Dornelas**, who built a development-only page that shows
a JSON file his AI agent keeps updated. devboard turns it into a plugin anyone can install.

The mascot is an original pixel character made for devboard. Agent icons come from
[Simple Icons](https://simpleicons.org) (CC0); the trademarks belong to their owners and only identify each tool. Font: Inter, © The Inter
Project Authors, SIL Open Font License 1.1.

## License

The code is licensed under the [AGPL-3.0](LICENSE): anyone may use, study, change and redistribute it. Versions up to 1.7.0 were released under MIT.

Anyone who offers the software as a network service, changed or not, must publish the source code of their changes under the AGPL.

A commercial license is available for companies that cannot use the AGPL or want other terms. To ask for one, open an issue in this repository titled "Commercial license". Opening a pull request means you accept the [CLA](CLA.md).
