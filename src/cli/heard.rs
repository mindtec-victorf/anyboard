use crate::cli::notice::{lock, Who};
use crate::error::Result;
use crate::model::text::json_text;
use crate::model::time::now_ts;
use crate::query::fold;
use crate::store::db::atomic_write;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const PROMPTS: usize = 40;

const HOURS: f64 = 24.0;

const WORDS: usize = 600;

const SHORT: usize = 4;

const NEGATIONS: [&str; 7] = ["nao", "nunca", "nem", "no", "not", "never", "don"];

/// Returns the file that keeps the marks of what the person typed to the agents of this computer; None for a data root shared between computers, where nothing of it is kept.
fn file(home: &Path) -> Option<PathBuf> {
    (!crate::store::lock::detect_shared(home)).then(|| home.join(".seen").join("typed.words"))
}

/// Returns `text` without its blocks of tag `tag` (`<tag ...>` to `</tag ...>`), and without everything after one that does not end.
fn without(text: &str, tag: &str) -> String {
    let (open, close) = (format!("<{tag}"), format!("</{tag}"));
    let (mut out, mut rest) = (String::new(), text);
    while let Some(i) = rest.find(&open) {
        out.push_str(&rest[..i]);
        out.push('\n');
        let end = rest[i..].find(&close).and_then(|j| rest[i + j..].find('>').map(|k| i + j + k + 1));
        rest = end.map_or("", |e| &rest[e..]);
    }
    out + rest
}

/// Returns the clauses of `text`, which end at a line break or at `.`, `!`, `?`, `;` or `:` before a space or the end, as (words in lower case without accents, whether it is a question); a clause without words is left out.
fn clauses(text: &str) -> Vec<(Vec<String>, bool)> {
    let (mut out, mut cur, mut word) = (Vec::new(), Vec::new(), String::new());
    let text = fold(text);
    let mut chars = text.chars().chain(['\n']).peekable();
    while let Some(c) = chars.next() {
        if c.is_alphanumeric() {
            word.push(c);
            continue;
        }
        if !word.is_empty() {
            cur.push(std::mem::take(&mut word));
        }
        let ends = c == '\n' || (".!?;:".contains(c) && chars.peek().is_none_or(|n| !n.is_alphanumeric()));
        if ends && !cur.is_empty() {
            out.push((std::mem::take(&mut cur), c == '?'));
        }
    }
    out
}

/// Returns the mark of `word` under `salt`: 3 characters, which many words share, so a mark does not say the word.
fn mark(salt: &str, word: &str) -> String {
    crate::login::challenge(&format!("{salt}\n{word}")).chars().take(3).collect()
}

/// Returns what `path` keeps, `{salt, said}`, with only the messages of the last `HOURS`; one with a new salt when there is nothing to read.
fn load(path: &Path) -> Result<Value> {
    let kept: Option<Value> = std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok());
    let mut v = match kept.filter(|v: &Value| v["salt"].is_string() && v["said"].is_array()) {
        Some(v) => v,
        None => json!({"salt": crate::login::random(16)?, "said": []}),
    };
    let since = now_ts() - HOURS * 3600.0;
    if let Some(l) = v["said"].as_array_mut() {
        l.retain(|m| m["t"].as_f64().is_some_and(|t| t > since));
    }
    Ok(v)
}

/// Keeps, only on this computer, the marks of what the person typed to agent session `session`, so `heard` can tell whether a quote is theirs: the time, the session and one short salted mark per word, never the text. What was pasted or came from the system inside the message is left out. The last `PROMPTS` messages stay, for `HOURS` hours, with up to `WORDS` words each.
pub fn keep(home: &Path, session: &str, prompt: &str) -> Result<()> {
    let Some(path) = file(home) else { return Ok(()) };
    let text = ["pasted_content", "system-reminder"].iter().fold(prompt.to_string(), |t, tag| without(&t, tag));
    let _lock = lock(&path);
    let mut v = load(&path)?;
    let salt = v["salt"].as_str().unwrap_or("").to_string();
    let (mut room, mut said) = (WORDS, Vec::new());
    for (words, asks) in clauses(&text) {
        let part: Vec<String> = words.iter().take(room).map(|w| mark(&salt, w)).collect();
        room -= part.len();
        if part.is_empty() {
            break;
        }
        said.push(part.join(" ") + if asks { " ?" } else { "" });
    }
    if let Some(l) = v["said"].as_array_mut() {
        l.push(json!({"t": now_ts(), "session": session, "words": said}));
        let extra = l.len().saturating_sub(PROMPTS);
        l.drain(..extra);
    }
    atomic_write(&path, json_text(&v).as_bytes())
}

/// Returns whether the marks `quote` come one after the other in the message `said`, not only inside questions and with none of the marks `no` among the 3 words before them in the same clause; with `whole`, whether they are all of the message.
fn found(said: &[(Vec<&str>, bool)], quote: &[String], no: &[String], whole: bool) -> bool {
    let flat: Vec<(&str, usize)> = said.iter().enumerate().flat_map(|(i, (w, _))| w.iter().map(move |m| (*m, i))).collect();
    if quote.is_empty() || flat.len() < quote.len() || (whole && flat.len() != quote.len()) {
        return false;
    }
    (0..=flat.len() - quote.len()).any(|i| {
        let run = &flat[i..i + quote.len()];
        let denied = flat[i.saturating_sub(3)..i].iter().any(|(m, c)| *c == run[0].1 && no.iter().any(|n| n == m));
        run.iter().zip(quote).all(|(a, b)| a.0 == b) && !denied && run.iter().any(|(_, c)| !said[*c].1)
    })
}

/// Returns whether the caller is a person at a terminal: input and output are one, and nothing in the environment tells of an agent.
pub fn at_terminal() -> bool {
    use std::io::IsTerminal;
    let agents = ["CLAUDE", "CODEX", "GEMINI", "CURSOR", "COPILOT", "OPENCODE", "AI_AGENT", "DEVBOARD_AGENT", "DEVBOARD_SESSION"];
    std::io::stdin().is_terminal() && std::io::stdout().is_terminal() && !std::env::vars_os().any(|(k, v)| !v.is_empty() && agents.iter().any(|a| k.to_string_lossy().starts_with(a)))
}

/// Returns how the words `quote` are known to be the person's: `terminal` when they run the command themselves (see `at_terminal`), or `chat` when they typed them to an agent of this computer (see `keep`), one after the other; None when neither shows. A quote of `SHORT` words or more counts when it was typed after `asked`. A shorter one, which says little of what it answers, counts only when it is the whole last message of the session that runs the command, or of any session when that is not known, typed after `written`, and for one card, `place`. It makes agents' mistakes show; it does not stop a program that writes the marks itself.
pub fn heard(home: &Path, quote: &str, place: &str, asked: f64, written: f64) -> Option<&'static str> {
    if at_terminal() {
        return Some("terminal");
    }
    let path = file(home).filter(|p| p.exists())?;
    let _lock = lock(&path);
    let mut v = load(&path).ok()?;
    let salt = v["salt"].as_str()?.to_string();
    let quote: Vec<String> = clauses(quote).into_iter().flat_map(|c| c.0).map(|w| mark(&salt, &w)).collect();
    let no: Vec<String> = NEGATIONS.iter().map(|w| mark(&salt, w)).collect();
    let session = match crate::cli::notice::caller(None) {
        Ok(Who::Session(s)) => Some(s),
        _ => None,
    };
    let short = quote.len() < SHORT;
    let list = v["said"].as_array_mut()?;
    let last = list.iter().rposition(|m| session.as_ref().is_none_or(|s| m["session"] == s.as_str()));
    let hit = (0..list.len()).rev().find(|i| {
        let m = &list[*i];
        let t = m["t"].as_f64().unwrap_or(0.0);
        let used = m["used"].as_str().is_some_and(|u| u != place);
        if if short { Some(*i) != last || t < written.max(asked) || used } else { t < asked } {
            return false;
        }
        let said: Vec<(Vec<&str>, bool)> = m["words"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|c| (c.split(' ').filter(|w| *w != "?").collect(), c.ends_with(" ?"))).collect();
        found(&said, &quote, &no, short)
    })?;
    if short {
        list[hit]["used"] = json!(place);
        atomic_write(&path, json_text(&v).as_bytes()).ok()?;
    }
    Some("chat")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quote_is_theirs_only_when_they_typed_it_after_the_question() {
        let t = tempfile::tempdir().unwrap();
        let ok = |q: &str, place: &str, asked: f64| heard(t.path(), q, place, asked, asked).is_some();
        assert!(!ok("pode fazer tudo isso", "p:1", 0.0));
        keep(t.path(), "s1", "Gostei.\nPode fazer o card do login, menos o e-mail. Posso ver o card amanhã? <pasted_content id=\"1\">aprovo o pacote inteiro agora</pasted_content id=\"1\">").unwrap();
        assert!(ok("pode fazer o CARD do login", "p:1", 0.0));
        assert!(!ok("aprovo o pacote inteiro agora", "p:1", 0.0), "what was pasted is not theirs");
        assert!(!ok("posso ver o card amanhã", "p:1", 0.0), "a question is not a yes");
        assert!(!ok("pode fazer o card do pagamento", "p:1", 0.0));
        assert!(!ok("pode fazer o card do login", "p:1", now_ts() + 5.0), "said before the question");
        assert!(!ok("Gostei", "p:1", 0.0), "a short quote is the whole message");
        keep(t.path(), "s1", "não pode publicar o site agora").unwrap();
        assert!(!ok("pode publicar o site agora", "p:1", 0.0));
        keep(t.path(), "s1", "Sim!").unwrap();
        assert!(ok("sim", "p:1", 0.0) && ok("sim", "p:1", 0.0) && !ok("sim", "p:2", 0.0), "a short yes is for one card");
        keep(t.path(), "s1", "e o menu?").unwrap();
        assert!(!ok("sim", "p:1", 0.0), "a short yes is the last message");
        let kept = std::fs::read_to_string(file(t.path()).unwrap()).unwrap();
        assert!(!kept.contains("login") && !kept.contains("publicar"));
    }

    #[test]
    fn only_the_last_messages_and_words_stay() {
        let t = tempfile::tempdir().unwrap();
        for _ in 0..PROMPTS + 5 {
            keep(t.path(), "s1", &"palavra ".repeat(WORDS + 50)).unwrap();
        }
        let v = load(&file(t.path()).unwrap()).unwrap();
        let said = v["said"].as_array().unwrap();
        assert_eq!((said.len(), said[0]["words"][0].as_str().unwrap().split(' ').count()), (PROMPTS, WORDS));
    }
}
