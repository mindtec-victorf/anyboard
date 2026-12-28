---
name: organize
description: Tidies an AnyBoard board on request - compares each next step with what was recorded after it, sets apart what waits for the person, corrects what has proof and proposes the rest in one batch. Also builds a roadmap or the next package from what was put off. Use only when the person asks for it ("organize the board", "arrume o quadro", "monte o roadmap", "próximo pacote"), never as part of another task.
---

# Organize a board

Correct what the records prove. Propose everything else, and wait. Never delete nor archive a card without the person's yes.

1. **Name the board** and say how many cards you will read: `devboard summary --all --board <board>`. Done cards stay out.
2. **Read each open card:** `devboard show <card> <card> ... --board <board>`, about 10 at a time. Its next step comes with the last
   things recorded after it. When they do not settle it, `show <card> --events 0`.
   A mirrored card is `<board>:<card>` on this board: to change it is to change the board it comes from. Say so in the proposal,
   and correct there only what you would correct on that board.
3. **Judge the next step by content.** Age and number of records do not count.

| A later record | The next step is | What you do |
|---|---|---|
| none speaks of it | right | leave it |
| did it, whole | already done | correct it: the next open item, `set <card> --next "..."` |
| did part of it | done in part | correct it: only what is left |
| changed the plan | against the record | correct it to what the record says |
| you cannot quote | without proof | propose |
| the card has no next step | missing | propose one: the first open item, or what the last record left |

   A wait, a block and an open checklist item go by the same table: a later record that contradicts one corrects it.
   A record of another card or board is proof too: quote it with its `<board>:<card>`.
   A correction needs the record that proves it. Write it down with the change: `note <card> "next step corrected: <record, with its date>"`.
4. **Set apart what waits for the person.** It is not old. Waits for an answer: `requests --board <board>` must list it, else propose
   the question. Waits for a third party: `set <card> --wait "<who, and what>"`.
   A fact only the person knows (did it ship, does it still matter)? Ask it before the proposal, all such questions together.
5. **Propose the rest in one batch,** at most 10 lines, each with the card's title, the change and the proof: close, archive,
   join, split, change column or priority. Criteria: [writing cards](../devboard/reference/organizing.md).
   End with one question that a yes answers.
6. **After the yes,** do only what was approved, in one `devboard apply` file or command by command, and
   say how many cards changed. `archive --card <card>` keeps the history; `restore --card <card>` brings it back.

## Roadmap and packages

When the person asks to plan a module, a roadmap or the next package:

1. **One board per module,** with the columns of [writing cards](../devboard/reference/organizing.md). Cards on the wrong board:
   show the person `move <card>... --to <board> --dry-run`, and move after the yes.
2. **Start from what was put off:** `devboard search tag:deferred` covers every board. Say of each one if it goes in or stays out.
3. **Propose a short list,** in the person's words. It is a list of candidates: keep it in the column that needs approval.
4. **The person closes the list.** Record it on the package card: `approve <card> --quote "<their words>" --covers "<what>" --not "<what>"`.
   What stayed out keeps the tag. What went in loses it: `set <card> --untag deferred`.
5. **The plan changed after the yes?** `approvals` shows what no longer holds. Ask again before going on.

Tell the person: how many cards you read, corrected with proof, wait for them, and are in the proposal.
