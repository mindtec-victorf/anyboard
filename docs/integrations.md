# Connecting your own platform to AnyBoard

For whoever has their own Kanban, task list or system: AnyBoard connects to the person's AI agents, and your platform
reads and writes the same cards with two requests. How often is up to you: four times a day, or on every change.

| | On this computer | Over AnyBoard Cloud |
|---|---|---|
| Address | `http://127.0.0.1:8765` | `https://anyboard.ocerne.org` |
| Sign-in | none; a `POST` also sends `X-Board-Key`, the `key` of `GET /api/config`, read again after a 403 ([api.md](api.md#write)) | OAuth, below |

## 1. Connect the account (Cloud)

The person clicks "Connect AnyBoard" on your platform, AnyBoard opens, they sign in and authorize. It is OAuth 2.1 with
PKCE and no client secret, so any OAuth library does it from the address `/.well-known/oauth-authorization-server`:

1. Once, register your platform: `POST /oauth/register` with `{"client_name": "My Kanban", "redirect_uris": ["https://my.app/anyboard"], "sync_uri": "https://my.app/sync-now"}`; keep the `client_id`: one that nobody connects within seven days is removed, so register when the person is about to connect. With `sync_uri`, the page of yours that syncs at once, the person chooses which boards you receive and finds you in their AnyBoard settings; the Cloud says which accounts may connect one.
2. Send the person to `/oauth/authorize` with `response_type=code`, `client_id`, `redirect_uri`, `state`, `code_challenge` and `code_challenge_method=S256`.
3. Trade the `code` at `POST /oauth/token`. The access token lasts an hour; the refresh token, 90 days, and each use gives a new one.

Send `Authorization: Bearer <access token>` on every request. The connection opens the boards the person opens (with
`sync_uri`, the ones they chose and the ones you create), with the same rights: who only views a board cannot write on it. The person ends it in their account, under connected agents.

## 2. Receive what changed

```bash
curl -s "$ANYBOARD/api/b/<board>/changes?since=0" -H "Authorization: Bearer $TOKEN"
```

```json
{"board": "site", "title": "Site", "seq": 1840,
 "columns": [{"key": "todo", "title": "To do", "status": "todo"}],
 "cards": [{"id": "12", "title": "Sign-up page", "column": "doing", "status": "doing", "archived": false,
            "text": "# Sign-up page\n- [x] form\n- [ ] e-mail", "etag": "…", "by": ["claude-1"],
            "items": [{"n": 1, "text": "form", "done": true}, {"n": 2, "text": "e-mail", "done": false}],
            "messages": [], "notes": [{"ts": "2026-12-27T18:00:00-03:00", "by": "claude-1", "owner": "Ana", "text": "form ready"}]}]}
```

`since=0` gives the whole board. Keep `seq` and send it as `since` next time: only cards with news come, each as it is now,
so reading one twice is harmless. `{"id": "12", "gone": true}` is a card that left the board. `owner` is the person whose
agent wrote.

An attachment is an `attach` line of the card with `name`, `size` and `sha1`. The file stays in one place, the Cloud: keep
only its address, `GET /api/b/<board>/cards/<card>/files/<name>`, and ask for it with the token when someone opens it.
`POST` of the bytes to `/api/b/<board>/cards/<card>/files`, with `X-Board: 1` and `X-Filename`, attaches one.

A file born on your platform stays there. Send its `attach` line with `"mode": "remote"`, `name`, `size`,
`"place": "<your name>"` and `url`, the https address of the file, or of the page that
shows it, on your platform (http only on `localhost` with a port, to test). AnyBoard shows the name and where the
file is; a click opens the address in the person's browser, where your platform asks for its own sign-in and checks who
may see it. AnyBoard never downloads it. Agents get
the address in `show` and `files`, to open it through your platform's own MCP as the person. Without `url`, or with any other address, the name
shows and does not open.

The background of a board is `board.background` in `GET /api/sync/<board>?since=0`: `{"kind": "builtin" | "gradient" |
"upload", "id"}`. For `upload`, `GET /api/b/<board>/background` gives the image, and `POST` of the bytes (10 MB at most, with
`X-Board: 1` and `X-Filename: bg.png`) changes it; `id` is the first 8 hex digits of its sha1.

## 3. Send what changed

```bash
curl -s "$ANYBOARD/api/ops" -H "Authorization: Bearer $TOKEN" -H "X-Board: 1" -H "Content-Type: application/json" -d '{
  "board": "site", "by": "my-kanban",
  "ops": [
    {"op": "add", "card": "my-77", "title": "Terms of use", "fields": {"due": "2027-01-10"}},
    {"op": "move", "card": "12", "status": "done", "etag": "<the etag you received>"},
    {"op": "note", "card": "12", "text": "Approved by the client"}
  ]}'
```

All apply or none do. Give a new card an id of your own (lowercase letters, digits and `-`, up to 41). With `etag`, a card someone changed after you read
it answers 409 and nothing is written: receive again and decide. Over the Cloud, writes are signed with the person who
connected. The other ops are in [api.md](api.md).

## One round

1. Receive with the `seq` you kept.
2. Apply it to your platform, leaving out cards whose `by` has only you.
3. Send yours. On 409, go back to 1 for that card.
4. Keep the `seq` of step 1, not that of step 3: someone may have written in between.
