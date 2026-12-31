use serde_json::Value;

/// Returns `s` in double quotes with Rust's string escapes: backslash, the double quote, tab, newline, carriage return and every non-printable character escaped; printable characters, accented letters included, stay as they are.
pub fn quoted(s: &str) -> String {
    format!("{s:?}")
}

/// Returns whether a character is printable: false for C0/C1 controls, DEL, format characters (`is_format_char`), line and paragraph separators, and space separators other than the ASCII space.
pub fn is_printable(c: char) -> bool {
    let n = c as u32;
    if n < 0x20 || (0x7f..=0xa0).contains(&n) {
        return false;
    }
    if matches!(n, 0x1680 | 0x2000..=0x200a | 0x2028 | 0x2029 | 0x202f | 0x205f | 0x3000) {
        return false;
    }
    !is_format_char(c) && !(0xd800..=0xdfff).contains(&n) && !(0xe000..=0xf8ff).contains(&n)
}

/// Returns whether a character is in Unicode general category Cf (format characters such as U+200B zero-width space, U+202E right-to-left override and U+FEFF byte order mark).
pub fn is_format_char(c: char) -> bool {
    matches!(c as u32,
        0x00ad | 0x0600..=0x0605 | 0x061c | 0x06dd | 0x070f | 0x0890..=0x0891 | 0x08e2 | 0x180e
        | 0x200b..=0x200f | 0x202a..=0x202e | 0x2060..=0x2064 | 0x2066..=0x206f | 0xfeff
        | 0xfff9..=0xfffb | 0x110bd | 0x110cd | 0x13430..=0x1343f | 0x1bca0..=0x1bca3
        | 0x1d173..=0x1d17a | 0xe0001 | 0xe0020..=0xe007f)
}

/// Returns whether a JSON value counts as set: null, false, 0, "", [] and {} are false; everything else is true.
pub fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
    }
}

/// Returns a JSON value as compact JSON text (`"text"`, `true`, `null`, `2.5`, `["a","b"]`).
pub fn json_text(v: &Value) -> String {
    serde_json::to_string(v).unwrap_or_default()
}

/// Returns a value as devboard prints it in text output: strings as they are, everything else as compact JSON.
pub fn plain(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => json_text(other),
    }
}

/// Returns `plain` of a value on one line, whole, for a line of a list: no text of a person or an agent starts a line of its own there.
pub fn flat(v: &Value) -> String {
    plain(v).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Returns the text of a card file, whatever program saved it: UTF-16 when it starts with that mark (as `>` of Windows PowerShell writes), else UTF-8, with each byte that is not UTF-8 read as Windows-1252, so a file saved in that encoding or in Latin-1 keeps its accents. The marks of UTF-16 are left out.
pub fn decode(bytes: &[u8]) -> String {
    let wide = |unit: fn([u8; 2]) -> u16| String::from_utf16_lossy(&bytes[2..].chunks_exact(2).map(|b| unit([b[0], b[1]])).collect::<Vec<_>>());
    match bytes {
        [0xff, 0xfe, ..] => return wide(u16::from_le_bytes),
        [0xfe, 0xff, ..] => return wide(u16::from_be_bytes),
        _ => {}
    }
    const HIGH: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
    ];
    let mut out = String::with_capacity(bytes.len());
    for part in bytes.utf8_chunks() {
        out.push_str(part.valid());
        out.extend(part.invalid().iter().map(|&b| if (0x80..0xa0).contains(&b) { HIGH[usize::from(b) - 0x80] } else { char::from(b) }));
    }
    out
}

/// Returns a JSON value indented by 2 spaces with non-ASCII characters kept, the form of every JSON file devboard writes.
pub fn pretty(v: &Value) -> String {
    serde_json::to_string_pretty(v).unwrap_or_default()
}

/// Returns an I/O error on `path` as `<path>: <message>`, the message without the OS error number.
pub fn io_text(e: &std::io::Error, path: &str) -> String {
    let s = e.to_string();
    format!("{path}: {}", s.split(" (os error").next().unwrap_or(&s))
}

/// Returns a JSON value as compact JSON text with every non-ASCII character written as `\uXXXX` (surrogate pairs above U+FFFF), so the text survives any console code page.
pub fn ascii_json(v: &Value) -> String {
    let mut out = String::new();
    for c in json_text(v).chars() {
        if c.is_ascii() {
            out.push(c);
        } else {
            let mut buf = [0u16; 2];
            for unit in c.encode_utf16(&mut buf) {
                out.push_str(&format!("\\u{unit:04x}"));
            }
        }
    }
    out
}

/// Returns the mentions of a message text as (kind, id), in order: every `@[label](kind:id)` whose kind is `user`, `agent` or `board` and whose id is not blank and has no whitespace.
pub fn mentions(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for part in text.split("@[").skip(1) {
        let Some((_, rest)) = part.split_once("](") else { continue };
        let Some((target, _)) = rest.split_once(')') else { continue };
        let Some((kind, id)) = target.split_once(':') else { continue };
        if ["user", "agent", "board"].contains(&kind) && !id.is_empty() && !id.contains(char::is_whitespace) {
            out.push((kind.to_string(), id.to_string()));
        }
    }
    out
}
