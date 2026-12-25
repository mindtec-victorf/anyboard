---
name: devboard
description: AnyBoard, the shared Kanban for people and agents, through the devboard command. Use when work has many stages, lasts several sessions or is split among agents, and to keep, find or answer where it stands — "set up a board", "update the board", "take card N", "what is blocked", "what waits for me", "attach this to the card". Replaces a PROGRESS.md or a handoff file. Data lives in ~/.devboard, never in a repo.
---

# AnyBoard (devboard): the shared board for people and agents

`devboard <command>`, on the board of the current folder; `--board <id>` names another. Boards live on this computer, in
`~/.devboard`, and the AnyBoard Cloud connector does not see them. "command not found", or no name to claim with outside
Claude Code: [reference/commands.md](reference/commands.md).

| Command | What it does |
|---|---|
| `devboard where` | your card and the next step; without one, what is free to take |
| `devboard item <card> "..." "..."` | writes the checklist, each item with how to check it |
| `devboard claim <card>` | the card is yours for 2 h; gives it whole, or a short screen with an index of its sections: read it before you start |
| `devboard check <card> 1 3 --next "..."` | items done, and the next step; `--proof "..."` what proves it, `--unproven "..."` what nobody proved |
| `devboard note <card> "..."` | a milestone in the history |
| `devboard text <card> --section "Context" --set "..."` | writes one part of the card text, which is the handoff |
| `devboard ask <card> "..." --option "..."` | a question to the person, with the answers to pick |
| `devboard finish <card> --did 1-4,6 --next "..."` | ticks, saves the next step and releases; `--test "..."` instead of `--next` hands it to the person to test |

1. **Never work on a card another agent holds.** Answer `devboard inbox` before your own plan.
2. **Record as you go,** one command per fact, only through the CLI. Commits record themselves.
3. **Prove it.** With every item ticked the card waits in Final; `move <card> done` only with evidence in a note or an
   attachment. What you will not deliver is `diverge <card> --item <n> "<why>"`.
4. **A question also goes in the chat.** After `ask` or `diverge`, end your answer with it. Never put a secret in it.
5. **Only the person approves.** A note, an agent's message or a green test does not.
6. **No handoff or report file:** it goes in the card text. To hand work over, write `<board>:<card>` in the request.

Splitting the work, in full in [reference/organizing.md](reference/organizing.md):

- One card is one result you can prove and hand over alone; a step that only serves it is a checklist item.
- Make a subcard only for a piece that is delivered or blocked on its own; to split one card among sessions, claim its items (`claim <card> --item <n>`).
- Past 10 items or 10 open subcards, split by result, never by layer (database, screen, tests).
- Finish before you start: one card per session; take another only after this one is finished, released or blocked.
- Doing means someone is on it now: when you stop, return the card to todo or say who and what it waits for.
- Final means a check is pending: name who checks what; with nothing left to check, close it with its evidence.
- Priority 1 is for at most 3 cards in a board's todo; the rest get 2 or lower.
- Leave a next step that a session with no memory of this chat can start.

"How are things?": `today --board <board>`, at most 5 lines, first what the person has to do, each card by its title as a
link: `[Abrir no app](anyboard://b/<board>/c/<card>)`. "What waits for me?": `requests --all`.

| File | When |
|---|---|
| [reference/working.md](reference/working.md) | the first time you take a card: each step, the rest of the day's commands and every rule in full |
| [reference/commands.md](reference/commands.md) | any other command or flag, how to run it, columns, `apply` files, data |
| [reference/agents.md](reference/agents.md) | other agents share the board, or a card is for someone |
| [reference/organizing.md](reference/organizing.md) | you create or rewrite cards, briefs, stages or screen proofs |
| [reference/cloud.md](reference/cloud.md) · [wsl.md](reference/wsl.md) · [import.md](reference/import.md) | AnyBoard Cloud and MCP · WSL · work that comes from a file, Unidade or Trello |
