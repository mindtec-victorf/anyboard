# Changelog

## Unreleased
- **The local server answers only programs of the account that opened it,** on Windows and Linux: the page, the API and `/mcp` give 403 to another account of the same computer. Agents already set up go on without a change. See [Security](SECURITY.md) for its limits.
- **Agents use only the boards of the computer.** AnyBoard Cloud no longer takes agent keys nor MCP: install the app, connect it once, and it syncs.
- **A long card opens with the section written last,** whole or by its end, and the older ones by name. The decisions and limits kept in sections of their own still come whole; those written in the middle of another section are told by its name.
- **Writing a whole text over a newer one is told.** When `text --set` takes out lines another agent, or another session of the same agent, wrote after you read the card, it says which ones and the command that brings each back, as it did for a saved file.
- **A session opened before an update says so,** with the version it runs and the one installed.
- **A card that got too large suggests a subcard for each front,** with the command that creates it, besides taking the old sections out.
- **A change that lost in a sync is warned about once** in the terminal; `today` and the page go on listing it.
- **`show` says who left each point not proven.** Exporting back to 0.7 files no longer loses a write made at the same moment, and a second conflicting 0.x file keeps the first.
- **A card that could not be read says so** and offers to try again. On a phone the card holds the keyboard focus, and more of its controls are 44 px on any touch screen.
- **On a phone, the top bar fits.** From 320 px the board's name, Today and your profile stay in sight; Share is an icon, and what does not fit is under "···". Buttons and menus are 44 px to the touch.
- **Text is easier to read** over background photos and in the dark theme: titles, avatars, the column tags of the table and the state of the sync.
- **Enter right after Tab opens the card that has the focus,** and Enter on a link follows the link.
- **Errors of the server show in the page's language,** with what to do next.
- **Archiving a card, a column or a board offers Undo** for ten seconds. New board and Archive board show only to who may use them.
- **Edit what you wrote in a card,** also in an answer. "edited" shows what it said before.
- **Only you give the yes a card waits for.** On a board with an approval column, a yes, the answer to an agent's question that only you settle, starting a waiting card and turning the approval off count only from the window of the app or the page of AnyBoard Cloud. A program of the computer, the page open in a browser, the terminal and words quoted from the chat ask you instead. The column menu has **Wait for my yes**. A card that waits keeps waiting in whatever column an agent puts it. Without the app (Mac and Linux today) you approve in AnyBoard Cloud. It guides agents and programs that use devboard; it does not stop a program that writes straight to the database file. Boards without an approval column work as before, and what you approved stays approved.
- **A yes given in the window of the app counts in the Cloud at once** on Windows, once the computer is connected from that window. A yes the Cloud cannot tell came from it waits there for your confirmation, and on Mac and Linux that is always so. Computers connected before this version connect once more from the window.
- **The app syncs only with AnyBoard Cloud or the one you connected from its window.** To use another, set `DEVBOARD_CLOUD_URL` and connect from the window.
- **A comment, an answer or a note that did not come from the window of the app says so** beside its author, in small text, when AnyBoard Cloud could not tell who typed it, and so does a text corrected that way. It changes nothing else.
- **On a phone with a short screen, a card opens on its content:** the fields and the message box stay closed until you tap them, and what you opened stays open.
- **A comment written without a connection waits on the card,** marked, and goes out by itself once, in order, when the connection is back. "Do not send" gives the text back. An answer to a question of an agent does not wait: it returns to its box.
- **Sync errors say what happened in plain words** on the command line, once, with the name of the board.
- **Syncing a large board with an approval column is faster.**
- **Syncing the same change again adds nothing:** no extra blank line between two sections, and no second entry of the same loss in Changes to check.
- **A yes also covers what nobody signed on the card** when it was given, so it opens the card for the whole team.
- **On Windows, a new card's text uses the same line endings** as on Mac and Linux.
- **Only the Approve button approves a card** on a board with an approval column. What an agent records with `approve` tells you on the card, and an answer written there is conversation. That message is not edited: the agent asks again. What you approved with the button stays approved; a yes typed in the chat before the board had an approval column counts only for a card that had started, and not for the cards under it.
- **The box with Approve also shows on a card that needs your yes to start,** before it gets to the column that asks for it, and on a done card an agent asks to open again.
- **A column of started work may ask for approval too.** When a column of To do or Doing asks for it, an agent starts no card without your yes: not in another column, nor on another board, nor by ticking an item. It still takes notes, plans and parks the card. Work that was going on when you turned the approval on, or that you started yourself, goes on, also after it waits or is blocked, until you say no; so does a card in Doing for the subcards that had started, on the computers that had the board by then. A decision or a next step an agent writes before it starts a card keeps your yes. A card that comes from another board without your yes waits for it. To open a done card again, or to put started work under a card without your yes, an agent needs it. `next` and `claim` say when a card still needs your yes.
- **A card that arrives started or done without the yes it needed waits for it,** in any column.
- **A busy board says so and asks to try again** (503, code `busy`) instead of an internal error, with nothing written.
- **After a conflict, the title that stayed shows who wrote it,** also when the sync of another person settled it.
- **Approve a card on the card itself.** The box says what your yes covers, or what changed since the last one, and a card that changes while you decide is not approved.
- **An agent cannot open a waiting card by changing the columns** of a board with an approval column, nor by turning a divider into a card. Other changes to columns work as before.
- **What you type survives a reload:** new cards, answers, comments and descriptions, until the tab closes.
- **The page's server asks a key of every write over HTTP,** new at each start, given to its own page. A program that posts to `/api/` reads it from `GET /api/config` first (see `docs/api.md`).
- **With `DEVBOARD_LANG` set to `pt`, the command line answers in Portuguese:** errors, with the error on the first line, and the answers of the most used commands. An agent reads it too when the variable is set for it. Without the variable, with `--json` and over MCP nothing changes.
- **The desktop app tells of a new version** in the menu of its tray icon (`DEVBOARD_NO_UPDATE=1` turns it off), and the files of a release carry a signed record of their build.
- **The installers bring the newest published version,** not the code of `main`, and check it against the `SHA256SUMS` of the release. `DEVBOARD_VERSION` picks one; a Mac binary is used when the release has it.
- **A sync that reached a limit of the Cloud says so,** in the terminal and on the page. It keeps your changes and goes on by itself.
- **Two people can edit the text of a card at the same time.** Lines, items, ticks and sections that do not overlap all stay; only the lines both rewrote keep the newest and list the other under Changes to check.
- **Each field of a card keeps its own newest change.** An older title no longer wins because the same card changed later in another field.
- **The terminal says when a sync left out a change of yours:** `sync` counts them, `today` lists them, and `history` shows what went.
- **A guest never sees the name of a board they cannot open** in related cards, links, history, search, sync or MCP, and what they save keeps the links they cannot see.
- **A board deleted in the Cloud stays whole on this computer.** Its sync stops, one notice says so, and it is never created there again. A space in the trash of the Cloud syncs again on its own once restored.
- **`devboard reword <card> <n> "<text>"` corrects a comment you wrote,** or an answer to it with `--answer`. The history keeps the old text. Every computer ends with the same one, and a correction never gives nor renews an approval.
- **A sync answers which corrections of comments it did not apply, and why,** in `refused`, and takes the rest. A comment that came from a platform is corrected only through that same platform.
- **A new title and a new text on both sides** no longer list the title twice under Changes to check.
- **Your approval covers what you saw.** When another person changes a card after your yes, or puts a card under one you approved, it waits for you again, and `next`, `show` and `approvals` say why. What you and your agents write does not ask for a new yes. Only you turn an approval column off. A board with no approval column works as before.
- **A yes also ends when the link, the references, an attachment or an approved line of the text changes.** New lines, new attachments, ticks and the summary do not end it.
- **`approve` checks the quote,** on a board without an approval column. It must be what the person typed to an agent on this computer after being asked; only salted marks of the words stay, here, for 24 hours. Any other quote is to confirm: it opens nothing, and the card asks the person.
- **In an approval column only the yes of who manages the board counts,** on every computer and in the Cloud. The yes of an editor shows with their name.
- **A card that waits for your yes asks for it on the page,** with what the yes covers or what changed since the last one. Approve or Do not approve counts only for what you saw: when the card changed meanwhile, nothing is recorded. Only a person who manages the board answers, and a no holds the card until a yes.
- **An agent cannot start a card that waits for a yes** with `claim`, `set --start`, `move`, `finish`, `apply` or MCP; the message says how to ask. A person still can, on the page.
- **A no to a divergence holds the card** until the person says yes to it or to a new one on the same item, and an agent no longer answers its own divergence.
- **What you read says who wrote it, right beside it.** In `next`, `claim`, `show`, `brief`, lists and the start of a session, what another person wrote comes after `written by <name>`. Your own text looks the same as before.
- **A setting listed as replaced by someone else** is yours only when the history on this computer has it.
- **Every installer is in `SHA256SUMS`.** Without a checksum for your system, the launcher downloads nothing and says so.
- **Installing:** on Windows without Git the installer finds the downloaded folder, and it replaces a program that is still
  running instead of failing. On a Mac it stops at the start and says how to build. `DEVBOARD_INSTALL_DIR` sets where the
  installer puts the files; `DEVBOARD_APP` only names the desktop app now.
- **Other agents** (Codex, Gemini, Cursor, Copilot) get the same card guide as Claude Code. Run `devboard setup-agent <agent>`
  again to update it.
- **`audit` no longer says a card was edited outside devboard** when an older change made on another computer arrives later and loses.
- **`devboard backup` keeps the newest card texts and files.** It only updated a card's text the first time; now every backup
  brings what changed, also what you edited straight in the file. In a folder inside another git repository it commits the
  boards and nothing else. Run it once after updating.
- **A checklist item, a bookmark or a text edited straight in the file that lost to another computer** also appears under
  Changes to check, a second loss of the same value too, and a background comes back with its image. A text written again
  since is not replaced whole: the page says so.
- **Moving a card takes the attachments this computer had not downloaded yet.** When one cannot come, also with the
  board disconnected from the Cloud, nothing moves.
- **A damaged `devboard.db`** is left as it is, and the message says what to do.
- **`devboard backup` also keeps the background and the removed attachments,** and sends the commit an earlier push left behind.
- **`setup-agent` keeps your instructions file whatever encoding it has.** One saved as UTF-16 or Windows-1252 was replaced
  by the AnyBoard block alone; the installer runs it for Codex and Gemini.
- **`logout` wins over a renewal in course,** which could sign the computer in again.
- **More places say who wrote it:** the start of a session, the answers of `finish` and `release`, and a section moved to another card.
  A text that arrives without following from yours appears under Changes to check.
- **`move` with cards of several boards moves each on its own board.** One card named `<board>:<card>` sent the others to that board too.
- **`set` saves everything or nothing.** With a wrong value it answered with an error and kept the new items, twice when run again.
- **A card, a subcard or a field the server refused comes back as you typed it,** and a field someone changed while you typed says so first.
- **`import` of a `.md` file keeps its accents** in any encoding, and `files` brings the attachments of a linked card.
- **A divergence stays until the person answers it.** `ask --instead` and a deleted message no longer take it away, also after
  two computers gave its message the same number.
- **Ticks written in the text and a column that changes status follow the same checks as a move.** The text is always saved; the
  card stays open while a divergence or a proof is missing.
- **The condition of a column says who wrote it** when it came from another person.
- **A board with a lot of text syncs in parts.** Changing many long cards at once made a request the Cloud refused each time,
  so nothing else from that board went out.
- **Closing the program in the middle of a sync no longer brings an older card text back.** The texts not yet saved with the
  history return to what they were on the next write.
- **`move --to` goes on where it stopped.** Cut in the middle, it no longer leaves a second copy of a card when you run it again.
- **A card file saved in another encoding keeps its accents** (Windows-1252, Latin-1, or UTF-16 as Windows PowerShell writes).
- The README says how to update, and `SECURITY.md` where to report a security problem.
- **What another person wrote never counts as yours.** What comes from another account shows the name of who sent it, with any other name it was signed with marked `unverified`. Approvals, answers, decisions, `next` and the start of a session follow the same rule. What you approved before stays approved.
- **Agents connected over MCP follow the same access rules as everyone,** on every tool.
- **`verify`, and a proof that is a file, read files only on this computer's own connection** (the plugin or the terminal). Through the HTTP address of the local server the answer says what to do instead.
- **What arrives by sync is checked like what you type.** A color, link, date, column, tag or background that is not valid is left out, and the rest of the card comes in. The page also checks colors and links by itself.
- **The page asks the browser for more protection:** only its own scripts run and no other site can put it in a frame. A background must be an image by its content, not only by its name.
- **A file at an address AnyBoard does not know shows the address first.** It opens by itself only on a platform connected to your account.
- **Behind AnyBoard Cloud, only admins archive a board,** and a board template saved from a board you cannot open is not replaced.
- **`devboard logout` also ends the connection at the Cloud,** when the Cloud supports it.
- **If you run your own AnyBoard Cloud, update it to this version first:** it is the Cloud that says who sent each change.
- **What is signed as the person on the command line says so.** It arrives with "from the command line" and is told to agents as not confirmed; only what is written on the page counts as the person's own word. `approve --quote` works as before.
- **Finishing a card names the cards that waited for it,** on any board, with the command that releases each one. `next` lists those still marked as waiting for finished cards. Nothing is released by itself.
- **`search is:blocked` finds everything that is stopped:** blocked, waiting or in a blocked column. `is:waiting` is still only what waits.
- **`finish` says only what is missing.** With a proof on the card it no longer asks for another, nor for an approval nobody required.
- **A message to one agent says whom it is for** in `inbox` and at the start of a session.
- **Messages of the command line are in English** unless `DEVBOARD_LANG` starts with `pt`: the question to repeat in the chat, the message of `finish --test` and the warnings on WSL. `--no-checklist` is the same as `--sem-checklist`.
- **Measured time stops at the agent's last activity.** A claim left open no longer counts the wait after it.
- **`search` is faster on large data:** it reads each card once, not up to three times.
- **The list of MCP tools is much shorter.** `run` names each step with its arguments, the guide (`anyboard://guide`) has the details, and a step with a wrong argument answers with its shape. Calls written before keep working.
- **Data written by a newer version is not changed by an older one.** The older program still reads it and asks to be updated before it writes.
- **What two computers changed on the same card is shown.** The title, a field or the text that left appears in Settings, under Changes to check, with what stayed, and can come back with one click. The history of the card says it too.
- **What you were writing is not lost.** A message or a description stays in its card when you close it, until you send, save or cancel.
- **Everything works from the keyboard.** A card or a dialog takes the focus when it opens, keeps Tab inside and gives the focus back when it closes.
- **The checklist has "+ Add item".** No need to edit the text.
- **The question an agent asks you is on top of its card,** and Today has the same answer buttons as For you.
- **A card nobody has says "No owner"** instead of "With you".
- **A switch of the Cloud moves at the click,** and goes back with a notice when it fails. "Sync everything?" comes with the safe choice marked.
- **An error says what happened and what to do,** in your language. A full space in the Cloud has its own message.
- **On a phone, links, archived, background and views are in "···",** and at 200% zoom the message box no longer covers the card.

## 1.22.1
- **Board settings changed on two machines all stay.** Columns, brief, tag colors, links and background now merge one by one, instead of one side replacing the other. When both sides change the same setting, the newer one stays and the other is kept in a `conflict` event of the board.
- **Another account or another Cloud gets a board only when you ask for it.** A board last synced with another account waits, shown as pending with the reason, until `devboard sync --board <board>` or its switch in the page; then all of it goes. Signing in again to the same account goes on from where it was. A data folder from an earlier version takes the account connected at its first sync.
- **A Cloud restored from a backup gets back what it lost.** When it answers from before the last sync, the whole history goes and comes again, with nothing repeated.
- **What a reader writes is no longer lost.** Changes made with view-only access stay pending on this computer and go up once the account can edit the board.
- **"Sync everything" turns on only when the Cloud says which account it is;** otherwise it says so and changes nothing.
- **If you run your own AnyBoard Cloud, update it to this version too:** the fixes for board settings and for a restored Cloud only hold there after that.

## 1.22.0
- **A card that got too large says so.** Past 30,000 characters, who writes on it is told once, in each session, its size, its largest section and the command that takes it out: `text <card> --section "<name>" --move-to <card>`. The section goes to an
  archived card, created when missing, and a link stays in its place.
- **`approvals --open`** lists what the person approved and is not delivered yet, the one waiting longest first.
- **A decision that replaces another no longer piles up:** adding one that says so ("replaces", "vale sobre") answers with the command that takes the earlier one out of the text. The history keeps it.
- **The button that goes back to the session opens Claude in the app.** In the desktop app it did nothing. Only the links to a Claude session open; any other `claude://` link is refused.
- **Commands no longer leave things behind in silence:** `brief --replace` without a card edits the board's brief, `approve` lists the questions still open with the `reply` that records each answer, and `release` without a name finds the claim of your session. The other
  commands that write on a card also sign with the name your session holds it under.
- **A complete card no longer closes itself when its wait ends:** when an agent takes off the wait or the block, it stays in Final with its next step, until someone moves it to Done. A person on the page still closes it.
- **A message from another session no longer puts you on a card:** when another session, a subagent or a background task names a card, your session gets the command that takes it, and stays where it is.
- **On WSL, commands survive a failed start and keep your name:** when WSL cannot start the Windows program (`accept4 failed`), the launcher tries up to 3 times, and the session and agent name of Claude Code reach it. Hooks and commands that keep running are not repeated.

## 1.21.0
- **The history keeps only what changed in a text,** like Git: the first version of a card is whole, each later one is the lines that changed, and any version is put together again and checked before it is shown. On a board with 900 edits of large cards, the same edits take about 2% of the space. History written before stays as it is and still opens. The timeline (`history`) no longer carries the texts; the card does.
- **What each person did:** `activity [<person>] --since 7d` lists, by person and their agents, the boards and cards they changed, only on the boards you open. It also answers in the Cloud's connector.
- **One CERNE at a time:** connecting another ends the connection of the one before and deletes nothing. A person's own name no longer shows as a robot.
- **A board with a long history syncs.** The history goes and comes in parts of about 4 MB, so a board of more than 32 MB no longer fails with a dropped connection.
- **A file born on a connected platform stays there** (`mode: remote`): AnyBoard shows its name and a link that opens it there, under that platform's own sign-in.
- **Attachments sync with their bytes.** The Cloud keeps the file, sent about 20 MB at a time, and a machine downloads it when someone opens it or runs `files <card>`.
- **Two messages that got the same number on two machines both stay.** The newer one gets the next free number (`renumber`), and answers, reactions and deletions name their message with `of` {ts, by}.
- **A background image of your own syncs,** not only the choice of it. Each image goes once.
- **A connected platform has its own tab in Settings,** with "Sync now" and the boards it receives. A board must sync with the Cloud first; turning the Cloud off for it disconnects the platform too, and deletes nothing.
- **Nothing is lost when both sides change a card's text:** the version that did not stay is kept in the history, with who wrote it and when.
- **The sync says whose account sent each event,** lists the boards of the account (`GET /api/sync`) and has a version (`contract: 1`).
- **Other platforms connect with two requests:** `GET /api/b/<board>/changes?since=<seq>` gives the cards with news, and `POST /api/ops` writes. The guide is `docs/integrations.md`.
- **Whose agent it is.** What is recorded on a computer carries its owner: the AnyBoard Cloud account, taken on the first sync, or the name given with `devboard me <name>`. On a board shared with other people, their agents show as `<name>'s agent`, in
  the commands and on the page, and only the owner gets the way back to the chat. What another person writes is signed with their name, no longer taken for you, and their agents'
  questions and cards stay out of your For you. Records made before have no name and show as before.
- **The next step comes with what was recorded after it:** 3 records, the last one of each author first, one short line each with the date, and how many stay out and whose, in `claim`, `show` and the opening of a session. It
  takes the place of `written before the last <n> changes`; a card you are only pointed to says how many there are. `note` no longer asks whether the next step still holds.
- **A claim only says who is on a card.** No command refuses because another agent is there: `claim`, with or without `--item`, `finish`, with or without `--test`, `release`
  and `apply`. The claims stay side by side, and `finish` needs none. `--force` is accepted and does nothing. `next` still prefers a card with nobody on it. The page
  still asks the person before a card with an agent on it goes to Done.
- **A request that names a card with an agent on it** puts the session there too and says who is beside it, also when a session goes on after it ended. A session busy with
  another card gets the command that takes the named one, once. A session that starts again gets the card it worked on, even with others on it, before any free card.
- **A write on a card tells, once for each session, the open comment** the session has not seen yet.
- **`reply --ask "<question>"`** answers and leaves the question waiting for the person, in `requests` and `today`. `reply` to a person says how to do it.
- **Who is on a card comes with when they last wrote** (`Ana (last wrote 2026-12-26 23:30)`), not with when the claim ends.
- **`show` of a mirrored card with subcards** no longer fails, and `show --events 0` has each note whole.
- **`claim` and the opening of a session say how to record** a done item, an idea from outside the card and the doubt one stops with. The opening is not longer: it has the last note, not the last three.
- **Commands start sooner on Windows.** In a Claude Code session `devboard` runs the program with no script in between; everywhere else in Git Bash the launcher starts no
  other program to find it.
- **`show` is shorter:** a card is printed whole up to 1,500 characters, not 3,000; above that comes the short screen, which leaves the last events out when it already
  tells what was recorded after the next step. `--full` still prints everything.
- **A line lost to an old copy of the card file is told.** When a file saved over a newer text takes out what another agent wrote, who opens or writes on the card next
  sees, once, the line, whose it was and the command that brings it back. It is told for a day, while the line is still out.
- **`<board>:<card>` and `<board>/<card>` name a card in every command,** without `--board`.
- **`add --item`** gives the new card its checklist, and `history <card>` has only the events of that card.
- **The usual wrong forms work:** `check <card> --item 1`, `note -m`, `comment`, `get` and `view` for `show`, `text --append`, `--board` before the command, `--card <id>`, `done <card>`, `create`, `items`, `log`, `status`, `find`, `context`, `batch`, `add <id> "title"`,
  `--assignee`, `--waiting`, and `finish <card>` with nothing else, which only releases it.
- **The skill has two modes.** Who was given a card reads only the operator's page; who talks with the person about the project reads the orchestrator's.
- **New skill `organize`,** run only on request: it compares each next step with the records after it, corrects what has proof and proposes the rest in one batch.
- **The desktop app frees the page's memory when its window is closed:** 30 seconds after closing, only the server, the sync, the notices and the tray
  stay; opening it again brings the same page, place and size back. A page with typed text that was not sent stays loaded. Started with the system, the
  app loads no page until it is opened.
- **The app and `serve` use less processor while idle:** the search for card texts edited outside reads folder listings instead of opening every file, and
  the tray counts the requests again only when the history changes, or once a minute.
- **An agent that stopped calls the one it needs:** `ask <card> "..." --to <agent>`. The call reaches the session that last wrote under that name, on the card or not,
  the answer says whether it is listening now, and `today` opens with who waits for whom until someone answers.
- **The person's yes has a place:** `approve <card> --quote "<their words>" --covers "..." --not "..."`. `claim` and `show` print it, `approvals` lists every one, and it
  stops holding when the title, the brief or the checklist items of the card change. `--withdraw` takes it back.
- **A candidate does not look approved:** in a column marked with `column <key> --approval`, cards read `candidate` and `next` offers none before the yes to it or to the card above it.
- **`move <card>... --to <board>`** takes cards to another board with their subcards, text, history and attachments, `--dry-run` shows it first and `apply` takes `move_board`.
  A card keeps its id when it is free there, and what named the card names the new one. Move to › Another board, on the page, takes the subcards too.
- **A card linked from another board no longer disappears** when it is in a column this board does not have: it shows in the column of the same status.
- **`columns` counts what `list` shows:** linked cards in, archived cards out.
- **The skill keeps what the person puts off:** it becomes a card tagged `deferred` at once, and `organize` builds a roadmap or the next package from those cards.

## 1.20.0
- **`finish` closes a card only with a proof.** When nothing proves the work, in the command (`--proof`) or on the card (an attachment, a proof written before or a
  comparison that passed), the last item ticked leaves it in Final, as `check` does, and the answer has the command that closes it.
- **A rule or a value without its reason is told:** `text --add` and `--with` in Decisions, Rules, Limits or a list of loose lines end with `no why given`.
- **`claim` of a card with no decision** asks first for the rules the task gives.
- **The card you are pointed to says its next step:** the opening of a session and `next` tell it, or the first open item of a card without one.
- **A compaction does not copy the card.** When the session holds a card, the new PreCompact hook asks for a summary with only what is not on the card yet.
- **For you is one list of what waits for you:** Answer, Test and Do. A question with options is answered in one click, and one the agent goes on without says what
  holds meanwhile. Only an agent with nothing to go on with counts as stopped. **Clean-up,** beside it, lists the old pending cards with the reason each looks settled, and archives the ones you mark.
- **An open card shows its question first,** with the options and the paragraph the agent wrote about it.
- **Writing on a card costs the same as in a file.** `text <card> --section "Decisions" --add "..."` puts a line at the end of the section, creates it when
  missing and answers in one short line; `--add -` reads stdin, and without `--section` it goes at the end of the text. Two sessions that add at the same time
  lose nothing. In the MCP `update`, the `text` op takes `add` and `section`. The help, `claim` and `check` teach the gesture.
- **A line can go in the middle:** `--add "..." --after "<excerpt>"` or `--before "<excerpt>"`, by the line that has the excerpt. When none or several have it,
  the error shows the candidate lines with number and section.
- **The text says what holds today.** A new fact is `--add`; a decision that changed is edited in its place, and the history keeps the old one. The help,
  `claim`, `where`, `show` and `check` say so. `--add` answers with how many lines the section has.
- **The card is a file you can edit.** `claim`, `where <card>` and the short screen of `show` give its path, as your shell takes it. `where` and `show` tell
  where to write notes before you take the card, once per session and card.
- **`text <card> --find "word"`** prints only the lines that have it, with number and section; `search` says the section of the line it found.
- **A session that comes back to its card,** also after a compaction, reads the brief and the goal in the original words, the decisions, the last notes whole
  and only the next open item, with how many more there are. Older reports stay in the index.
- **`check <card> <n> --note "..."`** ticks and logs what was decided and why, in one call.
- **What comes back is shorter.** A write answers with what is new, such as `saved · Decisions, 9 lines` or `saved · ticked 9 of 18 · next item 10: ...`, without the card
  id, the percentage or the proof you just typed. The opening skips the notes that only repeat a proof, ends with only the command of the whole text and, on a
  card with a section of decisions, leaves the decisions of other sections in the index; a limit written there (`Limit: ...`, `Never ...`) still comes whole. `move`
  goes on naming the card, since it takes several.
- **A card nobody holds opens with all of its decisions or with none.** When they do not fit, the opening says how many there are and that `claim` prints them
  whole, instead of the oldest ones.
- **A session with no card opens with the card `next` gives,** by the same rule, with its priority and the command that takes it, then the first card somebody left
  started, with how many decisions it has and the command to go on with it, and the description of the board, whole up to 300 characters. When no card is ready it opens with the one left started, as before,
  and `next` names that one too.
- **The decisions of the parent card come with the card** in `show`, `claim` and when a session goes on with it: all of them, or how many there are and the command.
  Reading with `text` says on stderr that the parent has them, so a text saved to a file and written back does not change; `where` says it too.
- **A next step older than the work says so:** `next step, written before the last 5 changes: ...` counts the edits of the text and the ticks after it.
- `release` says when you wrote on the card and ticked nothing since you took it, with the command that ticks.
- **A loose line added to an empty section, or to one of list entries, becomes a list entry.**
- **An item is ticked by its text too:** `check <card> "opens in Excel"` and `finish --did "opens in Excel"` take a text only one item has. When several have
  it, the error lists them with their numbers.
- **`finish --test "..." --next "..."` keeps both:** the card shows what to test, and the step that comes after goes in the handoff note.
- **`--board` given twice with the same board is accepted;** with two boards, the error names both.
- **`text --section X --replace a --with b` works** and looks only inside that section.
- **The line that asks for a summary comes once per session and card,** and never after `--add`.
- **`finish --did` with words** says it takes item numbers, with an example. `finish` on a card that is already done says it is closed instead of failing.
- **An edit made straight in a card's file enters the history.** The file is `<home>/<board>/cards/<card>.md`. An edit by a Claude Code session, with Edit,
  Write or a command that names the file, is signed by that session. Any other is recorded as `outside` by the next command, the open app or the sync. The entry
  names the sections and shows the old and the new lines. Ticking the last item in the file takes the card to Final, not Done, as `check` does. The sync now sends these edits; before, the other machine could overwrite them.
- **`finish` says which column the card is in and why** (`card 7 is in doing (1 of 3 item(s) open); released`). The next card it suggests is under the same
  parent; without one ready there, it suggests nothing.
- **`move` takes several cards** (`move 3 4 5 done`) or every subcard of a card (`move --under 1 done`). Each card answers on its own, and one that is refused
  does not stop the others.
- **`list <card>` counts the subcards by column and by situation** and shows the last note of each.
- **`item <card> --remove <n>` takes an item out, and `note <card> "..." --instead` corrects your last note** (`--instead="words"`: the one with those words).
  The history keeps the old text.
- **A write answers in one line with what changed** (`saved · next: ship · column todo → doing`) instead of the whole card line. An error is always the last line. With `--json` it is as before.
- **`show` keeps checklist changes out of the events,** where they hid the notes; `--events 0` has them. `show <card> --mine` lists only the items this session
  holds, added, corrected or ticked.
- **A session with a card hears only about that card,** at the start and during the work. Without a card, it opens with one line of at most 150 characters, and
  only when a message or a card waits for it.
- **`claude -p` with a card ends when its answer does.** The background wait for comments (`hook --wait`) leaves at once in a session with no person, which
  Claude Code marks with `CLAUDE_CODE_SESSION_ATTENDED=0`. In the terminal and in the desktop app a comment still wakes the session.
- **Work another session left is named when a new one opens** in the same folder: the cards started, not done and that nobody holds. When there is
  only one, the opening gives its goal, decisions and limits, next step, open items and file, in at most 1,200 characters. A decision comes whole or is counted
  as left out. When there are several, one line names the last one, in at most 400. The opening says that taking the card is part of the task and needs no
  leave. The card is not taken on its own.
- **Who edits files without writing on a card hears about the one left there,** once per session, at the end of the turn: which card, how to write on it and how to
  take it. Only when there is a single one, and never in a session that only read. Edits made through the shell are not noticed.
- **The commands that teach `--add` ask for the why** of each rule.
- **A long card opens as a short screen.** `claim`, a request that names a card and a session that comes back give the card whole up to 1,500 characters. A longer
  one gives its goal in the original words, decisions and limits, open items, what is not proven, open questions, the next step, and the other sections by name
  and size. Decisions and limits are never cut. Ticking the last item still gives the whole text.
- **`show` answers in about 3,000 characters,** and its last line says what is out and the command that shows it (`show <card> --full`). An older report is one
  entry, ticked items are a count and routine events stay out; nothing recorded changes. The MCP tool does the same, with `full`.
- **`summary` shows only the cards in progress** and counts the others; `summary --all` lists every card, as before.
- **`check` and `finish` record a whole step:** `--proof` (a text, a commit or a file, which is attached), `--unproven` and `--next`. What is not proven shows on
  the card until `--proves <n> --proof "..."` covers it. A commit never clears it by itself.
- **A claim that ran out comes back when its session writes on the card,** if nobody took the card.
- **`text --section` with `##` headings in the content** answers with every section it wrote, not only the first.
- **Printed commands say `devboard`,** with no version in the path, whenever that command is on the PATH.
- **The skill fits in one screen,** with a few commands and rules; the rest is in its references.
- **A subcard archived before it was done no longer counts as pending** in its parent. One archived when done still counts as done.
- **A question can carry its answers:** `ask <card> "..." --option "..." --option "..." --suggest 1 --meanwhile "..."`, also in the MCP tool.
- **The answer goes back to the session that asked,** on its next request or when it opens, from any folder. It says when it replaces an earlier answer and
  which cards still cite that one. The session also hears when you close, move or archive a card it created.
- **`finish --test "..."` hands a card to you to test:** it goes to Final, assigned to you, with what to test as its next step. Items that only close after
  your ok do not count as behind.
- **A new summary is asked for only when it fell behind:** a new section, or more than 600 characters changed since it was written.
- **A numbered list on a card with no checklist** gets one line that says how to make each entry an item.

## 1.19.0
- **A card has a summary, and its text is never cut.** `text <card> --summary "..."` keeps up to 600 characters on what was decided, where it stands and what
  to avoid. A session that comes back reads it whole, with the other sections by name and size. Before, it read the start of the text up to 1,200 characters.
  Writing a long text without a summary, or with an older one, says how to write it.
- **`where <card>` shows what is around a card:** its parent, subcards, related cards, the others of its column, with priority and due date, and every column
  with its count. Every summary ends saying that it is one, how to read the whole text and how to see what is around it.
- **`show` prints the text whole** up to 8,000 characters, and beyond that its summary, sections and open items. Before, it cut at 2,500.
- **The whole card at the start and at the end.** `claim`, and a request that names a card, give its whole text. Ticking the last item gives it again, to compare
  with what was done.
- **`check <card> <n> --next "..."`** saves the next step with the ticks; without it, the answer says which step still stands.
- **Subcards delivered and not checked are counted apart** (`subtasks: 1/91 done, 84 delivered and to be checked`): those in Final or with a commit that names them.
- **`show` takes several cards** (`show 1 2 3`), as its help said.
- **A new version is told once,** when a session that worked with an earlier one starts again.
- **`todo` no longer offers `--board`,** which it did not use, and its answer says how to see the whole inbox.

## 1.18.0
What the sessions asked for after 1.16.0, part two.
- **A commit updates the cards its subject names:** `fix M03` or `fix shop:7` writes the commit as the situation of that
  card. The column stays: whoever checks the fix says it is solved. `show` ends with the last commit of the card.
- **`todo "..."` leaves something for the user that has no board.** It goes to an inbox board, made on first use, and the
  user files it later from the page. Sessions kept such things in the chat because they did not know where to put them.
- **`apply` takes `move`:** one file closes many cards at once (`{"op": "move", "card": "7", "status": "done"}`).
- **The page draws tables:** a Markdown table in a card or a comment showed as raw bars. A wide one scrolls sideways.
- **A session that comes back is told when the card text is older than the next step,** so it does not trust a state that
  has passed.

## 1.17.0
What the sessions asked for after 1.16.0.
- **The reminder at the end of a long stretch names the card the session last wrote on,** also one another agent holds,
  with the command for what is true now (a section of the text) and the one for a milestone (a note).
- **A note on a card another agent holds no longer warns:** notes from others are welcome. Changes to the card still do.
- **`item <card> "..."` adds a checklist item** (also `add-item`), and `update` and `edit` work like `set`: the names
  sessions tried first. Adding items prints the number of each new one.
- **The help, `claim` and the start of a session say where a report or a handoff goes:** in the card text, with
  `text <card> --section "Report" --set - < file`. A session wrote a separate `.md` because nothing it saw named the command.

## 1.16.0
What the sessions asked for after 1.15.0.
- **`finish` and `release` work after the claim ran out.** On a long stretch the 2 hours passed and `finish` refused with
  "is not claimed". It now goes through while nobody else took the card.
- **The history says which section of the text changed:** `text Report, Paths`, not just `text`.
- **Hints show the short `devboard` command** in sessions opened before the last update of the plugin.
- **The warning about an old next step** also says when the text of the card is as old.

## 1.15.0
What the sessions asked for after 1.14.0.
- **The start of a session shows the boards of a folder that holds many projects.** A board on the parent folder of every
  repository used to be the only one shown, so sessions about another subject never found their own.
- **`finish` can take the next card in the same step:** `finish a --did 1-4,6 --note "..." --then b`. When `b` cannot be
  taken, nothing changes. Items accept ranges, in `check` too.
- **`--board` is not needed** to write on a card whose id has letters and is on a single board. A plain number still is.
- **Writes are signed with the name you claimed the card under,** without repeating `--by`.
- **A parent shows its own items apart from its subcards:** `subtasks: 0/91 done | own items: 4/7`.
- **`show` gives the newest note whole,** up to 2,500 characters; the older ones stay on one line.
- **A text may start with `-`:** `--note "- done"` works.

## 1.14.0
A survey of eight agent sessions: writing on the board was easy, remembering to was not.
- **A session starts on the card its request names.** When the first request has `<board>:<card>`, the session shows as
  working there and gets its brief, next step and handoff text.
- **A reminder at the end of a long stretch.** After about 30 minutes of work with nothing written, the turn ends with the
  command that records the state. It counts only the time inside turns, and also reaches a session with no card.
- **`note` answers with what it saved,** and says when the card is already complete and needs an item for new work.
- **An old next step shows.** Every three entries after it last changed, `note` and `check` ask whether it still holds.
- **Search goes by priority** among cards that match equally, so the most severe findings come first.
- **Work without ticks shows too.** Every three entries with no item ticked, it says how many are and how to tick them.
- **`show <board> <card>` and `card <id>` open a card,** the first tries of a session that did not know the command.
- **No false "claimed by" warning** when the holder is the same session under another name.
- **Text goes through Git Bash untouched.** `/api/users` in a note no longer turns into a Windows path.
- **`note <card> --text "..."` works too.**
- **A list of findings in a Markdown file becomes cards.** `import findings.md --section "..." --parent <card>` makes one
  card per row, with owner, severity and type as tags to search by. Importing it again updates them by their code.
- **The start of a session says how much of the handoff text was left out,** after what it shows.

## 1.13.3
What the same three sessions said after a first use of 1.13.2.
- **`where` leads to the whole package.** When the parent of your card has a handoff text, it gives `text <parent> --tree`.
- **`text --tree` has the open questions** to the person and the messages for you, in full.
- **`requests` shows the last real news** beside a question, not the question again.
- **A tick at 90% is accepted.** On a long checklist, `check` refused an item while another one was still open.
- **`release` on a free card is no error.** It says so, saves the note and exits 0, so scripts go on.

## 1.13.2
What three agent sessions asked for after using 1.13.1 in place of a Markdown handoff file.
- **A session starts with the handoff text of its card,** up to 1,200 characters, not only the notice that there is one.
- **One read to resume a package.** `text <card> --tree` prints the card and every open one under it, with briefs and items.
- **`text` shows only what someone wrote.** Empty template sections are gone, and a card with no text yet shows its brief.
- **The template sentence leaves `show`** once the card has a checklist.
- **Checklist items have their number** in `show` and `text --tree`, and `--item-text` answers with the old and new words.
- **Text and next step in one call:** `text <card> --section Context --set - --next "..."`.
- **A question can be corrected.** `ask <card> "..." --instead <n>` takes back your open question n.

## 1.13.1
- **A search with words is fast again.** Looking for related words, it worked out the time spent and the version mark of
  every card and threw most of it away. It now does that only for the cards it returns as JSON.

## 1.13.0
Several agents on one card, the time spent on it, and what three agent sessions said a plain Markdown file still did better.
- **Several agents on the same card.** `claim <card> --item <n>` takes one checklist item and leaves the others free. The
  card shows everyone who works on it, up to two faces and the count of the rest, and its panel says who has what.
- **Time spent.** The card adds up the time agents worked, three together for an hour counting as one hour, next to what
  people type with `devboard time`. For a day recorded elsewhere, that record wins.
- **The whole card follows the mouse** while you drag it, sharp, instead of a faint shadow.
- **`devboard` without a path.** In Claude Code, `devboard today` just works.
- **The card's text is the handoff.** `devboard text <card>` reads or rewrites it, whole or one section, and `where`,
  `claim` and the start of a session say it is there.
- **Many facts in one call.** `check <card> 1 2 3` and `attach <card> a.png b.png`: all or none.
- **An item can be corrected.** `set <card> --item-text <n> "..."` keeps the tick, and the history keeps both texts.
- **The last tick does not close the card.** An agent's last `check` leaves it in Final, with its next step and its
  reservation; `move <card> done` or `finish` closes it. Nothing changes for people on the page.
- **`today` shows the work of now:** the cards being worked on, latest first, each with its front beside it.
- **`where` lists every card of the session,** also those reserved under another name.
- **Shorter answers.** `show` gives one line per event, `claim` does not repeat a brief it has shown, and a reservation
  nobody works on ends by itself.
- **A lighter wait.** The background wait for comments reads the database only when it changed.
- **Sync says which board failed and why.** Before, another board that synced could hide the failure.
- **Esc closes a card that is still loading.**

## 1.12.2
What agents using 1.12.1 asked for, and the first fixes from hands-on use.
- **No more notes nobody wrote.** The board logged sentences of Claude's internal helpers, such as a guess of the
  person's next message, as notes of a subagent. They are no longer logged, and the old ones no longer show anywhere.
- **A note does not take the card.** Writing a note, asking, attaching a file or adding a checklist item leaves the card
  free. Ticking an item, starting or reporting progress still reserves it, and now says so and how to free it.
- **A short skill.** The agent reads one page with the daily cycle; the rest is in reference files, read when needed.
- **Old sessions run the new version.** A session opened with an earlier plugin kept calling its old program.
- **Everything that waits for you.** `today` and `requests` give the full count and the command that lists the rest, and
  recent cards come first among those that fell behind. `search` puts cards in progress ahead of finished ones.
- **Clearer answers.** `where` suggests the first open item when there is no next step, `--version` exists, `apply` takes
  a plain list, and an existing card is named when `add` repeats it. Over MCP, an unknown board lists the ones there are.
- **Comments wake a stopped session.** A comment on a card a Claude session holds wakes it by itself.
- **Sync behind an antivirus.** Sign-in and sync trust the certificates of the system. Archiving a board travels
  both ways.
- **References of any kind.** A card's proof of delivery no longer depends on one tool.
- **Cards can be dragged in the Windows app.** The app window kept every drag for itself, so cards could only be dragged
  in the browser. Files dropped on a card work the same way.
- **A top bar in two halves.** On the left, what changes the screen: board, view and filters, now in the same line. On
  the right, information and settings: sync, links, archived and background. Narrow windows show the settings as icons.
- **New board in every folder.** Hovering a folder shows an empty tile after its boards, like the one in Other.
- **One dot, one tooltip.** Each signal dot of a card says only what it means.
- **The version in the window title.** The app window shows its name and version, such as "AnyBoard 1.12.2".
- **A smaller due date.** The date and time of the card form take only the room they need.

## 1.12.1
- **What you type stays.** A redraw of the board, from an agent's update or your own last card, no longer takes the open
  "Add a card" form: its text, focus and caret stay. Before, the letters typed after it was gone ran as shortcuts.

## 1.12.0
The board as the agents' memory, on top of what 1.12.0-rc.1 and 1.12.0-rc.2 brought (below).
- **The right card, on its own.** A session starts, and comes back from a summary, with the card it works on: goal, next
  step and open items, in at most 1,500 characters. The board comes from the session's work, not from the folder.
- **The card follows the work.** Commits and finished subagents enter the card's history by themselves, and a card that
  fell behind (3 commits or 3 days without an update) says so on the board, on the card and to the agent.
- **Find the way.** `where` shows your card and what is around it, `list` opens a column or the subcards of a card, and
  `search` brings the most likely cards first, in short pages, with similar ones when nothing matches. `show` finds a
  card of another board.
- **Finish and take the next.** `finish` ticks the items, saves the next step, releases the card and shows the next one
  ready; `next --claim` takes it.
- **Comments reach the agent.** `watch` tells a session each new comment on the cards it holds, and the end of a turn
  checks that none was missed.
- **Today.** One screen for every board, with what waits for you, what is in progress, what fell behind and what was
  finished today; For you and Deadlines are now filters in it. `devboard today` answers the same in the chat, for every
  board or one (`--board`), and a column marked Ideas and future stays out.
- **Less text to read.** A session starts pointed at `where`, `today` and `search`; `summary` only counts the done cards
  past 10; `search` takes several words without quotes; `show` cuts a card text past 2,500 characters, keeps its open
  items and prints it whole with `--full`. It tells the next step of each open subtask and skips bare claims in the news,
  and `requests` says since when each card waits, what is open and its last news.
- **The page answers at once.** Every place already seen, boards included, appears from what was loaded and refreshes
  behind; a first visit shows its shape right away. Opening a board no longer waits for the list of all of them.
- **Actions show at once.** Moving, ticking, writing, tagging or linking changes the page on the click and the server
  confirms behind; when it refuses, the page goes back to what it was and says why.
- **Folders at home.** Each folder has its own New board on hover, and a right click on a board moves it to another
  folder, a new one or back to the folder of its project.
- **The dots explain themselves.** Hovering the three dots of a card says what each means; the third also says that the
  card fell behind.
- **One count of what waits for you.** The session line, `requests` and `today` follow the same rule: open cards that are
  yours or hold an unanswered request. `requests` also lists the cards with no question and sets finished ones apart.
- **Safer for agents.** What the hook tells from a card comes in quotes, cut at 300 characters, and cannot close the
  hook's block. An answer is told as the user's only when the user signed it. `finish` without a card ends only the
  caller's own card, Done refuses a card with an open question to the person, and `apply` honours `etag`.
- **`verify` runs nothing.** The agent compares the page with its approved screen in the tool it chooses and records the
  result: `verify <card> --proof <file> [--with <tool>] [--failed]`. `check:<command>` references are gone: new ones are
  refused, and those already on cards are never run and no longer hold a card back.
- **The board at a glance.** `list` alone shows the whole board column by column, as a person sees it, in about 4,000
  characters: subcards counted under their parent, done cards only counted and archived ones left out.
- **Search by meaning.** After the exact matches, `search` lists cards with variants and synonyms of the words: tradução
  also finds traduzido and i18n.
- **Short help.** `--help` shows the everyday commands and `commands` lists every one; the session line starts with
  `today`, and `check` says which item it ticked, where the card moved and the next open item.
- **Entrance in order.** Tiles, lines and cards come in one after the other on every place, and the home asks the server
  for two things instead of one per board.
- **Open in the app.** `devboard open` and `anyboard://` links open the desktop app on a card or on Today.

## 1.12.0-rc.2
Pre-release; the plugin keeps installing 1.11.0.
- **Empty home like the Cloud.** With no boards, the home shows "Your boards will appear here" with Connect Claude Code
  and + Create a board; the dialog walks through three steps, copies a message that points the agent to `/setup`, and
  notices on its own when the first board arrives.
- **`GET /setup`.** The local server answers the Claude Code instructions for itself in Markdown: install the plugin,
  add the MCP and check it.
- **Sync every board.** Sync everything also covers boards created later, and each board can be switched off.
- **MCP in two calls.** Reads stay top-level tools and every write goes through `run`, with steps that reference
  earlier results; the old write tools answer with the new form.
- **Behind the Cloud.** Save board as template works for anyone who can edit, and templates are listed and used only
  from boards the person sees; the Cloud links in the template panels start the connection.

## 1.12.0-rc.1
Pre-release for the Cloud gateway; the plugin keeps installing 1.11.0.
- **The WSL uses the Windows app.** Inside WSL, `devboard` talks to the AnyBoard installed on Windows, with one set of
  boards and one login, and paths under `/mnt/c` and the WSL home are translated.
- **Sync in batches, without waiting.** Boards sync to the Cloud in one request, a repeated event from the same author in
  the same second is dropped, and the CLI and MCP hand the sync to a detached process instead of waiting for the network.
  The page hears Cloud changes over SSE, with a 60 s poll as fallback.
- **Connect to the Cloud from the page.** Connect opens the authorization in the browser, the flow ends on its own
  screen, and the avatar menu is one menu for local and Cloud.
- **Cards.** Create a card with date in the region's format, priority, assignee and cover; move a card from For you;
  Enter sends a message and Shift+Enter breaks the line; cards created by a person show no robot picture.
- **Page.** Menus and dropdowns share one component, the board shows where a dragged card will land, recent boards and
  the background picker on the home page, and search and buttons follow the kit.
- **Agents.** `create_board` takes no path.

## 1.11.0
- **Create a card with everything at once.** "+ Add a card" opens a form with title, description, who the card is for
  and a due date; Enter or Create adds it. Divider, Link and Import moved to the ▾ beside the button. The `add` op takes
  the description as `md`.
- **Due date with a time.** `due` takes `YYYY-MM-DD` or a local `YYYY-MM-DDTHH:MM`; `is:late` and the deadline views
  count the time when there is one. See `docs/api.md`.
- **My deadlines.** A `#/prazos` screen, with a tile on the home page, lists the open cards with a due date across your
  boards, as a list or a table.
- **Board templates.** The board name menu saves the board as a template, with its columns, cards and background
  (the automatic photo included), and New board can start from one. Saving uses `save_board_template`, which takes
  `auto_background`.
- **Move a card to another board.** Move to ends with "Other board…", which sends the card with its text, history and
  files through the new `move_board` op and archives the source card with a note pointing to the new one.
- **Archive any column.** Archive column also works on status columns.
- **Settings › Cloud shows your account.** `GET /api/cloud` returns `account` (name, e-mail, photo); the key and
  Disconnect moved into Advanced.
- **Smaller fixes to match the approved screens.** Columns are tinted with their color; a folded column takes the
  board height; images in the conversation open full screen; in Ctrl K, Enter opens the first result and Ctrl Enter
  runs the deep search; the card tabs have no counts; the 6th card color is orange; the List gets its own `#id`
  column and leaves dividers and links out.
- **Deleted messages and removed files come back.** The Files tab of a card gains an Archived section, shown while it
  holds something: each deleted message (with its thread) and each removed attachment, with Restore. The page sends the new
  `resay` and `reattach` ops; `detach` now keeps a copied file in `<board>/archived-files/<card>` instead of deleting it.
  The card lists them as `unsaid` and `detached`. See `docs/api.md`.
- **Pick the cards to import from another board.** Choosing a board in Import from another board lists its cards with
  checkboxes, and Bring adds copies of the checked ones in one batch (text, due date, tags, color, and the column when this
  board has it). The source board stays as it was, and behind the Cloud only a board you may open lists its cards. The
  picker opens in the side panel, the destination column shows a strip while it opens, and the prompt for other tools
  is short.
- **The app matches the approved screens, screen by screen.**
  - *One menu.* Every dropdown and right-click menu comes from one component, one open at a time. Items show colored
    glyphs and their shortcuts (Enter to open, Ctrl L to copy the link). Move to lists every column with its dot. The
    column menu renames the column.
  - *Icons without a box.* Menu items, links and palette rows show a colored glyph with no background. The avatar
    shows the first letter of the first and last name.
  - *One side panel.* Settings and the card picker of the import open in the same panel. Opening it closes the open
    card, and opening a card closes the panel.
  - *Cover.* A card gets a `cover` field. The cover shows on the open card and on the board card, and the open card
    has a ··· menu.
  - *Conversation.* A comment has a right-click menu: Reply, Set as description, Copy text. Go to the end sits above
    the message box.
  - *Links and subcards.* Both sit in the card in the style of the Checklist, with + Link in the header.
  - *Palette.* It opens centered over a darkened page. Alt N creates a card. A card result shows its state dot.
  - *Filters.* The panel ends with a hint line only. The advanced field sits apart from the chips. Clear is gone.
  - *List and Timeline.* The List has the columns Card, Column, Priority, Due and With. Timeline bars take the color
    of the column.
  - *Files of the card.* The tab lists Attached, Sent in the conversation and Archived, each row with a colored glyph,
    the author, the size and when.
  - *Settings as a panel.* The gear opens a side panel with General, Appearance, Cloud and Agents. Cloud shows the
    agent key section with a key glyph.
  - *Links of the board.* The Add and Cancel buttons of the form are compact.
  - *Column templates.* The strip of the card chips follows the template color, or the status color of the column.
    Saving a template asks what to keep: names and titles, or content and attachments too.

## 1.10.0
- **Connect to the Cloud from the app, no terminal.** The gear at the top right opens the Cloud settings: **Conectar ao
  Cloud** signs in with the same browser flow and the same login as `devboard login`, a switch per board puts it in the
  automatic sync, and **Desconectar** forgets the login. An indicator next to the search says whether everything went
  out (Synced, Syncing, Offline with the changes waiting) and tries again on request. `BROWSER`, when set, now picks the
  browser that `login`, `serve --open` and the app open. See `docs/api.md`.
- **Timeline.** A third view next to Board and Table: 21 days from five days before today, one row per card with a due
  date, the bar running from due date minus estimate to the due date, colored by state.
- **Comments with rich text, mentions and reactions.** A formatting bar in the message box (bold, italic, strike, code,
  lists, link, image, mention, board, emoji), `@[label](user|agent|board:id)` mentions that notify a person when an
  agent writes them, and emoji reactions on messages and replies (`react` event, synced like any history line).
- **Ctrl K does more.** The palette opens under the search bar, offers New card, Filter the board and Go to column for
  what you type, and Enter with nothing selected runs a deep search through comments, events and attachments, saying
  who wrote what it found.
- **Filters for people.** The board and table filter becomes a Filters panel with clickable due date, owner, tag,
  priority and state, a regex field and the query in CLI syntax. The query language gains `re:<regex>` and `has:due`.
- **Card links across boards and an editable description.** `related` (`<board>:<card>`) with `relate`/`unrelate` in
  the CLI, page and MCP; the description can be edited, and an older version set back.
- **More on the board.** Colored, editable tags; divider and link cards (`--kind divider|link`, `--url`); card color in
  the drawer; a right-click menu on cards; collapse a column (only for you); archive and restore columns, with an
  Archived panel; board Links with team favorites on top (`bookmarks`); column templates that create a column with its
  cards (`templates`, `template`); import from another board in the Add menu, with a ready prompt for other tools; My
  deadlines in the profile menu. A card created on the page is for you and opens in the drawer.
- **The app idles cheaply.** Animations pause when the window is out of focus or nobody touches it for a few seconds,
  cutting the CPU of an idle app from about 140% of a core to a few percent.
- **The page no longer breaks** when a shortcut changes the route while the previous one is still loading (`g u`, then
  `g h`).
- **Behind AnyBoard Cloud, links and search show only the guest's boards.** Linked cards of a board the guest cannot
  open, MCP `search` and the deep search no longer reach other boards; `devboard search` honours `--board`. Update any
  server that runs `serve --behind`.
- **The skill connects an agent to the person's AnyBoard Cloud account.** It shows `claude mcp add --transport http
  anyboard https://anyboard.ocerne.org/mcp` and how to send a local board there with `devboard login` and `devboard sync`.
- **For you behind AnyBoard Cloud shows only your boards.** With `serve --behind`, For you (`user`) opens for every
  guest and is built only from the boards in `X-AnyBoard-Boards`: its cards, history, requests, change token, home row
  and attachments. A card of another board answers 404. Guests write on the card's own board, never through For you
  (403), and MCP opens `user` only to whoever may open every board. Update any server that runs `serve --behind`.

## 1.9.1
- **The color stripes reach the corners.** The line on top of a column and the stripe of a colored card are now straight
  bands that run from edge to edge, trimmed by the rounded corners, instead of stopping short of them.

## 1.9.0
- **Sync keeps itself.** A board synced once with `devboard sync` goes on its own from then on: the app and `serve`
  send every minute what changed (retrying 30 seconds after a failure), and without them what an agent writes goes up
  right after the command or MCP call.
- **`batch`: several MCP calls in one.** An agent sends a list of `{tool, arguments}` and gets every answer back
  together, so a round of work takes fewer round trips and tokens.
- **An agent creates boards on AnyBoard Cloud.** `create_board` over a remote MCP connection works when the gateway
  grants it for the account that is connected, as it does on your own machine.
- **Behind AnyBoard Cloud, nothing a guest sends runs or reads files on the server.** MCP `verify`, which runs the
  card's `check:` commands, is refused to remote callers; an attachment is served only when its bytes are stored in
  the data root; a sync push drops attachments that point to a path and links to boards the sender cannot open.
  Update any server that runs `serve --behind`.
- **`devboard login`, `logout` and `login --status`.** Signs in to AnyBoard Cloud with your account in the browser
  (OAuth 2.1, loopback redirect, PKCE). `sync`, `serve` and the app then sign with that login when no agent key is
  given, and renew the access token on their own. See `docs/api.md`.
- **A checklist before work.** `claim`, `set --start` and `add --start` refuse a card with no checklist item (and no subtask) and show
  how to write one: `set <card> --item "<what delivery means and how to check it>"` (repeatable; MCP: `items` in a
  `set` op; `add --start` takes a `--md-file` with items, and an `add` op with `started` an `md` with items;
  `no_checklist` on an `add` or `set` op gives the reason).
  `--sem-checklist "<why>"` goes on without one and logs the reason as a `no_checklist` event. `claim`
  shows the checklist with the briefs. Final and Done refuse a card with an open item unless `diverge --item <n>`
  names it; a person moving the card on the page gets a warning instead of the refusal. MCP `claim` signs as its
  writer, and takes `no_checklist`.
- **Every question also reaches the chat.** `ask`, `diverge` and `apply` with an `ask` op end with
  `Repita no chat: <question>`, and the skill forbids a question only on the card. A question asked from an agent
  session records the session; the hook recalls each one still open on the session's next prompt, once.

- **Back to the session, from anything an agent wrote.** Every event an agent writes from an agent session (claim,
  note, set, check, move, ask, reply, attach and the rest) records the session as `session` and the app's id of it
  as `host`, read from `CLAUDE_CODE_HOST_SESSION_ID` or `CLAUDE_CODE_REMOTE_SESSION_ID`; writes from the page record
  neither. On the page, the agent's avatar on the card, "Back to the session" in the card's panel, and the back
  button on a message, a question, an answer or a history line open that session: a session of the Claude desktop app
  opens in the app; a claude.ai/code session opens in the app or the browser; a terminal session copies
  `claude --resume <id>` (or `codex resume <id>` for Codex). The API gives each event, message and answer a `back`
  link, and `show` (CLI and MCP) prints it. The database moves to schema 3 on its own; events written before keep no
  way back.
## 1.8.0
- **License: AGPL-3.0.** From 1.8.0 the code is AGPL-3.0-only, like AnyFeedback; 1.7.0 and earlier stay MIT, with a commercial license available; pull requests accept the CLA.
- **`anyfeedback:` proofs read the canvas.** `verify` logs the artboard, page and file briefs and the divergences
  `anyfeedback verify` returns; a divergence the person has not accepted keeps the reference unproven.
- **Card briefs.** A card carries a hidden brief (`add --brief`, `set --brief`, `brief <card> --replace ... --with ...`
  to edit one part; past 800 characters it warns). `claim`, `brief <card>` and `verify` show the briefs of the board
  (`brief --set` with no card), the parents and the card. MCP: `brief`, `diverge` and `verify` tools.
- **Divergences wait for the person.** `diverge <card> "<item>: <why>"` asks the person; the card cannot enter Final or
  Done while one is unanswered.
- **Delivery proved against the approved reference.** `set --ref` gives a card references (`anyfeedback:<canvas>/<artboard>@<url>`
  or `check:<command>`); `verify <card>` runs them, attaches each result and logs a `verified` event. A card with
  references enters Final or Done only when each has a passing run since its last change; a card without references
  works as before.
- **Planning leaves a card free.** In an agent session, `set --next`, `--title`, `--priority` and `move` no longer
  claim the card; notes, checklist ticks, attachments, `--start`, progress, blocks and waits still do.
- **The skill teaches how to organize a board:** one card per stage, a parent per front, cards in their final state.
- **`devboard sync`.** A local board syncs with AnyBoard Cloud with an agent key: offline work waits and goes out
  when the connection is back, and the other copies' changes come in. `serve` and the app do it on their own with
  `DEVBOARD_CLOUD_URL`, `DEVBOARD_CLOUD_KEY` and `DEVBOARD_CLOUD_BOARDS`. See `docs/api.md`.
- **`sync --cloud --key --status`.** The Cloud and the key can come as flags; `--status` counts the events still waiting
  to go out. Cards merge field by field: the newer write wins a field both copies changed, and a `conflict` event keeps
  the value that lost.
- **MCP behind a gateway.** With `serve --behind`, `/mcp` answers the gateway's agents as the person in
  `X-AnyBoard-User`, limited to the listed boards and to what the role allows. See `docs/api.md`.

## 1.7.0
- **The conversation is a chat with threads.** Reply, Quote and Delete show on hover and in a right-click menu on
  each message. Reply opens the thread right under the message; on an open request the answer box sits in that thread.
- **Messages can be deleted.** The `unsay` op removes a message and its thread from the card, the inbox and the
  requests; the history keeps the event and the message number is not reused.
- **Spent counts agent sessions.** A card's detail has `worked`, the seconds agents held it (claim to release, or to
  their last action when a claim runs out). The Spent chip shows the typed time plus that, and its tooltip splits them.
- **Card panel.** Chips stay on one line, cut with an ellipsis and shown whole on hover; priority is High, Medium or
  Low; tags are added and removed on the card.

## 1.6.0
- **`serve --behind`.** The server can run behind a gateway such as AnyBoard Cloud: a shared token in
  `DEVBOARD_BEHIND_TOKEN`, the person and their role (viewer, commenter, editor) in headers, only the listed boards
  visible, writes signed with the person, and no agent terminal or MCP. See `docs/api.md`.
- **The page is written in Rust.** The board page now runs as WebAssembly built from `page/`, with the same
  screens, keys and behaviour as before; the JavaScript files are gone. The whole of AnyBoard (CLI, server, MCP,
  desktop app and page) is now one language.
- **The command is `devboard`.** Help, hints, errors and the page now name it `devboard` instead of `devboard.py`;
  `python3 .../devboard.py` keeps working for older instructions.
- **The timeline is cut in SQLite.** `history` and the page's history read only the events they show.
- **Tools in Rust.** The agent icons come from `cargo run --example make_agent_icons`, and the launcher and plugin hook
  tests run inside `cargo test`, which also checks that the committed page matches `page/`; `cargo run --example build_page` rebuilds the page.
- **Output no longer imitates Python.** Messages quote names with double quotes (`card "3" not found`), values
  print as JSON (`true`, `null`), file errors read `<path>: <message>`, and JSON the CLI and the server write is plain
  JSON (the server's compact form has no spaces after `,` and `:`). Boards, history and etags carry over unchanged:
  card files are written byte for byte as before, so an etag an agent holds stays valid. Scripts that matched the old
  text (`'3'`, `None`, `[Errno 2]`) need the new form. Data folders of devboard 0.x still convert with `devboard migrate`.
- **Browser tests on AnyE2E.** The page tests are Playwright specs in `e2e/specs`, run with `npx anye2e run --all`;
  Python is no longer needed to develop AnyBoard's page. `node docs/make-screenshots.mjs` rebuilds the screenshots.

## 1.5.0
- **Subtasks.** `add`/`set --parent <card>` makes a card a subtask of another (one level). The parent shows its
  subtasks and counts them, its progress is the mean of its checklist items and subtasks, and it counts as
  started once a subtask moves. `search parent:<card>` lists them. On the page, a subtask links to its parent and
  the parent lists its subtasks in the Conversation tab.
- **Columns per board.** `devboard column` adds, renames, reorders and removes columns. A column stands for a
  status or for none; the default column of a status gets its cards on their own (a rename), the others only get
  cards moved there. Each column can name the next one and the condition to get there, and `devboard advance`
  moves a card along. The page, the MCP tools (`columns`, `column`, `advance`) and search follow the columns.
- **Your reply in a thread reaches the agent.** When you answer in the thread of a message that is closed, or of
  your own message, the message opens again in the agents' inbox (and the hook) with your last answer; the
  agent's reply closes it. Answering an agent's request still closes it and hands the card back.
- **The desktop app speaks the system language.** Without `DEVBOARD_LANG`, the app takes the language of the
  Windows session, so the board, the tray menu and the notice button follow it.
- **Threads on messages.** A message takes any number of replies: the first one closes it (and hands a request
  back, as before), later ones continue its thread. `reply` on an answered message adds to the thread instead
  of failing, and each message carries `replies` (all answers in order) next to `reply` (the first). On the
  page, Reply opens a box under the message, and a thread of more than two answers folds into one line
  ("3 replies · last 2 h ago") that opens on click.
- **The card panel is a conversation.** One bar holds the title (full text on hover) and the actions; under it,
  chips show the column, who the card is for, open requests and each filled field, and every chip edits with one
  click (`+ Priority`, `+ Due` and More add the rest). The Conversation tab starts with the description and its
  checklist, then messages and history in one timeline by day, with the open request highlighted and answered in
  place, a Quote button on each message, markdown (lists, bold, italic, code, links, quotes) and a pill that jumps
  to the end. The panel is wider (760 px).
- **The notice opens the card.** On Windows, with the desktop app installed, AnyBoard itself shows the notice when
  an agent hands you a card (its name and logo, an Open card button) and starts in the tray if it was closed;
  a click opens that card in the app. Without the app the notice works as before. `DEVBOARD_APP` points to
  another copy of the app.

## 1.4.0
- **Backup in git.** `devboard backup --to <folder>` writes the boards as text into a git folder and commits
  (and pushes, with a remote); the page and the desktop app repeat it within a minute of any change.
  `devboard backup` runs it now and `--off` stops it.
- **Big boards stay smooth.** On a board with more than 150 cards the page lets the browser skip laying out and
  painting the cards off screen (and their animations); smaller boards render as before.
- **First run.** While there is no board, the home shows how to connect an agent (the Claude Code plugin and
  this server's MCP address, with copy buttons) and a field that creates the first board and opens it
  (`POST /api/boards`).
- **Home groups by hand.** Right-click a board on the home page to put it in a group of your choice, or back to
  the automatic group (its repository folder). Scripts set it with `POST /api/boards/<id>/group` `{"group": "..."}`.
- **Send a card to an agent.** The robot button on a card opens a new terminal in the board's repository folder
  running the agent with the card as its request (`DEVBOARD_AGENT_CMD`, default `claude`;
  `POST /api/b/<board>/cards/<card>/agent`).

## 1.3.0
- **MCP server.** `devboard mcp` (stdio) and `POST /mcp` on `devboard serve` and the desktop app expose the board as
  twelve tools (`boards`, `summary`, `show`, `search`, `inbox`, `requests`, `update`, `ask`, `reply`, `claim`,
  `release`, `create_board`) plus the agent guide as a resource. Each tool runs the CLI command, so rules, history
  and claims match the command line; writes are signed with the MCP client's name when no agent is set.
  [docs/api.md](docs/api.md) shows how to connect it and documents the HTTP API.
- **Cards claim themselves in Claude Code.** The hook names each session (`DEVBOARD_AGENT=claude-<session>`,
  `DEVBOARD_SESSION`) through `CLAUDE_ENV_FILE`. A write on a card from that session claims it when nobody holds
  it, each prompt renews the session's claims, Done releases the card, and a new `SessionEnd` hook releases the
  rest. Claim events from a session carry `session`. Outside a session nothing changes.
- **Desktop app: waiting questions in the tray.** The tray icon is the logo's white squares and gets a red dot while
  agents wait for you; its tooltip says how many, and a click opens For you. The page's home button is the same mark.

## 1.2.0
- **devboard is now AnyBoard**, part of the Any* family: new logo, the page, the app and the README carry the new
  name, and the repository moved to `mindtec-victorf/anyboard` (the old address redirects). Nothing you type changes:
  the command is still `devboard`, with the same variables, data folder and plugin name.
- **Desktop app.** devboard in its own window for Windows, macOS and Linux (Tauri 2), with installers on the release
  page. It reads the same data folder as the CLI, lives in the tray (closing hides it, a click brings it back, a
  second launch focuses it), can start with the system, and opens links to other sites in your browser.
- `devboard::server::spawn` serves the board on a free port from a thread of its own, for apps that embed it.

## 1.1.0
- **A new page.** Glass columns over a landscape, compact cards with a status pill, a card drawer (General,
  Messages, Files, History), a sortable table, a home grouped by project folder and the For you board. Light and dark
  themes, motion that respects reduced motion, and Inter embedded so the page works offline.
- **Keyboard first.** `Ctrl K` palette (jump to any board or card, run actions), `/` filter, `j`/`k`/`h`/`l` and the
  arrows, `Enter`/`Esc`, `1`–`5` move a card, `a` assign, `m` message, `g h`, `g u`, `?`.
- **One query language** for the page filter, `devboard search "<query>"` and `GET /api/search`:
  `for:me is:blocked tag:x p:high col:doing claimed:<agent> board:<id> has:files` plus free text.
- **Live updates** over Server-Sent Events (`GET /api/events`), including card texts edited by hand; the page falls
  back to polling. `summary --watch` and `inbox --watch` keep printing as things change.
- **For you:** drag to reorder (your order only) or to another column; drop on Done to deliver the source card, with
  a question first when an agent holds it. Answers to requests take files picked, pasted or dropped.
- **Backgrounds** per board: eight Pexels landscapes downloaded on first use and cached in `<home>/_backgrounds/`
  (gradients without network), gradients, or your own image.
- **Cards in two parts:** the task on top (id, counters, priority/due/state dots, title, status, tags) and who has it
  below (avatars of every agent on the card and you, who holds it, time to the due date, the agent's question as a
  chat bubble, and a time bar of `spent` against the estimate). New card field `spent` (`set <card> --spent 12h37`).
- **Under the hood:** the page writes through `POST /api/ops`, one validated batch per action; archive, background
  and For you order are events in the history too. `apply` and every 0.7 output are unchanged.

## 1.0.0
- **One Rust binary on SQLite.** The same commands, flags, exit codes and output as 0.7, checked case by case
  against 0.7.0 (`tests/golden`). Reads are several times faster; the hook costs a few milliseconds.
- **Data:** boards, cards and history move into `devboard.db`. Card texts (`cards/<id>.md`) and attachments stay
  where they were. The first command imports a 0.x data folder without losing anything; old files are kept in
  `_legacy-0.x/`. Files a 0.x install writes later are imported on the next command; a history that diverges goes to
  `_legacy-0.x/conflicts/` and `validate` lists it.
- **New commands:** `migrate [--dry-run]`, `export --format files [--to DIR] [--yes]` (back to the 0.7 layout),
  `rebuild` (recompute messages, claims and attachments from the history) and `version`.
- **Shared data folders** (network shares, synced folders, Windows + WSL on `/mnt/c`) are detected and use a
  rollback journal with a folder lock; `DEVBOARD_SHARED=1|0` forces the mode.
- **Install:** the plugin launcher `scripts/devboard` downloads the binary for this machine from the GitHub release
  and checks its SHA-256 before running it (`DEVBOARD_BINARY` skips the download). `install.sh` and `install.ps1`
  no longer need Python. `skills/devboard/scripts/devboard.py` stays as a small entry point, so instructions that
  call `python3 .../devboard.py` keep working.
- **Differences from 0.7:**
  - `ask` on a rollout board exits 2 with the read-only message, and `requests` on a rollout board prints
    `nothing waiting for the user`; 0.7 crashed (exit 1).
  - `BOARD_ACTOR=""` falls back to `agent`; 0.7 refused every write.
  - `--help` and usage errors come from a different parser: same exit codes, different wording.
  - `apply` on a file that is not JSON keeps `<file>: invalid JSON (` but gives a different reason after it.
  - `hint` and `setup-agent` print `bash <launcher>` (or `devboard` when installed on the PATH) instead of
    `python3 <path>/devboard.py`.

## 0.7.0
- Linked cards: a board can show cards of other boards next to its own, for example a delivery board.
  `devboard link-card --board <id> <board>/<card> ...` adds the links, and `unlink-card` removes them.
  board.json keeps only the references (`"links"`); nothing is copied.
- A linked card (`<board>:<card>`) shows its source card's status. Status, notes, checklist, messages,
  requests and files written through the delivery board, from the page or the CLI, go to the source card,
  and its history stays there. A manual reorder is not passed on, so the source board keeps its order.
- A source card that is gone shows in Blocked until it is unlinked, and `validate` reports it. `link-card`
  refuses missing cards, cards of the same board, and the `user` and rollout boards. `show` prints the source.

## 0.6.1
- No `bin/` folder: claude.ai-hosted marketplaces refuse plugins that ship one. The launcher moved to
  `scripts/devboard` (`install.sh` links it as before); the hooks run it with `bash`; in Claude Code the
  skill calls `devboard.py` by its full path.
- No `.cmd` in the repo (antivirus flags them): `install.ps1` writes the Windows shim itself.

## 0.6.0
- Who a card is for: `--for user|agent|agent:<name>|agent@<repo>|agent:<name>@<repo>` on `add` and `set`
  (`--para` is an alias, `--unassign` clears it), shown on the card and changeable from the page.
- Agents ask the person: `devboard ask <card> "text"` assigns the card to the user until they answer on the page;
  the answer hands the card back to the agent that asked. `devboard requests` (`--all` for every board) lists them;
  `apply` takes an `ask` op.
- The automatic **For you** board (`user`, read-only, built on each read): every open card from every active board
  that is for the user or waits for their answer. It comes first on the home screen while it has cards. The board
  id `user` is now reserved.
- Desktop notice when an agent hands something to the person (Windows toast, macOS Notification Center,
  `notify-send`), or any command in `DEVBOARD_NOTIFY_CMD`; `DEVBOARD_NOTIFY=0` turns it off.
- The Claude Code hook also runs on every prompt and tells the agent only what is new: messages from people,
  cards assigned to it, and the person's answers to its requests.
- Manual order: drag a card up or down inside its column (`rank`; `move --rank` in the CLI). A reorder inside the
  card's own column does not pin it there.
- Columns scroll on their own, so a long column no longer stretches the page.

## 0.5.0
- Agent icons on claims and in the history, picked from the first word of the agent's name (Claude, Gemini,
  GitHub Copilot, Cursor; Codex and unknown names get a neutral icon). Built by `docs/make-agent-icons.py`
  from Simple Icons (CC0) at a pinned version.

## 0.4.1
- French, German, Italian, Japanese and Simplified Chinese; default column names follow the page language.
- A test checks that every translation keeps the placeholders and the markup of the English text.
- Font stack falls back to the system's Japanese and Chinese fonts.

## 0.4.0
- Logo and favicon (original pixel mascot holding a kanban card), light and dark.
- Page polish: tab title with the board and waiting messages, keyboard shortcuts (`/`, `Esc`, `Ctrl/Cmd+Enter`),
  drop hint in empty columns, a flash on the moved card, relative times, focus rings, reduced-motion support.
- Languages are discovered from `web/i18n/*.json`; Spanish added.

## 0.3.0
- Agents claim cards: `claim` (renew by claiming again, expires after `--ttl`, `--force` logged), `release --note`
  for handoffs, `who`; shown on the page, in `summary` and in the session-start line. Writes on a card held by
  another agent warn instead of failing.
- Windows: `msvcrt` lock, `devboard.cmd`, `install.ps1` (`irm … | iex`); the hook finds `python3`, `python` or `py`.
  CI on Linux, macOS and Windows.
- The skill ships a full working protocol (identity, inbox first, claim, record, hand off); `setup-agent` blocks carry it.

## 0.2.0
- Works with other agents: `install.sh` (CLI on the PATH, skill linked for Codex and Copilot, blocks for
  Codex and Gemini) and `devboard setup-agent <codex|gemini|cursor|copilot|agents>`.
- `devboard hint` defaults to the current folder.

## 0.1.0
- First public release: board, home screen, async messages, attachments, rollout ledgers, SessionStart hook,
  translatable UI.
