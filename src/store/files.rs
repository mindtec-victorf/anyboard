use crate::error::{BoardError, Result};
use crate::model::ids::check_by;
use crate::model::names::safe_name;
use crate::model::paths::{expand_user, resolve_path};
use crate::model::text::quoted;
use crate::store::board::Board;
use crate::store::db::{sql_err, Db};
use crate::store::read::{filed_of, files_of};
use serde_json::{json, Map, Value};
use sha1::{Digest, Sha1};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

struct Staged {
    tmp: PathBuf,
    name: String,
    sha: String,
    size: u64,
}

/// Returns the lowercase hex sha1 of a byte slice.
fn hex(digest: &[u8]) -> String {
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// Returns the sha1 of the file at `path` in hex, read a piece at a time.
pub fn sha_of(path: &Path) -> Result<String> {
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha1::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        match f.read(&mut buf)? {
            0 => return Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect()),
            n => h.update(&buf[..n]),
        }
    }
}

/// Returns `name`, or `name` with a `-2`, `-3`… suffix before its extension when its lowercase is in `taken`.
fn free_name(name: &str, taken: &[String]) -> String {
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    let mut fin = name.to_string();
    let mut k = 2;
    while taken.contains(&fin.to_lowercase()) {
        fin = format!("{stem}-{k}{ext}");
        k += 1;
    }
    fin
}

impl Board {
    /// Returns the folder holding a card's copied attachments: `<home>/<board>/files/<card>`.
    pub fn files_dir(&self, cid: &str) -> PathBuf {
        self.dir.join("files").join(cid)
    }

    /// Returns a card's current attachments, each {name, size, sha1, mode, path, ts, by}; fails when the card does not exist.
    pub fn files(&self, conn: &rusqlite::Connection, cid: &str) -> Result<Vec<Map<String, Value>>> {
        self.read_card(conn, cid)?;
        Ok(files_of(&self.events(conn, cid)?))
    }

    /// Checks that `name` can be the cover of card `cid`: an attachment the card has now whose extension is png, jpg, jpeg, gif, webp, svg or avif (case aside); fails with `cover must be an image attached to card <repr>; <repr> is not one`.
    pub fn check_cover(&self, conn: &rusqlite::Connection, cid: &str, name: &str) -> Result<()> {
        let image = name.rsplit_once('.').is_some_and(|(_, e)| ["png", "jpg", "jpeg", "gif", "webp", "svg", "avif"].contains(&e.to_ascii_lowercase().as_str()));
        let attached = files_of(&self.events(conn, cid)?).iter().any(|f| f.get("name").and_then(Value::as_str) == Some(name));
        if image && attached {
            return Ok(());
        }
        Err(BoardError::Usage(format!("cover must be an image attached to card {}; {} is not one", quoted(cid), quoted(name))))
    }

    /// Returns the folder keeping the copies of a card's detached attachments: `<home>/<board>/archived-files/<card>`.
    pub fn archived_dir(&self, cid: &str) -> PathBuf {
        self.dir.join("archived-files").join(cid)
    }

    /// Returns whether a detached attachment record `f` of card `cid` can come back: a linked file always can, a copied one while its copy is kept in `archived_dir`.
    pub fn kept(&self, cid: &str, f: &Map<String, Value>) -> bool {
        matches!(f.get("mode").and_then(Value::as_str), Some("link" | "remote")) || self.archived_dir(cid).join(f.get("name").and_then(Value::as_str).unwrap_or("")).is_file()
    }

    /// Returns where an attachment's bytes live: the original path for a linked file, else the copy in the card's files folder; fails with `no attachment <repr> on card <repr>`.
    pub fn file_path(&self, conn: &rusqlite::Connection, cid: &str, name: &str) -> Result<PathBuf> {
        let f = self
            .files(conn, cid)?
            .into_iter()
            .find(|f| f.get("name").and_then(Value::as_str) == Some(name))
            .ok_or_else(|| BoardError::NotFound(format!("no attachment {} on card {}", quoted(name), quoted(cid))))?;
        Ok(match f.get("mode").and_then(Value::as_str) {
            Some("link") => PathBuf::from(f.get("path").and_then(Value::as_str).unwrap_or("")),
            _ => self.files_dir(cid).join(name),
        })
    }

    /// Copies exactly `len` bytes from `reader` into the card as an attachment (see `stage` and `keep`) and returns its file record; the bytes of an attachment the card already has by that name, whose copy is not on this machine, take their place without a new event; a stream that ends early leaves nothing behind and fails with `upload ended early; nothing was attached`.
    #[allow(clippy::too_many_arguments)]
    pub fn attach_stream(&self, db: &mut Db, cid: &str, filename: &str, reader: &mut dyn Read, len: u64, by: &str, src: Option<&str>) -> Result<Map<String, Value>> {
        let by = check_by(by)?;
        self.read_card(&db.conn, cid)?;
        let staged = self.stage(cid, filename, reader, len)?;
        let known = self.files(&db.conn, cid)?.into_iter().find(|f| f["name"] == staged.name.as_str() && f["sha1"] == staged.sha.as_str() && f["mode"] == "copy");
        if let Some(f) = known.filter(|_| !self.files_dir(cid).join(&staged.name).exists()) {
            std::fs::rename(&staged.tmp, self.files_dir(cid).join(&staged.name))?;
            return Ok(f);
        }
        let names = self.keep(db, cid, &[staged], &by, src)?;
        Ok(self.records(db, cid, &names)?.remove(0))
    }

    /// Writes the bytes of attachment `rec` (a file record) of card `cid`, read from `reader`, where its copy lives on this machine; fails, leaving nothing behind, when they are not the ones the record names.
    pub fn fill(&self, cid: &str, rec: &Map<String, Value>, reader: &mut dyn Read) -> Result<()> {
        let name = rec["name"].as_str().unwrap_or_default();
        let staged = self.stage(cid, name, reader, rec["size"].as_u64().unwrap_or(0))?;
        if rec["sha1"] != staged.sha.as_str() || staged.name != name {
            let _ = std::fs::remove_file(&staged.tmp);
            return Err(BoardError::Io(format!("the bytes of attachment {} are not the ones it was saved with", quoted(name))));
        }
        std::fs::rename(&staged.tmp, self.files_dir(cid).join(name))?;
        Ok(())
    }

    /// Writes exactly `len` bytes from `reader` to a temporary file in the card's files folder, to be named after `filename` (made safe with `safe_name`); a failure removes that file, and a stream that ends early fails with `upload ended early; nothing was attached`.
    fn stage(&self, cid: &str, filename: &str, reader: &mut dyn Read, len: u64) -> Result<Staged> {
        static COUNT: AtomicU64 = AtomicU64::new(0);
        let dir = self.files_dir(cid);
        std::fs::create_dir_all(&dir)?;
        let tmp = dir.join(format!(".up.{}.{}.{}.tmp", std::process::id(), crate::model::time::now_ts().to_bits(), COUNT.fetch_add(1, Ordering::Relaxed)));
        let written = (|| -> Result<String> {
            let mut out = std::fs::File::create(&tmp)?;
            let mut h = Sha1::new();
            let mut left = len;
            let mut buf = vec![0u8; 1 << 20];
            while left > 0 {
                let want = left.min(buf.len() as u64) as usize;
                let got = reader.read(&mut buf[..want])?;
                if got == 0 {
                    return Err(BoardError::Usage("upload ended early; nothing was attached".into()));
                }
                out.write_all(&buf[..got])?;
                h.update(&buf[..got]);
                left -= got as u64;
            }
            out.sync_all()?;
            Ok(hex(&h.finalize()))
        })();
        match written {
            Ok(sha) => Ok(Staged { tmp, name: safe_name(filename), sha, size: len }),
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                Err(e)
            }
        }
    }

    /// Turns the files of `staged` into attachments of the card in one transaction, each given a `-2`, `-3`… suffix when its name is already used (ignoring case), with an `attach` event {name, size, sha1, mode: copy} by `by`; when anything fails none of them stays. Returns the names given.
    fn keep(&self, db: &mut Db, cid: &str, staged: &[Staged], by: &str, src: Option<&str>) -> Result<Vec<String>> {
        let dir = self.files_dir(cid);
        let mut names: Vec<String> = Vec::new();
        let done = db.write(|ctx| {
            let mut taken = self.taken_names(&ctx.tx, cid)?;
            for f in staged {
                let fin = free_name(&f.name, &taken);
                std::fs::rename(&f.tmp, dir.join(&fin))?;
                taken.push(fin.to_lowercase());
                names.push(fin.clone());
                let extra = vec![("name", json!(fin)), ("size", json!(f.size)), ("sha1", json!(f.sha)), ("mode", json!("copy"))];
                self.append_event(ctx, cid, by, "attach", None, None, extra, src)?;
            }
            Ok(())
        });
        if let Err(e) = done {
            for path in staged.iter().map(|f| f.tmp.clone()).chain(names.iter().map(|n| dir.join(n))) {
                let _ = std::fs::remove_file(path);
            }
            return Err(e);
        }
        Ok(names)
    }

    /// Gives the copied attachment of card `cid` that event `seq`, whose content is `ev`, attached a free name (see `free_name`): the file, the event, the cover and the links to it in the card text follow. The event gets a new number, so it counts as written now.
    pub fn rename_attached(&self, db: &mut Db, cid: &str, seq: i64, mut ev: Map<String, Value>) -> Result<String> {
        let old = ev.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
        let dir = self.files_dir(cid);
        db.write(|ctx| {
            let new = free_name(&old, &self.taken_names(&ctx.tx, cid)?);
            let (mut card, md, _) = self.read_card(&ctx.tx, cid)?;
            ctx.tx.execute("DELETE FROM events WHERE seq = ?1", [seq]).map_err(sql_err)?;
            ctx.tx.execute("DELETE FROM files WHERE board = ?1 AND card = ?2 AND name = ?3", [&self.id, cid, &old]).map_err(sql_err)?;
            ev.insert("name".into(), json!(new));
            crate::store::board::insert_event(&ctx.tx, &self.id, cid, &ev, None)?;
            let by = ev.get("by").and_then(Value::as_str).unwrap_or("sync").to_string();
            let at = |n: &str| format!("/api/b/{}/cards/{cid}/files/{n}", self.id);
            let covered = card.get("cover").and_then(Value::as_str) == Some(&old);
            let linked = md.contains(&at(&old));
            if covered {
                card.insert("cover".into(), json!(new));
                self.append_event(ctx, cid, &by, "set", Some(Map::from_iter([("cover".to_string(), json!([old, new]))])), None, vec![], None)?;
            }
            if linked {
                let text = md.replace(&at(&old), &at(&new));
                self.write_card_md(ctx, cid, &text)?;
                self.append_event(ctx, cid, &by, "text", None, Some(&crate::model::derive::edit_note(&md, &text)), vec![("md", json!(text)), ("was", json!(md))], None)?;
            }
            if covered || linked {
                card.insert("updated".into(), json!(crate::model::time::now()));
                self.store_card(ctx, &card)?;
            }
            if dir.join(&old).is_file() {
                std::fs::rename(dir.join(&old), dir.join(&new))?;
            }
            Ok(new)
        })
    }

    /// Returns the names, in lowercase, that a new attachment of card `cid` cannot take: the ones of its attachments and of every file in its folder.
    fn taken_names(&self, conn: &rusqlite::Connection, cid: &str) -> Result<Vec<String>> {
        let mut taken: Vec<String> = files_of(&self.events(conn, cid)?).iter().filter_map(|f| f.get("name").and_then(Value::as_str).map(str::to_lowercase)).collect();
        if let Ok(rd) = std::fs::read_dir(self.files_dir(cid)) {
            taken.extend(rd.flatten().map(|e| e.file_name().to_string_lossy().to_lowercase()));
        }
        Ok(taken)
    }

    /// Returns the file records of the attachments `names` of a card, in that order.
    fn records(&self, db: &Db, cid: &str, names: &[String]) -> Result<Vec<Map<String, Value>>> {
        let all = self.files(&db.conn, cid)?;
        names
            .iter()
            .map(|n| all.iter().find(|f| f.get("name").and_then(Value::as_str) == Some(n.as_str())).cloned().ok_or_else(|| BoardError::Io("attachment vanished".into())))
            .collect()
    }

    /// Attaches one local file: `attach_all` with one path. Returns its file record.
    #[allow(clippy::too_many_arguments)]
    pub fn attach(&self, db: &mut Db, cid: &str, path: &str, link: bool, by: &str, src: Option<&str>, cwd: &Path) -> Result<Map<String, Value>> {
        Ok(self.attach_all(db, cid, &[path.to_string()], link, by, src, cwd)?.remove(0))
    }

    /// Attaches the local files `paths` (with `~` expanded), all of them or none, and returns their file records in order: copied into the board by default (see `keep`), or with `link` referenced in place by their resolved path (sha1 and size computed now; a name already used, also by another of `paths`, fails with `card <repr> already has an attachment named <repr>; detach it first`). A path that is not a file fails with `<path> is not a file`.
    #[allow(clippy::too_many_arguments)]
    pub fn attach_all(&self, db: &mut Db, cid: &str, paths: &[String], link: bool, by: &str, src: Option<&str>, cwd: &Path) -> Result<Vec<Map<String, Value>>> {
        let files: Vec<PathBuf> = paths.iter().map(|p| expand_user(p)).collect();
        if let Some(p) = files.iter().find(|p| !p.is_file()) {
            return Err(BoardError::Usage(format!("{} is not a file", p.display())));
        }
        let by = check_by(by)?;
        let base = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if !link {
            self.read_card(&db.conn, cid)?;
            let mut staged = Vec::new();
            for p in &files {
                let one = std::fs::File::open(p).map_err(BoardError::from).and_then(|mut f| {
                    let len = f.metadata()?.len();
                    self.stage(cid, &base(p), &mut f, len)
                });
                match one {
                    Ok(f) => staged.push(f),
                    Err(e) => {
                        for f in &staged {
                            let _ = std::fs::remove_file(&f.tmp);
                        }
                        return Err(e);
                    }
                }
            }
            let names = self.keep(db, cid, &staged, &by, src)?;
            return self.records(db, cid, &names);
        }
        let mut links = Vec::new();
        for p in &files {
            let real = resolve_path(&p.to_string_lossy(), cwd);
            let bytes = std::fs::read(&real)?;
            links.push((safe_name(&base(p)), bytes.len(), hex(&Sha1::digest(&bytes)), real));
        }
        db.write(|ctx| {
            self.read_card(&ctx.tx, cid)?;
            for (name, size, sha, real) in &links {
                if files_of(&self.events(&ctx.tx, cid)?).iter().any(|f| f.get("name").and_then(Value::as_str) == Some(name.as_str())) {
                    return Err(BoardError::Usage(format!("card {} already has an attachment named {}; detach it first", quoted(cid), quoted(name))));
                }
                let extra = vec![("name", json!(name)), ("size", json!(size)), ("sha1", json!(sha)), ("mode", json!("link")), ("path", json!(real.to_string_lossy()))];
                self.append_event(ctx, cid, &by, "attach", None, None, extra, src)?;
            }
            Ok(())
        })?;
        let names: Vec<String> = links.into_iter().map(|l| l.0).collect();
        self.records(db, cid, &names)
    }

    /// Moves the board's copy of attachment `name` of card `cid` to `archived_dir`, replacing an older copy of the same name, or deletes it when it cannot move; does nothing without a copy.
    pub fn put_away(&self, cid: &str, name: &str) {
        let (from, keep) = (self.files_dir(cid).join(name), self.archived_dir(cid));
        if from.is_file() && std::fs::create_dir_all(&keep).and_then(|_| std::fs::rename(&from, keep.join(name))).is_err() {
            let _ = std::fs::remove_file(from);
        }
    }

    /// Puts away (see `put_away`) the copy named `name` in the files of card `cid` when it is not the one the card's attachment of that name records, by sha1, or when the card has none.
    pub fn settle_copy(&self, conn: &rusqlite::Connection, cid: &str, name: &str) -> Result<()> {
        let Ok(sha) = sha_of(&self.files_dir(cid).join(name)) else { return Ok(()) };
        if !self.files(conn, cid)?.iter().any(|f| f["name"] == name && f["mode"] == "copy" && f["sha1"] == sha.as_str()) {
            self.put_away(cid, name);
        }
        Ok(())
    }

    /// Removes an attachment and logs a `detach` event: the board's copy moves to `archived_dir`, replacing an older copy of the same name, so `reattach` can bring it back (deleted instead when it cannot move); a linked file stays where it is. Fails with `no attachment <repr> on card <repr>`.
    pub fn detach(&self, db: &mut Db, cid: &str, name: &str, by: &str, src: Option<&str>) -> Result<Map<String, Value>> {
        let by = check_by(by)?;
        db.write(|ctx| {
            let f = self
                .files(&ctx.tx, cid)?
                .into_iter()
                .find(|f| f.get("name").and_then(Value::as_str) == Some(name))
                .ok_or_else(|| BoardError::NotFound(format!("no attachment {} on card {}", quoted(name), quoted(cid))))?;
            if f.get("mode").and_then(Value::as_str) == Some("copy") {
                self.put_away(cid, name);
                ctx.moved(self.files_dir(cid).join(name), self.archived_dir(cid).join(name));
            }
            let mut extra = vec![("name", json!(name))];
            extra.extend(f.get("sha1").filter(|s| s.is_string()).map(|s| ("sha1", s.clone())));
            self.append_event(ctx, cid, &by, "detach", None, None, extra, src)?;
            Ok(())
        })?;
        self.view(&db.conn, cid)
    }

    /// Brings back the detached attachment `name` of a card and logs an `attach` event with its record (name, size, sha1, mode, and path for a linked file): a copied file moves back from `archived_dir`. Fails with `card <repr> already has an attachment named <repr>` when the name is in use, `no detached attachment <repr> on card <repr>` when nothing of that name was detached, and `the kept copy of <repr> is gone` when its copy is no longer kept.
    pub fn reattach(&self, db: &mut Db, cid: &str, name: &str, by: &str, src: Option<&str>) -> Result<Map<String, Value>> {
        let by = check_by(by)?;
        db.write(|ctx| {
            self.read_card(&ctx.tx, cid)?;
            let (now, gone) = filed_of(&self.events(&ctx.tx, cid)?);
            if now.iter().any(|f| f.get("name").and_then(Value::as_str) == Some(name)) {
                return Err(BoardError::Usage(format!("card {} already has an attachment named {}", quoted(cid), quoted(name))));
            }
            let f = gone
                .into_iter()
                .find(|f| f.get("name").and_then(Value::as_str) == Some(name))
                .ok_or_else(|| BoardError::NotFound(format!("no detached attachment {} on card {}", quoted(name), quoted(cid))))?;
            let mut extra = vec![("name", json!(name))];
            for k in ["size", "sha1", "mode", "path", "url", "place"] {
                if let Some(v) = f.get(k).filter(|v| !v.is_null()) {
                    extra.push((k, v.clone()));
                }
            }
            self.append_event(ctx, cid, &by, "attach", None, None, extra, src)?;
            if f.get("mode").and_then(Value::as_str) == Some("copy") {
                let kept = self.archived_dir(cid).join(name);
                if !kept.is_file() {
                    return Err(BoardError::NotFound(format!("the kept copy of {} is gone", quoted(name))));
                }
                std::fs::create_dir_all(self.files_dir(cid))?;
                let to = self.files_dir(cid).join(name);
                std::fs::rename(&kept, &to)?;
                ctx.moved(kept, to);
            }
            Ok(())
        })?;
        self.view(&db.conn, cid)
    }
}
