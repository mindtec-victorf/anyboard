use crate::error::{BoardError, Result};
use crate::store::db::{sql_err, Db};
use rusqlite::{Connection, OptionalExtension};
use serde_json::{json, Map, Value};

#[derive(Clone)]
pub struct Caller {
    pub person: String,
    pub boards: Vec<String>,
    pub manages: Vec<String>,
    pub agent: bool,
}

/// Limits `db` to what `who` may open (see `Db::only` and `Veil`) and makes it read and write as that person (see `act_as`), who manages the boards of its temporary view `managed`; with None, `db` stays that of the owner of the data root.
pub fn admit(db: &mut Db, who: Option<&Caller>) -> Result<()> {
    if let Some(w) = who {
        db.only = Some(w.boards.clone());
        crate::store::veil::Veil::of(Some(&w.boards)).lay(&db.conn)?;
        act_as(&db.conn, &w.person, w.agent)?;
        let list = json!(w.manages).to_string().replace('\'', "''");
        db.conn.execute_batch(&format!("DROP VIEW IF EXISTS temp.managed; CREATE TEMP VIEW managed AS SELECT value AS board FROM json_each('{list}')")).map_err(sql_err)?;
    }
    Ok(())
}

/// Makes the temporary view `me` of this connection, whose only row, when there is one, has in `name` the owner of the data root.
pub fn make_view(conn: &Connection) -> Result<()> {
    conn.execute_batch("DROP VIEW IF EXISTS temp.me; CREATE TEMP VIEW me AS SELECT value AS name FROM main.meta WHERE key = 'me'").map_err(sql_err)
}

/// Makes this connection read and write as `name`, whatever the owner of the data root: a server behind AnyBoard Cloud answers each person as themself, `agent` saying that a program of theirs asks.
fn act_as(conn: &Connection, name: &str, agent: bool) -> Result<()> {
    conn.execute_batch(&format!("DROP VIEW IF EXISTS temp.me; CREATE TEMP VIEW me AS SELECT '{0}' AS name; DROP VIEW IF EXISTS temp.caller; CREATE TEMP VIEW caller AS SELECT '{0}' AS name, {agent} AS agent", name.replace('\'', "''"))).map_err(sql_err)
}

/// Returns whether this connection answers for AnyBoard Cloud, as one of its people (see `admit`).
pub fn behind(conn: &Connection) -> bool {
    conn.prepare_cached("SELECT name FROM temp.caller").is_ok()
}

/// Returns whether this connection answers a program of someone, behind AnyBoard Cloud, and not the page.
pub fn program(conn: &Connection) -> bool {
    conn.prepare_cached("SELECT agent FROM temp.caller").and_then(|mut st| st.query_row([], |r| r.get(0))).unwrap_or(false)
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

pub const OF: &str = "CASE WHEN lower(e.actor) <> lower(COALESCE((SELECT name FROM temp.me), '')) \
     THEN CASE lower(ltrim(e.actor, '@')) WHEN '' THEN '?' WHEN lower((SELECT name FROM temp.me)) THEN e.actor ELSE ltrim(e.actor, '@') END ELSE json_extract(e.line, '$.owner') END";

/// Returns how a data root keeps, beside an event, the person `from` it came in through when the Cloud answered account `account`: None for that same account, whose own events they are, else `@` and the name, which no owner can be called, or just `@` when the Cloud does not say.
pub fn stranger(from: Option<&str>, account: &str) -> Option<String> {
    let from = from.unwrap_or_default();
    (from.is_empty() || !from.eq_ignore_ascii_case(account)).then(|| format!("@{from}"))
}

/// Returns whether event `ev` is one the sync itself writes, which nobody signs: a `conflict` or a `renumber` by `sync` with no key other than theirs.
fn of_sync(ev: &Map<String, Value>) -> bool {
    let is = |k: &str, v: &[&str]| ev.get(k).and_then(Value::as_str).is_some_and(|x| v.contains(&x));
    is("by", &["sync"]) && is("kind", &["conflict", "renumber"]) && ev.keys().all(|k| ["ts", "by", "kind", "fields", "n", "of", "to_n", "again"].contains(&k.as_str()))
}

/// Returns the name of the person an event came in through, `from` being its `actor`: `?` when unknown, with the `@` for an account called like `me` and while there is no `me`.
fn named<'a>(from: &'a str, me: Option<&str>) -> &'a str {
    let bare = from.trim_start_matches('@');
    if bare.is_empty() { "?" } else if me.is_some() && foreign(Some(bare), me) { bare } else { from }
}

/// Returns the name of the person who sent event `ev`, just as it is stored, when that is not `me`, on one line and at most 40 characters: who it came in through (`actor`), else its owner (see `other`). Unlike `vouched`, it names who sent the events of the sync itself too.
pub fn sent_by(ev: &Map<String, Value>, actor: Option<&str>, me: Option<&str>) -> Option<String> {
    let name = actor.filter(|a| foreign(Some(a), me)).map(|a| crate::model::text::flat(&json!(named(a, me)))).or_else(|| other(ev, me))?;
    Some(name.chars().take(40).collect())
}

/// Returns event `ev` signed only by who can be vouched for. A conflict the sync of someone else wrote loses who it says each value was of, and names in `from` whose sync it was. `actor` is who it came in through (see `sent` and `stranger`), None for one written here. Whatever an event that came in through someone else says, that person is its `owner` (`?` when unknown, with the `@` for an account called like `me` and while there is no `me`), and a `by` that names a person, or the sync, names them; when it said it was of another person, that name stays in `unverified`. The ones the sync itself writes (see `of_sync`) and those of `me` come back as they are.
pub fn vouched(mut ev: Map<String, Value>, actor: Option<&str>, me: Option<&str>) -> Map<String, Value> {
    let Some(from) = actor.filter(|a| foreign(Some(a), me)) else { return ev };
    if of_sync(&ev) {
        if let Some(fields) = ev.get_mut("fields").and_then(Value::as_object_mut) {
            for x in fields.values_mut().filter_map(Value::as_object_mut) {
                x.retain(|k, _| !matches!(k.as_str(), "by" | "owner" | "now"));
            }
            ev.insert("from".into(), json!(named(from, me)));
        }
        return ev;
    }
    let (bare, name) = (from.trim_start_matches('@'), named(from, me));
    match ev.insert("owner".into(), json!(name)) {
        Some(Value::String(said)) if !said.trim_start_matches('@').eq_ignore_ascii_case(bare) => {
            ev.insert("unverified".into(), json!(crate::model::text::flat(&json!(said)).chars().take(40).collect::<String>()));
        }
        _ => {}
    }
    if ev.get("by").and_then(Value::as_str).is_some_and(|b| b == "sync" || b.starts_with("user:")) {
        ev.insert("by".into(), json!(format!("user:{}", name.trim_start_matches('@'))));
    }
    ev
}

/// Returns event `ev` as `me` may see it. One of another owner loses `session` and `host`; what that person wrote, or an agent of theirs that signed as a person, is signed `user:<owner>`, what an agent of theirs wrote gets `theirs: true`, and the note of an approval of theirs (see `Board::approve`) names them, not the person here. Any other event comes back as it is.
pub fn seen(mut ev: Map<String, Value>, me: Option<&str>) -> Map<String, Value> {
    let Some(owner) = ev.get("owner").and_then(Value::as_str).filter(|o| foreign(Some(o), me)).map(str::to_string) else { return ev };
    let session = ev.remove("session").is_some();
    ev.remove("host");
    let by = ev.get("by").and_then(Value::as_str).unwrap_or_default().to_string();
    let person = matches!(by.as_str(), "human" | "user") || by.eq_ignore_ascii_case(&owner);
    if person {
        ev.insert("by".into(), json!(format!("user:{}", owner.trim_start_matches('@'))));
    }
    if if person { session } else { !by.starts_with("user:") } {
        ev.insert("theirs".into(), json!(true));
    }
    if let Some(note) = ev.get("note").and_then(Value::as_str).filter(|_| me.is_some() && ev.contains_key("approval")) {
        let note = note.replacen("by the person", &format!("by {owner}"), 1);
        ev.insert("note".into(), json!(note));
    }
    ev
}

/// Returns the name of the person event `ev` (see `vouched`) is of when that is not `me`, on one line; None for an event of `me` and for one that does not say whose it is. With no `me`, only one that came in through someone else has a name here. The creation a sync recorded for a card that came with no history is of `?`.
pub fn other(ev: &Map<String, Value>, me: Option<&str>) -> Option<String> {
    if ev.get("kind").is_some_and(|k| k == "create") && ev.get("by").is_some_and(|b| b == "sync") {
        return Some("?".into());
    }
    let came = |o: &str| me.is_some() || o.starts_with(['@', '?']);
    ev.get("owner").filter(|o| foreign(o.as_str(), me) && o.as_str().is_some_and(came)).map(crate::model::text::flat)
}

/// Returns, in lower case, the other person event, message or answer `v`, as `seen` leaves it, is of; None for one of the person here.
pub fn theirs(v: &Map<String, Value>) -> Option<String> {
    let owner = v.get("owner").and_then(Value::as_str)?;
    let signed = v.get("by").and_then(Value::as_str).and_then(|b| b.strip_prefix("user:")).is_some_and(|b| b == owner.trim_start_matches('@'));
    (signed || v.contains_key("theirs")).then(|| owner.to_lowercase())
}

/// Returns the name in field `key` of `v`, on one line, followed in parentheses by `<owner>'s agent` when `v` is `theirs`, by `signed as <name>, unverified` when it said it was of someone else (see `vouched`), by `from the command line` when it was signed as the person there (see `Board::append_event`), and by `not from the app window` when AnyBoard Cloud marked it so (`unproven`, or `unsworn` on a note whose `unproven` lists points); empty when there is no name.
pub fn signed(v: &Map<String, Value>, key: &str) -> String {
    let name = v.get(key).filter(|n| !n.is_null()).map(crate::model::text::flat).unwrap_or_default();
    format!("{name}{}", credit(v))
}

/// Returns what `signed` puts after the name, with a space before it; empty when there is nothing to say.
pub fn credit(v: &Map<String, Value>) -> String {
    let get = |k: &str| v.get(k).and_then(Value::as_str);
    let agent = get("owner").filter(|_| v.contains_key("theirs")).map(|o| format!("{o}'s agent"));
    let said: Vec<String> = agent.into_iter().chain(get("unverified").map(|o| format!("signed as {o}, unverified"))).chain(get("via").map(|_| "from the command line".to_string())).chain(["unproven", "unsworn"].iter().any(|k| v.get(*k) == Some(&json!(true))).then(|| "not from the app window".to_string())).collect();
    if said.is_empty() { String::new() } else { format!(" ({})", said.join(", ")) }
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
        assert_eq!(agent, json!({"by": "claude-1", "owner": "bia", "unverified": "Ana", "theirs": true}));
        let third = read(json!({"by": "human", "owner": "Igor"}), Some("@bia"));
        assert_eq!(third, json!({"by": "user:bia", "owner": "bia", "unverified": "Igor"}));
        assert_eq!(signed(third.as_object().unwrap(), "by"), "user:bia (signed as Igor, unverified)");
        for by in ["user:Ana", "user:Igor", "sync"] {
            assert_eq!(read(json!({"by": by, "kind": "note", "approval": {}}), Some("@bia"))["by"], "user:bia", "{by}");
        }
        assert_eq!(read(json!({"by": "sync", "kind": "conflict", "approval": {}}), Some("@bia"))["owner"], "bia");
        assert_eq!(read(json!({"by": "human", "session": "s1"}), Some("@bia")), json!({"by": "user:bia", "owner": "bia", "theirs": true}));
        assert_eq!(read(json!({"by": "sync", "kind": "conflict"}), Some("@bia")), json!({"by": "sync", "kind": "conflict"}));
        let lost = json!({"by": "sync", "kind": "conflict", "fields": {"title": {"kept": "a", "lost": "b", "by": "human", "owner": "Ana", "now": {"owner": "Igor"}}}});
        assert_eq!(read(lost.clone(), Some("@bia")), json!({"by": "sync", "kind": "conflict", "from": "bia", "fields": {"title": {"kept": "a", "lost": "b"}}}));
        assert_eq!(read(lost.clone(), None), lost);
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

    #[test]
    fn nobody_corrects_the_note_of_another() {
        let note = |by: &str, text: &str, more: Value| {
            let mut n = map(json!({"ts": "2026-01-01T10:00:00+00:00", "by": by, "kind": "note", "note": text}));
            n.extend(map(more));
            n
        };
        let read = |more: Value| crate::store::read::with_fixes(vec![note("human", "a", json!({})), note("user:bia", "b", more)]);
        let fix = json!({"fixes": "2026-01-01T10:00:00+00:00", "was": "a", "owner": "bia"});
        assert_eq!(read(fix.clone()).len(), 2);
        assert_eq!(crate::store::read::with_fixes(vec![note("ana", "a", json!({})), note("ana-2", "b", json!({"fixes": fix["fixes"], "was": "a", "owner": "Ana"}))])[0]["note"], "b");
    }

    #[test]
    fn without_a_name_here_what_came_through_someone_else_is_still_theirs() {
        let ev = |actor: Option<&str>| vouched(map(json!({"by": "human", "owner": "Ana"})), actor, None);
        assert_eq!(other(&ev(Some("@bia")), None).as_deref(), Some("@bia"));
        assert_eq!(other(&ev(Some("@")), None).as_deref(), Some("?"));
        assert_eq!(other(&ev(None), None), None);
    }
}
