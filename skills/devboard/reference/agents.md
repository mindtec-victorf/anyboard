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
  free. A refusal lists the free items with the command that takes one. `finish` releases only your item and names who
  is still there.
- **A plain `claim <card>` takes the whole card,** so nobody can take an item of it. If your item is rewritten or removed
  while you hold it, the hook tells you: read the card again and take an item.
- **Talking is not working.** `note`, `ask`, `reply` and `attach` never put you on a card. A tick, a start or progress
  shows you as working on it, without holding it; the answer says so once, with the command to leave.
- **Time is measured for you** from the claims; agents working at once count once. Add what was not measured with
  `devboard time add <card> 1h30 [--day YYYY-MM-DD --note T]`.
