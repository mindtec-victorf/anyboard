use crate::cli::apply::{self, OpSet};
use crate::cli::handoff::{section, with_section};
use crate::cli::import::slug;
use crate::error::{BoardError, Result};
use crate::query::fold;
use crate::special::AnyBoard;
use crate::store::db::Db;
use serde_json::{json, Map, Value};
use std::collections::HashSet;

const PART: &str = "Ficha";

const TITLE: usize = 110;

pub struct Record {
    code: String,
    title: String,
    fields: Map<String, Value>,
    tags: Vec<String>,
    text: String,
}

#[derive(Default, Debug, PartialEq)]
pub struct Counts {
    pub new: usize,
    pub changed: usize,
    pub same: usize,
    pub gone: Vec<String>,
}

/// Returns the cells of Markdown table row `l`, trimmed; `\\|` is a bar inside a cell.
fn cells(l: &str) -> Vec<String> {
    let l = l.trim().replace("\\|", "\u{1}");
    let l = l.strip_prefix('|').unwrap_or(&l);
    l.strip_suffix('|').unwrap_or(l).split('|').map(|c| c.trim().replace('\u{1}', "|")).collect()
}

/// Returns whether `l` is the line of dashes under the heading of a table.
fn rule(l: &str) -> bool {
    l.contains('-') && l.contains('|') && l.chars().all(|c| matches!(c, '|' | '-' | ':' | ' ' | '\t' | '\r'))
}

/// Returns (level, title) of Markdown heading line `l`, or None for any other line.
fn heading(l: &str) -> Option<(usize, &str)> {
    let level = l.chars().take_while(|c| *c == '#').count();
    (level > 0 && l[level..].starts_with(' ')).then(|| (level, l[level..].trim()))
}

/// Returns the priority a severity stands for: 1 for `grave`, `critica`, `alta` and their English words, 2 for `media`, 3 for `baixa` and `leve`; None for any other.
fn weight(v: &str) -> Option<i64> {
    let v = fold(v);
    [(1, &["grave", "crit", "alta", "high", "severe"][..]), (2, &["medi"]), (3, &["baixa", "leve", "low", "minor"])].into_iter().find(|(_, w)| w.iter().any(|w| v.starts_with(w))).map(|(n, _)| n)
}

/// Returns what `text` says first, for a title: up to its first `: ` or `. ` past 20 characters, cut to `TITLE` characters.
fn short(text: &str) -> String {
    let end = text.char_indices().skip(20).find(|(i, c)| matches!(c, ':' | '.') && text[i + 1..].starts_with(' ')).map_or(text.len(), |(i, _)| i);
    crate::cli::context::clip(&text[..end], TITLE)
}

/// Returns the records of one table, given its heading `heads`, its `rows` and the owner its place in the file gives. Columns are read by their heading, without case or accents: the code (`ficha`, `codigo`, `code`, `id`, `#`), required; the title (`titulo`, `title`, `achado`, `falha...`, `item`, `nome`, else the first column with no other role); `situacao`, `proximo`, `prazo`, `prioridade` and their English words, which fill those fields; `dono`, `gravidade`, `tipo`, `area` and their English words, a tag `<heading>:<value>` per value separated by commas. A severity also sets the priority when no column does (see `weight`). The title starts with the code, and the text has every other column, and the title in full when it was cut.
fn read(heads: &[String], rows: &[Vec<String>], owner: Option<&str>) -> Option<Result<Vec<Record>>> {
    let names: Vec<String> = heads.iter().map(|h| fold(h.trim_matches(['*', '`', ' ']))).collect();
    let field = |n: &str| Some(match n {
        "situacao" | "situation" => "situation",
        "proximo" | "proximo passo" | "next" => "next",
        "prazo" | "due" => "due",
        "prioridade" | "priority" => "priority",
        _ => return None,
    });
    let tag = |n: &str| matches!(n, "dono" | "owner" | "gravidade" | "severity" | "tipo" | "type" | "area");
    let coded = |n: &str| matches!(n, "ficha" | "codigo" | "code" | "id" | "#");
    let code = names.iter().position(|n| coded(n))?;
    let titled = names.iter().position(|n| ["titulo", "title", "achado", "item", "nome"].contains(&n.as_str()) || n.starts_with("falha"));
    let title = titled.or_else(|| names.iter().position(|n| !coded(n) && !tag(n) && field(n).is_none()))?;
    let one = |row: &Vec<String>| -> Result<Record> {
        let get = |i: usize| row.get(i).map(String::as_str).unwrap_or("");
        if get(code).is_empty() || get(title).is_empty() {
            return Err(BoardError::Usage(format!("a row needs {} and {}: {}", heads[code], heads[title], row.join(" | "))));
        }
        let (mut fields, mut tags, mut text) = (Map::new(), Vec::new(), Vec::new());
        let said = short(get(title));
        if said != get(title) {
            text.push(format!("{}: {}", heads[title], get(title)));
        }
        for i in (0..names.len()).filter(|i| *i != code && *i != title && !get(*i).is_empty()) {
            if tag(&names[i]) {
                tags.extend(get(i).split(',').map(|v| format!("{}:{}", names[i], slug(v))));
                if let Some(n) = weight(get(i)).filter(|_| matches!(names[i].as_str(), "gravidade" | "severity")) {
                    fields.entry("priority").or_insert(json!(n));
                }
            } else if let Some(k) = field(&names[i]) {
                fields.insert(k.into(), if k == "priority" { get(i).parse::<i64>().map_or(json!(get(i)), |n| json!(n)) } else { json!(get(i)) });
            } else {
                text.push(format!("{}: {}", heads[i], get(i)));
            }
        }
        if let Some(o) = owner.filter(|_| !names.iter().any(|n| n == "dono" || n == "owner")) {
            tags.push(format!("dono:{}", slug(o)));
        }
        Ok(Record { code: get(code).to_string(), title: format!("{} · {said}", get(code)), fields, tags, text: text.join("\n\n") })
    };
    Some(rows.iter().map(one).collect())
}

/// Returns the records of the tables of Markdown text `md` that have a code column (see `read`): with `part`, every one under the heading of that name, a table under a smaller heading inside it belonging to the owner that heading names; without it, the first one. Fails when there is no such heading or table, and when two rows have the same first code.
pub fn parse(md: &str, part: Option<&str>) -> Result<Vec<Record>> {
    let lines: Vec<&str> = md.lines().collect();
    let (mut from, mut to, mut top) = (0, lines.len(), 0);
    if let Some(name) = part {
        let at = lines.iter().position(|l| heading(l).is_some_and(|(_, t)| fold(t) == fold(name.trim_start_matches('#').trim())));
        from = at.ok_or_else(|| BoardError::Usage(format!("no section {name:?} in the file")))?;
        top = heading(lines[from]).map_or(0, |h| h.0);
        to = (from + 1..lines.len()).find(|i| heading(lines[*i]).is_some_and(|h| h.0 <= top)).unwrap_or(lines.len());
    }
    let (mut out, mut owner) = (Vec::new(), None);
    let mut i = from;
    while i < to {
        if let Some((level, t)) = heading(lines[i]).filter(|_| part.is_some()) {
            owner = (level > top).then_some(t);
        }
        if i > from && rule(lines[i]) && lines[i - 1].contains('|') {
            let rows: Vec<Vec<String>> = lines[i + 1..to].iter().take_while(|l| l.contains('|')).map(|l| cells(l)).collect();
            if let Some(found) = read(&cells(lines[i - 1]), &rows, owner) {
                out.extend(found?);
                if part.is_none() {
                    break;
                }
            }
            i += rows.len();
        }
        i += 1;
    }
    if out.is_empty() {
        return Err(BoardError::Usage("no table with a code column (Ficha, Código or ID) and a title column".into()));
    }
    let mut met = HashSet::new();
    if let Some(r) = out.iter().find(|r| !met.insert(key(&r.code, None))) {
        return Err(BoardError::Usage(format!("{} is in the file twice", r.code)));
    }
    Ok(out)
}

/// Returns the card id of code `code` under card `parent`: `<parent>-<code>`, from the first code when it has several (`M03 = U08`), in lowercase, at most 41 characters.
fn key(code: &str, parent: Option<&str>) -> String {
    let first = code.split(['=', '+', ',', '/']).next().unwrap_or(code);
    let id = parent.map(|p| format!("{p}-")).unwrap_or_default() + &slug(first);
    id.chars().take(41).collect()
}

/// Brings `records` into board `b`, one card each, in one checked batch: a code the board does not have yet becomes a card (see `key`) under `parent`, in `column` when given; one it has gets the title, tags, fields and `Ficha` section of the file, only where they differ, and keeps everything else: its column, notes, other sections and other tags, and the situation when the file has none. Returns how many cards are new, changed and the same, and the ids of cards an earlier file brought under `parent` that this one no longer has, which stay as they are.
pub fn bring(db: &mut Db, b: &AnyBoard, records: Vec<Record>, parent: Option<&str>, column: Option<&str>, by: &str) -> Result<Counts> {
    let tb = b.writable()?.clone();
    let have: HashSet<String> = tb.card_ids(&db.conn)?.into_iter().collect();
    let (mut ops, mut n, mut met) = (Vec::new(), Counts::default(), HashSet::new());
    for mut r in records {
        let id = key(&r.code, parent);
        met.insert(id.clone());
        if !have.contains(&id) {
            n.new += 1;
            r.fields.insert("tags".into(), json!(r.tags));
            for (k, v) in [("parent", parent), ("status", column)] {
                if let Some(v) = v {
                    r.fields.insert(k.into(), json!(v));
                }
            }
            let md = with_section(&format!("# {}\n", r.title), PART, &r.text);
            ops.push(json!({"op": "add", "card": id, "title": r.title, "fields": r.fields, "md": md}));
            continue;
        }
        let (card, md, _) = tb.read_card(&db.conn, &id)?;
        let kinds: Vec<&str> = r.tags.iter().filter_map(|t| t.split_once(':').map(|t| t.0)).collect();
        let kept = card.get("tags").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).filter(|t| !t.split_once(':').is_some_and(|t| kinds.contains(&t.0)));
        let tags: HashSet<String> = kept.clone().map(str::to_string).chain(r.tags.iter().cloned()).collect();
        let old: HashSet<String> = card.get("tags").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
        let mut changes: Map<String, Value> = r.fields.into_iter().filter(|(k, v)| card.get(k) != Some(v)).collect();
        if tags != old {
            changes.insert("tags".into(), json!(kept.map(str::to_string).chain(r.tags.iter().cloned()).collect::<Vec<_>>()));
        }
        let was = card.get("title").and_then(Value::as_str).unwrap_or("");
        if was != r.title {
            changes.insert("title".into(), json!(r.title));
        }
        let text = (section(&md, PART).map(|s| md[s].trim()) != Some(r.text.trim())).then(|| with_section(&md, PART, &r.text));
        match (&text, changes.is_empty()) {
            (None, true) => n.same += 1,
            _ => n.changed += 1,
        }
        if let Some(md) = text {
            ops.push(json!({"op": "text", "card": id, "md": md}));
        }
        if !changes.is_empty() {
            ops.push(json!({"op": "set", "card": id, "changes": changes}));
        }
    }
    if let Some(p) = parent {
        for id in tb.children_ids(&db.conn, p)? {
            if !met.contains(&id) && section(&tb.read_card(&db.conn, &id)?.1, PART).is_some() {
                n.gone.push(id);
            }
        }
    }
    let planned = apply::plan(db, b, &ops, OpSet::Apply07)?;
    apply::run(db, b, planned, Some("import"), by)?;
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "# R\n\n| Ficha | Pergunta |\n|---|---|\n| X1 | outra? |\n\n## Lista única\n\n### Infra e manual\n\n| Ficha | Tipo | Gravidade | Falha e local | Prova |\n|---|---|---|---|---|\n| M03 = U08 | CORRIGIR | média, suspeita | O rascunho cria duas reuniões: `R/Book.tsx:85` | a\\|b |\n| F1 | DONO | grave | Curta | |\n\n## Fora\n\n| Ficha | Dono | O que |\n|---|---|---|\n| F1 | Kernel | CI |\n";

    #[test]
    fn a_section_gives_its_tables_with_the_owner_of_each() {
        let r = parse(FILE, Some("lista unica")).unwrap();
        assert_eq!(r.len(), 2);
        assert_eq!((r[0].title.as_str(), key(&r[0].code, Some("p3"))), ("M03 = U08 · O rascunho cria duas reuniões", "p3-m03".to_string()));
        assert_eq!(r[0].tags, ["tipo:corrigir", "gravidade:media", "gravidade:suspeita", "dono:infra-e-manual"]);
        assert_eq!(r[0].text, "Falha e local: O rascunho cria duas reuniões: `R/Book.tsx:85`\n\nProva: a|b");
        assert_eq!((r[0].fields["priority"].clone(), r[1].fields["priority"].clone()), (json!(2), json!(1)));
        assert_eq!(parse(FILE, None).unwrap()[0].title, "X1 · outra?");
        assert!(parse(FILE, Some("nada")).is_err() && parse("sem tabela", None).is_err());
        assert!(parse("| ID | Item |\n|--|--|\n| A | x |\n| a + B | y |\n", None).is_err(), "the same code twice");
    }
}
