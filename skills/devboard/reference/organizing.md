# Organizing the board and writing cards

## What a card is

A card is one result you can prove and hand over alone: a feature, a fix, or a bounded block of work.

- **The title carries the card, not the number.** Write it so it names the whole result.
- **Write for whoever owns the outcome.** Say in plain words what it does; a dev detail is an example inside.
- **A parent closes only when its package is whole,** and it ships working, never half-applied.

| Choice | Good | Bad |
|---|---|---|
| Card | "Password reset by e-mail" | "Auth adjustments, round 3" |
| Checklist item | "expired link is refused (cargo test reset)" | "tests" |
| Subcard | "Reset e-mail template" (delivered on its own) | "Create the migration" (only serves the parent) |
| Split | "Reset by e-mail" + "Reset by SMS" | "Reset: database" + "Reset: screen" |
| Join | one card for three one-line text fixes on a screen | three cards for them |
| Parent | one delivery, up to 10 open subcards | a feedback bucket that keeps receiving subcards |
| Priority | three cards at 1, ordered by drag | twenty cards at 1 |
| Blocked | `--wait "DBA: index on Orders"` | "blocked" |
| Done | items ticked, commit or screenshot attached | "works here" |
| Silent for 7 days | refresh the next step, return to todo, or archive with the reason | left in doing |

Past 10 checklist items or 10 open subcards, split by result. Several sessions on one card claim its items
(`claim <card> --item <n>`) and need no subcards.

## Columns

Five are enough. Add one only for a stage where cards really wait, write its entry and exit condition (`--when`), and
remove a column that stays empty.

| Column | Enters when | Leaves when |
|---|---|---|
| todo | the result is named and someone could start it | a session claims it, checklist written |
| blocked | it says who or what it waits for | that answer or card arrives |
| doing | a session is working on it now | items are done, or it goes back to todo or blocked |
| final | the work is done and a named check is pending | the check passes (done) or fails (doing) |
| done | every item is ticked and the evidence is on the card | only a reopen (`move <card> doing`) |

A long project has a roadmap: one board per module, and on it these columns before todo.

| Column | What is in it | How to make it |
|---|---|---|
| ideas | no date yet; out of `today` and `next` | `column ideas --status todo --first --later` |
| next | candidates for the next package, not a promise | `column next --status todo --after ideas --approval` |

With `--approval` on a column of To do or Doing, an agent works on a card (start, tick, `move` to started work, in any column or
board) only after the person's yes, which they give with the Approve button of the card, in the AnyBoard app or on the page of
AnyBoard Cloud. Notes, planning and parking it stay free, and so does work that was going on. `next` and `claim` say when a card needs the yes. The yes to a card covers its subcards and ends when its title, brief, link, references,
checklist items or attachments change, or a line of the approved text does. New lines, new attachments, ticks and the
summary do not end it. `approvals` lists each one, whether it still holds and what changed.

- **Whose yes counts:** in an approval column, only that of who manages the board. The yes of an editor shows with their
  name and opens nothing. A board only on this computer is of the person here.
- **On a board with an approval column,** `approve` records their words and tells them on the card; only the Approve button
  opens it, never an answer there or in the chat. To change what you asked, run `approve` again. Only the person turns the approval of a column off, in the column's menu of the app.
- **On a board without one,** `approve` checks the quote against what the person typed to an agent on this computer in the
  last 24 hours, after you asked. Quote word for word. Under 4 words (`ok`, `pode`), it must be their whole last message, and
  it counts for one card. Words not found there stay `to confirm`.
- **The limit:** this does not stop a program that writes to the database or signs in as the person.

`move` pins a card to its column; `set <card> --status auto` lets the column follow the items again.

To another board: `move <card>... --to <board> --dry-run`, then without `--dry-run`. Subcards, text, history and attachments go
along, and what named the card names the new one. Many cards to many boards: one `apply` file with `move_board` ops.
To show the same card on two boards, `link-card <board>/<card> --board <other>`.

## Writing cards people can trust

- **Title:** the deliverable, not the activity ("Fraud checks", not "Work on fraud").
- **Next:** one imperative action someone could start now ("wire the score API into checkout").
- **Situation:** one line of state ("hold queue in staging, threshold not tuned").
- **Checklist:** items a reviewer can verify; the progress comes from them.
- **Blocked/waiting:** who and what, never "blocked".

## Organizing the board

- **Priority gives the order** (1 first), with at most 3 cards at 1 in todo.
- **Cards hold the final state only.** Feedback or a changed plan rewrites the title, next and checklist; the
  reason goes in a `note`, never as a new card.
- **Done means delivered:** move a card to Done only with its evidence (commit, PR, attachment) in a note.
- **Every card has a brief** (`add --brief`, about 800 characters): what delivery means and the points that matter.
  When something changes, edit only that part: `brief <card> --replace "<old>" --with "<new>"`. `claim` and `brief <card>`
  show the briefs of the board, the parents and the card: read them before you work. On an older board, write briefs
  only when the person asks, from the card's text, notes and history.
- **A screen is proved, not reported.** Give a card with a screen what it must match: `set <card> --ref "<kind>:<approved screen>@<url>"`
  (the approved screen and the real page; the kind is any word that says where the screen is, such as `figma:<file>/<frame>@<url>`). To deliver, compare the two in the tool you choose, then record it:
  `verify <card> --proof <image or report> [--with <tool>]`, or `--failed` when they differ. AnyBoard runs nothing: the
  comparison is yours, on your machine. Final and Done refuse a card without a passing record since its last change. The person reviews the proof.
- **Check the delivery against the briefs too.** Where it differs, fix it, or declare each point:
  `diverge <card> "<item>: <why>"` (`--item <n>` when it leaves checklist item n open). That asks the person, and the
  card stays out of Final and Done until they answer.
  A divergence is a cost, not a way out: deliver what the brief says.
