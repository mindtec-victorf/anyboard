use super::card::{canonical, validate_changes};
use super::derive::{checklist, column, progress, progress_source, round_half_even, toggle};
use super::ids::{assignee_for, check_agent, check_by, check_id, normalize_assignee, parse_ttl};
use super::names::safe_name;
use super::text::{decode, io_text, json_text, mentions, plain, quoted};
use super::time::{iso, parse_ts, short_time};
use serde_json::{json, Map, Value};

const MD: &str = "## Checklist\n- [x] a\n- [ ] b\n```\n- [ ] not an item\n```\n* [X] c\n";

fn obj(v: Value) -> Map<String, Value> {
    v.as_object().unwrap().clone()
}

fn err_of(v: Value) -> String {
    validate_changes(obj(v)).unwrap_err().render()
}

#[test]
fn checklist_ignores_fenced_code() {
    let items: Vec<(bool, String)> = checklist(MD).into_iter().map(|(_, d, t)| (d, t)).collect();
    assert_eq!(items, vec![(true, "a".into()), (false, "b".into()), (true, "c".into())]);
}

#[test]
fn progress_from_checklist_rounds_half_even() {
    assert_eq!(progress(&obj(json!({"progress": 10})), MD), Some(67));
    assert_eq!(progress_source(MD), "checklist");
    let eight = "- [x] a\n- [ ] b\n- [ ] c\n- [ ] d\n- [ ] e\n- [ ] f\n- [ ] g\n- [ ] h\n";
    assert_eq!(progress(&Map::new(), eight), Some(12));
    assert_eq!(round_half_even(12.5), 12);
    assert_eq!(round_half_even(72.5), 72);
    assert_eq!(round_half_even(62.5), 62);
    assert_eq!(round_half_even(66.6666), 67);
}

#[test]
fn progress_manual_without_checklist() {
    assert_eq!(progress(&obj(json!({"progress": 40})), "texto"), Some(40));
    assert_eq!(progress(&Map::new(), ""), None);
    assert_eq!(progress_source("texto"), "manual");
}

#[test]
fn column_rules() {
    let cases = [
        (json!({"blocked": "ETL"}), Some(100), "blocked"),
        (json!({"waiting": "vendor"}), Some(0), "blocked"),
        (json!({}), Some(100), "done"),
        (json!({}), Some(90), "final"),
        (json!({}), Some(99), "final"),
        (json!({"started": true}), None, "doing"),
        (json!({}), Some(1), "doing"),
        (json!({}), Some(0), "todo"),
        (json!({}), None, "todo"),
        (json!({"status": "done", "blocked": "x"}), Some(0), "done"),
    ];
    for (card, prog, col) in cases {
        assert_eq!(column(&obj(card.clone()), prog), col, "{card}");
    }
}

#[test]
fn toggle_keeps_line_endings_fences_and_bom() {
    let md = "- [ ] a\r\n- [ ] b\r\n";
    let (new, text) = toggle(md, 2, true).unwrap();
    assert_eq!((new.as_str(), text.as_str()), ("- [ ] a\r\n- [x] b\r\n", "b"));
    assert_eq!(toggle(&new, 2, false).unwrap().0, md);
    assert_eq!(toggle("```\n- [ ] fake\n```\n- [ ] real\n", 1, true).unwrap().0, "```\n- [ ] fake\n```\n- [x] real\n");
    assert_eq!(toggle("- [ ] a\n", 2, true).unwrap_err().render(), "error: checklist has 1 item(s); got 2");
    let (new, text) = toggle("\u{feff}- [ ] a\n- [ ] b", 1, true).unwrap();
    assert_eq!((new.as_str(), text.as_str()), ("\u{feff}- [x] a\n- [ ] b", "a"));
}

#[test]
fn checklist_splits_on_newline_only() {
    let t: Vec<String> = checklist("\u{feff}- [ ] a\n- [ ] b").into_iter().map(|i| i.2).collect();
    assert_eq!(t, ["a", "b"]);
    let t: Vec<String> = checklist("- [ ] a\u{85}- [ ] b\n- [ ] c\r\n").into_iter().map(|i| i.2).collect();
    assert_eq!(t, ["a\u{85}- [ ] b", "c"]);
}

#[test]
fn validation_messages() {
    let allowed = "archived, assignee, blocked, brief, color, cover, due, estimate, kind, next, parent, priority, progress, rank, refs, related, situation, spent, started, status, tags, title, url, waiting";
    let cases = [
        (json!({"progress": 101}), "error: progress must be an integer 0-100 or null".to_string()),
        (json!({"progress": "50"}), "error: progress must be an integer 0-100 or null".into()),
        (json!({"progress": true}), "error: progress must be an integer 0-100 or null".into()),
        (json!({"progress": 50.0}), "error: progress must be an integer 0-100 or null".into()),
        (json!({"priority": 0}), "error: priority must be an integer >= 1 or null".into()),
        (json!({"due": "2026-13-01"}), format!("error: {}", super::card::DUE_FORMAT)),
        (json!({"due": "20260924"}), format!("error: {}", super::card::DUE_FORMAT)),
        (json!({"due": 3}), format!("error: {}", super::card::DUE_FORMAT)),
        (json!({"cor": "azul"}), format!("error: unknown field \"cor\"; allowed: {allowed}")),
        (json!({"title": "  "}), "error: title cannot be empty".into()),
        (json!({"tags": [""]}), "error: tags must be a list of non-empty texts".into()),
        (json!({"started": "sim"}), "error: started must be true/false".into()),
        (json!({"next": 3}), "error: next must be text".into()),
        (json!({"status": "Pós MVP"}), "error: status must be one of todo, blocked, doing, final, done (or null for automatic)".into()),
        (json!({"rank": true}), "error: rank must be a number (the card's place in its column; lower goes first) or null".into()),
        (json!({"rank": "1"}), "error: rank must be a number (the card's place in its column; lower goes first) or null".into()),
        (json!({"rank": 1e16}), "error: rank must be a number (the card's place in its column; lower goes first) or null".into()),
        (json!({"parent": true}), "error: parent must be a card id or null".into()),
        (json!({"related": ["q"]}), "error: related must be a list of <board>:<card>".into()),
        (json!({"related": "q:1"}), "error: related must be a list of <board>:<card>".into()),
        (json!({"parent": "M 1"}), "error: invalid card id \"M 1\": lowercase letters, digits and '-', max 41 chars".into()),
        (json!({"assignee": "igor"}), "error: assignee must be user, agent, agent:<name>, agent@<repo> or agent:<name>@<repo>".into()),
        (json!({"kind": "section"}), "error: kind must be divider or link (empty: a regular card)".into()),
        (json!({"url": "javascript:alert(1)"}), "error: url must start with http://, https:// or #/ (a board or card of this page; empty clears)".into()),
    ];
    for (changes, msg) in cases {
        assert_eq!(err_of(changes.clone()), msg, "{changes}");
    }
    assert_eq!(err_of(json!({"next": 3, "cor": 1})), "error: next must be text");
}

#[test]
fn validation_normalizes() {
    let out = validate_changes(obj(json!({"next": "  go ", "situation": "  ", "tags": [" a", "b", "a "], "rank": 2.0, "assignee": "", "related": ["q/1", " q:1", "r:2"]}))).unwrap();
    assert_eq!(Value::Object(out), json!({"next": "go", "situation": null, "tags": ["a", "b"], "rank": 2.0, "assignee": null, "related": ["q:1", "r:2"]}));
}

#[test]
fn kind_and_url_normalize() {
    let out = validate_changes(obj(json!({"kind": " divider ", "url": " https://drive.google.com/x "}))).unwrap();
    assert_eq!(Value::Object(out), json!({"kind": "divider", "url": "https://drive.google.com/x"}));
    let out = validate_changes(obj(json!({"kind": "", "url": "#/b/p/c/2"}))).unwrap();
    assert_eq!(Value::Object(out), json!({"kind": null, "url": "#/b/p/c/2"}));
}

#[test]
fn assignees() {
    let cwd = std::env::current_dir().unwrap();
    for v in ["user", "agent", "agent:codex-1", "agent:claude.main"] {
        assert_eq!(normalize_assignee(v, &cwd).unwrap(), v);
    }
    for v in ["igor", "users", "agent:", "agent:-x", "agent@", "agent:a b"] {
        assert!(normalize_assignee(v, &cwd).unwrap_err().render().contains("assignee"), "{v}");
    }
    let tmp = tempfile::tempdir().unwrap();
    let repo = super::paths::strip_verbatim(tmp.path().canonicalize().unwrap()).join("repo");
    std::fs::create_dir_all(repo.join("sub")).unwrap();
    assert_eq!(normalize_assignee(&format!("agent:codex@{}", repo.display()), &cwd).unwrap(), format!("agent:codex@{}", repo.display()));
    assert!(assignee_for(Some("agent"), &repo, Some("codex")));
    assert!(assignee_for(Some("agent:codex"), &repo, Some("codex")));
    assert!(!assignee_for(Some("agent:claude"), &repo, Some("codex")));
    assert!(assignee_for(Some(&format!("agent@{}", repo.display())), &repo.join("sub"), None));
    assert!(!assignee_for(Some(&format!("agent@{}", repo.display())), tmp.path(), None));
    assert!(!assignee_for(Some("user"), &repo, Some("codex")));
    assert!(!assignee_for(None, &repo, Some("codex")));
}

#[test]
fn ids_agents_by_and_ttl() {
    for bad in ["../x", "A1", "", &"a".repeat(42), "x/y"] {
        assert_eq!(check_id("card", bad).unwrap_err().render(), format!("error: invalid card id {}: lowercase letters, digits and '-', max 41 chars", quoted(bad)));
    }
    assert!(check_id("card", &"a".repeat(41)).is_ok());
    assert_eq!(check_agent("a b").unwrap_err().render(), "error: agent name must be 1-40 letters, digits, '.', '_' or '-' (e.g. codex-1, claude-review)");
    assert_eq!(check_by("").unwrap_err().render(), "error: by must be a short non-empty text (agent, human, ...)");
    assert_eq!(check_by(" codex ").unwrap(), "codex");
    assert_eq!(parse_ttl("30m").unwrap(), 1800);
    assert_eq!(parse_ttl(" 2h ").unwrap(), 7200);
    assert_eq!(parse_ttl("1d").unwrap(), 86400);
    for bad in ["0h", "2", "h", "2w"] {
        assert_eq!(parse_ttl(bad).unwrap_err().render(), "error: ttl must look like 30m, 2h or 1d");
    }
}

#[test]
fn quoted_strings() {
    assert_eq!(quoted("A1"), "\"A1\"");
    assert_eq!(quoted("it's"), "\"it's\"");
    assert_eq!(quoted("a\nb"), r#""a\nb""#);
    assert_eq!(quoted("ação"), "\"ação\"");
}

#[test]
fn values_as_text() {
    use serde_json::json;
    assert_eq!(json_text(&json!({"a": [1, 2.5, true, null]})), r#"{"a":[1,2.5,true,null]}"#);
    assert_eq!(plain(&json!("x")), "x");
    assert_eq!(plain(&json!(false)), "false");
    assert_eq!(plain(&json!(null)), "null");
    let e = std::io::Error::from_raw_os_error(2);
    assert!(io_text(&e, "a.json").starts_with("a.json: "));
    assert!(!io_text(&e, "a.json").contains("os error"));
}

#[test]
fn safe_names() {
    let cases = [
        ("note.", "note"), ("CON.txt", "_CON.txt"), ("nul", "_nul"), ("a\u{202e}gpj.exe", "agpj.exe"),
        ("  rep. final .pdf . ", "rep. final .pdf"), ("../../etc/pass\u{0}wd", "passwd"), ("...", "file"),
        ("dir\\x.png", "x.png"), ("", "file"),
    ];
    for (raw, want) in cases {
        assert_eq!(safe_name(raw), want, "{raw:?}");
    }
    let long = safe_name(&format!("{}.pdf", "文".repeat(100)));
    assert!(long.len() <= 200 && long.ends_with(".pdf"));
}

#[cfg(unix)]
#[test]
fn times() {
    std::env::set_var("TZ", "America/Sao_Paulo");
    let ts = parse_ts("2026-10-16T12:00:01-03:00").unwrap();
    assert_eq!(iso(ts), "2026-10-16T12:00:01-03:00");
    assert_eq!(short_time("2001-02-03T04:05:06-03:00"), "2001-02-03 04:05");
    let today = super::time::now();
    assert_eq!(short_time(&today), today[11..16]);
    assert_eq!(parse_ts("garbage"), None);
}

#[test]
fn canonical_order_and_drops_empty() {
    let card = obj(json!({"updated": "u", "tags": [], "title": "T", "id": "1", "blocked": null, "ação": 1, "progress": 5}));
    assert_eq!(canonical(&card), "{\n  \"id\": \"1\",\n  \"title\": \"T\",\n  \"progress\": 5,\n  \"updated\": \"u\"\n}\n");
}

#[test]
fn mentions_name_people_agents_and_boards() {
    let m = mentions("oi @[Ana](user:ana), @[claude-igor](agent:claude-igor) usa @[Campanha de Natal](board:natal) @[x](card:1) @[y](user: z) @[sem fim](agent:a");
    let want: Vec<(String, String)> = [("user", "ana"), ("agent", "claude-igor"), ("board", "natal")].iter().map(|(k, i)| (k.to_string(), i.to_string())).collect();
    assert_eq!(m, want);
    assert!(mentions("e-mail a@b.c e @[só texto]").is_empty());
}

#[test]
fn a_reference_has_a_kind_a_screen_and_a_page() {
    use crate::model::card::is_ref;
    for r in ["figma:file/frame@https://app.test/login", "https://design.test/7@https://app.test/login"] {
        assert!(is_ref(r), "{r}");
    }
    for r in ["check:exit 0", "check:mail ana@x.test", "figma:file/frame", "figma:@https://app.test", "figma:file@ ", "file/frame@https:", "Figma:file@https://app.test", ""] {
        assert!(!is_ref(r), "{r}");
    }
}

#[test]
fn a_text_keeps_its_accents_whatever_program_saved_it() {
    assert_eq!(decode("ação €\n".as_bytes()), "ação €\n");
    assert_eq!(decode(b"a\xe7\xe3o \x80 \x93x\x94\n"), "ação € “x”\n");
    let wide: Vec<u8> = "\u{feff}ação\r\n".encode_utf16().flat_map(u16::to_le_bytes).collect();
    assert_eq!(decode(&wide), "ação\r\n");
    let big: Vec<u8> = "\u{feff}ação".encode_utf16().flat_map(u16::to_be_bytes).collect();
    assert_eq!(decode(&big), "ação");
    assert_eq!(decode(b"\xff\xfe"), "");
}
