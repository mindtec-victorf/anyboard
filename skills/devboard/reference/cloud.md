# AnyBoard Cloud and MCP

## AnyBoard Cloud: the person's account

You never talk to the Cloud: you use the boards of this computer, and the app syncs them. The Cloud refuses agents, with a
key or over MCP. When the person wants their boards with a team, on the web (`https://anyboard.ocerne.org/user/boards`)
or on another machine, pass them these steps:

1. **Install the app.** Windows: the `-setup.exe` of https://github.com/mindtec-victorf/anyboard/releases/latest. It is
   not signed yet, so Windows asks to confirm (*More info → Run anyway*). Linux: the `.AppImage` or `.deb` of the same
   page. There is no Mac installer.
2. **Connect it once.** In the app, **Conectar** (*Connect*), then **Permitir** in the browser.
   Without the app, `devboard login` does the same. They sign up at `https://anyboard.ocerne.org/cloud/`.
3. **Ask in the chat.** You go on with the local board, and it syncs on its own.

`devboard sync --board <id>` sends a board for the first time; from then on it goes by itself. Never ask for the e-mail
code, a token or a key in the chat.

## Over MCP

The MCP tools that read take one call each and never write: `boards`, `summary`, `where`, `list`, `show`,
`search`, `inbox`, `requests`, `today`, `activity`, `brief`, `columns`, `tags`, `bookmarks`, `column_templates`. Every write goes through `run`,
one call with steps in order, each `{tool, arguments}`: `update` (the ops of `apply`), `claim`, `release`, `finish` (`did`, `next`, `proof`, `unproven`, `proves`, `note`), `next` (`claim: true` takes it), `ask`, `reply`,
`diverge`, `brief` with `set`, `bookmarks` with `add`, `column`, `advance`, `tag`, `archive`, `restore`, `import`,
`column_template`, `verify`, or a read. `create_board` stays a tool of its own. A round is two calls:

```json
{"name": "summary", "arguments": {"board": "checkout", "all": true}}
{"name": "run", "arguments": {"board": "checkout", "steps": [
  {"tool": "claim", "arguments": {"card": "3"}},
  {"tool": "update", "arguments": {"ops": [{"op": "note", "card": "3", "text": "score API wired"}]}},
  {"tool": "finish", "arguments": {"card": "3", "did": [1], "next": "tune the threshold"}}]}}
```

`board` of the run is the board of every step. A step argument `{"$ref": n, "path": "/json/pointer"}` takes what
step n (from 0) returned: reads answer in JSON inside `run` (`summary` `{board, cards}`, `list` the same
with its column or card, `show` the card, `search` `[{board, card}]`, with `found` when `deep`), so `{"$ref": 0, "path": "/cards/0/id"}` is the first card of a `summary` in
step 0. `run` stops at the first step that fails and says which; the steps before it stay done.

## Reading a file that lives on CERNE

`show` and `files` give such an attachment as `remote`, with its address on CERNE. Read it through the CERNE MCP, signed in
as the person: with `execute`, run `return (await cerne.quadros.attachment.get({ id: '<file of the address>' })).file.url`,
then download that URL, following redirects. It opens without a sign-in for 10 minutes: never write it on a card, in a
comment or in a log. Without that MCP, ask the person for the file.
