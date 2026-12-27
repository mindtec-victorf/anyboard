# Operator: do your card

Your card has the decisions, the checklist and the next step. You need nothing else of the board, and you may look at
all of it.

1. **Start:** `devboard claim <board>:<card>`. Read what it prints: decisions and limits hold for you. Under the
   next step come the last things recorded after it; when they already did it, go to the next open item.
2. **Work, and record as you go:**

| When | Command |
|---|---|
| items done | `check <card> 1 3 --proof "<command and result, commit or file>"` |
| you decided something others must follow | `text <card> --section "Decisions" --add "<decision>, because <why>"` |
| one changed | `text <card> --replace "<old>" --with "<new>"` |
| something could not be proved | `check <card> 3 --unproven "<what>"` |
| it is stuck | `set <card> --wait "<who or what>"` |
| you stopped until another agent acts | `ask <card> "<what you need>" --to <agent>`: it is told; a note tells nobody |
| a decision is missing, or the card is wrong | `note <card> "Question: ..."`, and the same question in your answer to who gave you the card |
| an idea or a problem outside the card | `add <short-id> "<idea>" --situation "found on <card>: <where to pick it up>"`, then back to work |

3. **End:** `finish <card> --did 1-4 --proof "..." --next "<what is left>"`. Answer with the proof and one line of what is left.

The card text is also a file, whose path `claim` gives: read and edit it like any `.md`. Every command takes
`<board>:<card>` for `<card>`. Told that a file took out a line of someone? Run the command it gives, unless it was on purpose.

You may also see what comes next (`where <card>`), comment on another card (`note`), create a subcard
(`add <id> "..." --parent <card>`) and take the next one (`next --claim`).
