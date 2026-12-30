use crate::error::{BoardError, Result};
use crate::store::db::{sql_err, Db};
use rusqlite::{Connection, OptionalExtension};
use serde_json::{json, Map, Value};

#[derive(Clone)]
pub struct Caller {
    pub person: String,
    pub boards: Vec<String>,
    pub agent: bool,
}

/// Limits `db` to what `who` may open (see `Db::only`) and makes it read and write as that person (see `act_as`); with None, `db` stays that of the owner of the data root.
pub fn admit(db: &mut Db, who: Option<&Caller>) -> Result<()> {
    if let Some(w) = who {
        db.only = Some(w.boards.clone());
        act_as(&db.conn, &w.person)?;
    }
    Ok(())
}

/// Makes the temporary view `me` of this connection, whose only row, when there is one, has in `name` the owner of the data root.
pub fn make_view(conn: &Connection) -> Result<()> {
    conn.execute_batch("DROP VIEW IF EXISTS temp.me; CREATE TEMP VIEW me AS SELECT value AS name FROM main.meta WHERE key = 'me'").map_err(sql_err)
}

/// Makes this connection read and write as `name`, whatever the owner of the data root: a server behind AnyBoard Cloud answers each person as themself.
fn act_as(conn: &Connection, name: &str) -> Result<()> {
    conn.execute_batch(&format!("DROP VIEW IF EXISTS temp.me; CREATE TEMP VIEW me AS SELECT '{0}' AS name; DROP VIEW IF EXISTS temp.caller; CREATE TEMP VIEW caller AS SELECT '{0}' AS name", name.replace('\'', "''"))).map_err(sql_err)
}

/// Returns the name this connection reads and writes as; None until `set` gives one.
pub fn me(conn: &Connection) -> Option<String> {
    conn.prepare_cached("SELECT name FROM temp.me").ok()?.query_row([], |r| r.get(0)).optional().ok().flatten()
}

/// Records that event `seq` came in through the person this connection acts as (see `act_as`), in table `senders` and in the `actor` of the event; does nothing on a connection of the owner of the data root.
pub fn sent(conn: &Connection, seq: i64) -> Result<()> {
    let Ok(mut st) = conn.prepare_cached("SELECT name FROM temp.caller") else { return Ok(()) };
    let who: String = st.query_row([], |r| r.get(0)).map_err(sql_err)?;
    conn.execute_batch("CREATE TABLE IF NOT EXISTS senders (seq INTEGER PRIMARY KEY, person TEXT NOT NULL)").map_err(sql_err)?;
    conn.prepare_cached("INSERT OR REPLACE INTO senders (seq, person) VALUES (?1, ?2)").and_then(|mut st| st.execute((seq, &who))).map_err(sql_err)?;
    conn.prepare_cached("UPDATE events SET actor = ?2 WHERE seq = ?1").and_then(|mut st| st.execute((seq, who))).map(|_| ()).map_err(sql_err)
}

/// Returns the person event `seq` came in through (see `sent`), None when not on record.
pub fn sender(conn: &Connection, seq: i64) -> Option<String> {
    conn.prepare_cached("SELECT person FROM senders WHERE seq = ?1").ok()?.query_row([seq], |r| r.get(0)).optional().ok().flatten()
}

/// Names the owner of the data root, trimmed, and returns the name. Fails when it is empty, longer than 40 characters, or holds `@`, `:` or a control character.
pub fn set(db: &mut Db, name: &str) -> Result<String> {
    let name = name.trim().to_string();
    if name.is_empty() || name.chars().count() > 40 || name.chars().any(|c| matches!(c, '@' | ':') || c.is_control()) {
        return Err(BoardError::Usage("the name must be 1-40 characters, without '@' or ':' (e.g. Ana)".into()));
    }
    db.write(|ctx| ctx.tx.execute("INSERT OR REPLACE INTO meta (key, value) VALUES ('me', ?1)", [&name]).map(|_| ()).map_err(sql_err))?;
    Ok(name)
}

/// Returns whether `owner` is someone other than `me`, letter case aside; with no `me`, every owner is someone else.
pub fn foreign(owner: Option<&str>, me: Option<&str>) -> bool {
    owner.is_some_and(|o| !me.is_some_and(|m| m.eq_ignore_ascii_case(o)))
}

/// SQL for the owner of event `e` as this connection reads it: the counterpart of `vouched` for a query on `events e`.
pub const OF: &str = "CASE WHEN lower(e.actor) <> lower(COALESCE((SELECT name FROM temp.me), '')) AND lower(COALESCE(json_extract(e.line, '$.owner'), (SELECT name FROM temp.me), '')) = lower(COALESCE((SELECT name FROM temp.me), '')) \
     THEN CASE lower(ltrim(e.actor, '@')) WHEN '' THEN '?' WHEN lower((SELECT name FROM temp.me)) THEN e.actor ELSE ltrim(e.actor, '@') END ELSE json_extract(e.line, '$.owner') END";

/// Returns how a data root keeps, beside an event, the person `from` it came in through when the Cloud answered account `account`: None for that same account, whose own events they are, else `@` and the name, which no owner can be called, or just `@` when the Cloud does not say.
pub fn stranger(from: Option<&str>, account: &str) -> Option<String> {
    let from = from.unwrap_or_default();
    (from.is_empty() || !from.eq_ignore_ascii_case(account)).then(|| format!("@{from}"))
}

/// Returns event `ev` without a signature nobody vouches for. `actor` is who it came in through (see `sent` and `stranger`), None for one written here. An event that says it is of `me`, or does not say whose it is, but came in through someone else gets that person as its `owner`, `?` when unknown and with the `@` for an account called like `me`; any other, and the ones the sync itself writes, comes back as it is.
pub fn vouched(mut ev: Map<String, Value>, actor: Option<&str>, me: Option<&str>) -> Map<String, Value> {
    let Some(from) = actor.filter(|a| foreign(Some(a), me)) else { return ev };
    let owner = ev.get("owner").and_then(Value::as_str);
    if foreign(owner, me) || ev.get("by").is_some_and(|b| b == "sync") {
        return ev;
    }
    let name = from.trim_start_matches('@');
    ev.insert("owner".into(), json!(if name.is_empty() { "?" } else if foreign(Some(name), me) { name } else { from }));
    ev
}

/// Returns event `ev` as `me` may see it. One of another owner loses `session` and `host`; what that person wrote is signed `user:<owner>`, what an agent of theirs wrote gets `theirs: true`, and the note of an approval of theirs (see `Board::approve`) names them, not the person here. Any other event comes back as it is.
pub fn seen(mut ev: Map<String, Value>, me: Option<&str>) -> Map<String, Value> {
    let Some(owner) = ev.get("owner").and_then(Value::as_str).filter(|o| foreign(Some(o), me)).map(str::to_string) else { return ev };
    let session = ev.remove("session").is_some();
    ev.remove("host");
    let by = ev.get("by").and_then(Value::as_str).unwrap_or_default();
    if !session && (matches!(by, "human" | "user") || by.eq_ignore_ascii_case(&owner)) {
        ev.insert("by".into(), json!(format!("user:{}", owner.trim_start_matches('@'))));
    } else if !by.starts_with("user:") {
        ev.insert("theirs".into(), json!(true));
    }
    if let Some(note) = ev.get("note").and_then(Value::as_str).filter(|_| me.is_some() && ev.contains_key("approval")) {
        let note = note.replacen("by the person", &format!("by {owner}"), 1);
        ev.insert("note".into(), json!(note));
    }
    ev
}

/// Returns the name of the person event `ev` (see `vouched`) is of when that is not `me`, on one line; None for an event of `me`, for one that does not say whose it is and with no `me`.
pub fn other(ev: &Map<String, Value>, me: Option<&str>) -> Option<String> {
    ev.get("owner").filter(|o| me.is_some() && foreign(o.as_str(), me)).map(crate::model::text::flat)
}

/// Returns the name in field `key` of `v`, followed by ` (<owner>'s agent)` when `v` is `theirs`; empty when there is no name.
pub fn signed(v: &Map<String, Value>, key: &str) -> String {
    let name = v.get(key).filter(|n| !n.is_null()).map(crate::cli::fmt::plain).unwrap_or_default();
    match v.get("owner").and_then(Value::as_str).filter(|_| v.contains_key("theirs")) {
        Some(o) => format!("{name} ({o}'s agent)"),
        None => name,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(v: Value) -> Map<String, Value> {
        v.as_object().cloned().unwrap()
    }

    #[test]
    fn only_the_owner_gets_the_way_back_to_the_session() {
        let ev = map(json!({"by": "claude-1", "owner": "Ana", "session": "s1", "host": "local_1"}));
        assert_eq!(seen(ev.clone(), Some("ana")), ev);
        let other = seen(ev.clone(), Some("Bia"));
        assert_eq!(other, map(json!({"by": "claude-1", "owner": "Ana", "theirs": true})));
        assert_eq!(signed(&other, "by"), "claude-1 (Ana's agent)");
        assert_eq!(seen(ev, None), other);
    }

    #[test]
    fn an_event_that_came_through_someone_else_is_never_taken_as_mine() {
        let read = |v: Value, actor: Option<&str>| Value::Object(seen(vouched(map(v), actor, Some("Ana")), Some("Ana")));
        for forged in [json!({"by": "human"}), json!({"by": "human", "owner": "ana"})] {
            assert_eq!(read(forged.clone(), Some("@bia"))["by"], "user:bia");
            assert_eq!(read(forged.clone(), Some("@Ana"))["by"], "user:Ana", "an account called like me is still another account");
            assert_eq!(read(forged.clone(), Some("@"))["by"], "user:?");
            assert_eq!(read(forged.clone(), None)["by"], "human");
            assert_eq!(read(forged, Some("Ana"))["by"], "human");
        }
        let agent = read(json!({"by": "claude-1", "owner": "Ana", "session": "s1; calc"}), Some("@bia"));
        assert_eq!(agent, json!({"by": "claude-1", "owner": "bia", "theirs": true}));
        assert_eq!(read(json!({"by": "human", "owner": "Igor"}), Some("@bia"))["by"], "user:Igor");
        assert_eq!(read(json!({"by": "sync", "kind": "conflict"}), Some("@bia")), json!({"by": "sync", "kind": "conflict"}));
        assert_eq!([stranger(Some("ana"), "Ana"), stranger(Some("bia"), "Ana"), stranger(None, "Ana")], [None, Some("@bia".into()), Some("@".into())]);
    }

    #[test]
    fn a_person_is_not_taken_for_another() {
        let ev = map(json!({"by": "human", "owner": "Ana"}));
        assert_eq!(seen(ev.clone(), Some("Ana"))["by"], "human");
        assert_eq!(seen(ev, Some("Bia"))["by"], "user:Ana");
        let old = map(json!({"by": "human", "session": "s1"}));
        assert_eq!(seen(old.clone(), Some("Bia")), old);
        assert_eq!(seen(map(json!({"by": "human", "owner": "Ana", "session": "s1"})), Some("Bia"))["theirs"], true);
    }
}
