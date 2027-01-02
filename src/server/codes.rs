use serde_json::{json, Value};

const CODES: &[(&str, &str, &str)] = &[
    ("key", "missing or old X-Board-Key header", ""),
    ("window", "only the person does this, in the window", ""),
    ("window", "card ", "waits for the person's yes"),
    ("board_id", "invalid board id ", ""),
    ("board_id", "board id", "reserved for"),
    ("board_taken", "board ", "already exists"),
    ("board_title", "id and title are required", ""),
    ("card_id", "invalid card id ", ""),
    ("card_taken", "card ", "already exists: "),
    ("card_there", "card ", "is already on board"),
    ("card_gone", "card ", "not found"),
    ("stale", "card changed since you read it", ""),
    ("claimed", "card ", "is claimed by"),
    ("parent_gone", "parent card ", "not found"),
    ("parent_loop", "a card cannot be its own parent", ""),
    ("parent_loop", "card ", "is inside the subtasks of"),
    ("self_link", "a card cannot be related to itself", ""),
    ("title_empty", "title cannot be empty", ""),
    ("due", "due must be", ""),
    ("day", "day must be a date", ""),
    ("time", "time must look like", ""),
    ("progress", "progress comes from the checklist", ""),
    ("progress_subs", "progress comes from the subtasks", ""),
    ("item_empty", "the text of a checklist item", ""),
    ("item_empty", "no checklist item to add", ""),
    ("item_gone", "checklist has ", "item(s); got"),
    ("item_held", "", "nothing was removed"),
    ("checklist_last", "card ", "would have no checklist"),
    ("checklist_first", "card ", "has no checklist"),
    ("proof", "card ", "needs proof before"),
    ("decision", "card ", "has a divergence waiting"),
    ("decision", "message ", "is a divergence waiting"),
    ("column_gone", "unknown column", ""),
    ("column_gone", "status must be one of", ""),
    ("column_full", "column ", "move them first"),
    ("column_base", "cannot remove a base column", ""),
    ("filter", "unknown filter ", ""),
    ("filter_value", "unknown value ", ""),
    ("regex", "invalid regex", ""),
    ("regex_long", "regex longer than", ""),
    ("empty", "message is empty", ""),
    ("empty", "reply is empty", ""),
    ("empty", "request is empty", ""),
    ("empty", "note is empty", ""),
    ("not_author", "only who wrote it", ""),
    ("person", "another person wrote this comment", ""),
    ("question", "an answer to a question is not sent later", ""),
    ("url", "url must start with", ""),
    ("url", "link ", "must be an http"),
    ("link_name", "link name is longer", ""),
    ("tag", "tag must be", ""),
    ("tag", "tags must be", ""),
    ("template_name", "template needs a name", ""),
    ("template_name", "template name is too long", ""),
    ("template_taken", "there is already a template named", ""),
    ("template_gone", "no board template ", ""),
    ("template_gone", "no template ", ""),
    ("template_gone", "unknown template ", ""),
    ("image", "background must be an image", ""),
    ("image", "cover must be", ""),
    ("file_taken", "card ", "already has an attachment named"),
    ("upload_short", "upload ended early", ""),
    ("no_folder", "", "no repository folder"),
    ("busy", "board is busy", ""),
    ("newer", "a newer devboard wrote the data", ""),
    ("settled", "this change was already settled", ""),
    ("moved_on", "the text of this card changed after that", ""),
    ("sign_in", "sign in to the Cloud first", ""),
    ("turn_on", "turn the Cloud on for this board first", ""),
    ("admin", "only admins of the board", ""),
];

const TERMINAL: &[(&str, &str)] = &[
    ("card {} not found in board {}", "o card {} não existe no quadro {}"),
    ("board {} not found (devboard boards lists them)", "o quadro {} não existe (devboard boards mostra os que existem)"),
    ("card {} already exists: {}, in column {} (see it: {}; change it: {})", "já existe o card {}: {}, na coluna {} (para ver: {}; para mudar: {})"),
    ("card {} has no checklist: before you work, write what delivery means as items, each with how to check it (a command, a screenshot or a criterion):", "o card {} não tem checklist: antes de começar, escreva a entrega em itens, cada um com o jeito de conferir (um comando, um print ou um critério):"),
    ("or say why this card needs none: --sem-checklist {}", "ou diga por que este card não precisa de um: --sem-checklist {}"),
    ("card {} is done; nothing was claimed. If there is more to do on it, reopen it first: {}", "o card {} está feito, então nada mudou. Se ainda há o que fazer nele, reabra antes: {}"),
    ("checklist has {} item(s); got {}", "o checklist tem {} item(ns); você pediu o {}"),
    ("card {} needs proof before {}: {} (run {})", "o card {} precisa de prova antes de {}: {} (rode {})"),
    ("card {} has open checklist items before {}: {} (tick each with {}, or declare the gap with {})", "o card {} tem itens abertos no checklist antes de {}: {} (marque cada um com {}, ou declare a diferença com {})"),
    ("card {} waits for the person's yes{}: they give it with the Approve button of the card, in the AnyBoard app or on the page of AnyBoard Cloud; to ask them there: {}", "o card {} espera o sim da pessoa{}: ela aprova no botão Aprovar do card, no app AnyBoard ou na página do AnyBoard Cloud; para pedir: {}"),
    ("card {} waits for the person's yes{}: only who manages this board gives it, with the Approve button of the card; to ask: {}", "o card {} espera o sim da pessoa{}: só quem administra este quadro aprova, no botão Aprovar do card; para pedir: {}"),
    ("the message that asks for an approval is not edited: ask again with {}", "a mensagem que pede uma aprovação não se edita: peça de novo com {}"),
    ("progress comes from the checklist; use check", "o progresso vem do checklist; use check"),
    ("nothing to change (see devboard set --help)", "nada a mudar (veja devboard set --help)"),
    ("note is empty", "a nota está vazia"),
    ("the note is blank", "a nota está vazia"),
    ("status must be one of {} (or null for automatic)", "a coluna precisa ser uma destas: {}"),
    ("status must be one of {}", "a coluna precisa ser uma destas: {}"),
    ("say who you are: --as <agent-name> or DEVBOARD_AGENT=<agent-name> (e.g. codex-1)", "diga quem é você: --as <nome-do-agente> ou DEVBOARD_AGENT=<nome-do-agente> (por exemplo, codex-1)"),
    ("card {} is not claimed", "ninguém está no card {}"),
    ("card {} is claimed by {}, not {}", "o card {} está com {}, não com {}"),
    ("no checklist item has {}; name the items by number, such as 2 or 5-7, or by a text only one has", "nenhum item do checklist tem {}; diga os itens pelo número, como 2 ou 5-7, ou por um texto que só um tem"),
    ("name the cards, then the column: move <card>... <column>, or move --under <card> <column>", "diga os cards e depois a coluna: move <card>... <coluna>, ou move --under <card> <coluna>"),
    ("{} of {} card(s) not moved", "{} de {} card(s) não mudaram de coluna"),
];

/// Returns `msg` without the `op <n>: ` a batch puts before the message of the op that failed.
fn bare(msg: &str) -> &str {
    msg.strip_prefix("op ").and_then(|r| r.split_once(": ")).filter(|(n, _)| n.bytes().all(|c| c.is_ascii_digit())).map_or(msg, |(_, m)| m)
}

/// Returns the stable code of the error message `msg`, which a client can translate, or None for a message without one: the first line of `CODES`, each (code, how the message starts, what it has further on), that fits.
pub fn of(msg: &str) -> Option<&'static str> {
    let m = bare(msg);
    CODES.iter().find(|(_, start, more)| m.strip_prefix(start).is_some_and(|rest| rest.contains(more))).map(|(code, ..)| *code)
}

/// Returns the first text between quotes of `msg`, the id, name or filter it is about, or None without one.
fn what(msg: &str) -> Option<&str> {
    let at = msg.find(['\'', '"'])?;
    let quote = msg[at..].chars().next()?;
    msg[at + 1..].split_once(quote).map(|(w, _)| w)
}

/// Returns message `msg` in Portuguese, as the page words it (`err.<code>`), or None for a message without a code or whose words need a name it does not quote.
pub fn portuguese(msg: &str) -> Option<String> {
    let words: Value = serde_json::from_slice(&super::Web::get("i18n/pt-BR.json")?.data).ok()?;
    let text = words[format!("err.{}", of(msg)?)].as_str()?;
    match what(bare(msg)) {
        Some(w) => Some(text.replace("{what}", w)),
        None => Some(text.to_string()).filter(|t| !t.contains("{what}")),
    }
}

/// Returns `text` worded as `to` when it is worded as `from`, what stands at each `{}` of `from` going, in order, to those of `to`; None when it is not.
fn reword(text: &str, from: &str, to: &str) -> Option<String> {
    let mut words = from.split("{}");
    let (mut rest, mut said) = (text.strip_prefix(words.next()?)?, Vec::new());
    for next in words {
        let at = if next.is_empty() { rest.len() } else { rest.find(next)? };
        said.push(&rest[..at]);
        rest = &rest[at + next.len()..];
    }
    rest.is_empty().then(|| to.split("{}").zip(said.into_iter().chain([""])).flat_map(|(a, b)| [a, b]).collect())
}

/// Returns error message `msg` in Portuguese as the command line words it, with every name and command it has (see `TERMINAL`), a line without words for it staying as it is; None when its first line has none.
pub fn terminal(msg: &str) -> Option<String> {
    let of = |line: &str| TERMINAL.iter().find_map(|(from, to)| reword(line, from, to));
    let (first, rest) = msg.split_once('\n').unwrap_or((msg, ""));
    Some(rest.lines().fold(of(first)?, |all, l| format!("{all}\n{}", of(l).unwrap_or_else(|| l.to_string()))))
}

/// Returns what the page tells of a sync or a sign-in that failed with `e`, in Portuguese with `pt`, else in English: why (see `sync::why`) and that nothing was lost. None for an error whose message already says what to do.
pub fn cloud(e: &crate::error::BoardError, pt: bool) -> Option<String> {
    let word = crate::sync::why(e);
    if matches!(word, "local" | "account" | "deleted") || e.message().contains("devboard login") {
        return None;
    }
    let words: Value = serde_json::from_slice(&super::Web::get(if pt { "i18n/pt-BR.json" } else { "i18n/en.json" })?.data).ok()?;
    Some(words["cloud.err_why"].as_str()?.replace("{why}", words[format!("cloud.why_{word}")].as_str()?))
}

/// Returns the error answer `body` of message `msg` with its `code` (see `of`) and, when the message quotes one, `what` it is about; a message without a code leaves `body` as it is.
pub fn add(mut body: Value, msg: &str) -> Value {
    if let Some(code) = of(msg) {
        body["code"] = json!(code);
        if let Some(w) = what(bare(msg)) {
            body["what"] = json!(w);
        }
    }
    body
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_keeps_its_code_inside_a_batch() {
        for (msg, code) in [
            ("op 1: title cannot be empty", Some("title_empty")),
            ("unknown filter 'foo' (for, is)", Some("filter")),
            ("op 12: card \"7\" already exists: A, in column todo", Some("card_taken")),
            ("card \"7\" already has an attachment named \"a.png\"", Some("file_taken")),
            ("board 'x' already exists", Some("board_taken")),
            ("board ids starting with 'rollout-' are reserved for rollouts", Some("board_id")),
            ("reaction must be an emoji", None),
        ] {
            assert_eq!(of(msg), code, "{msg}");
        }
        assert_eq!(add(json!({"error": "x"}), "op 1: unknown filter 'foo' ('for')"), json!({"error": "x", "code": "filter", "what": "foo"}));
    }

    #[test]
    fn a_message_is_told_in_portuguese_with_what_it_is_about() {
        assert_eq!(portuguese("card \"7\" already exists: A, in column todo").as_deref(), Some("já existe um card 7. Tente de novo e ele recebe o próximo número livre"));
        assert_eq!(portuguese("reaction must be an emoji"), None);
    }

    #[test]
    fn the_terminal_words_keep_every_name_and_command() {
        let told = [
            ("card \"7\" not found in board \"p\"", Some("o card \"7\" não existe no quadro \"p\"")),
            ("status must be one of todo, doing (or null for automatic)", Some("a coluna precisa ser uma destas: todo, doing")),
            ("card 7 waits for the person's yes: only who manages this board gives it, with the Approve button of the card; to ask: devboard approve 7", Some("o card 7 espera o sim da pessoa: só quem administra este quadro aprova, no botão Aprovar do card; para pedir: devboard approve 7")),
            ("board \"x\" not found (devboard boards lists them)\n  q · A", Some("o quadro \"x\" não existe (devboard boards mostra os que existem)\n  q · A")),
            ("reaction must be an emoji", None),
        ];
        for (msg, pt) in told {
            assert_eq!(terminal(msg).as_deref(), pt, "{msg}");
        }
    }

    #[test]
    fn a_failed_sync_is_told_in_words_and_never_as_the_raw_error() {
        let io = |m: &str| crate::error::BoardError::Io(m.into());
        for raw in ["cloud: json: expected value at line 1 column 1", "cloud: http status: 403", "cloud: http status: 429", crate::sync::REFUSED] {
            for (pt, start) in [(true, "Motivo: "), (false, "Reason: ")] {
                let told = cloud(&io(raw), pt).unwrap();
                assert!(told.starts_with(start) && !told.contains("http") && !told.contains("json"), "{told}");
            }
        }
        assert_eq!(cloud(&io("disk full"), true), None);
    }

    #[test]
    fn every_message_with_a_code_is_still_written_somewhere() {
        fn read(dir: &std::path::Path, out: &mut String) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    read(&p, out);
                } else if p.extension().is_some_and(|x| x == "rs") && !p.ends_with("codes.rs") {
                    out.push_str(&std::fs::read_to_string(p).unwrap());
                }
            }
        }
        let mut src = String::new();
        read(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut src);
        for (code, start, more) in CODES {
            assert!(src.contains(start) && src.contains(more), "{code}: {start} … {more}");
        }
        for (from, to) in TERMINAL {
            assert!(from.split("{}").all(|part| src.contains(part.trim_matches([':', ' ']))) && from.matches("{}").count() >= to.matches("{}").count(), "{from}");
        }
    }

    #[test]
    fn every_code_has_words_in_both_languages() {
        for lang in ["en", "pt-BR"] {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("skills/devboard/web/i18n/{lang}.json"));
            let words: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
            for (code, ..) in CODES.iter().filter(|(c, ..)| *c != "key") {
                assert!(words[format!("err.{code}")].is_string(), "{lang}: {code}");
            }
        }
    }
}
