# Organizing the board and writing cards

## What a card is

A card is one complete package: a feature, a fix, or a bounded block of work that stands on its own.
Its subcards are the subblocks of that package, not loose errands.

- **The title carries the card, not the number.** Someone reads "Fraud checks" and knows the card; the
  number is only a handle. Write the title so it names the whole package.
- **A parent closes only when its package is whole** — every subcard delivered, and the feature, fix or
  block complete and plain enough that the dev or the owner gets it at a glance.
- **Write for whoever owns the outcome, not only the dev.** Say in plain words what the package does; a
  dev detail belongs inside as an example, never as the whole card.
- **The PR delivers a stable version.** A card's package ships as a PR that leaves the implementation
  working, never half-applied.

## Writing cards people can trust

- **Title:** the deliverable, not the activity ("Fraud checks", not "Work on fraud").
- **Next:** one imperative action someone could start now ("wire the score API into checkout").
- **Situation:** one line of state ("hold queue in staging, threshold not tuned").
- **Checklist:** items a reviewer can verify; the progress comes from them.
- **Blocked/waiting:** who and what, never "blocked".

## Organizing the board

- **One card per stage**, in the order it runs; **priority gives the order** (1 first).
- **A front with several stages:** one parent card, the stages as its subcards (`--parent`).
- **Cards hold the final state only.** Feedback or a changed plan rewrites the title, next and checklist; the
  reason goes in a `note`, never as a new card or a decisions file.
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
