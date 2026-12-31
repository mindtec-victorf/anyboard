use crate::error::Result;
use crate::model::time::now_ts;
use crate::store::board::{host_session, Board};
use crate::cli::context::focus;
use crate::cli::remember::all_named;
use crate::model::text::truthy;
use crate::store::db::{sql_err, Db};
use crate::store::outside;
use crate::store::read::state_of;
use regex::Regex;
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};
use std::path::Path;
use std::sync::LazyLock;
use std::time::Duration;

const LINE: usize = 200;

const LATE: Duration = Duration::from_secs(10);

static COMMIT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"\bgit(?:\.exe)?["']?(?:\s+(?:(?:-[Cc]|--git-dir|--work-tree)\s+(?:"[^"]*"|'[^']*'|\S+)|-\S+))*\s+commit\b"#).expect("commit pattern")
});

static CODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b[A-Z]{1,4}-?\d{1,4}\b").expect("code pattern"));

static MADE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\[.+? ([0-9a-f]{7,40})\] (.+)$").expect("commit line pattern"));

#[derive(Clone)]
struct Entry {
    text: String,
    sha: Option<String>,
}

/// Records the card texts a `PostToolUse` call edited without devboard, signed by agent session `session` (see `edits`; its failure does not stop the rest), and on the card that session holds what a Claude Code hook call tells: for `PostToolUse`, one entry per commit a `git commit` command made (see `commits_in`), leaving out a sha the card already has; for `SubagentStop`, one line about the subagent (see `subagent_line`), and nothing when the call names no `agent_type`, which is how Claude Code reports its own internal agents. Each entry is a `note` event signed by the agent of the claim, with `auto` (`commit`, plus `sha`, or `subagent`), `session` and, when known, `host`; the card's fields, text, column, progress, etag and claim stay as they are. The card is the one `held` returns. A commit goes too on each card its subject names (see `cited`), signed by the same agent, else by `claude-` and the first 8 characters of the session; there, the situation of the card becomes the entry, once per sha, and nothing else changes: whether the commit solved it is for whoever checks it to say. Does nothing for another event, for an empty session, when there is nothing to record or when there is no card to write on; the database is opened only when there is something to record, and for writing only when there is a card.
pub fn on_event(home: &Path, event: &str, payload: &Value, session: &str) -> Result<()> {
    if event == "PostToolUse" {
        let _ = edits(home, payload, session);
    }
    let entries = match event {
        "PostToolUse" => commits_in(payload),
        "SubagentStop" => subagent_line(payload).map(|text| Entry { text, sha: None }).into_iter().collect(),
        _ => Vec::new(),
    };
    if session.is_empty() || entries.is_empty() {
        return Ok(());
    }
    let own = held(home, session)?;
    let agent = name_of(own.as_ref(), session);
    let own = own.map(|o| (o.0, o.1));
    let named = match Db::open_quick(home)? {
        Some(db) => entries.iter().filter(|e| e.sha.is_some()).map(|e| Ok((cited(&db, session, &e.text)?, e.clone()))).collect::<Result<Vec<_>>>()?,
        None => Vec::new(),
    };
    if own.is_none() && named.iter().all(|(cards, _)| cards.is_empty()) {
        return Ok(());
    }
    let mut db = Db::open_rw(home)?;
    if let Some((bid, cid)) = &own {
        record(&mut db, bid, cid, &agent, session, entries)?;
    }
    for (cards, e) in named {
        for (bid, cid) in cards {
            let new = own.as_ref() == Some(&(bid.clone(), cid.clone())) || record(&mut db, &bid, &cid, &agent, session, vec![e.clone()])? > 0;
            let board = Board::open(&db.conn, &db.home, &bid)?;
            if new && board.view(&db.conn, &cid)?.get("situation").and_then(Value::as_str) != Some(e.text.as_str()) {
                board.set(&mut db, &cid, [("situation".to_string(), json!(e.text))].into_iter().collect(), None, &agent, None, None)?;
            }
        }
    }
    Ok(())
}

/// Returns the name agent session `session` signs with: the agent of the claim `own` it holds, else `claude-` and the first 8 characters of the session.
fn name_of(own: Option<&(String, String, String)>, session: &str) -> String {
    own.map_or_else(|| format!("claude-{}", session.chars().take(8).collect::<String>()), |o| o.2.clone())
}

/// Records, signed by agent session `session`, the card texts that tool call `payload` edited without devboard (see `Board::record_edit`): the file that `tool_input.file_path` (Edit, Write) names, or each card file that `tool_input.command` (Bash, PowerShell) names (see `names`) and that changed while the call ran, up to `LATE` before it started. Other changed files are left for `outside::record`.
fn edits(home: &Path, payload: &Value, session: &str) -> Result<()> {
    let input = &payload["tool_input"];
    let (file, command) = (input["file_path"].as_str(), input["command"].as_str().unwrap_or(""));
    if session.is_empty() || !file.unwrap_or(command).contains(".md") {
        return Ok(());
    }
    let Some(db) = Db::open_quick(home)? else { return Ok(()) };
    let cwd = payload["cwd"].as_str().unwrap_or("");
    let file = file.and_then(|f| Path::new(cwd).join(f).canonicalize().ok());
    let ran = LATE + Duration::from_millis(payload["duration_ms"].as_u64().unwrap_or(0));
    let mine: Vec<_> = outside::edited(&db, None)?
        .into_iter()
        .filter(|e| match &file {
            Some(f) => home.join(&e.board).join("cards").join(format!("{}.md", e.card)).canonicalize().is_ok_and(|p| p == *f),
            None => names(command, cwd, &e.board, &e.card) && !e.older(ran),
        })
        .collect();
    drop(db);
    if mine.is_empty() {
        return Ok(());
    }
    let agent = name_of(held(home, session)?.as_ref(), session);
    let mut db = Db::open_rw(home)?;
    for e in mine {
        Board::open(&db.conn, &db.home, &e.board)?.record_edit(&mut db, &e.card, &agent, Some(session), payload["tool_name"] != "Edit")?;
    }
    Ok(())
}

/// Returns whether shell command `command`, run in folder `cwd`, names the text file of card `card` of board `board`: the word `<card>.md`, with the folder `<board>/cards` in the command or as `cwd`. Both kinds of slash count.
fn names(command: &str, cwd: &str, board: &str, card: &str) -> bool {
    let (command, cwd) = (command.replace('\\', "/"), cwd.replace('\\', "/"));
    let word = |text: &str, w: &str| {
        let part = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_');
        text.match_indices(w).any(|(i, _)| !text[..i].ends_with(part) && !text[i + w.len()..].starts_with(part))
    };
    let folder = format!("{board}/cards");
    word(&command, &format!("{card}.md")) && (word(&command, &folder) || (cwd.trim_end_matches('/').ends_with(&folder) && word(&cwd, &folder)))
}

/// Returns the open cards the subject of a commit made in agent session `session` names: each `<board>:<card>`, and each code in capitals and digits, such as `M03`, that starts the title of exactly one open card (`M03 = U08 · ...`, any of its codes) on the boards the session works on (see `context::focus`). A code of several open cards names none.
fn cited(db: &Db, session: &str, subject: &str) -> Result<Vec<(String, String)>> {
    let mut out = all_named(db, subject)?;
    let codes: Vec<&str> = CODE.find_iter(subject).map(|m| m.as_str()).collect();
    if codes.is_empty() {
        return Ok(out);
    }
    let boards = focus(db, session, 8)?.boards;
    for code in codes {
        let mut found = Vec::new();
        for b in &boards {
            let mut st = db.conn.prepare_cached("SELECT id, json_extract(json, '$.title') FROM cards WHERE board = ?1 AND instr(json, ?2) > 0").map_err(sql_err)?;
            let rows: Vec<(String, Option<String>)> = st.query_map(params![b.id, code], |r| Ok((r.get(0)?, r.get(1)?))).map_err(sql_err)?.flatten().collect();
            for (cid, title) in rows {
                let title = title.unwrap_or_default();
                let starts = title.split_once(" · ").is_some_and(|(head, _)| head.split(['=', '+', ',', '/']).any(|c| c.trim() == code));
                if starts && b.view(&db.conn, &cid).is_ok_and(|v| state_of(&v) != Some("done") && !truthy(v.get("archived"))) {
                    found.push((b.id.clone(), cid));
                }
            }
        }
        if let [one] = found.as_slice() {
            if !out.contains(one) {
                out.push(one.clone());
            }
        }
    }
    Ok(out)
}

/// Writes `entries` on card `cid` of board `bid` as automatic notes of `agent` in session `session` (see `on_event`), leaving out a sha the card already has, and returns how many it wrote.
fn record(db: &mut Db, bid: &str, cid: &str, agent: &str, session: &str, entries: Vec<Entry>) -> Result<usize> {
    let board = Board::open(&db.conn, &db.home, bid)?;
    db.write(|ctx| {
        let mut known: Vec<String> = ctx
            .tx
            .prepare("SELECT json_extract(line, '$.sha') FROM events WHERE board = ?1 AND card = ?2 AND kind = 'note' AND json_extract(line, '$.auto') = 'commit' AND json_extract(line, '$.sha') IS NOT NULL")
            .and_then(|mut st| st.query_map(params![bid, cid], |r| r.get(0)).and_then(|rows| rows.collect()))
            .map_err(sql_err)?;
        let mut wrote = 0;
        for e in entries {
            let mut extra = vec![("auto", json!(if e.sha.is_some() { "commit" } else { "subagent" }))];
            if let Some(sha) = e.sha {
                if known.iter().any(|k| k.starts_with(&sha) || sha.starts_with(k.as_str())) {
                    continue;
                }
                extra.push(("sha", json!(sha)));
                known.push(sha);
            }
            extra.push(("session", json!(session)));
            if let Some(h) = host_session() {
                extra.push(("host", json!(h)));
            }
            board.append_event(ctx, cid, agent, "note", None, Some(&e.text), extra, None)?;
            wrote += 1;
        }
        Ok(wrote)
    })
}

/// Returns (board, card, agent) of the active claim made from agent session `session`; with several, the card that session worked on last, a claim counting when it was first taken; renewals, automatic entries, notes, messages and attachments do not count. None when the session holds no card or there is no database. Reads only, waiting at most 150 ms for a busy database.
fn held(home: &Path, session: &str) -> Result<Option<(String, String, String)>> {
    let Some(db) = Db::open_quick(home)? else { return Ok(None) };
    db.conn
        .query_row(
            "SELECT c.board, c.card, c.agent FROM holds c WHERE c.session = ?1 AND c.until_ts > ?2
             ORDER BY (SELECT coalesce(max(e.seq), 0) FROM events e WHERE e.board = c.board AND e.card = c.card
                       AND json_extract(e.line, '$.session') = ?1 AND (e.kind = 'claim' OR json_extract(e.line, '$.auto') IS NULL)
                       AND e.kind NOT IN ('note', 'message', 'reply', 'react', 'unsay', 'resay', 'reword', 'attach', 'detach')
                       AND (e.kind <> 'claim' OR e.ts = c.since)) DESC LIMIT 1",
            params![session, now_ts()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .map_err(sql_err)
}

/// Returns one entry `commit <short sha>: <subject>` per line `[<branch> <short sha>] <subject>` in the output of a tool call whose `tool_input.command` runs `git commit`, in order. The output is `tool_response`: a text, or an object whose text values (`stdout`, `stderr`) are all read. A call that ran no `git commit`, or whose output has no such line (a commit that failed or ran quietly), gives none.
fn commits_in(payload: &Value) -> Vec<Entry> {
    if !payload["tool_input"]["command"].as_str().is_some_and(|c| COMMIT.is_match(c)) {
        return Vec::new();
    }
    let texts: Vec<&str> = match &payload["tool_response"] {
        Value::String(s) => vec![s.as_str()],
        Value::Object(o) => o.values().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    };
    texts
        .iter()
        .flat_map(|t| t.lines())
        .filter_map(|l| MADE.captures(l.trim()))
        .map(|m| Entry { text: format!("commit {}: {}", &m[1], &m[2]), sha: Some(m[1].to_string()) })
        .collect()
}

/// Returns the line about a finished subagent, `subagent <agent_type>: <first line with text of last_assistant_message>`, cut to 200 characters with `…` as the last one when it is longer; a missing message is left out. None when the call has no `agent_type`.
fn subagent_line(payload: &Value) -> Option<String> {
    let get = |k: &str| payload[k].as_str().unwrap_or("").lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("").to_string();
    let (kind, said) = (get("agent_type"), get("last_assistant_message"));
    if kind.is_empty() {
        return None;
    }
    let mut line = format!("subagent {kind}");
    if !said.is_empty() {
        line.push_str(&format!(": {said}"));
    }
    if line.chars().count() > LINE {
        line = line.chars().take(LINE - 1).chain(['…']).collect();
    }
    Some(line)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Returns the texts of the entries a Bash call with `command` and `stdout` gives.
    fn texts(command: &str, stdout: &str) -> Vec<String> {
        commits_in(&json!({"tool_input": {"command": command}, "tool_response": {"stdout": stdout, "stderr": "", "interrupted": false}})).into_iter().map(|e| e.text).collect()
    }

    #[test]
    fn commits_are_read_from_the_output_of_git_commit() {
        let out = "[feat/x 1a2b3c4] feat: one\r\n 1 file changed\n[detached HEAD 5d6e7f8] two\n[main (root-commit) 9a8b7c6] three\n";
        assert_eq!(texts("cd /x && git add -A && git commit -m a", out), ["commit 1a2b3c4: feat: one", "commit 5d6e7f8: two", "commit 9a8b7c6: three"]);
        for command in ["git -C /x/y commit -m a", "git -C \"/x y\" -c user.name=a commit -m a", "git --no-pager commit --amend", "git.exe commit -m a"] {
            assert_eq!(texts(command, "[main 1a2b3c4] one"), ["commit 1a2b3c4: one"], "{command}");
        }
    }

    #[test]
    fn a_command_names_a_card_file_by_its_folder_and_name() {
        for (command, cwd) in [
            ("cat >> ~/.devboard/site/cards/7.md <<'E'", "/x"),
            ("Add-Content C:\\Users\\a\\.devboard\\site\\cards\\7.md b", "C:\\x"),
            ("cd /h/site/cards && echo a >> 7.md", "/x"),
            ("echo a >> 7.md", "C:\\h\\site\\cards"),
        ] {
            assert!(names(command, cwd, "site", "7"), "{command}");
        }
        for (command, cwd) in [("echo a >> /h/site/cards/17.md", "/x"), ("echo a >> /h/my-site/cards/7.md", "/x"), ("echo a >> 7.md", "/x"), ("ls /h/site/cards", "/x")] {
            assert!(!names(command, cwd, "site", "7"), "{command}");
        }
    }

    #[test]
    fn other_commands_and_failed_commits_give_nothing() {
        assert!(texts("git log --grep commit", "[main 1a2b3c4] one").is_empty());
        assert!(texts("cat notes.txt", "[main 1a2b3c4] one").is_empty());
        assert!(texts("git commit -m a", "nothing to commit, working tree clean").is_empty());
        assert!(commits_in(&json!({"tool_input": {"file_path": "x"}, "tool_response": "[main 1a2b3c4] one"})).is_empty());
        assert_eq!(commits_in(&json!({"tool_input": {"command": "git commit"}, "tool_response": "[main 1a2b3c4] one"})).len(), 1);
    }

    #[test]
    fn the_subagent_line_is_one_line_of_at_most_200_characters() {
        assert_eq!(subagent_line(&json!({"agent_type": "Explore", "last_assistant_message": "\n  Found it.\nMore"})).as_deref(), Some("subagent Explore: Found it."));
        assert_eq!(subagent_line(&json!({"agent_type": "Explore"})).as_deref(), Some("subagent Explore"));
        assert_eq!(subagent_line(&json!({"last_assistant_message": "ship it"})), None);
        let long = subagent_line(&json!({"agent_type": "Explore", "last_assistant_message": "ç".repeat(500)})).unwrap();
        assert_eq!(long.chars().count(), 200);
        assert!(long.ends_with('…'));
    }
}
