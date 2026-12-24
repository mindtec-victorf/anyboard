# Bringing work into a board

## Starting from an existing progress file

Read the file once, write one `apply` file with an `add` per stage (title, next action,
blocked/waiting, estimate, due) and run it. From then on, update the board and stop editing the file.

## Importing a board from another tool (Unidade, Trello)

One `import` (CLI `devboard import <file> --board B`, MCP: the `import` step of `run`, with `data`) writes columns and
cards into an existing board; it checks everything first and writes nothing when one entry is wrong.

```json
{"columns": [{"title": "Em revisão", "status": "doing", "color": "#7b61ff"}],
 "cards": [{"title": "Roteiro do vídeo", "content": "markdown body", "due": "2026-12-20",
            "tags": ["vídeo"], "column": "em-revisao",
            "comments": [{"by": "Ana", "ts": "2026-12-01", "text": "Luz do forno às 5h?"}],
            "subcards": [{"title": "Agendar gravação", "subcards": []}]}]}
```

- A column's key is its `key`, else its title in lowercase with `-` (`Em revisão` → `em-revisao`);
  `status` is todo, blocked, doing, final or done (null or absent on a new column: free).
- A card's `column` is a base status or a column key; cards get the next free numeric ids, subcards
  nest to any depth, comments become notes on the card (`Ana (2026-12-01): …`).
- Unidade: read the project with its MCP connector (projects, then each demand with its checklist,
  comments and due date); its lists become columns, demands become cards, sub-demands subcards.
- Trello: read the board through its MCP or `GET https://api.trello.com/1/boards/<id>?lists=open&cards=open&actions=commentCard`
  (or the board's JSON export); lists become columns, cards keep `name` → title, `desc` → content,
  `due` (first 10 characters) → due, label names → tags, checklists as `- [ ]` lines in content,
  `commentCard` actions → comments.
- Show the person the counts the tool returns and open the board.
