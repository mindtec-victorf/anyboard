# Bringing work into a board

## Starting from an existing progress file

Read the file once, write one `apply` file with an `add` per stage (title, next action,
blocked/waiting, estimate, due) and run it. From then on, update the board and stop editing the file.

## A list of findings kept in a table

`devboard import findings.md --section "Lista única" --parent <card> --column fichas --board B` makes one card per row of
the tables under that heading (without `--section`, of the first table).

- **The code** (`Ficha`, `Código` or `ID`) is required. The card is `<parent>-<code>`; a double code such as `M03 = U08`
  uses the first one, and search finds both.
- **Import again after the file changes:** the cards are updated by their code, never doubled. Column, notes, situation
  and what you wrote in other sections stay. Codes that left the file are listed and stay on the board.
- **Tags to search by:** `Dono`, `Gravidade`, `Tipo` and `Área`, such as `dono:infra-e-manual`. Without a `Dono` column,
  the smaller heading above the table is the owner. Severity also sets the priority.
- **Fields:** `Situação`, `Próximo`, `Prazo`, `Prioridade`. Every other column goes in the text.
- **Keep them off the board's main columns:** `devboard column fichas --title Fichas --free --later` once, then
  `--column fichas`. They stay out of `today`, and the parent shows the count.
- **Ask:** `devboard search parent:<card> tag:dono:reunioes is:open`. **Close one:**
  `set <id> --situation "corrigida em 1a2b3c4"`, then `move <id> done`.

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
- A card also takes `priority`, `for`, `situation` and `next`; `--parent <card>` puts the imported cards under one.
- A card's `column` is a base status or a column key; cards get the next free numeric ids, subcards
  nest to any depth, comments become notes on the card (`Ana (2026-12-01): …`).
- Unidade: read the project with its MCP connector (projects, then each demand with its checklist,
  comments and due date); its lists become columns, demands become cards, sub-demands subcards.
- Trello: read the board through its MCP or `GET https://api.trello.com/1/boards/<id>?lists=open&cards=open&actions=commentCard`
  (or the board's JSON export); lists become columns, cards keep `name` → title, `desc` → content,
  `due` (first 10 characters) → due, label names → tags, checklists as `- [ ]` lines in content,
  `commentCard` actions → comments.
- Show the person the counts the tool returns and open the board.
