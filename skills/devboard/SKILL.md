---
name: devboard
description: AnyBoard, the shared Kanban for people and agents, through the devboard command. Use when work has many stages, lasts several sessions or is split among agents, and to keep, find or answer where it stands — "set up a board", "update the board", "take card N", "what is blocked", "what waits for me". Replaces a PROGRESS.md or a handoff file.
---

# AnyBoard

`devboard <command>`, on the board of the current folder; `--board <id>` names another. Not found, or no name to claim
with: [reference/commands.md](reference/commands.md).

| Command | What it does |
|---|---|
| `where` | your card and its next step, or what is free to take |
| `claim <card>` | yours for 2 h; read what it prints before you start |
| `item <card> "..." "..."` | the checklist, each item with how to check it |
| `check <card> 1 3 --proof "..." --unproven "..." --next "..."` | records a step |
| `text <card> --section "Decisions" --add "..."` | your notes while you work: decisions, rules, values and why. One changed? Edit its line (`text <card> --replace "..." --with "..."`): the history keeps the old one |
| the file that `claim` names | the same card text, to read and edit like any `.md` |
| `ask <card> "..." --option "..."` | a question to the person; ask it in the chat too |
| `finish <card> --did 1-4 --next "..."` | releases it; `--test "..."` hands it to the person to test |

- One card is one result you can prove and hand over alone; a step that only serves it is an item. Split by result, not by layer.
- Never work on a card another agent holds. Finish, release or block yours before you take another.
- `move <card> done` only with evidence; what you will not deliver is `diverge <card> --item <n> "<why>"`.
- Only the person approves: not a note, another agent or a green test.
- No notes, report or handoff file: the card is that file. To hand work over, write `<board>:<card>`. Never put a secret on a card.

"How are things?": `today`, in at most 5 lines, first what the person has to do, cards as
`[title](anyboard://b/<board>/c/<card>)`. "What waits for me?": `requests --all`.

More: [every step and rule](reference/working.md) · [all commands](reference/commands.md) · [other agents](reference/agents.md) ·
[organizing cards](reference/organizing.md) · [Cloud](reference/cloud.md) · [WSL](reference/wsl.md) · [import](reference/import.md)
