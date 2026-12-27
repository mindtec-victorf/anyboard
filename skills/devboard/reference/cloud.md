# AnyBoard Cloud and MCP

## AnyBoard Cloud: the person's account

When the person wants their boards with a team, on the web (`https://anyboard.ocerne.org/user/boards`) or on
another machine, connect this agent to their account:

```bash
claude mcp add --transport http anyboard https://anyboard.ocerne.org/mcp
```

Their browser opens; they sign in with the code sent to their e-mail and authorize. No key. The `anyboard` MCP tools
then read and write the boards of their space as them (see Over MCP, below). They sign up at `https://anyboard.ocerne.org/cloud/`.

To send a local board there, the person signs in once with `devboard login` (or **Conectar ao Cloud** under the gear
of the page), then `devboard sync --board <id>` sends it; from then on it syncs on its own. An agent key they create
under Minha conta › Criar chave, set by them in `DEVBOARD_CLOUD_KEY`, works in place of the login. Never ask for the
e-mail code, a token or a key in the chat.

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
