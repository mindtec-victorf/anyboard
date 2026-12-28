use devboard::store::diff;
use rusqlite::{params, Connection};
use serde_json::{Map, Value};

type Event = Map<String, Value>;

/// Rewrites, in the data file named by the first argument, the `text` events of the boards named by the others that hold whole texts, as `diff::write` writes them: the first version of each card stays whole. Every card is read back and compared
/// with what it was before anything is saved, so one difference leaves the file as it was; the order, the number and the other fields of the events do not change. Works on a file nobody has open, and refuses a board that already synced with a Cloud,
/// whose lines have to stay equal on both sides. Prints the size of the lines of each board before and after.
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut conn = Connection::open(&args[0]).expect("open the data file");
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).expect("the file is in use");
    for board in &args[1..] {
        let synced: i64 = tx.query_row("SELECT count(*) FROM meta WHERE key = ?1", [format!("sync.{board}.remote")], |r| r.get(0)).unwrap();
        assert_eq!(synced, 0, "board {board} already synced");
        let mut st = tx.prepare("SELECT DISTINCT card FROM events WHERE board = ?1 AND kind = 'text'").unwrap();
        let cards: Vec<String> = st.query_map([board], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
        let (mut before, mut after) = (0, 0);
        for card in &cards {
            let mut st = tx.prepare("SELECT seq, line FROM events WHERE board = ?1 AND card = ?2 AND kind = 'text' ORDER BY seq").unwrap();
            let rows: Vec<(i64, String)> = st.query_map(params![board, card], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
            before += rows.iter().map(|r| r.1.len()).sum::<usize>();
            let mut whole: Vec<Event> = rows.iter().map(|r| serde_json::from_str(&r.1).expect("event")).collect();
            diff::unpack(&mut whole);
            let mut base: Option<String> = None;
            let mut lines: Vec<String> = Vec::new();
            for (ev, row) in whole.iter().zip(&rows) {
                let text = |k: &str| ev.get(k).and_then(Value::as_str);
                let (Some(md), Some(was)) = (text("md"), text("was")) else {
                    lines.push(row.1.clone());
                    continue;
                };
                let over = base.as_deref().map(|b| (diff::sum(b), (b != was).then(|| diff::cut(b, was))));
                lines.push(Value::Object(diff::write(ev, over)).to_string());
                base = Some(md.to_string());
            }
            let mut back: Vec<Event> = lines.iter().map(|l| serde_json::from_str(l).expect("event")).collect();
            diff::unpack(&mut back);
            assert!(back == whole, "card {card} of {board} does not read back alike");
            for (line, row) in lines.iter().zip(&rows).filter(|(l, r)| **l != r.1) {
                assert_eq!(tx.execute("UPDATE events SET line = ?1 WHERE seq = ?2", params![line, row.0]).unwrap(), 1);
            }
            after += lines.iter().map(String::len).sum::<usize>();
        }
        println!("{board}: {} cards, {:.1} MB -> {:.1} MB", cards.len(), before as f64 / 1e6, after as f64 / 1e6);
    }
    tx.commit().expect("commit");
    conn.execute_batch("VACUUM").expect("vacuum");
}
