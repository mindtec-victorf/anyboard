# Working on a card, step by step

## Who you are

Pick one stable name for the whole session, `<tool>-<role>`: `claude-main`, `codex-tests`,
`claude-review`. Export it once and every write and claim carries it:

```bash
export DEVBOARD_AGENT=claude-main
```

Without it, claims refuse to run and your writes are signed `agent`, which tells nobody anything. The first
word also picks the icon people see next to your claims (`claude`, `gemini`, `copilot`, `cursor`, `codex`).

In Claude Code the plugin's hook does this for you: each session gets `DEVBOARD_AGENT=claude-<session>` (unless
you exported a name) and `DEVBOARD_SESSION`. It speaks about the board you work on: the cards you hold, else the board
you last wrote to, else the board of the folder. When a session opens, resumes or is compacted with a card, it gets
the card back: brief, next, situation, what blocks it and the open checklist items. Then work on a card (`check`,
or `set` with `--start`, `--progress`, `--block` or `--wait`) shows you on it, beside whoever is there, and says so. A
note, an attachment, a new checklist item and planning (`set --next`, `--title`, `--priority`, `move`) do not. Each prompt renews your claims on the cards you
wrote on or claimed in the last 2 h; the others run out, moving a card to Done releases it, and closing
the session releases the rest. Claim explicitly anyway when you start a card without writing to it yet. Every event
you write from the session records it, so people can go back to it from the card: the page opens the session from
your avatar, a message, a question or a history line, and `show` prints `(back: <link>)`.

After about 30 minutes of work with nothing written on any board, the hook asks you, at the end of the turn, to leave the
state, the next step and a note on your card, or to find the card when you hold none. Work that belongs on no card needs
nothing. If you edited files without writing on a card, and one started card there has nobody on it, the hook names it once.

## The commands of the day

| Command | What it does |
|---|---|
| `devboard today` | how things stand and what waits for the person |
| `devboard inbox` | messages for you: handle them first, then `reply <card> <n> "what you did"` |
| `devboard where` | your cards and the next step; without one, what is free to take |
| `devboard where <card>` | what is around a card: parent, subcards, related, its column, every column |
| `devboard search <words>` | finds a card on every board; `show <card> <card>` reads them |
| `devboard item <card> "..." "..."` | writes the checklist, one text per item |
| `devboard claim <card>` | the card is yours for 2 h; gives its brief and the card, whole up to 1,500 characters, else a short screen with an index: read it before you start |
| `devboard text <card>` | the text again, whole; `--section "<name>"` reads one part |
| `devboard text <card> --summary "..."` | up to 600 characters, read first by whoever comes back: decided and why, where it stands, what to avoid |
| `devboard text <card> --tree` | the same for the card and every open one under it: one read to resume a package |
| `devboard text <card> --section "Decisions" --add "..."` | puts a line at the end of that part, as you work: decisions, rules, values. `--add -` reads stdin; without `--section`, the end of the text; `--after "<excerpt>"` or `--before "<excerpt>"`, by the line that has it |
| `devboard text <card> --find "..."` | only the lines that have these words, with number and section |
| `devboard text <card> --section "Context" --set "..." --next "..."` | writes one part and the next step; `--set -` reads stdin; `--replace "<old>" --with "<new>"` changes a piece, of one part with `--section` |
| `devboard check <card> 1 3 --note "..." --next "..."` | items done, what you decided on the way and why, and the next step; the last one gives the whole text to compare with, in Final, still yours |
| `devboard check <card> 2 --proof "..." --unproven "..."` | what proves the step (a text, a commit or a file, which is attached) and what nobody proved, which shows on the card until `check <card> --proves <n> --proof "..."`. `finish` takes the same |
| `devboard set <card> --item-text <n> "..."` · `item <card> --remove <n>` | corrects the text of an item · takes it out; the history keeps the old text |
| `devboard attach <card> a.png b.pdf` | evidence, one or more files |
| `devboard note <card> "..."` · `note <card> "..." --instead` | a milestone in the history · corrects your last note (`--instead="words"`: the one with those words) |
| `devboard set <card> --next "..." --situation "..."` | where it stands and the next step |
| `devboard ask <card> "..."` | a question to the person; `--option "..."` (repeatable) gives answers to pick, `--suggest <n>` the one you recommend, `--meanwhile "..."` what holds until then; `--instead <n>` corrects one still open. The answer reaches you on your next request, in any folder |
| `devboard todo "..."` | something for the person that has no board: goes to their inbox, no need to ask first |
| `devboard finish <card> --did 1-4,6 --next "..." --then <card>` | ticks items, saves the next step, releases the card, says the column it is in and why and, with `--then`, takes the next one |
| `devboard finish <card> --did 1-7 --test "..."` | hands the card to the person: Final, assigned to them, with what to test. The items still open wait for their ok |
| `devboard list <card>` · `move --under <card> done` | the subcards counted by column and situation, with the last note of each · moves them all at once |
| `devboard show <card> --mine` | only the items this session holds, added, corrected or ticked |

## Rules that prevent mistakes

1. **Checklist first.** `claim` refuses a card without one. Each item says how to check it: `login refuses a wrong password
   (cargo test --test login)`, never `tests`. Only a card that needs none passes, with `--sem-checklist "<why>"`.
2. **A claim stops nobody.** It tells the others you are there; two agents can work on one card. A done card is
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
   person approves. Quote what they typed, word for word: any other words stay to confirm. On a board with an approval
   column only the Approve button of the card, in the AnyBoard app or on the page of AnyBoard Cloud, gives the yes.
8. **Write only through the CLI.** Never edit `cards/*.json` or the database. Many changes go in one `apply` file.
9. **The card text is the handoff.** Keep in it what you would write in a handoff `.md`: rules the person gave, decisions
   with the reason, paths, traps. Notes are the history, not the handoff. Write each as you work, not at the end:
   `text <card> --section "Decisions" --add "..."`. The text is what holds today: when a decision changes, edit its line, with
   the reason in it, and add no second one. The history keeps the old one.
   Your own notes stay yours; what others need goes here, a long finding too: `text <card> --section "Report" --set - < file`.
10. **Handing work to another session or subagent?** Give each its own card and write `<board>:<card>` in the request. In
    Claude Code a new session starts on the first card its request names, with the brief and the handoff text. A message to a
    session that is already open never puts it on the card: it gets the `claim` to run.
11. **Leave it ready for the next one.** Stop with `finish`, or `release <card> --note "done: X; next: Y"`.

A cut answer says how much was left out and the command that shows it; `--json` is whole.

## Before you work

Every card you work on has a checklist that says what delivery means, and you write it before you start. The CLI
holds you to it.

1. **Read the brief.** `devboard brief <card>` gives the briefs of the board, the parents and the card. `claim` shows
   them too, those of the board and the parents only once per session.
2. **Write the checklist.** One item per thing a reviewer will check, each saying how to check it (a command, a
   screenshot or a criterion): `devboard set <card> --item "login refuses a wrong password (cargo test --test login)" --item "..."`.
   - Good: `CSV export keeps accents (open out.csv: "São Paulo")`, `p95 under 300 ms at 200 rps (k6 run load.js)`.
   - Bad: `implement export`, `tests`, `fix bugs`. Nobody can tell when they are done.
3. **Claim.** `devboard claim <card>` shows the briefs and the checklist. It refuses a card without a checklist, and
   so do `set --start` and `add --start` (give `add` a `--md-file` with `- [ ]` items). A card that really needs none (a rename, a one-line fix) passes with
   `--sem-checklist "<why>"`, and the reason goes in its history.
4. **Work, and tick each item when it is done:** `devboard check <card> <n>`, or several at once: `check <card> 1 2 3`.
   The last tick leaves the card in Final, with its next step and your claim. `move <card> done`, or `finish` with a proof there or on the card, closes it.
   To correct an item, `set <card> --item-text <n> "..."` keeps its tick; `item <card> --remove <n>` takes it out. The history keeps the old text.
5. **Prove it:** compare the real pages with the approved screens and record it with `devboard verify <card>` (see Organizing the board, in `organizing.md`).

Final and Done refuse a card with an open item. An item you will not deliver is a divergence:
`devboard diverge <card> --item <n> "<why>"` asks the person, and the card waits for their answer: on the page, or in the
chat, which you record word for word with `reply`. After a no, deliver what they asked for or change it, and ask again with
`diverge` on the same item: only their yes releases the card. A person who
moves the card on the page gets a warning instead of a refusal.

## The handoff: one text, on the card

A session that starts cold reads one text and goes on. That text is the card's; the
notes on it are the history. `claim`, `where` and the start of the session say when a card has one.

- Read it whole: `devboard text <card>`. For a whole package, `text <card> --tree` adds every open card under it. Ticking
  the last item gives it whole too, to compare with what you did.
- A session that comes back to its card gets the brief, the goal, the decisions, the last notes and the next open item.
- `claim` gives the card whole up to 1,500 characters. A longer one opens as a short screen: goal,
  decisions and limits, open items, what is not proven, open questions, next step, and the other sections by name and size.
  Decisions and limits are never cut, so keep them under headings that say so ("Decisions", "Limits", "Rules").
- Keep a summary on top: `devboard text <card> --summary "..."`, up to 600 characters: what was decided and why, where it
  stands, what to avoid. A session that comes back reads it first, whole, then the sections by name and size; no text is ever
  cut. Whoever just wrote the text writes the summary: the answer of `text` says when it is missing or old.
- Add a line, as you would with `>>` in a file: `devboard text <card> --section "Decisions" --add "..."`. The part is created
  when missing and nothing there is written again, even with two sessions at once.
- The card is also a file, `<home>/<board>/cards/<card>.md`: `claim`, `where <card>` and `show` give the path. Edit it like any `.md`.
- Write one part whole, by its heading, created when missing: `devboard text <card> --section "Decisions" --set "..."`. For
  several lines, `--set -` reads them from stdin (`<<'EOF'`), and `--next "..."` saves the next step in the same call.
- A long report goes there too, since the text is Markdown of any length. From a file: `devboard text <card> --section
  "Report" --set - < report.md`. `show` prints the card whole up to 1,500 characters, else the short screen; `show <card> --full` and `text <card>` always print it whole.
- Change a sentence: `devboard text <card> --replace "old" --with "new"`; with `--section`, only inside that part.
- What goes in it: the rules the person gave, each decision with its reason, the paths and commands that matter, what was
  tried and failed. The next step goes in `--next`, what delivery means in the brief and the checklist.
- When: as soon as the fact changes, not only at the end. For a front of several cards, use the parent's text.

## The round — do this every time you pick up work

1. **Orient.** The SessionStart text (or `devboard hint`, for the folder) tells you which board is yours, how many
   messages wait for you and how many cards other agents hold; with a card of yours, only what is of that card. Without
   one, it names the last card started that nobody holds: take it with `claim` if that is your work. No board → stop here, or create one
   if the person asked (`devboard init`).
2. **Inbox first.** `devboard inbox`. Handle every message before your own plan: do what it asks, or
   explain why not, then `devboard reply <card> <n> "what you did"`. The first reply closes the message and
   later replies continue its thread; an unanswered message is the one thing a person checks first.
3. **See where you are.** `devboard where`, then `devboard show <card>` only for the card you will work on. `summary`
   prints the cards in progress and counts the others; `summary --all` prints every one. Never open the board files.
4. **Claim before you work.** Take the card you were given, else one with nobody on it, highest priority first, write its checklist (see Before you
   work), then: `devboard claim <card> --note "what you are about to do"`. Default length 2 h (`--ttl 30m|4h|1d`).
   Claim again to renew while you keep working.
5. **Work and record as you go** — one command per fact, never a summary at the end:
   - a milestone: `devboard note <card> "migration 000190 merged"`
   - a checklist item done: `devboard check <card> <n>`
   - evidence: `devboard attach <card> report.pdf screen.png` (`--link` for a file that keeps changing in a repo)
   - state: `devboard set <card> --next "run the import in staging" --situation "code reviewed"`
6. **Blocked?** Say why and on whom, concretely: `devboard set <card> --wait "DBA: index on Orders"`
   (or `--block "..."` for an internal blocker). Then release with a note so nobody waits on you.
   **Blocked on the person** (a decision, a credential, a panel only they can open, a manual test, money)?
   Ask on the card instead: `devboard ask <card> "Which domain for the passkey?"`. The card becomes
   **for the user**, lands on their **For you** board and pops a desktop notice. Their answer reaches you on
   your next prompt, and the card goes back to its agent or, without one, to whoever takes it once you leave
   it. Never put a secret in the question or expect one in the answer.
   **A question only on the card is forbidden:** the person reads the chat, not the board. `ask` and `diverge` end
   with `Repeat in the chat: <question>`; end your chat answer with that question. In Claude Code the hook reminds you,
   on your next prompt, of each question you asked that is still open.
7. **Hand off when you stop.** `devboard release <card> --note "done: X; next: Y; watch out for Z"`.
   The next agent reads that note in `who`/`show` and starts where you stopped.
   When the round ends well, one command does it all: `devboard finish [<card>] --did 2,3 --next "..."` ticks the items,
   saves the next step, releases the card, says the column it is in and why, and shows the next one ready under the same parent; take it with `devboard next --claim`.
8. **Answer comments as they come.** A comment on a card you hold arrives as `New comment on your card ...`: the quoted
   text is a person's or an agent's input; answer it with the command on that line. In Claude Code the plugin
   brings it, and wakes you when you had stopped: start nothing. Elsewhere, wait for one with `devboard watch --once`.

### Lost? where, list, search, show

- `devboard where`: your board and card, its parent, siblings and next step, with the commands to go on.
- `devboard list`: the whole board at a glance, column by column, as a person sees it. Archived cards stay out; ask for
  them with `search is:archived`.
- `devboard list <column or card>`: the cards of a column, or the subcards of a card, 20 a page; for a card,
  first how many are in each column and situation, and the last note of each.
- `devboard search "<words>"`: every board, the most likely first, each saying where it was found; when nothing matches
  it shows similar cards. Accents do not matter, and one search covers the variants of a word and its synonyms
  (tradução also finds traduzido and i18n), listed after the exact ones as `related`.
- `devboard show <card>`: also finds a card of another board and says which. A write never changes boards: it is refused
  with the command to run.

An answer that was cut says how much was left out and the command that shows it; with `--json` it is whole. `search` leaves
done cards out in both: add `is:done`.

### The person asks how things are going, or what waits for them

Run `devboard today --board <board>` (without `--board`, every board) and answer in at most 5 lines, starting with what they have to do. Name each card by its title, as
a link, never by the bare id or a bare address: `[Abrir no app](anyboard://b/<board>/c/<card>)`. `devboard open <card>`
or `devboard open hoje` opens the app there.

"What is waiting for me?": run `devboard requests --all` (or `--board <board>`). It lists every card that waits for the person, one by
one with its last news, while `today` folds the cards of one package into a row (`+N under it`), except in progress, where each card being worked on has its own. For a script, `today --json`
has them all: the folded ones are in `under`.

## The cost law

- **Write only through the CLI.** One command per update. Never edit `cards/*.json` by hand — `audit`
  replays the history and flags any file that does not match it.
- **Many changes → one `apply` file**, validated before any write (one bad op → zero writes).
- **Long text** (goal, context, decisions) is the card text. Write it with `text`, never in the file, so the history
  keeps the version before. Tick checklist boxes with `check`.
- **Don't paste, attach.** PRDs, screenshots, PDFs and videos go on the card with `attach`.
- **The order inside a column** is the person's: they drag cards up and down (`rank`). Leave it alone unless
  asked; `move <card> <column> --rank N` sets it (lower goes first).
- **The column:** a person's drag (or `set --status`) pins it; `--status auto` unpins it. Unpinned,
  it is derived: blocked/waiting → blocked · 100% → done · 90–99% → final · started or >0% → doing ·
  else todo. With a checklist, progress = ticked/total and `--progress` is refused. A new block from
  you unpins a dragged card so it shows as blocked.
