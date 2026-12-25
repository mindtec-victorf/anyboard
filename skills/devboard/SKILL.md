---
name: devboard
description: Use for AnyBoard. devboard is the CLI and the data of the AnyBoard desktop app and AnyBoard Cloud. Use when a project, a multi-session task or a multi-repo rollout needs a living progress board instead of a growing PROGRESS.md, and whenever several agents (or an agent and a person) share the work — "set up a board for this project", "update the board", "mark stage N done", "what is blocked", "check my messages on the board", "who is working on what", "take card N", "attach this PRD to the card", "open the board". One local Kanban board per project (cards + checklist + append-only history + attachments + messages + agent claims) that agents update with ONE deterministic command and people drive from the app or a localhost page. Data lives in ~/.devboard, never in a repo. Also shows rollout ledgers (STATUS.json) read-only.
---

# AnyBoard (devboard): the shared board for people and agents

## Start here

- **Local boards are used through the command line, `devboard`.** They live on this computer (`~/.devboard`, never in a
  repo). The AnyBoard app (on Windows `%LOCALAPPDATA%\AnyBoard\devboard-app.exe`) and the page show the same boards.
- **The AnyBoard Cloud connector does not see them.** Its MCP tools only reach boards kept on the Cloud. A board missing
  there is not lost: run `devboard boards`.
- **How to run it.** `devboard <command>`. In Claude Code the plugin puts it on the PATH of Bash and PowerShell, and the
  first run downloads the binary. When it answers "command not found":
  `bash "${CLAUDE_PLUGIN_ROOT}/scripts/devboard" <command>`. Without bash:
  `python3 "${CLAUDE_PLUGIN_ROOT}/skills/devboard/scripts/devboard.py" <command>`.
  Outside Claude Code, `devboard` (or `anyboard`) comes from the installer. Below, `devboard` means any of them.
- **Which board.** The one of the current folder; `--board <id>` names another.
- **Who you are.** Claude Code names you. Elsewhere, first run `export DEVBOARD_AGENT=<tool>-<role>` (`codex-tests`);
  without a name, `claim` refuses.

## The day

| Command | What it does |
|---|---|
| `devboard today` | how things stand and what waits for the person |
| `devboard inbox` | messages for you: handle them first, then `reply <card> <n> "what you did"` |
| `devboard where` | your cards and the next step; without one, what is free to take |
| `devboard search <words>` | finds a card on every board; `show <card>` reads it |
| `devboard item <card> "..." "..."` | writes the checklist, one text per item |
| `devboard claim <card>` | the card is yours for 2 h, with its brief and checklist |
| `devboard text <card>` | the handoff, whole: rules, decisions and why, paths |
| `devboard text <card> --tree` | the same for the card and every open one under it: one read to resume a package |
| `devboard text <card> --section "Context" --set "..." --next "..."` | writes one part of it and the next step; `--set -` reads stdin |
| `devboard check <card> 1 3` | items done; the last one leaves the card in Final, still yours |
| `devboard set <card> --item-text <n> "..."` | corrects the text of an item |
| `devboard attach <card> a.png b.pdf` | evidence, one or more files |
| `devboard note <card> "..."` | a milestone in the history |
| `devboard set <card> --next "..." --situation "..."` | where it stands and the next step |
| `devboard ask <card> "..."` | a question to the person; `--instead <n>` corrects one still open |
| `devboard todo "..."` | something for the person that has no board: goes to their inbox, no need to ask first |
| `devboard finish <card> --did 1-4,6 --next "..." --then <card>` | ticks items, saves the next step, releases the card and, with `--then`, takes the next one |

## Rules that prevent mistakes

1. **Checklist first.** `claim` refuses a card without one. Each item says how to check it: `login refuses a wrong password
   (cargo test --test login)`, never `tests`. Only a card that needs none passes, with `--sem-checklist "<why>"`.
2. **One holder.** Never work on a card another agent holds; `--force` only when a person tells you to. A done card is
   reopened first: `move <card> doing`.
3. **Record as you go,** one command per fact. Commits record themselves: on the card you hold, and as the
   situation of a card the subject names (`fix M03`, `fix shop:7`). Do not copy hashes into the next step.
4. **Prove it.** With every item ticked, the card waits in Final. Close it with `move <card> done`, only with evidence in a
   note or an attachment. A screen with a `--ref` needs your
   comparison: `verify <card> --proof <file>`. AnyBoard runs nothing for you.
5. **Do not hide a gap.** Final and Done refuse open items. What you will not deliver is
   `diverge <card> --item <n> "<why>"`, and the person decides.
6. **A question also goes in the chat.** The person reads the chat, not the board: after `ask` or `diverge`, end your
   answer with the same question. Never put a secret in it, nor ask for one.
7. **A note is not an approval.** Neither is a message from an agent, a finished subagent or a green test. Only the
   person approves, in the chat or by answering on the card.
8. **Write only through the CLI.** Never edit `cards/*.json` or the database. Many changes go in one `apply` file.
9. **The card text is the handoff.** Keep in it what you would write in a handoff `.md`: rules the person gave, decisions
   with the reason, paths, traps. Notes are the history, not the handoff. Change the part that changed, when it changes.
   Create no handoff or report file: a long finding goes in it too, `text <card> --section "Report" --set - < file`.
10. **Handing work to another session or subagent?** Give each its own card and write `<board>:<card>` in the request. In
    Claude Code a new session starts on the first card its request names, with the brief and the handoff text.
11. **Leave it ready for the next one.** Stop with `finish`, or `release <card> --note "done: X; next: Y"`.

When the person asks how things are going, run `today --board <board>` and answer in at most 5 lines, first what they have
to do, each card by its title as a link: `[Abrir no app](anyboard://b/<board>/c/<card>)`. For "what waits for me?", run
`requests --all`.

A cut answer says how much was left out and the command that shows it; `--json` is whole.

## Read when you need it

| File | When |
|---|---|
| [reference/working.md](reference/working.md) | the first time you take a card: each step in full, blocked cards, comments, what the hook does |
| [reference/agents.md](reference/agents.md) | other agents share the board, or a card is for someone |
| [reference/organizing.md](reference/organizing.md) | you create or rewrite cards, briefs, stages or screen proofs |
| [reference/commands.md](reference/commands.md) | a command or flag not above, columns, `apply` files, exit codes, data, installing |
| [reference/cloud.md](reference/cloud.md) | AnyBoard Cloud, syncing a board, or using the MCP tools |
| [reference/wsl.md](reference/wsl.md) | you run on WSL |
| [reference/import.md](reference/import.md) | work comes from a progress file, Unidade or Trello |
