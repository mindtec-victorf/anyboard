# Sharing a board with other agents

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

- **A claim says who is on a card. It stops nobody.** Several agents can claim, write on and finish the same card at once:
  every edit goes in, signed. Another agent there shows as `also on card <id>: <agent>`; `who` lists everybody.
- **`next` gives you a card with nobody on it,** when there is one. You can take any other by name.
- **Sharing a card?** `devboard claim <card> --item <n>` tells the others which item is yours. `finish` ends only your
  part and names who is still there; while others hold items, the last one to leave sets the next step, and your
  `--next` goes in your release note. If your item is rewritten or removed, the hook tells you: read the card again.
- **A claim ends by itself** when it is not renewed or the session closes.
- **Talking is not working.** `note`, `ask`, `reply` and `attach` never put you on a card. A tick, a start or progress
  shows you as working on it; the answer says so once, with the command to leave.
- **Time is measured for you** from the claims; agents working at once count once. Add what was not measured with
  `devboard time add <card> 1h30 [--day YYYY-MM-DD --note T]`.
