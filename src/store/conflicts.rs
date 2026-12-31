use crate::error::{BoardError, Result};
use crate::store::board::{append_board_event, Board};
use crate::store::db::{sql_err, Db, WriteCtx};
use crate::store::owner;
use rusqlite::params;
use serde_json::{json, Map, Value};

const DAYS: f64 = 7.0;
const RECENT: i64 = 20_000;
const TEXT: &str = "md";

/// Returns the `meta` key that says a person already looked at what `field` lost in conflict `seq` of board `bid`.
fn seen_key(bid: &str, seq: i64, field: &str) -> String {
    format!("conflict.{bid}.{seq}.{field}")
}

/// Returns who `x` ({by, owner}) names, None when that is the person of this data root, `me`: the owner when it is known, else the writer, where `human` and `user` are the person here.
fn other(x: &Value, me: Option<&str>) -> Option<String> {
    match (x["owner"].as_str(), x["by"].as_str()) {
        (Some(o), _) => owner::foreign(Some(o), me).then(|| o.to_string()),
        (None, None | Some("human" | "user")) => None,
        (None, Some(by)) => Some(by.to_string()),
    }
}

/// Returns the lines of card text `md` that have words, as a list.
fn text_lines(md: &str) -> Value {
    md.lines().map(str::trim).filter(|l| !l.is_empty()).collect()
}

/// Returns the settings of board `bid`, whose metadata is `meta`, and the fields and texts of its cards, where the person of this data root lost to a newer change made elsewhere at the same time, settled by a sync in the last seven days, newest first, the board's own before the ones of its cards: [{seq, field: the metadata key or the card field, `md` for the text, kept, lost: both values, null when absent, the lines of the text for `md`, kept_by: who wrote the one that stayed, null for this same person, kept_at, lost_at: when each was written, epoch seconds, 0 when unknown, and, for one of a card, card: its id, card_title}]. Leaves out the ones that do not name the person who lost, the ones the person already looked at (see `settle`), those whose value changed again since, the place of a card in its column, and the ones of cards before the last `RECENT` events.
pub fn open(db: &Db, bid: &str, meta: &Value) -> Result<Vec<Value>> {
    let me = owner::me(&db.conn);
    let at = |v: &Value| v.as_str().and_then(crate::model::time::parse_ts).unwrap_or(0.0);
    let since = crate::model::time::now_ts() - DAYS * 86400.0;
    let mut rows: Vec<(i64, String, String)> = Vec::new();
    for (of, from) in [("card = ''", 0), ("card != ''", crate::sync::max_seq(&db.conn)? - RECENT)] {
        let mut st = db.conn.prepare_cached(&format!("SELECT seq, card, line FROM events WHERE board = ?1 AND {of} AND seq > ?2 AND kind = 'conflict' ORDER BY seq DESC LIMIT 20")).map_err(sql_err)?;
        rows.extend(st.query_map(params![bid, from], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map_err(sql_err)?.collect::<rusqlite::Result<Vec<_>>>().map_err(sql_err)?);
    }
    let mut out = Vec::new();
    for (seq, cid, line) in rows {
        let ev: Value = serde_json::from_str(&line).unwrap_or_default();
        if at(&ev["ts"]) < since {
            continue;
        }
        let card = if cid.is_empty() { None } else { Some(Board::open(&db.conn, &db.home, bid)?.read_card(&db.conn, &cid)) };
        let (now, md) = match card {
            None => (meta.clone(), String::new()),
            Some(Ok((card, md, _))) => (Value::Object(card), md),
            Some(Err(_)) => continue,
        };
        for (field, x) in ev["fields"].as_object().into_iter().flatten() {
            let text = !cid.is_empty() && field == TEXT;
            let (kept, lost) = if text { (text_lines(&md), text_lines(x["lost"].as_str().unwrap_or_default())) } else { (x["kept"].clone(), x["lost"].clone()) };
            let stands = if text { kept != lost } else { now[field.as_str()] == kept && (cid.is_empty() || field != "rank") };
            let seen = db.conn.query_row("SELECT EXISTS (SELECT 1 FROM meta WHERE key = ?1)", [seen_key(bid, seq, field)], |r| r.get::<_, bool>(0)).map_err(sql_err)?;
            if !seen && stands && x["owner"].is_string() && other(x, me.as_deref()).is_none() {
                let mut c = json!({"seq": seq, "field": field, "kept": kept, "lost": lost, "kept_by": other(&x["now"], me.as_deref()), "kept_at": at(&x["now"]["ts"]), "lost_at": at(&x["ts"])});
                if !cid.is_empty() {
                    c["card"] = json!(cid);
                    c["card_title"] = now["title"].clone();
                }
                out.push(c);
            }
        }
    }
    Ok(out)
}

/// Returns the kind and the payload of the board event that says `field` became `value`, None for a setting no event tells.
fn event_of(field: &str, value: &Value) -> Option<(&'static str, Map<String, Value>)> {
    let with = |k: &str, v: Value| Map::from_iter([(k.to_string(), v)]);
    Some(match field {
        "lanes" => ("columns", with("lanes", value.clone())),
        "approval_columns" => ("columns", with("approval_columns", value.clone())),
        "column_templates" => ("columns", with("template", Value::Null)),
        "bookmarks" => ("bookmark", Map::new()),
        "tag_colors" => ("tag_color", Map::new()),
        "background" => ("background", with("background", value.clone())),
        "home_group" => ("home_group", with("home_group", value.clone())),
        "brief" => ("brief", with("brief", value.clone())),
        "links" => ("links", Map::new()),
        _ => return None,
    })
}

/// Returns columns `lost` followed by the ones of `kept` that it does not have, so taking a list of columns back never drops a column, with its cards, that someone else added.
fn with_columns_of(lost: Value, kept: &Value) -> Value {
    let Value::Array(mut out) = lost else { return lost };
    let extra: Vec<Value> = kept.as_array().into_iter().flatten().filter(|k| !out.iter().any(|l| l["key"] == k["key"])).cloned().collect();
    out.extend(extra);
    Value::Array(out)
}

/// Closes what `field` lost in conflict `seq` of board `bid`, so `open` no longer lists it. With `back`, the lost value becomes the setting again (columns keep the ones added since, see `with_columns_of`) or the field or the text of its card, signed by `by`, with its event, which the next sync takes to the other machines. Fails with `NotFound` when `open` does not list it, and like `Board::set` for a card value a write here refuses.
pub fn settle(db: &mut Db, bid: &str, seq: i64, field: &str, back: bool, by: &str) -> Result<()> {
    let board = Board::open(&db.conn, &db.home, bid)?;
    let gone = || BoardError::NotFound("this change was already settled".into());
    let found = open(db, bid, &Value::Object(board.meta.clone()))?.into_iter().find(|c| c["seq"] == json!(seq) && c["field"] == json!(field)).ok_or_else(gone)?;
    if let Some(cid) = found["card"].as_str() {
        if back && field == TEXT {
            let line: String = db.conn.query_row("SELECT line FROM events WHERE seq = ?1", [seq], |r| r.get(0)).map_err(sql_err)?;
            let ev: Value = serde_json::from_str(&line).unwrap_or_default();
            board.rewrite(db, cid, ev["fields"][TEXT]["lost"].as_str().ok_or_else(gone)?, by, None)?;
        } else if back {
            board.set(db, cid, Map::from_iter([(field.to_string(), found["lost"].clone())]), None, by, None, None)?;
        }
        return db.write(|ctx| seen(ctx, bid, seq, field));
    }
    let lost = if field == "lanes" { with_columns_of(found["lost"].clone(), &found["kept"]) } else { found["lost"].clone() };
    let lost = crate::store::received::setting(field, &lost).filter(|_| !lost.is_null()).unwrap_or(Value::Null);
    let (kind, payload) = event_of(field, &lost).ok_or_else(gone)?;
    db.write(|ctx| {
        if back {
            crate::store::board::edit_meta(ctx, bid, |m| {
                Ok(match lost {
                    Value::Null => m.remove(field),
                    v => m.insert(field.to_string(), v),
                })
            })?;
            append_board_event(ctx, bid, kind, payload, by)?;
        }
        seen(ctx, bid, seq, field)
    })
}

/// Marks what `field` lost in conflict `seq` of board `bid` as looked at.
fn seen(ctx: &WriteCtx, bid: &str, seq: i64, field: &str) -> Result<()> {
    ctx.tx.execute("INSERT OR REPLACE INTO meta (key, value) VALUES (?1, '1')", [seen_key(bid, seq, field)]).map_err(sql_err)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_person_on_another_machine_is_not_someone_else() {
        assert_eq!(other(&json!({"by": "human", "owner": "Ana"}), Some("ana")), None);
        assert_eq!(other(&json!({"by": "claude-1", "owner": "Igor"}), Some("Ana")).as_deref(), Some("Igor"));
        assert_eq!(other(&json!({"by": "human"}), Some("Ana")), None);
        assert_eq!(other(&json!({"by": "igor"}), None).as_deref(), Some("igor"));
        assert_eq!(other(&Value::Null, None), None);
    }

    #[test]
    fn columns_taken_back_keep_the_ones_someone_else_added() {
        let (lost, kept) = (json!([{"key": "todo", "title": "Meu"}]), json!([{"key": "todo", "title": "Dele"}, {"key": "nova"}]));
        assert_eq!(with_columns_of(lost, &kept), json!([{"key": "todo", "title": "Meu"}, {"key": "nova"}]));
        assert_eq!(with_columns_of(Value::Null, &kept), Value::Null);
    }

    #[test]
    fn what_a_card_lost_is_listed_and_can_come_back() {
        let t = tempfile::tempdir().unwrap();
        let mut db = Db::open_rw(t.path()).unwrap();
        owner::set(&mut db, "Ana").unwrap();
        let b = Board::init(&mut db, "s", "Site", &[], None, t.path()).unwrap();
        b.add(&mut db, "1", "Piso frio", Map::new(), Some("novo\n".into()), "human", None).unwrap();
        let now = crate::model::time::now();
        let lost = json!({"title": {"kept": "Piso frio", "lost": "Piso novo", "by": "human", "owner": "Ana", "ts": now, "now": {"by": "human", "owner": "Bia", "ts": now}}, "md": {"lost": "velho\n", "by": "human", "owner": "Ana", "ts": now}, "rank": {"kept": null, "lost": 2, "owner": "Ana"}, "due": {"kept": null, "lost": "2027-01-01", "owner": "Bia"}});
        db.write(|ctx| b.append_event(ctx, "1", "sync", "conflict", None, None, vec![("fields", lost)], None).map(|_| ())).unwrap();
        let list = |db: &Db| open(db, "s", &json!({})).unwrap();
        let all = list(&db);
        assert_eq!(all.iter().map(|c| c["field"].as_str().unwrap()).collect::<Vec<_>>(), ["md", "title"]);
        assert_eq!((&all[1]["card"], &all[1]["kept_by"], &all[0]["lost"]), (&json!("1"), &json!("Bia"), &json!(["velho"])));
        let seq = all[0]["seq"].as_i64().unwrap();
        settle(&mut db, "s", seq, "title", true, "human").unwrap();
        settle(&mut db, "s", seq, "md", false, "human").unwrap();
        assert!(list(&db).is_empty());
        assert_eq!(b.read_card(&db.conn, "1").unwrap().0["title"], "Piso novo");
    }

    #[test]
    fn every_setting_that_can_conflict_can_come_back() {
        for f in ["lanes", "approval_columns", "column_templates", "bookmarks", "tag_colors", "background", "home_group", "brief", "links"] {
            let (kind, mut payload) = event_of(f, &json!("x")).unwrap();
            payload.insert("kind".into(), json!(kind));
            assert_eq!(crate::sync::board_key(&Value::Object(payload)), Some(f));
        }
        assert!(event_of("title", &json!("x")).is_none());
    }
}
