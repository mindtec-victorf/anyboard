use std::fmt;

#[derive(Debug)]
pub enum BoardError {
    Usage(String),
    NotFound(String),
    ReadOnly(String),
    Claimed(String),
    Conflict(String, serde_json::Value),
    Io(String),
    Findings,
    Told(i32),
}

impl BoardError {
    /// Returns the process exit code: 1 for `Findings` (validate/audit problems), the one `Told` carries, 3 for `Claimed` and `Conflict`, 2 for every other error.
    pub fn exit_code(&self) -> i32 {
        match self {
            BoardError::Findings => 1,
            BoardError::Told(code) => *code,
            BoardError::Claimed(_) | BoardError::Conflict(..) => 3,
            _ => 2,
        }
    }

    /// Returns what stderr gets without its last newline, the error always on the last line: a message of several lines has its first one moved to the end (see `headline_last`). It is `conflict: <msg>` for `Claimed`/`Conflict`, `error: <msg>` for the others, and an empty string for `Findings` and `Told`, which were already printed.
    pub fn render(&self) -> String {
        match self {
            BoardError::Findings | BoardError::Told(_) => String::new(),
            BoardError::Claimed(m) | BoardError::Conflict(m, _) => headline_last(&format!("conflict: {m}")),
            BoardError::Usage(m) | BoardError::NotFound(m) | BoardError::ReadOnly(m) | BoardError::Io(m) => headline_last(&format!("error: {m}")),
        }
    }
}

/// Returns `text` with its first line, without a colon at its end, moved after the others, so a reader of the last line only still sees the error; a text of one line stays as it is.
pub fn headline_last(text: &str) -> String {
    match text.trim_end().split_once('\n') {
        Some((first, rest)) => format!("{}\n{}", rest.trim_matches(['\r', '\n']), first.trim_end().trim_end_matches(':')),
        None => text.to_string(),
    }
}

impl BoardError {
    /// Returns the bare message of an error (without the `error: ` or `conflict: ` prefix); empty for `Findings` and `Told`.
    pub fn message(&self) -> String {
        match self {
            BoardError::Findings | BoardError::Told(_) => String::new(),
            BoardError::Usage(m) | BoardError::NotFound(m) | BoardError::ReadOnly(m) | BoardError::Claimed(m) | BoardError::Io(m) | BoardError::Conflict(m, _) => m.clone(),
        }
    }

    /// Returns the error as error rows and HTTP 500 bodies show it: `<kind>: <message>` (BoardError, NotFound, ReadOnly, Claimed, Conflict, IoError); an I/O message that already starts with a kind such as `JSONDecodeError:` is returned unchanged.
    pub fn row_message(&self) -> String {
        let class = match self {
            BoardError::NotFound(_) => "NotFound",
            BoardError::ReadOnly(_) => "ReadOnly",
            BoardError::Claimed(_) => "Claimed",
            BoardError::Conflict(..) => "Conflict",
            BoardError::Io(m) if m.split_once(": ").is_some_and(|(c, _)| c.ends_with("Error")) => return m.clone(),
            BoardError::Io(_) => "IoError",
            _ => "BoardError",
        };
        format!("{class}: {}", self.message())
    }
}

impl fmt::Display for BoardError {
    /// Writes the same text as `render`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.render())
    }
}

impl From<std::io::Error> for BoardError {
    /// Converts an I/O error into `BoardError::Io` carrying the OS message.
    fn from(e: std::io::Error) -> Self {
        BoardError::Io(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, BoardError>;
