use crate::dom::{el, enc, icon, qsa, Kid};
use web_sys::Element;

#[derive(Debug, PartialEq)]
pub enum Tok {
    Text(String),
    Bold(String),
    Code(String),
    Link(String, String),
    Url(String),
    Italic(String),
    Strike(String),
    Mention(String, String, String),
    Image(String, String),
}

/// Returns the end of a run starting at `i` of characters for which `ok` holds, at least one long; None when the run is empty.
fn run(s: &[char], i: usize, ok: impl Fn(char) -> bool) -> Option<usize> {
    let mut j = i;
    while j < s.len() && ok(s[j]) {
        j += 1;
    }
    (j > i).then_some(j)
}

/// Returns whether `s` holds `pat` at `i`.
fn at(s: &[char], i: usize, pat: &str) -> bool {
    let p: Vec<char> = pat.chars().collect();
    s.len() >= i + p.len() && s[i..i + p.len()] == p[..]
}

/// Returns the end of an `http://` or `https://` address at `i` whose body runs while `ok` holds, or None.
fn url_end(s: &[char], i: usize, ok: impl Fn(char) -> bool) -> Option<usize> {
    let body = if at(s, i, "https://") { i + 8 } else if at(s, i, "http://") { i + 7 } else { return None };
    run(s, body, ok)
}

/// Returns the `[label](target)` that starts at `i` as (label, target, end), the target a run without whitespace that `ok` accepts, or None.
fn bracket(s: &[char], i: usize, ok: impl Fn(&str) -> bool) -> Option<(String, String, usize)> {
    let j = run(s, i + 1, |c| c != ']' && c != '\n')?;
    if !at(s, j, "](") {
        return None;
    }
    let k = run(s, j + 2, |c| c != ')' && !c.is_whitespace())?;
    let target: String = s[j + 2..k].iter().collect();
    (at(s, k, ")") && ok(&target)).then(|| (s[i + 1..j].iter().collect(), target, k + 1))
}

/// Returns the inline mark that starts at `i` and where it ends, trying in order: `**bold**`, `~~strike~~`, `` `code` ``, a mention `@[label](user:<name>)`, `@[label](agent:<name>)` or `@[label](board:<id>)`, an image of this server `![alt](/api/…)`, `[text](http link)`, a bare http link, `*italic*` and `_italic_`.
fn mark_at(s: &[char], i: usize) -> Option<(Tok, usize)> {
    let txt = |a: usize, b: usize| s[a..b].iter().collect::<String>();
    if at(s, i, "~~") {
        if let Some(j) = run(s, i + 2, |c| c != '~' && c != '\n') {
            if at(s, j, "~~") {
                return Some((Tok::Strike(txt(i + 2, j)), j + 2));
            }
        }
    }
    if at(s, i, "@[") {
        let kind = |t: &str| t.split_once(':').filter(|(k, id)| ["user", "agent", "board"].contains(k) && !id.is_empty()).map(|(k, id)| (k.to_string(), id.to_string()));
        if let Some((label, target, end)) = bracket(s, i + 1, |t| kind(t).is_some()) {
            let (k, id) = kind(&target)?;
            return Some((Tok::Mention(k, id, label), end));
        }
    }
    if at(s, i, "![") {
        if let Some((alt, src, end)) = bracket(s, i + 1, |t| t.starts_with("/api/")) {
            return Some((Tok::Image(alt, src), end));
        }
    }
    if at(s, i, "**") {
        if let Some(j) = run(s, i + 2, |c| c != '*' && c != '\n') {
            if at(s, j, "**") {
                return Some((Tok::Bold(txt(i + 2, j)), j + 2));
            }
        }
    }
    if s[i] == '`' {
        if let Some(j) = run(s, i + 1, |c| c != '`' && c != '\n') {
            if at(s, j, "`") {
                return Some((Tok::Code(txt(i + 1, j)), j + 1));
            }
        }
    }
    if s[i] == '[' {
        if let Some(j) = run(s, i + 1, |c| c != ']' && c != '\n') {
            if at(s, j, "](") {
                if let Some(k) = url_end(s, j + 2, |c| c != ')' && !c.is_whitespace()) {
                    if at(s, k, ")") {
                        return Some((Tok::Link(txt(i + 1, j), txt(j + 2, k)), k + 1));
                    }
                }
            }
        }
    }
    if let Some(j) = url_end(s, i, |c| !c.is_whitespace() && c != ')' && c != '<') {
        return Some((Tok::Url(txt(i, j)), j));
    }
    for m in ['*', '_'] {
        if s[i] == m && i + 1 < s.len() && s[i + 1] != m && !s[i + 1].is_whitespace() {
            let j = run(s, i + 2, |c| c != m && c != '\n').unwrap_or(i + 2);
            if j < s.len() && s[j] == m {
                return Some((Tok::Italic(txt(i + 1, j)), j + 1));
            }
        }
    }
    None
}

/// Splits one line into text and inline marks (see `mark_at`), leftmost mark first; nothing is read as HTML.
pub fn inline_tokens(line: &str) -> Vec<Tok> {
    let s: Vec<char> = line.chars().collect();
    let mut out = Vec::new();
    let (mut i, mut from) = (0, 0);
    while i < s.len() {
        match mark_at(&s, i) {
            Some((tok, end)) => {
                if i > from {
                    out.push(Tok::Text(s[from..i].iter().collect()));
                }
                out.push(tok);
                i = end;
                from = end;
            }
            None => i += 1,
        }
    }
    if from < s.len() {
        out.push(Tok::Text(s[from..].iter().collect()));
    }
    out
}

/// Shows image `src` alone over the darkened page, as large as the window allows at its own proportion; Esc, a click outside it or a click on it closes it.
fn view_image(src: String) {
    crate::dom::spawn(async move {
        crate::dom::modal(move |close| el("img.full").a("src", &src).a("alt", "").on("click", move |_| close(serde_json::Value::Null)).e()).await;
    });
}

/// Returns the inline markdown of one line as nodes: bold, italic, strike, code, links and bare http links (opening in a new tab), images of this server (a click shows one full screen, see `view_image`), and mentions as chips (a person, an agent with its glyph, a board with its glyph that opens it); everything else stays text.
pub fn inline(line: &str) -> Vec<Kid> {
    let link = |href: &str, label: String| Kid::from(el("a").a("href", href).a("target", "_blank").a("rel", "noopener").c(label));
    inline_tokens(line)
        .into_iter()
        .map(|t| match t {
            Tok::Text(x) => x.into(),
            Tok::Bold(x) => el("b").c(x).into(),
            Tok::Code(x) => el("code").c(x).into(),
            Tok::Link(label, href) => link(&href, label),
            Tok::Url(u) => link(&u.clone(), u),
            Tok::Italic(x) => el("i").c(x).into(),
            Tok::Strike(x) => el("s").c(x).into(),
            Tok::Image(alt, src) => {
                let full = src.clone();
                el("img.shot").a("src", src).a("alt", &alt).a("title", alt).a("loading", "lazy").on("click", move |e| {
                    e.stop_propagation();
                    view_image(full.clone());
                }).into()
            }
            Tok::Mention(k, id, label) => match k.as_str() {
                "board" => el("a.mn.q").a("href", format!("#/b/{}", enc(&id))).c(icon("board")).c(label).into(),
                "agent" => el("span.mn.a").a("title", &id).c(icon("bot")).c(label).into(),
                _ => el("span.mn.p").a("title", &id).c(format!("@{label}")).into(),
            },
        })
        .collect()
}

/// Returns the checklist item of a line (`- [ ] text`, `* [x] text`, after any indent) as (done, text), or None.
pub fn check_item(l: &str) -> Option<(bool, String)> {
    let t = l.trim_start();
    let rest = t.strip_prefix("- [").or_else(|| t.strip_prefix("* ["))?;
    let mut ch = rest.chars();
    let mark = ch.next()?;
    let after = ch.as_str().strip_prefix("] ")?;
    match mark {
        ' ' => Some((false, after.to_string())),
        'x' | 'X' => Some((true, after.to_string())),
        _ => None,
    }
}

/// Returns the checklist items of a card text, in order.
pub fn checklist(md: &str) -> Vec<(bool, String)> {
    md.lines().filter_map(check_item).collect()
}

/// Returns the text of a heading line (`#` to `######` and a space), or None.
fn heading(l: &str) -> Option<&str> {
    let n = l.chars().take_while(|c| *c == '#').count();
    (1..=6).contains(&n).then(|| l[n..].strip_prefix(' ')).flatten()
}

/// Returns the text of a `>` quote line, after at most one whitespace character, or None.
fn quote(l: &str) -> Option<&str> {
    let r = l.strip_prefix('>')?;
    let mut c = r.chars();
    Some(match c.next() {
        Some(w) if w.is_whitespace() => c.as_str(),
        _ => r,
    })
}

/// Returns a list item line as (numbered, text): `- x`, `* x`, `1. x` or `1) x` after any indent; None for other lines.
fn list_item(l: &str) -> Option<(bool, &str)> {
    let t = l.trim_start();
    if let Some(r) = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")) {
        return Some((false, r));
    }
    let d = t.chars().take_while(char::is_ascii_digit).count();
    if d == 0 {
        return None;
    }
    let r = &t[d..];
    r.strip_prefix(". ").or_else(|| r.strip_prefix(") ")).map(|x| (true, x))
}

/// Returns the cells of a table line, trimmed, or None when `l` does not start with `|`; the last `|` may be missing, and `\\|` is a bar inside a cell.
fn cells(l: &str) -> Option<Vec<String>> {
    let t = l.trim().strip_prefix('|')?;
    let t = t.strip_suffix('|').filter(|r| !r.ends_with('\\')).unwrap_or(t);
    Some(t.replace("\\|", "\u{1}").split('|').map(|c| c.trim().replace('\u{1}', "|")).collect())
}

/// Returns whether `l` is the line of dashes under the heading of a table (`|---|:--:|`).
fn table_rule(l: &str) -> bool {
    cells(l).is_some_and(|c| c.iter().all(|x| x.contains('-') && x.chars().all(|ch| matches!(ch, '-' | ':'))))
}

/// Returns the table that starts at line `i` of `lines` as its rows of cells, the heading first and each row with as many cells as the heading, and how many lines it takes; None when no table starts there.
fn table_at(lines: &[&str], i: usize) -> Option<(Vec<Vec<String>>, usize)> {
    let head = cells(lines[i])?;
    if !lines.get(i + 1).is_some_and(|l| table_rule(l)) {
        return None;
    }
    let n = head.len();
    let body: Vec<Vec<String>> = lines[i + 2..].iter().map_while(|l| cells(l)).map(|mut r| {
        r.resize(n, String::new());
        r
    }).collect();
    let took = body.len() + 2;
    Some((std::iter::once(head).chain(body).collect(), took))
}

/// Renders markdown as plain elements: headings (as `h3`), bullet and numbered lists, `>` quotes, fenced code, tables (scrolling sideways when wider than the text), paragraphs and the inline marks of `inline`; with `card` it leaves out the title line, the checklist (shown on its own), the line of the Checklist section that says how to add items and headings with nothing under them. Nothing is read as HTML.
pub fn render_md(md: &str, card: bool) -> Element {
    let out = el("div.md").e();
    let mut para: Vec<String> = Vec::new();
    let mut code: Option<Vec<String>> = None;
    let mut list: Option<(bool, Element)> = None;
    let mut quote_el: Option<Element> = None;
    let put = |k: Kid| crate::dom::add(&out, k);
    let flush = |para: &mut Vec<String>, list: &mut Option<(bool, Element)>, quote_el: &mut Option<Element>| {
        if !para.is_empty() {
            put(el("p").c(inline(&para.join(" "))).into());
        }
        para.clear();
        *list = None;
        *quote_el = None;
    };
    let lines: Vec<&str> = md.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).collect();
    let mut from = 0;
    for (i, l) in lines.iter().copied().enumerate() {
        if i < from {
            continue;
        }
        if let Some(c) = code.as_mut() {
            if l.starts_with("```") {
                put(el("pre").c(c.join("\n")).into());
                code = None;
            } else {
                c.push(l.to_string());
            }
            continue;
        }
        if l.starts_with("```") {
            flush(&mut para, &mut list, &mut quote_el);
            code = Some(Vec::new());
            continue;
        }
        if card && (check_item(l).is_some() || (i == 0 && l.starts_with("# "))) {
            flush(&mut para, &mut list, &mut quote_el);
            continue;
        }
        if card && l.contains("`- [ ]`") && lines[..i].iter().rev().find_map(|p| heading(p)).is_some_and(|h| h.trim() == "Checklist") {
            continue;
        }
        if let Some((rows, took)) = table_at(&lines, i) {
            flush(&mut para, &mut list, &mut quote_el);
            let row = |tag: &str, r: &[String]| r.iter().fold(el("tr"), |tr, c| tr.c(el(tag).c(inline(c))));
            let body = rows[1..].iter().fold(el("tbody"), |b, r| b.c(row("td", r)));
            put(el("div.md-table").a("tabindex", "0").c(el("table").c(el("thead").c(row("th", &rows[0]))).c(body)).into());
            from = i + took;
            continue;
        }
        if let Some(h) = heading(l) {
            flush(&mut para, &mut list, &mut quote_el);
            put(el("h3").c(inline(h)).into());
            continue;
        }
        if let Some(q) = quote(l) {
            if quote_el.is_none() {
                flush(&mut para, &mut list, &mut quote_el);
                let b = el("blockquote").e();
                put(b.clone().into());
                quote_el = Some(b);
            } else if let Some(b) = &quote_el {
                crate::dom::add(b, el("br").into());
            }
            if let Some(b) = &quote_el {
                crate::dom::add(b, inline(q).into());
            }
            continue;
        }
        if let Some((numbered, txt)) = list_item(l) {
            if list.as_ref().is_none_or(|(n, _)| *n != numbered) {
                let keep = list.take();
                flush(&mut para, &mut list, &mut quote_el);
                list = match keep {
                    Some(k) if k.0 == numbered => Some(k),
                    _ => {
                        let e = el(if numbered { "ol" } else { "ul" }).e();
                        put(e.clone().into());
                        Some((numbered, e))
                    }
                };
            }
            if let Some((_, e)) = &list {
                crate::dom::add(e, el("li").c(inline(txt)).into());
            }
            continue;
        }
        if l.trim().is_empty() {
            flush(&mut para, &mut list, &mut quote_el);
            continue;
        }
        list = None;
        quote_el = None;
        para.push(l.trim().to_string());
    }
    flush(&mut para, &mut list, &mut quote_el);
    if let Some(c) = code {
        put(el("pre").c(c.join("\n")).into());
    }
    if card {
        for h in qsa(&out, "h3") {
            if h.next_element_sibling().is_none_or(|n| n.tag_name() == "H3") {
                h.remove();
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_marks_split_the_line() {
        assert_eq!(
            inline_tokens("a **b** `c` [d](https://e.f/g) h https://i.j *k* _l_ 2*3"),
            vec![
                Tok::Text("a ".into()), Tok::Bold("b".into()), Tok::Text(" ".into()), Tok::Code("c".into()), Tok::Text(" ".into()),
                Tok::Link("d".into(), "https://e.f/g".into()), Tok::Text(" h ".into()), Tok::Url("https://i.j".into()), Tok::Text(" ".into()),
                Tok::Italic("k".into()), Tok::Text(" ".into()), Tok::Italic("l".into()), Tok::Text(" 2*3".into()),
            ]
        );
        assert_eq!(inline_tokens("<b>x</b>"), vec![Tok::Text("<b>x</b>".into())]);
        assert_eq!(inline_tokens("* not italic*"), vec![Tok::Text("* not italic*".into())]);
    }

    #[test]
    fn mentions_strike_and_images_are_marks() {
        assert_eq!(
            inline_tokens("@[Ana](user:ana) e @[claude-igor](agent:claude-igor) ~~x~~ no @[Natal](board:natal)."),
            vec![
                Tok::Mention("user".into(), "ana".into(), "Ana".into()), Tok::Text(" e ".into()),
                Tok::Mention("agent".into(), "claude-igor".into(), "claude-igor".into()), Tok::Text(" ".into()), Tok::Strike("x".into()),
                Tok::Text(" no ".into()), Tok::Mention("board".into(), "natal".into(), "Natal".into()), Tok::Text(".".into()),
            ]
        );
        assert_eq!(inline_tokens("![p](/api/b/x/cards/1/files/p.png)"), vec![Tok::Image("p".into(), "/api/b/x/cards/1/files/p.png".into())]);
        assert_eq!(inline_tokens("a@[b](card:1)"), vec![Tok::Text("a@[b](card:1)".into())]);
        assert_eq!(inline_tokens("![x](https://e.f/t.png)"), vec![Tok::Text("!".into()), Tok::Link("x".into(), "https://e.f/t.png".into())]);
    }

    #[test]
    fn a_table_is_read_with_its_heading_and_even_rows() {
        let lines = ["| Ficha | Nota |", "|---|:-:|", "| M01 | a \\| b | extra |", "| M02", "", "| x |"];
        let row = |a: &str, b: &str| vec![a.to_string(), b.to_string()];
        assert_eq!(table_at(&lines, 0), Some((vec![row("Ficha", "Nota"), row("M01", "a | b"), row("M02", "")], 4)));
        assert!(table_at(&lines, 2).is_none() && table_at(&lines, 5).is_none() && !table_rule("| - x |") && !table_rule("---"));
    }

    #[test]
    fn checklist_and_block_lines_are_recognised() {
        assert_eq!(checklist("# T\n- [ ] one\n  * [X] two\n- [y] no\n- [ ]no"), vec![(false, "one".into()), (true, "two".into())]);
        assert_eq!(heading("## Plan"), Some("Plan"));
        assert_eq!(heading("####### x"), None);
        assert_eq!(heading("#x"), None);
        assert_eq!(quote("> a"), Some("a"));
        assert_eq!(quote(">a"), Some("a"));
        assert_eq!(list_item("  2) b"), Some((true, "b")));
        assert_eq!(list_item("- "), Some((false, "")));
        assert_eq!(list_item("2.b"), None);
    }
}
