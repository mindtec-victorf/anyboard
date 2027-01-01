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
