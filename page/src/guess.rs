use crate::val::{arr, get, has, n, s};
use serde_json::{json, Map, Value};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::task::{Poll, Waker};

thread_local! {
    static GOING: Cell<usize> = const { Cell::new(0) };
    static EPOCH: Cell<u32> = const { Cell::new(0) };
    static NEXT: Cell<u32> = const { Cell::new(0) };
    static SERVING: Cell<u32> = const { Cell::new(0) };
    static WAITING: RefCell<Vec<Waker>> = const { RefCell::new(Vec::new()) };
    static TOUCHED: RefCell<HashSet<String>> = RefCell::default();
}

pub struct Going(());

impl Drop for Going {
    fn drop(&mut self) {
        GOING.with(|g| g.set(g.get() - 1));
        EPOCH.with(|e| e.set(e.get().wrapping_add(1)));
    }
}

/// Marks the start of a write.
pub fn begin() -> Going {
    GOING.with(|g| g.set(g.get() + 1));
    EPOCH.with(|e| e.set(e.get().wrapping_add(1)));
    Going(())
}

/// Returns whether no write waits for an answer.
pub fn idle() -> bool {
    GOING.with(Cell::get) == 0
}

/// Returns a mark to take before reading the server (see `fresh`).
pub fn mark() -> u32 {
    EPOCH.with(Cell::get)
}

/// Returns whether an answer read since `mark` can be shown: no write was going on, started or ended meanwhile, so it cannot undo on the screen what the person has just done.
pub fn fresh(mark: u32) -> bool {
    idle() && EPOCH.with(Cell::get) == mark
}

pub struct Turn(());

impl Drop for Turn {
    fn drop(&mut self) {
        SERVING.with(|x| x.set(x.get().wrapping_add(1)));
        WAITING.with(|w| std::mem::take(&mut *w.borrow_mut())).into_iter().for_each(Waker::wake);
    }
}

/// Waits until every write asked for before this one was answered, so writes reach the server in the order the person made them.
pub async fn turn() -> Turn {
    let mine = NEXT.with(|x| x.replace(x.get().wrapping_add(1)));
    std::future::poll_fn(|cx| {
        if SERVING.with(Cell::get) == mine {
            return Poll::Ready(());
        }
        WAITING.with(|w| w.borrow_mut().push(cx.waker().clone()));
        Poll::Pending
    })
    .await;
    Turn(())
}

/// Drops the etag of the ops on cards this page wrote and has not read again, whose etag on screen is the one from before that write; an op that replaces the whole text keeps it, and so does an approval, which counts only for what the person saw.
pub fn loosen(board: &str, ops: &mut [Value]) {
    TOUCHED.with(|t| {
        for op in ops.iter_mut().filter(|op| !["text", "approve"].contains(&s(op, "op").as_str())) {
            if t.borrow().contains(&format!("{board}:{}", s(op, "card"))) {
                if let Some(o) = op.as_object_mut() {
                    o.remove("etag");
                }
            }
        }
    });
}

/// Remembers the cards that `ops` wrote on `board` (see `loosen`).
pub fn touched(board: &str, ops: &[Value]) {
    TOUCHED.with(|t| t.borrow_mut().extend(ops.iter().filter(|op| has(op, "card")).map(|op| format!("{board}:{}", s(op, "card")))));
}

/// Forgets the cards written (see `touched`), once they were read again.
pub fn settled() {
    TOUCHED.with(|t| t.borrow_mut().clear());
}

/// Turns item `i` (1 for the first) of the checklist of card text `md` on or off; the other lines stay as they are.
fn tick(md: &str, i: usize, done: bool) -> String {
    let mut at = 0;
    md.split('\n')
        .map(|l| {
            if crate::md::check_item(l).is_none() {
                return l.to_string();
            }
            at += 1;
            let Some(p) = l.find('[').filter(|_| at == i) else { return l.to_string() };
            format!("{}[{}]{}", &l[..p], if done { "x" } else { " " }, &l[p + 3..])
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Returns card text `md` with an open item per text of `items` after its last checklist item, or in a Checklist section at the end when it has none.
fn append(md: &str, items: &[Value]) -> String {
    let mut lines: Vec<String> = md.split('\n').map(String::from).collect();
    let at = lines.iter().rposition(|l| crate::md::check_item(l).is_some()).map(|i| i + 1).unwrap_or_else(|| {
        lines.extend(["".into(), "## Checklist".into(), "".into()]);
        lines.len()
    });
    lines.splice(at..at, items.iter().map(|i| format!("- [ ] {}", crate::val::text(i))));
    lines.join("\n")
}

/// Applies to card view `c` what op `op` changes on any view of a card: its fields, its column and place, its checklist count, its agents, its time (the totals in the op's `shows`) and its open messages.
fn card_op(c: &mut Map<String, Value>, op: &Value) {
    match s(op, "op").as_str() {
        "move" => {
            if has(op, "status") && s(op, "status") != "auto" {
                c.insert("column".into(), op["status"].clone());
            }
            if has(op, "rank") {
                c.insert("rank".into(), op["rank"].clone());
            }
        }
        "set" => {
            for (k, v) in get(op, "changes").as_object().into_iter().flatten() {
                c.insert(if k == "status" { "column".into() } else { k.clone() }, v.clone());
            }
            if has(op, "items") {
                let count = |i: usize| arr(&Value::Object(c.clone()), "checklist").get(i).and_then(Value::as_i64).unwrap_or(0);
                let now = json!([count(0) + arr(op, "items").len() as i64, count(1)]);
                c.insert("checklist".into(), now);
            }
        }
        "check" => {
            let count: Vec<f64> = c.get("checklist").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_f64).collect();
            if let [total, done] = count[..] {
                let done = (done + if get(op, "done") == &json!(true) { 1.0 } else { -1.0 }).clamp(0.0, total);
                c.insert("checklist".into(), json!([total as i64, done as i64]));
                if s(&Value::Object(c.clone()), "progress_source") == "checklist" && total > 0.0 {
                    c.insert("progress".into(), json!((done * 100.0 / total).round() as i64));
                }
            }
        }
        "free" => {
            let mut left = crate::crew::agents(&Value::Object(c.clone()));
            left.retain(|a| s(a, "agent") != s(op, "agent"));
            c.insert("claimed_by".into(), left.first().cloned().unwrap_or(Value::Null));
            if left.len() > 1 || left.iter().any(|a| has(a, "item")) {
                c.insert("claims".into(), Value::Array(left));
            } else {
                c.remove("claims");
            }
        }
        "type_time" | "fix_time" | "use_time" if has(op, "shows") => {
            c.insert("time".into(), op["shows"].clone());
        }
        "message" => {
            let open = c.get("messages_open").and_then(Value::as_i64).unwrap_or(0);
            c.insert("messages_open".into(), json!(open + 1));
        }
        _ => {}
    }
}

/// Returns whether op `op` takes its card off the board.
fn leaves(op: &Value) -> bool {
    s(op, "op") == "move_board" || (s(op, "op") == "set" && get(get(op, "changes"), "archived") == &json!(true))
}

/// Applies op `op` to the columns and settings `meta` of a board.
fn board_op(meta: &mut Map<String, Value>, op: &Value) {
    match s(op, "op").as_str() {
        "column" => {
            let key = s(op, "key");
            if let Some(on) = op.get("approval") {
                let gates = meta.entry("approval_columns").or_insert_with(|| json!([]));
                if let Some(l) = gates.as_array_mut() {
                    l.retain(|k| k != &json!(key));
                    l.extend((on == &json!(true)).then(|| json!(key)));
                }
            }
            if let Some(lanes) = meta.get_mut("lanes").and_then(Value::as_array_mut) {
                lanes.retain(|l| s(l, "key") != key || get(op, "archived") != &json!(true));
                for l in lanes.iter_mut().filter(|l| s(l, "key") == key) {
                    for k in ["title", "color", "later"] {
                        if op.get(k).is_some() {
                            l[k] = op[k].clone();
                        }
                    }
                }
            }
        }
        "tag_color" => {
            let colors = meta.entry("tag_colors").or_insert_with(|| json!({}));
            if let Some(o) = colors.as_object_mut() {
                o.insert(s(op, "tag"), get(op, "color").clone());
            }
        }
        "background" => {
            meta.insert("background".into(), get(op, "value").clone());
        }
        _ => {}
    }
}

/// Returns the board payload `d` as it should look once `ops` are written on board `board`, or None when they change nothing it shows. On For you and for linked cards, the ops reach the card by its source board and id.
pub fn board(d: &Value, board: &str, ops: &[Value]) -> Option<Value> {
    let own = s(get(d, "board"), "id") == board;
    let mut out = d.clone();
    for op in ops {
        let (kind, id) = (s(op, "op"), s(op, "card"));
        if own {
            if let Some(meta) = out.get_mut("board").and_then(Value::as_object_mut) {
                board_op(meta, op);
            }
        }
        let Some(cards) = out.get_mut("cards").and_then(Value::as_array_mut) else { continue };
        if kind == "user_order" && own {
            let order: Vec<String> = arr(op, "cards").iter().map(crate::val::text).collect();
            cards.sort_by_key(|c| order.iter().position(|o| *o == s(c, "id")).unwrap_or(usize::MAX));
            continue;
        }
        if kind == "add" && own {
            let mut c = get(op, "fields").as_object().cloned().unwrap_or_default();
            let col = c.remove("status").unwrap_or_else(|| json!("todo"));
            c.extend([("id".to_string(), json!(id)), ("title".into(), get(op, "title").clone()), ("column".into(), col), ("etag".into(), json!("")), ("messages_open".into(), json!(0)), ("requests_open".into(), json!(0)), ("files_count".into(), json!(0))]);
            cards.push(Value::Object(c));
            continue;
        }
        let is = |c: &Value| if has(c, "source_board") { s(c, "source_board") == board && s(c, "source_id") == id } else { own && s(c, "id") == id };
        if leaves(op) {
            cards.retain(|c| !is(c));
            continue;
        }
        for c in cards.iter_mut().filter(|c| is(c)).filter_map(Value::as_object_mut) {
            card_op(c, op);
        }
    }
    (out != *d).then_some(out)
}

/// Returns the open card's detail `d` as it should look once `ops` are written on it: its fields (see `card_op`), text, ticked items, messages, answers, reactions, subtasks, links, files and time (see `spent::apply`). `now` is the time new messages show.
pub fn card(d: &Value, ops: &[Value], now: &str) -> Value {
    let mut out = d.clone();
    let id = if has(d, "source_id") { s(d, "source_id") } else { s(d, "id") };
    for op in ops {
        crate::spent::apply(&mut out, op);
        let Some(c) = out.as_object_mut() else { break };
        let kind = s(op, "op");
        if kind == "add" {
            if s(get(op, "fields"), "parent") == id {
                push(c, "subtasks", json!({"id": s(op, "card"), "title": s(op, "title"), "column": "todo", "progress": null, "depth": 0}));
            }
            continue;
        }
        card_op(c, op);
        let same = |m: &Value| get(m, "n") == get(op, "n");
        match kind.as_str() {
            "check" => {
                let md = tick(c.get("md").and_then(Value::as_str).unwrap_or_default(), n(op, "item").unwrap_or(0.0) as usize, get(op, "done") == &json!(true));
                c.insert("md".into(), json!(md));
            }
            "text" => {
                c.insert("md".into(), get(op, "md").clone());
            }
            "set" if has(op, "items") => {
                let md = append(c.get("md").and_then(Value::as_str).unwrap_or_default(), arr(op, "items"));
                c.insert("md".into(), json!(md));
            }
            "message" => {
                let next = arr(d, "messages").iter().filter_map(|m| n(m, "n")).fold(0.0, f64::max) as i64 + 1;
                push(c, "messages", json!({"n": next, "ts": now, "by": "human", "text": s(op, "text"), "to": "agent", "open": true, "reply": null, "replies": []}));
            }
            "reply" => {
                for m in list(c, "messages").iter_mut().filter(|m| same(m)) {
                    if s(m, "to") == "user" {
                        m["open"] = json!(false);
                    }
                    if let Some(o) = m.as_object_mut() {
                        push(o, "replies", json!({"by": "human", "ts": now, "text": s(op, "text")}));
                    }
                }
            }
            "reword" => {
                for o in named(c, op) {
                    let was = o.insert("text".into(), get(op, "text").clone());
                    o.insert("edited".into(), json!({"ts": now, "by": "human", "was": was}));
                }
            }
            "approve" => {
                c.remove("approval_request");
                for m in list(c, "messages").iter_mut().filter(|m| has(op, "shows") && get(m, "n") == get(op, "shows")) {
                    m["open"] = json!(false);
                    if let Some(o) = m.as_object_mut() {
                        let said = [s(op, "text"), crate::i18n::t(if get(op, "yes") == &json!(true) { "ap.done_yes" } else { "ap.done_no" })];
                        push(o, "replies", json!({"by": "human", "ts": now, "text": said.iter().find(|x| !x.is_empty())}));
                    }
                }
            }
            "unsay" => list(c, "messages").retain(|m| !same(m)),
            "react" => {
                for o in named(c, op) {
                    react(o, &s(op, "emoji"));
                }
            }
            "relate" => {
                let to = s(op, "to");
                let (b, i) = to.split_once(':').unwrap_or(("", &to));
                push(c, "related_cards", json!({"ref": to, "dir": "out", "board": b, "board_title": b, "id": i, "title": "", "column": "todo"}));
            }
            "unrelate" => list(c, "related_cards").retain(|r| s(r, "dir") != "out" || s(r, "ref") != s(op, "to")),
            "detach" => list(c, "files").retain(|f| s(f, "name") != s(op, "name")),
            _ => {}
        }
    }
    out
}

/// Returns the message op `op` names by `n`, or its answer named by `reply_ts` and `reply_by`; empty when the card has none.
fn named<'a>(c: &'a mut Map<String, Value>, op: &Value) -> Vec<&'a mut Map<String, Value>> {
    let m = list(c, "messages").iter_mut().filter(|m| get(m, "n") == get(op, "n"));
    if !has(op, "reply_ts") {
        return m.filter_map(Value::as_object_mut).collect();
    }
    m.filter_map(|m| m.get_mut("replies").and_then(Value::as_array_mut).and_then(|l| l.iter_mut().find(|r| s(r, "ts") == s(op, "reply_ts") && s(r, "by") == s(op, "reply_by"))))
        .filter_map(Value::as_object_mut)
        .collect()
}

/// Returns the list under `k` of `o`, created empty when it is missing or is not a list.
fn list<'a>(o: &'a mut Map<String, Value>, k: &str) -> &'a mut Vec<Value> {
    let v = o.entry(k.to_string()).or_insert_with(|| json!([]));
    if !v.is_array() {
        *v = json!([]);
    }
    v.as_array_mut().expect("a list")
}

/// Adds `v` at the end of the list under `k` of `o`.
fn push(o: &mut Map<String, Value>, k: &str, v: Value) {
    list(o, k).push(v);
}

/// Adds the person's reaction `emoji` to message or answer `o`, or takes it off when it was there.
fn react(o: &mut Map<String, Value>, emoji: &str) {
    let all = list(o, "reactions");
    let Some(r) = all.iter_mut().find(|r| s(r, "emoji") == emoji).and_then(Value::as_object_mut) else {
        return all.push(json!({"emoji": emoji, "by": ["human"]}));
    };
    let by = list(r, "by");
    let had = by.len();
    by.retain(|b| b != "human" && b != "user");
    if by.len() == had {
        by.push(json!("human"));
    }
    all.retain(|r| !arr(r, "by").is_empty());
}

#[cfg(test)]
mod tests {
    use super::{board, card};
    use serde_json::json;

    #[test]
    fn board_ops_show_before_the_server_answers() {
        let d = json!({"board": {"id": "b", "lanes": [{"key": "todo"}, {"key": "doing"}]}, "cards": [{"id": "1", "column": "todo"}, {"id": "x:2", "source_board": "x", "source_id": "2", "column": "todo"}]});
        let moved = board(&d, "b", &[json!({"op": "move", "card": "1", "status": "doing"})]).unwrap();
        assert_eq!(moved["cards"][0]["column"], "doing");
        let linked = board(&d, "x", &[json!({"op": "set", "card": "2", "changes": {"title": "T"}})]).unwrap();
        assert_eq!(linked["cards"][1]["title"], "T");
        assert_eq!(board(&d, "b", &[json!({"op": "column", "key": "doing", "archived": true})]).unwrap()["board"]["lanes"], json!([{"key": "todo"}]));
        assert_eq!(board(&d, "b", &[json!({"op": "add", "card": "3", "title": "N", "fields": {"status": "doing"}})]).unwrap()["cards"][2]["column"], "doing");
        assert_eq!(board(&d, "z", &[json!({"op": "move", "card": "1", "status": "doing"})]), None);
    }

    #[test]
    fn card_ops_show_before_the_server_answers() {
        let d = json!({"id": "1", "md": "a\n- [ ] x\n- [ ] y", "checklist": [2, 0], "progress": 0, "progress_source": "checklist", "messages": [{"n": 1, "to": "agent", "replies": []}]});
        let c = card(&d, &[json!({"op": "check", "item": 2, "done": true})], "now");
        assert_eq!((&c["md"], &c["checklist"], &c["progress"]), (&json!("a\n- [ ] x\n- [x] y"), &json!([2, 1]), &json!(50)));
        let c = card(&d, &[json!({"op": "set", "items": ["z"]})], "now");
        assert_eq!((&c["md"], &c["checklist"]), (&json!("a\n- [ ] x\n- [ ] y\n- [ ] z"), &json!([3, 0])));
        let c = card(&json!({"id": "1", "md": "a"}), &[json!({"op": "set", "items": ["z"]})], "now");
        assert_eq!((&c["md"], &c["checklist"]), (&json!("a\n\n## Checklist\n\n- [ ] z"), &json!([1, 0])));
        let c = card(&d, &[json!({"op": "react", "n": 1, "emoji": "+"}), json!({"op": "reply", "n": 1, "text": "oi"})], "now");
        assert_eq!((&c["messages"][0]["reactions"][0]["by"][0], &c["messages"][0]["replies"][0]["text"]), (&json!("human"), &json!("oi")));
        let twice = card(&c, &[json!({"op": "react", "n": 1, "emoji": "+"})], "now");
        assert_eq!(twice["messages"][0]["reactions"], json!([]));
    }

    #[test]
    fn an_edit_and_a_yes_show_before_the_server_answers() {
        let d = json!({"id": "1", "approval_request": {"state": "new"}, "messages": [{"n": 1, "text": "a", "replies": [{"ts": "t", "by": "human", "text": "b"}]}]});
        let out = card(&d, &[json!({"op": "reword", "card": "1", "n": 1, "text": "c"}), json!({"op": "reword", "card": "1", "n": 1, "reply_ts": "t", "reply_by": "human", "text": "e"})], "now");
        let m = &out["messages"][0];
        assert_eq!((&m["text"], &m["edited"]["was"], &m["replies"][0]["text"], &m["replies"][0]["edited"]["was"]), (&json!("c"), &json!("a"), &json!("e"), &json!("b")));
        assert!(card(&d, &[json!({"op": "approve", "card": "1", "yes": true, "etag": "x"})], "now").get("approval_request").is_none());
    }

    #[test]
    fn a_released_agent_leaves_at_once_and_the_others_stay() {
        let d = json!({"id": "1", "claimed_by": {"agent": "a"}, "claims": [{"agent": "a", "item": "x"}, {"agent": "b", "item": "y"}]});
        let c = card(&d, &[json!({"op": "free", "agent": "a"})], "now");
        assert_eq!((&c["claimed_by"]["agent"], c["claims"].as_array().map(Vec::len)), (&json!("b"), Some(1)));
        let c = card(&c, &[json!({"op": "free", "agent": "b"})], "now");
        assert_eq!((&c["claimed_by"], c.get("claims")), (&json!(null), None));
    }
}
