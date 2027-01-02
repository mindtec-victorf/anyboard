use serde_json::Value;
use std::collections::{HashMap, HashSet};

const CELLS: usize = 4 << 20;

pub type Writers = HashMap<String, (f64, Value)>;

#[derive(Debug, PartialEq)]
pub struct Joined {
    pub text: String,
    pub clash: Option<Clash>,
}

#[derive(Debug, PartialEq)]
pub struct Clash {
    pub mine: bool,
    pub back: String,
    pub lost: Value,
    pub kept: Value,
}

struct Hunk {
    from: usize,
    to: usize,
    lines: Vec<String>,
}

enum Part {
    Plain(Vec<String>),
    Clash(Vec<String>, Vec<String>),
}

/// Returns text line `l` without the spaces around it, its bullet and its box: how `Writers` names it.
pub fn bare(l: &str) -> String {
    let l = l.trim_start_matches('\u{feff}').trim();
    let l = l.strip_prefix(['-', '*']).filter(|r| r.starts_with([' ', '\t'])).map_or(l, str::trim_start);
    let l = ["[ ]", "[x]", "[X]"].iter().find_map(|b| l.strip_prefix(b)).unwrap_or(l);
    l.trim().to_string()
}

/// Returns where the mark of the box of checklist line `l` is, None for any other line.
fn mark(l: &str) -> Option<usize> {
    let rest = l.trim_start().strip_prefix(['-', '*']).filter(|r| r.starts_with([' ', '\t']))?.trim_start();
    ["[ ]", "[x]", "[X]"].iter().any(|b| rest.starts_with(b)).then(|| l.len() - rest.len() + 1)
}

/// Returns line `l` as two versions compare it: without its `\r` or byte order mark, and with an open box.
fn key(l: &str) -> String {
    let mut k = l.to_string();
    if let Some(i) = mark(l) {
        k.replace_range(i..=i, " ");
    }
    k.trim_end_matches('\r').trim_start_matches('\u{feff}').to_string()
}

/// Returns whether line `l` says something: it has a letter or a digit.
fn says(l: &str) -> bool {
    l.chars().any(char::is_alphanumeric)
}

/// Returns, for each line of `lines`, whether it is in a fenced code block or opens or closes one.
fn fenced<S: AsRef<str>>(lines: &[S]) -> Vec<bool> {
    let mut on = false;
    let mut flip = |l: &str| {
        let fence = l.trim_start().starts_with("```");
        on ^= fence;
        on || fence
    };
    lines.iter().map(|l| flip(l.as_ref())).collect()
}

/// Returns whether line `a` became line `b` by an edit of its wording: what both start and end with is at least half of the longer one.
fn reworded(a: &str, b: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (key(a).chars().collect(), key(b).chars().collect());
    let head = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let tail = a.iter().rev().zip(b.iter().rev()).take(a.len().min(b.len()) - head).take_while(|(x, y)| x == y).count();
    (head + tail) * 2 >= a.len().max(b.len())
}

/// Returns what turns lines `was` into `now`, in order: each run of lines that changed, a line that only changed its box, or its line ending, on its own, and, where as many lines came as left, each line that was only reworded on its own, whatever its neighbours became. Texts whose changed middle is too long to compare line by line give one run.
fn hunks(was: &[&str], now: &[&str]) -> Vec<Hunk> {
    let (a, b): (Vec<String>, Vec<String>) = (was.iter().map(|l| key(l)).collect(), now.iter().map(|l| key(l)).collect());
    let head = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let tail = a.iter().rev().zip(b.iter().rev()).take(a.len().min(b.len()) - head).take_while(|(x, y)| x == y).count();
    let (n, m) = (a.len() - head - tail, b.len() - head - tail);
    let mut same: Vec<(usize, usize)> = (0..head).map(|i| (i, i)).collect();
    if n * m <= CELLS {
        let mut len = vec![0u32; (n + 1) * (m + 1)];
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                len[i * (m + 1) + j] = if a[head + i] == b[head + j] { len[(i + 1) * (m + 1) + j + 1] + 1 } else { len[(i + 1) * (m + 1) + j].max(len[i * (m + 1) + j + 1]) };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < n && j < m {
            if a[head + i] == b[head + j] {
                same.push((head + i, head + j));
                (i, j) = (i + 1, j + 1);
            } else if len[(i + 1) * (m + 1) + j] >= len[i * (m + 1) + j + 1] {
                i += 1;
            } else {
                j += 1;
            }
        }
    }
    same.extend((0..tail).map(|i| (a.len() - tail + i, b.len() - tail + i)));
    let mut out: Vec<Hunk> = Vec::new();
    let (mut x, mut y) = (0, 0);
    for (i, j) in same.into_iter().chain([(a.len(), b.len())]) {
        if i - x == j - y {
            let mut run = false;
            for k in 0..i - x {
                let (alone, line) = (reworded(was[x + k], now[y + k]), now[y + k].to_string());
                match out.last_mut() {
                    Some(h) if run && !alone => {
                        h.to += 1;
                        h.lines.push(line);
                    }
                    _ => out.push(Hunk { from: x + k, to: x + k + 1, lines: vec![line] }),
                }
                run = !alone;
            }
        } else if x < i || y < j {
            out.push(Hunk { from: x, to: i, lines: now[y..j].iter().map(|l| l.to_string()).collect() });
        }
        if i < a.len() && j < b.len() && was[i] != now[j] {
            out.push(Hunk { from: i, to: i + 1, lines: vec![now[j].to_string()] });
        }
        (x, y) = (i + 1, j + 1);
    }
    out
}

/// Returns lines `from` to `to` of `was` after `hunks`, all of them inside that range.
fn region(was: &[&str], from: usize, to: usize, hunks: &[Hunk]) -> Vec<String> {
    let (mut out, mut at) = (Vec::new(), from);
    for h in hunks {
        out.extend(was[at..h.from].iter().map(|l| l.to_string()));
        out.extend(h.lines.iter().cloned());
        at = h.to;
    }
    out.extend(was[at..to].iter().map(|l| l.to_string()));
    out
}

/// Returns the line both versions `x` and `y` of line `was` make when one of them only changed its box and the other its wording, None otherwise.
fn ticked(was: &str, x: &str, y: &str) -> Option<String> {
    let (tick, line) = if key(x) == key(was) { (x, y) } else if key(y) == key(was) { (y, x) } else { return None };
    let (from, to) = (mark(tick)?, mark(line)?);
    let mut line = line.to_string();
    line.replace_range(to..=to, &tick[from..=from]);
    Some(line)
}

/// Returns when line `l` was last brought or taken out, by `w`.
fn time(w: &Writers, l: &str) -> f64 {
    w.get(&bare(l)).or_else(|| w.get("")).map_or(0.0, |(t, _)| *t)
}

/// Returns the newest entry of `w` for the lines that `now` brought to `was` or took out of it.
fn newest(w: &Writers, was: &[&str], now: &[String]) -> (f64, Value) {
    let (a, b): (HashSet<&str>, HashSet<&str>) = (was.iter().copied().collect(), now.iter().map(String::as_str).collect());
    let known = a.symmetric_difference(&b).filter_map(|l| w.get(&bare(l)).filter(|_| says(l)));
    known.max_by(|x, y| x.0.total_cmp(&y.0)).or_else(|| w.get("")).cloned().unwrap_or((0.0, Value::Null))
}

/// Adds block `x` at the end of `out`; of the blank lines both have where they meet, only the longer run stays.
fn add(out: &mut Vec<String>, x: Vec<String>) {
    let blank = |l: &&String| l.trim().is_empty();
    let twice = out.iter().rev().take_while(blank).count().min(x.iter().take_while(blank).count());
    out.truncate(out.len() - twice);
    out.extend(x);
}

/// Puts together two lists of blocks, each block with its time, the older one first and, of the same time, in the order of their text; the blocks of one list keep their order, and they meet as `add` says.
fn blend(a: Vec<(f64, Vec<String>)>, b: Vec<(f64, Vec<String>)>) -> Vec<String> {
    let run = |l: &mut std::iter::Peekable<std::vec::IntoIter<(f64, Vec<String>)>>, t: f64| {
        let mut out = Vec::new();
        while let Some((_, x)) = l.next_if(|(at, _)| *at == t) {
            add(&mut out, x);
        }
        out
    };
    let (mut a, mut b) = (a.into_iter().peekable(), b.into_iter().peekable());
    let mut out = Vec::new();
    while let (Some(x), Some(y)) = (a.peek().map(|x| x.0), b.peek().map(|y| y.0)) {
        if x == y {
            let (x, y) = (run(&mut a, x), run(&mut b, y));
            let (first, last) = if x <= y { (x, y) } else { (y, x) };
            add(&mut out, first);
            add(&mut out, last);
        } else {
            add(&mut out, if x < y { run(&mut a, x) } else { run(&mut b, y) });
        }
    }
    a.chain(b).for_each(|(_, x)| add(&mut out, x));
    out
}

/// Returns the depth of heading `l` (`##` is 2), None for any other line.
fn depth(l: &str) -> Option<usize> {
    let n = l.chars().take_while(|c| *c == '#').count();
    (n > 0 && l[n..].starts_with(' ')).then_some(n)
}

/// Splits `lines` where `starts` says a block begins, each block with the blank lines right before it; the lines before the first one come apart.
fn blocks(lines: Vec<String>, starts: impl Fn(&str) -> bool) -> (Vec<String>, Vec<Vec<String>>) {
    let code = fenced(&lines);
    let (mut before, mut out): (Vec<String>, Vec<Vec<String>>) = (Vec::new(), Vec::new());
    for (i, l) in lines.into_iter().enumerate() {
        if starts(&l) && (i == 0 || !code[i] || !code[i - 1]) {
            let last = out.last_mut().unwrap_or(&mut before);
            let blank = last.iter().rev().take_while(|l| l.trim().is_empty()).count();
            let mut block = last.split_off(last.len() - blank);
            block.push(l);
            out.push(block);
        } else {
            out.last_mut().unwrap_or(&mut before).push(l);
        }
    }
    (before, out)
}

/// Puts together the lines `x` and `y` that two versions brought to the same place: the sections with the same heading become one, what is the same in both comes once, and the rest goes from the oldest to the newest, by `tx` and `ty`, without splitting a section, an item from what is under it or a code block.
fn weave(x: Vec<String>, y: Vec<String>, tx: &Writers, ty: &Writers) -> Vec<String> {
    if x.is_empty() || y.is_empty() || x == y {
        return if x.is_empty() { y } else { x };
    }
    let heads = |l: &[String]| l.iter().zip(fenced(l)).filter(|(_, code)| !code).filter_map(|(l, _)| depth(l)).min();
    let first = |b: &Vec<String>| b.iter().find(|l| says(l)).map(|l| key(l));
    if let Some(d) = heads(&x).into_iter().chain(heads(&y)).min() {
        let split = |l| blocks(l, |l| depth(l) == Some(d));
        let ((bx, sx), (by, mut sy)) = (split(x), split(y));
        let mut out = weave(bx, by, tx, ty);
        let when = |b: &Vec<String>, w: &Writers| b.iter().find(|l| says(l)).map_or(0.0, |l| time(w, l));
        let mut left = Vec::new();
        for mut b in sx {
            let mut at = when(&b, tx);
            if let Some(i) = sy.iter().position(|o| first(o).is_some() && first(o) == first(&b)) {
                let mut o = sy.remove(i);
                at = at.min(when(&o, ty));
                let body = |b: &mut Vec<String>| b.split_off(b.iter().position(|l| says(l)).map_or(0, |i| i + 1));
                let (mine, theirs) = (body(&mut b), body(&mut o));
                b.extend(weave(mine, theirs, tx, ty));
            }
            left.push((at, b));
        }
        add(&mut out, blend(left, sy.into_iter().map(|b| (when(&b, ty), b)).collect()));
        return out;
    }
    let units = |l: Vec<String>, w: &Writers| {
        let (before, mut out) = blocks(l, |l| !l.trim().is_empty() && !l.starts_with([' ', '\t']));
        if !before.is_empty() {
            out.insert(0, before);
        }
        out.into_iter().map(|b| (first(&b).map_or(0.0, |l| time(w, &l)), b)).collect::<Vec<_>>()
    };
    let (mut a, mut b) = (units(x, tx), units(y, ty));
    let said = |b: &Vec<String>| b.iter().filter(|l| says(l)).map(|l| key(l)).collect::<Vec<_>>();
    for (at, u) in &mut a {
        if let Some(i) = b.iter().position(|(_, o)| !said(o).is_empty() && said(o) == said(u)) {
            let (t, o) = b.remove(i);
            *at = at.min(t);
            if o > *u {
                *u = o;
            }
        }
    }
    blend(a, b)
}

/// Returns how many times each line that says something is in `lines`, outside code blocks.
fn counts<S: AsRef<str>>(lines: &[S]) -> HashMap<String, usize> {
    let mut n = HashMap::new();
    for (l, _) in lines.iter().zip(fenced(lines)).filter(|(l, code)| !code && says(l.as_ref())) {
        *n.entry(key(l.as_ref())).or_insert(0) += 1;
    }
    n
}

/// Puts together texts `mine` and `theirs`, both written over text `base`: what only one of them changed comes as it left it, the same change in both counts once, lines both brought to the same place all stay (see `weave`), and the box of an item one ticked stays ticked when the other reworded it. Where both changed the same lines in different ways, all of these places keep the version whose lines were written last, by `my` and `their`, the greater text of the same time, and `clash` says what was left out. Swapping both versions gives the same text. None when that would repeat a line or bring back one that a version took out, as when both move the same line.
pub fn join(base: &str, mine: &str, theirs: &str, my: &Writers, their: &Writers) -> Option<Joined> {
    let split = |t| str::split(t, '\n').collect::<Vec<&str>>();
    let (o, m, t) = (split(base), split(mine), split(theirs));
    let (a, b) = (hunks(&o, &m), hunks(&o, &t));
    let (mut i, mut j, mut at) = (0, 0, 0);
    let mut parts = Vec::new();
    let mut free: HashSet<String> = HashSet::new();
    let (mut lost, mut kept) = ((0.0, Value::Null), (0.0, Value::Null));
    let mut sides = [String::new(), String::new()];
    while let Some(from) = a.get(i).into_iter().chain(b.get(j)).map(|h| h.from).min() {
        parts.push(Part::Plain(o[at..from].iter().map(|l| l.to_string()).collect()));
        at = from;
        let brings = |h: Option<&Hunk>| h.filter(|h| h.from == from && h.to == from).map(|h| h.lines.clone());
        let (x, y) = (brings(a.get(i)), brings(b.get(j)));
        if x.is_some() || y.is_some() {
            (i, j) = (i + usize::from(x.is_some()), j + usize::from(y.is_some()));
            parts.push(Part::Plain(weave(x.unwrap_or_default(), y.unwrap_or_default(), my, their)));
            continue;
        }
        let (i0, j0, mut to) = (i, j, from + 1);
        loop {
            if let Some(h) = a.get(i).filter(|h| h.from < to) {
                (i, to) = (i + 1, to.max(h.to));
            } else if let Some(h) = b.get(j).filter(|h| h.from < to) {
                (j, to) = (j + 1, to.max(h.to));
            } else {
                break;
            }
        }
        let (x, y) = (region(&o, from, to, &a[i0..i]), region(&o, from, to, &b[j0..j]));
        let both = if to == from + 1 && x.len() == 1 && y.len() == 1 { ticked(o[from], &x[0], &y[0]) } else { None };
        parts.push(if i == i0 || x == y {
            Part::Plain(y)
        } else if j == j0 {
            Part::Plain(x)
        } else if let Some(l) = both {
            Part::Plain(vec![l])
        } else {
            let (p, q) = (newest(my, &o[from..to], &x), newest(their, &o[from..to], &y));
            lost = if p.0 > lost.0 || lost.1.is_null() { p } else { lost };
            kept = if q.0 > kept.0 || kept.1.is_null() { q } else { kept };
            sides[0] += &x.join("\n");
            sides[1] += &y.join("\n");
            free.extend(o[from..to].iter().map(|l| key(l)).chain(x.iter().chain(&y).map(|l| key(l))));
            Part::Clash(x, y)
        });
        at = to;
    }
    parts.push(Part::Plain(o[at..].iter().map(|l| l.to_string()).collect()));
    let mine_lost = lost.0 < kept.0 || (lost.0 == kept.0 && sides[0] < sides[1]);
    let whole = |theirs: bool| parts.iter().flat_map(|p| match p {
        Part::Plain(l) => l,
        Part::Clash(x, y) => if theirs { y } else { x },
    }).cloned().collect::<Vec<String>>();
    let out = whole(mine_lost);
    let (co, cm, ct) = (counts(&o), counts(&m), counts(&t));
    let of = |c: &HashMap<String, usize>, l: &String| c.get(l).copied().unwrap_or(0);
    let broken = counts(&out).iter().any(|(l, n)| {
        let (was, x, y) = (of(&co, l), of(&cm, l), of(&ct, l));
        !free.contains(l) && (*n > was.max(x).max(y) || (was > x.min(y) && *n > x.min(y)))
    });
    if broken {
        return None;
    }
    let clash = parts.iter().any(|p| matches!(p, Part::Clash(..))).then(|| {
        let (lost, kept) = if mine_lost { (lost.1, kept.1) } else { (kept.1, lost.1) };
        Clash { mine: mine_lost, back: whole(!mine_lost).join("\n"), lost, kept }
    });
    Some(Joined { text: out.join("\n"), clash })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const BASE: &str = "# T\n\n## Notas\n\num\ndois\ntres\n\n## Checklist\n\n- [ ] a\n- [ ] b\n";

    fn at(t: f64) -> Writers {
        HashMap::from([(String::new(), (t, json!({"ts": t})))])
    }

    fn both(mine: &str, theirs: &str) -> Joined {
        let j = join(BASE, mine, theirs, &at(1.0), &at(2.0)).unwrap();
        assert_eq!(join(BASE, theirs, mine, &at(2.0), &at(1.0)).unwrap().text, j.text);
        assert_eq!(join(BASE, mine, &j.text, &at(1.0), &at(2.0)).unwrap().text, j.text);
        j
    }

    #[test]
    fn parts_that_do_not_meet_all_stay() {
        let j = both(&BASE.replace("um", "um A").replace("- [ ] a", "- [x] a").replace("- [ ] b\n", "- [ ] b\n- [ ] da ana\n"), &BASE.replace("dois", "dois B").replace("- [ ] a", "- [ ] a melhor").replace("- [ ] b\n", "- [ ] b\n- [ ] da bia\n"));
        assert_eq!(j.text, "# T\n\n## Notas\n\num A\ndois B\ntres\n\n## Checklist\n\n- [x] a melhor\n- [ ] b\n- [ ] da ana\n- [ ] da bia\n");
        assert_eq!(j.clash, None);
    }

    #[test]
    fn the_same_change_counts_once_and_what_one_took_out_stays_out() {
        let j = both(&BASE.replace("um\n", "").replace("tres", "3"), &BASE.replace("tres", "3").replace("dois", "2"));
        assert_eq!(j.text, BASE.replace("um\n", "").replace("dois", "2").replace("tres", "3"));
    }

    #[test]
    fn only_the_lines_both_rewrote_clash() {
        let j = both(&BASE.replace("um", "um A").replace("- [ ] b", "- [x] b"), &BASE.replace("um", "um B").replace("dois", "2"));
        assert_eq!(j.text, BASE.replace("um", "um B").replace("dois", "2").replace("- [ ] b", "- [x] b"));
        let c = j.clash.unwrap();
        assert_eq!((c.mine, c.back, c.lost), (true, BASE.replace("um", "um A").replace("dois", "2").replace("- [ ] b", "- [x] b"), json!({"ts": 1.0})));
    }

    #[test]
    fn a_line_only_one_reworded_stays_beside_one_both_rewrote() {
        let j = join("line a\nline b\nline c", "line a ana\nb ANA\nline c", "line a\nb BIA\nline c bia", &Writers::new(), &Writers::new()).unwrap();
        assert!(j.text.starts_with("line a ana\nb ") && j.text.ends_with("\nline c bia"), "{}", j.text);
        assert!(j.clash.is_some());
    }

    #[test]
    fn an_item_ticked_here_and_taken_out_there_is_a_clash() {
        let c = both(&BASE.replace("- [ ] a", "- [x] a"), &BASE.replace("- [ ] a\n", "")).clash.unwrap();
        assert!(c.mine && c.back.contains("- [x] a"));
    }

    #[test]
    fn sections_brought_to_the_same_place_are_not_mixed() {
        let end = |s: &str| format!("{BASE}\n{s}");
        assert_eq!(both(&end("## Ana\n\nx\ny\n"), &end("## Bia\n\nz\n")).text, format!("{BASE}\n## Ana\n\nx\ny\n\n## Bia\n\nz\n"));
        let j = both(&end("## Uso\n\nda ana\n"), &end("## Uso\n\nda bia\n"));
        assert_eq!(j.text.matches("## Uso").count(), 1);
        assert!(j.text.contains("da ana") && j.text.contains("da bia"));
    }

    #[test]
    fn a_line_both_moved_is_not_repeated() {
        let (mine, theirs) = (BASE.replace("um\ndois\ntres", "dois\num\ntres"), BASE.replace("um\ndois\ntres", "dois\ntres\num"));
        assert_eq!(join(BASE, &mine, &theirs, &at(1.0), &at(2.0)), None);
    }
}
