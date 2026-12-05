use serde_json::{json, Map, Value};
use std::process::Command;

const VERSION: &str = "16.35.0";
const KINDS: [(&str, Option<&str>, &str); 5] = [
    ("claude", Some("claude"), "Claude"),
    ("gemini", Some("googlegemini"), "Gemini"),
    ("copilot", Some("githubcopilot"), "GitHub Copilot"),
    ("cursor", Some("cursor"), "Cursor"),
    ("openai", None, "OpenAI Codex"),
];

/// Downloads `url` with curl and returns its body as text; panics when the download fails.
fn get(url: &str) -> String {
    let o = Command::new("curl").args(["-fsSL", "--max-time", "30", url]).output().expect("curl");
    assert!(o.status.success(), "download failed: {url}");
    String::from_utf8(o.stdout).expect("utf-8 body")
}

/// Writes page/agent-icons.json, the brand icon of each agent kind (the first word of an agent's name) built into the page: {kind: {title, hex, path}} from Simple Icons (CC0) at VERSION, where OpenAI has no icon there and gets a null hex and path. Run as `cargo run --example make_agent_icons`.
fn main() {
    let cdn = format!("https://cdn.jsdelivr.net/npm/simple-icons@{VERSION}");
    let data: Vec<Value> = serde_json::from_str(&get(&format!("{cdn}/data/simple-icons.json"))).expect("simple-icons.json");
    let path_re = regex::Regex::new(r#"<path d="([^"]+)""#).unwrap();
    let mut icons = Map::new();
    for (kind, slug, title) in KINDS {
        let entry = match slug {
            None => json!({"title": title, "hex": null, "path": null}),
            Some(slug) => {
                let hex = data.iter().find(|i| i["slug"] == slug).and_then(|i| i["hex"].as_str()).expect("slug in simple-icons.json");
                let svg = get(&format!("{cdn}/icons/{slug}.svg"));
                let path = &path_re.captures(&svg).expect("svg path")[1];
                json!({"title": title, "hex": hex, "path": path})
            }
        };
        icons.insert(kind.to_string(), entry);
    }
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("page/agent-icons.json");
    std::fs::write(&out, serde_json::to_string_pretty(&Value::Object(icons)).unwrap() + "\n").unwrap();
    println!("written {}", out.display());
}
