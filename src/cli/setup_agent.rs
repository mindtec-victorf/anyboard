use crate::error::Result;
use std::path::{Path, PathBuf};

pub const START: &str = "<!-- devboard:start -->";
pub const END: &str = "<!-- devboard:end -->";
const CURSOR_HEAD: &str = "---\ndescription: devboard — the project board (inbox first, then summary; write only through the CLI)\nalwaysApply: true\n---\n\n";

const OPERATOR: &str = include_str!("../../skills/devboard/reference/operator.md");

/// Returns the instruction block written for other agents, between the devboard markers and ending with a newline: how to start a session, then the operator guide that ships with the skill, its titles one level down. The last line names `cli` as the command to use when `devboard` is not on the PATH, and is left out when `cli` is `devboard` itself.
pub fn snippet(cli: &str) -> String {
    let guide = OPERATOR.replace("\r\n", "\n");
    let guide = guide.trim().replacen("# ", "### ", 1);
    let other = if cli == "devboard" { String::new() } else { format!("\n\nIf `devboard` is not on the PATH, use `{cli}` instead.") };
    format!(
        "{START}
## devboard: the project board

This machine tracks development work with devboard (https://github.com/mindtec-victorf/anyboard).
In any folder that has a board:

1. Pick one name for the session and export it: `export DEVBOARD_AGENT=<tool>-<role>` (e.g. `codex-tests`).
2. Run `devboard hint`. If it prints a board, run `devboard inbox` and answer every message with
   `devboard reply <card> <n> \"what you did\"` before anything else.
3. Take the card you were given, or see the board with `devboard summary` and take one with nobody on it. A card with no
   checklist needs one first: `devboard item <card> \"what delivery means and how to check it\"`.
4. Need the person (a decision, a credential, a manual test)? `devboard ask <card> \"question\"`, and the same question in
   your answer. Leave cards for `agent:<other-name>` to that agent.

{guide}

`devboard --help` lists everything.{other}
{END}
"
    )
}

/// Returns where an agent's instructions go: `~/.codex/AGENTS.md` and `~/.gemini/GEMINI.md` (global), or `.cursor/rules/devboard.mdc`, `.github/copilot-instructions.md` and `AGENTS.md` under the project folder.
pub fn target_path(agent: &str, home: &Path, project: &Path) -> PathBuf {
    match agent {
        "codex" => home.join(".codex/AGENTS.md"),
        "gemini" => home.join(".gemini/GEMINI.md"),
        "cursor" => project.join(".cursor/rules/devboard.mdc"),
        "copilot" => project.join(".github/copilot-instructions.md"),
        _ => project.join("AGENTS.md"),
    }
}

/// Returns `existing` with the marked block replaced by `block` when both markers are present (the text around it kept), else with `block` appended after one blank line (or alone when `existing` is blank).
pub fn merge(existing: &str, block: &str) -> String {
    if let (Some(s), Some(_)) = (existing.find(START), existing.find(END)) {
        let head = &existing[..s];
        let rest = &existing[s + START.len()..];
        let tail = rest.split_once(END).map(|(_, t)| t).unwrap_or("");
        return format!("{head}{}{tail}", block.trim_end_matches('\n'));
    }
    if existing.trim().is_empty() {
        block.to_string()
    } else {
        format!("{}\n\n{block}", existing.trim_end_matches('\n'))
    }
}

/// Writes an agent's instructions (Cursor: the rule file is replaced by its header plus the block; others: merged into the file, whose own text stays whatever encoding it has, see `model::text::decode`, and is written back as UTF-8) and returns the path written. Fails, writing nothing, when the file is there and cannot be read.
pub fn setup(agent: &str, home: &Path, project: &Path, cli: &str) -> Result<PathBuf> {
    let path = target_path(agent, home, project);
    let block = snippet(cli);
    let text = if agent == "cursor" {
        format!("{CURSOR_HEAD}{block}")
    } else {
        let mine = match std::fs::read(&path) {
            Ok(b) => crate::model::text::decode(&b),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(e.into()),
        };
        merge(&mine, &block)
    };
    std::fs::create_dir_all(path.parent().unwrap_or(project))?;
    std::fs::write(&path, text)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instructions_saved_in_another_encoding_stay() {
        let home = std::env::temp_dir().join(format!("anyboard-setup-{}", std::process::id()));
        let path = target_path("codex", &home, &home);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let wide: Vec<u8> = [0xff, 0xfe].into_iter().chain("# Meu\n\nnão apague\n".encode_utf16().flat_map(u16::to_le_bytes)).collect();
        std::fs::write(&path, wide).unwrap();
        setup("codex", &home, &home, "devboard").unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_dir_all(&home).unwrap();
        assert!(text.starts_with("# Meu\n\nnão apague\n") && text.contains(START), "{text}");
    }

    #[test]
    fn merge_replaces_block_and_keeps_text() {
        let first = merge("# Mine\n\nkeep me\n", &snippet("x"));
        assert!(first.starts_with("# Mine\n\nkeep me\n\n<!-- devboard:start -->"));
        let again = merge(&format!("{first}after\n"), &snippet("y"));
        assert_eq!(again.matches(START).count(), 1);
        assert!(!snippet("devboard").contains("not on the PATH") && first.contains("devboard item <card>") && first.contains("### Operator"));
        assert!(again.contains("use `y` instead") && again.ends_with("<!-- devboard:end -->\nafter\n"));
    }
}
