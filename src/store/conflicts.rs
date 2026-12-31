use crate::error::{BoardError, Result};
use crate::store::board::{append_board_event, Board};
use crate::store::db::{sql_err, Db};
use crate::store::owner;
use serde_json::{json, Map, Value};

const DAYS: f64 = 7.0;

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

/// Returns the event of board `bid` written at `ts` that changed setting `field`, signed only by who can be vouched for (see `owner::vouched`) and read as `me`; None when the history here has none.
fn told(db: &Db, bid: &str, field: &str, ts: &Value, me: Option<&str>) -> Result<Option<Map<String, Value>>> {
    let mut st = db.conn.prepare_cached("SELECT line, actor FROM events WHERE board = ?1 AND card = '' AND ts = ?2 AND kind <> 'conflict'").map_err(sql_err)?;
    let rows: Vec<(String, Option<String>)> = st.query_map(rusqlite::params![bid, ts.as_str()], |r| Ok((r.get(0)?, r.get(1)?))).map_err(sql_err)?.collect::<rusqlite::Result<_>>().map_err(sql_err)?;
    Ok(rows.into_iter().find_map(|(line, actor)| {
        let ev: Value = serde_json::from_str(&line).ok()?;
        (crate::sync::board_key(&ev) == Some(field)).then(|| owner::vouched(ev.as_object().cloned().unwrap_or_default(), actor.as_deref(), me))
    }))
}

/// Returns the settings of board `bid`, whose metadata is `meta`, where the person of this data root lost to a newer change made elsewhere at the same time, settled by a sync in the last seven days (one that another person's computer settled counts only when the history here has the event of this person that wrote the lost value, and names who kept theirs only by such an event), newest first: [{seq, field: the metadata key, kept, lost: both values, null when absent, kept_by: who wrote the one that stayed, null for this same person, kept_at, lost_at: when each was written, epoch seconds, 0 when unknown}]. Leaves out the ones that do not name the person who lost, the ones the person already looked at (see `settle`) and those whose setting changed again since.
pub fn open(db: &Db, bid: &str, meta: &Value) -> Result<Vec<Value>> {
    let me = owner::me(&db.conn);
    let at = |v: &Value| v.as_str().and_then(crate::model::time::parse_ts).unwrap_or(0.0);
    let since = crate::model::time::now_ts() - DAYS * 86400.0;
    let mut st = db.conn.prepare_cached("SELECT seq, line, actor FROM events WHERE board = ?1 AND card = '' AND kind = 'conflict' ORDER BY seq DESC LIMIT 20").map_err(sql_err)?;
    let rows: Vec<(i64, String, Option<String>)> = st.query_map([bid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map_err(sql_err)?.collect::<rusqlite::Result<_>>().map_err(sql_err)?;
    let mut out = Vec::new();
    for (seq, line, actor) in rows {
        let reported = owner::foreign(actor.as_deref(), me.as_deref());
        let ev: Value = serde_json::from_str(&line).unwrap_or_default();
        if at(&ev["ts"]) < since {
            continue;
        }
        for (field, x) in ev["fields"].as_object().into_iter().flatten() {
            let seen = db.conn.query_row("SELECT EXISTS (SELECT 1 FROM meta WHERE key = ?1)", [seen_key(bid, seq, field)], |r| r.get::<_, bool>(0)).map_err(sql_err)?;
            if !seen && meta[field.as_str()] == x["kept"] && x["owner"].is_string() && other(x, me.as_deref()).is_none() {
                let mut by = other(&x["now"], me.as_deref());
                if reported {
                    let mine = told(db, bid, field, &x["ts"], me.as_deref())?.is_some_and(|e| owner::other(&e, me.as_deref()).is_none() && e.get(field.as_str()) == Some(&x["lost"]));
                    if !mine {
                        continue;
                    }
                    by = told(db, bid, field, &x["now"]["ts"], me.as_deref())?.and_then(|e| owner::other(&e, me.as_deref()));
                }
                out.push(json!({"seq": seq, "field": field, "kept": x["kept"], "lost": x["lost"], "kept_by": by, "kept_at": at(&x["now"]["ts"]), "lost_at": at(&x["ts"])}));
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

/// Closes what `field` lost in conflict `seq` of board `bid`, so `open` no longer lists it. With `back`, the lost value becomes the setting again (columns keep the ones added since, see `with_columns_of`), signed by `by`, with its board event, which the next sync takes to the other machines. Fails with `NotFound` when `open` does not list it.
pub fn settle(db: &mut Db, bid: &str, seq: i64, field: &str, back: bool, by: &str) -> Result<()> {
    let meta = Board::open(&db.conn, &db.home, bid)?.meta;
    let gone = || BoardError::NotFound("this change was already settled".into());
    let found = open(db, bid, &Value::Object(meta))?.into_iter().find(|c| c["seq"] == json!(seq) && c["field"] == json!(field)).ok_or_else(gone)?;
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
        ctx.tx.execute("INSERT OR REPLACE INTO meta (key, value) VALUES (?1, '1')", [seen_key(bid, seq, field)]).map_err(sql_err)?;
        Ok(())
    })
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
    fn what_the_computer_of_another_person_says_i_lost_counts_only_when_my_history_has_it() {
        let t = tempfile::tempdir().unwrap();
        let mut db = Db::open_rw(t.path()).unwrap();
        owner::set(&mut db, "Ana").unwrap();
        Board::init(&mut db, "p", "P", &[], None, t.path()).unwrap();
        let ts = crate::model::time::iso(crate::model::time::now_ts());
        let put = |ev: Value, actor: Option<&str>| {
            db.conn.execute("INSERT INTO events (board, card, ts, by_, kind, line, actor) VALUES ('p', '', ?1, ?2, ?3, ?4, ?5)", rusqlite::params![ev["ts"].as_str(), ev["by"].as_str(), ev["kind"].as_str(), ev.to_string(), actor]).unwrap();
        };
        put(json!({"ts": ts, "by": "human", "owner": "Ana", "kind": "brief", "brief": "mine"}), None);
        let lost = |lost: &str| json!({"ts": ts, "by": "sync", "kind": "conflict", "fields": {"brief": {"kept": "theirs", "lost": lost, "by": "human", "owner": "Ana", "ts": ts, "now": {"by": "human", "owner": "Igor", "ts": "2020-01-01T00:00:00+00:00"}}}});
        put(lost("never said"), Some("@bia"));
        let read = |db: &Db| open(db, "p", &json!({"brief": "theirs"})).unwrap();
        put(lost("mine"), Some("@bia"));
        let found = read(&db);
        assert_eq!((found.len(), &found[0]["lost"], &found[0]["kept_by"]), (1, &json!("mine"), &Value::Null), "{found:?}");
        db.conn.execute("UPDATE events SET actor = NULL", []).unwrap();
        assert_eq!((read(&db).len(), &read(&db)[0]["kept_by"]), (2, &json!("Igor")));
    }

    #[test]
    fn columns_taken_back_keep_the_ones_someone_else_added() {
        let (lost, kept) = (json!([{"key": "todo", "title": "Meu"}]), json!([{"key": "todo", "title": "Dele"}, {"key": "nova"}]));
        assert_eq!(with_columns_of(lost, &kept), json!([{"key": "todo", "title": "Meu"}, {"key": "nova"}]));
        assert_eq!(with_columns_of(Value::Null, &kept), Value::Null);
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
