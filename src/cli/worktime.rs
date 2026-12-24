use crate::cli::args::TimeCmd;
use crate::cli::commands::{board_of, by_of, os_error, Ctx};
use crate::cli::fmt::out;
use crate::error::{BoardError, Result};
use crate::model::time::now;
use crate::store::board::Board;
use crate::store::worktime::{check_day, check_seconds, parse_length, Entry};
use serde_json::{json, Map, Value};

/// Returns a length of time as people write it: `1h30`, `2h`, `45m`, seconds left out and less than a minute as `0m`.
pub fn length(seconds: i64) -> String {
    match (seconds / 3600, seconds % 3600 / 60) {
        (0, m) => format!("{m}m"),
        (h, 0) => format!("{h}h"),
        (h, m) => format!("{h}h{m:02}"),
    }
}

/// Returns the time of a card view as `<total> (<measured> measured, <typed> typed)`, a part that is zero left out; None when the card has less than a minute.
pub fn total(view: &Map<String, Value>) -> Option<String> {
    let t = view.get("time")?;
    let part = |k: &str| t.get(k).and_then(Value::as_i64).unwrap_or(0);
    let parts: Vec<String> = ["measured", "typed"].into_iter().filter(|k| part(k) > 0).map(|k| format!("{} {k}", length(part(k)))).collect();
    Some(format!("{} ({})", length(part("measured") + part("typed")), parts.join(", ")))
}

/// Runs `time`. `add` stores time typed for a day (today when none is given) and prints the card's total. `import` reads a file with one JSON entry per line, {board, card, day, seconds, how, source, id, note?} (see `Entry::parse`), `board` defaulting to `--board`; every line is checked, its card included, before the first is written, and an error names its line. Sending a file again writes nothing new, since `source` and `id` name each entry. Blank lines are skipped.
pub fn run(ctx: &Ctx, cmd: TimeCmd) -> Result<()> {
    let mut db = ctx.rw()?;
    match cmd {
        TimeCmd::Add { c, card, length: typed, day, note } => {
            let seconds = check_seconds(Some(&json!(parse_length(&typed)?)))?;
            if seconds < 60 {
                return Err(BoardError::Usage("time must be a minute or more".into()));
            }
            let day = check_day(&day.unwrap_or_else(|| now().chars().take(10).collect()))?;
            let (tb, tc, _) = board_of(ctx, Some(&db), &c)?.target(&db, &card)?;
            let view = tb.type_time(&mut db, &tc, None, &day, seconds, note.as_deref(), &by_of(&c), None)?;
            out(&format!("card {card}: {} on {day}; total {}\n", length(seconds), total(&view).unwrap_or_default()));
        }
        TimeCmd::Import { c, file } => {
            let raw = std::fs::read_to_string(&file).map_err(|e| os_error(&e, &file))?;
            let mut ready: Vec<(Board, String, Entry)> = Vec::new();
            for (i, row) in raw.trim_start_matches('\u{feff}').lines().enumerate().filter(|(_, l)| !l.trim().is_empty()) {
                let at = |e: BoardError| BoardError::Usage(format!("{file} line {}: {}", i + 1, e.render()));
                let usage = |m: String| at(BoardError::Usage(m));
                let v: Value = serde_json::from_str(row).map_err(|e| usage(format!("invalid JSON ({e})")))?;
                let o = v.as_object().ok_or_else(|| usage("an entry is an object {board, card, day, seconds, how, source, id, note?}".into()))?;
                let name = |k: &str| match o.get(k) {
                    Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
                    Some(Value::Number(n)) => Some(n.to_string()),
                    _ => None,
                };
                let board = name("board").or_else(|| c.board.clone()).ok_or_else(|| usage("missing board (or pass --board)".into()))?;
                let card = name("card").ok_or_else(|| usage("missing card".into()))?;
                let (tb, tc, _) = crate::store::home::open_any(&db, &board).and_then(|b| b.target(&db, &card)).map_err(at)?;
                tb.read_card(&db.conn, &tc).map_err(at)?;
                ready.push((tb, tc, Entry::parse(o).map_err(at)?));
            }
            let (all, mut new) = (ready.len(), 0);
            for (tb, tc, e) in ready {
                new += usize::from(tb.put_time(&mut db, &tc, &e, &by_of(&c), None)?);
            }
            out(&format!("{new} time entries written, {} already there\n", all - new));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_length_reads_as_people_write_it() {
        assert_eq!([0, 2700, 7200, 5400, 3660].map(length), ["0m", "45m", "2h", "1h30", "1h01"]);
        let v = json!({"time": {"measured": 5400, "typed": 1800}}).as_object().cloned().unwrap();
        assert_eq!(total(&v).unwrap(), "2h (1h30 measured, 30m typed)");
        assert!(total(&Map::new()).is_none());
    }
}
