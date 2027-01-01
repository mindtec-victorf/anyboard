mod cloud;
pub(crate) mod codes;
pub mod live;
mod mine;
mod ops;
mod feed;
mod peer;

use crate::error::{BoardError, Result};
use crate::model::text::json_text;
use crate::special::link_view;
use crate::store::db::Db;
use crate::store::owner::{admit, Caller};
use axum::body::Body;
use axum::extract::connect_info::{ConnectInfo, Connected};
use axum::extract::{Request, State};
use axum::http::{HeaderMap, Method};
use axum::response::Response;
use axum::serve::IncomingStream;
use axum::Router;
use rust_embed::RustEmbed;
use serde_json::{json, Map, Value};
use std::path::PathBuf;
use std::sync::Arc;

const MAX_BODY: usize = 256_000;
const MAX_SYNC: usize = 64 << 20;
pub(crate) const MAX_BACKGROUND: usize = 10 * 1024 * 1024;
pub(crate) const BACKGROUND_EXTS: [&str; 6] = ["png", "jpg", "jpeg", "webp", "gif", "avif"];

/// Returns the id of an uploaded background: the first 8 hex digits of the sha1 of its `bytes`.
pub(crate) fn background_id(bytes: &[u8]) -> String {
    use sha1::{Digest, Sha1};
    Sha1::digest(bytes).iter().take(4).map(|b| format!("{b:02x}")).collect()
}

/// Returns the extension of the background image format `bytes` starts as (png, jpg, gif, webp or avif), whatever the file is called; None for any other content.
pub(crate) fn image_ext(bytes: &[u8]) -> Option<&'static str> {
    let at = |i: usize, s: &[u8]| bytes.get(i..i + s.len()) == Some(s);
    if at(0, b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if at(0, b"\xff\xd8\xff") {
        Some("jpg")
    } else if at(0, b"GIF87a") || at(0, b"GIF89a") {
        Some("gif")
    } else if at(0, b"RIFF") && at(8, b"WEBP") {
        Some("webp")
    } else if at(4, b"ftypavif") || at(4, b"ftypavis") {
        Some("avif")
    } else {
        None
    }
}

/// Writes `bytes` as the background file `_bg.<ext>` of the board folder `dir`, replacing one of any extension.
pub(crate) fn write_background(dir: &std::path::Path, ext: &str, bytes: &[u8]) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!("_bg.{ext}.tmp"));
    std::fs::write(&tmp, bytes)?;
    for old in BACKGROUND_EXTS {
        let _ = std::fs::remove_file(dir.join(format!("_bg.{old}")));
    }
    std::fs::rename(&tmp, dir.join(format!("_bg.{ext}")))?;
    Ok(())
}

/// Sets the background image of board folder `dir` aside as `_bg-<id>.<ext>`, the only one kept that way; does nothing without an image.
pub(crate) fn keep_background(dir: &std::path::Path) -> Result<()> {
    let Some((old, ext)) = BACKGROUND_EXTS.iter().map(|e| (dir.join(format!("_bg.{e}")), e)).find(|(p, _)| p.is_file()) else { return Ok(()) };
    let id = background_id(&std::fs::read(&old)?);
    for e in std::fs::read_dir(dir)?.flatten().filter(|e| e.file_name().to_string_lossy().starts_with("_bg-")) {
        let _ = std::fs::remove_file(e.path());
    }
    Ok(std::fs::rename(old, dir.join(format!("_bg-{id}.{ext}")))?)
}

/// Makes the image with id `id` (see `background_id`) that `keep_background` set aside the background file of board folder `dir` again, setting the present one aside; does nothing when no image with that id is there.
pub(crate) fn bring_background(dir: &std::path::Path, id: &str) -> Result<()> {
    let Some((bytes, ext)) = BACKGROUND_EXTS.iter().find_map(|e| Some((std::fs::read(dir.join(format!("_bg-{id}.{e}"))).ok()?, *e))) else { return Ok(()) };
    keep_background(dir)?;
    write_background(dir, ext, &bytes)
}

/// Stores an uploaded background of a regular board as `<board folder>/_bg.<ext>` (replacing any earlier one) and sets the board's background to {kind: upload, id: the first 8 hex digits of the image's sha1} (a new image gets a new id, so pages fetch it again); fails with a usage error for a file name whose extension is not png, jpg, jpeg, webp, gif or avif or whose content is none of them (see `image_ext`; the content decides the extension kept), and with the read-only error for the user and rollout boards. Answers 200 {background}.
fn save_background(home: &std::path::Path, bid: &str, name: &str, bytes: &[u8], by: &str) -> Result<(u16, Value)> {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default();
    let mut db = Db::open_rw(home)?;
    let b = crate::special::open(&db, bid)?;
    let dir = b.writable()?.dir.clone();
    let not_image = || BoardError::Usage(format!("background must be an image ({})", BACKGROUND_EXTS.join(", ")));
    if !BACKGROUND_EXTS.contains(&ext.as_str()) {
        return Err(not_image());
    }
    let ext = image_ext(bytes).ok_or_else(not_image)?;
    let value = json!({"kind": "upload", "id": background_id(bytes)});
    let chosen = b.writable()?.meta.get("background") == Some(&value);
    write_background(&dir, ext, bytes)?;
    if !chosen {
        crate::store::admin::set_background(&mut db, bid, value.clone(), by)?;
    }
    Ok((200, json!({"background": value})))
}

/// Returns a built-in background photo (`p<n>.jpg`, 1920 px, or `p<n>-sm.jpg`, 600 px) for an id listed in the embedded `backgrounds/credits.json`. The first request downloads it with `curl` from Pexels (`DEVBOARD_BACKGROUNDS_URL`, with `{n}` and `{w}` placeholders, replaces the source) into `<home>/_backgrounds/`; later requests read that copy. Returns None for an unlisted id, or when the photo is not cached and cannot be downloaded (no network, no curl).
fn builtin_background(home: &std::path::Path, name: &str) -> Option<Vec<u8>> {
    let (stem, small) = match name.strip_suffix("-sm.jpg") {
        Some(s) => (s, true),
        None => (name.strip_suffix(".jpg")?, false),
    };
    let listed: Value = serde_json::from_slice(&Web::get("backgrounds/credits.json")?.data).ok()?;
    if !listed.as_array()?.iter().any(|c| c["id"] == stem) {
        return None;
    }
    let n = stem.strip_prefix('p').filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))?;
    let dir = home.join("_backgrounds");
    let path = dir.join(name);
    if let Ok(bytes) = std::fs::read(&path) {
        return Some(bytes);
    }
    let template = std::env::var("DEVBOARD_BACKGROUNDS_URL").unwrap_or_else(|_| "https://images.pexels.com/photos/{n}/pexels-photo-{n}.jpeg?auto=compress&cs=tinysrgb&w={w}".into());
    let url = template.replace("{n}", n).replace("{w}", if small { "600" } else { "1920" });
    std::fs::create_dir_all(&dir).ok()?;
    let tmp = dir.join(format!("{name}.{}.tmp", std::process::id()));
    let ok = std::process::Command::new("curl").args(["-fsSL", "--max-time", "30", "-o"]).arg(&tmp).arg(&url).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().is_ok_and(|s| s.success());
    if !ok {
        let _ = std::fs::remove_file(&tmp);
        return None;
    }
    std::fs::rename(&tmp, &path).ok()?;
    std::fs::read(&path).ok()
}

/// Returns the bytes of a board's uploaded background (`<board folder>/_bg.<ext>`) and the extension of what they are (see `image_ext`), or None when the board has none or the file is not an image.
pub(crate) fn background_file(home: &std::path::Path, bid: &str) -> Option<(Vec<u8>, &'static str)> {
    let db = ro(home).ok()?;
    let dir = crate::store::board::Board::open(&db.conn, &db.home, bid).ok()?.dir;
    BACKGROUND_EXTS.iter().find_map(|e| {
        let bytes = std::fs::read(dir.join(format!("_bg.{e}"))).ok()?;
        let ext = image_ext(&bytes)?;
        Some((bytes, ext))
    })
}
const MAX_UPLOAD: u64 = 2 * 1024 * 1024 * 1024;
const PDF_POLICY: &str = "default-src 'none'; style-src 'unsafe-inline'; object-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'self'";
const TEXT_EXT: [&str; 13] = ["md", "markdown", "txt", "log", "json", "jsonl", "csv", "yaml", "yml", "xml", "sql", "ini", "toml"];

#[derive(RustEmbed)]
#[folder = "skills/devboard/web/"]
pub(crate) struct Web;

struct App {
    home: PathBuf,
    port: u16,
    behind: Option<String>,
    key: String,
    window: String,
}

impl App {
    /// Returns the state of a server of data folder `home` on `port`, behind AnyBoard Cloud with `behind`, with a new random key for its writes (see `refused`) and another that only the window of the app gets (see `by_window`). Fails when no secure random source can be read.
    fn new(home: PathBuf, port: u16, behind: Option<String>) -> Result<App> {
        Ok(App { home, port, behind, key: crate::login::verifier()?, window: crate::login::verifier()? })
    }

    /// Returns the refusal of a write of this computer with headers `h`, None when it may go on: 403 for an `Origin` that is not a page of this server, for a request without `X-Board: 1`, and, with code `key`, for one whose `X-Board-Key` is not the key of this start, which `GET /api/config` gives (compared in constant time). Behind AnyBoard Cloud the token of the request stands for the key and the origin is the Cloud's to check, so only `X-Board: 1` is asked.
    fn refused(&self, h: &HeaderMap) -> Option<Response> {
        let header = |k: &str| h.get(k).map(|v| v.to_str().unwrap_or("?"));
        let own = |o: &str| ["127.0.0.1", "localhost"].iter().any(|a| o == format!("http://{a}:{}", self.port));
        if self.behind.is_none() && header("origin").is_some_and(|o| !own(o)) {
            return Some(err(403, "origin not allowed"));
        }
        if header("x-board") != Some("1") {
            return Some(err(403, "missing X-Board header"));
        }
        let known = self.behind.is_some() || same(header("x-board-key").unwrap_or(""), &self.key);
        (!known).then(|| err(403, "missing or old X-Board-Key header: read `key` from GET /api/config of this server and send it"))
    }

    /// Returns whether the request with headers `h` comes from where only the person writes: the window of the app, which sends in `X-Board-Window` the key `spawn` gave it and that no route answers (compared in constant time), or AnyBoard Cloud, which checks who asks.
    fn by_window(&self, h: &HeaderMap) -> bool {
        self.behind.is_some() || same(h.get("x-board-window").and_then(|v| v.to_str().ok()).unwrap_or(""), &self.window)
    }
}

/// Returns whether `sent` is `secret`, compared in constant time for texts of the same length.
fn same(sent: &str, secret: &str) -> bool {
    sent.len() == secret.len() && sent.bytes().zip(secret.bytes()).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0
}

#[derive(Clone, Copy, PartialEq)]
enum Role {
    Viewer,
    Commenter,
    Editor,
}

struct Guest {
    user: String,
    person: String,
    agent: bool,
    role: Role,
    boards: Vec<String>,
    manages: Vec<String>,
    people: Vec<String>,
}

impl Guest {
    /// Returns the guest as the store sees who asks (see `owner::admit`).
    fn caller(&self) -> Caller {
        Caller { person: self.person.clone(), boards: self.boards.clone(), manages: self.manages.clone(), agent: self.agent }
    }

    /// Returns whether the guest may open board `bid`: one of the ids of its `X-AnyBoard-Boards` header, or `user`, which for a guest is built from those boards alone (see `ro_as`).
    fn sees(&self, bid: &str) -> bool {
        bid == crate::store::board::USER_BOARD || self.boards.iter().any(|b| b == bid)
    }
}

/// Reads who a request comes from when the server runs behind AnyBoard Cloud with `token`: the `Authorization: Bearer <token>` header must match (compared in constant time) or the answer is 401; `X-AnyBoard-User` (the author of the writes, at most 40 characters), `X-AnyBoard-Role` (`viewer`, `commenter` or `editor`, the role on the board of the request) and `X-AnyBoard-Boards` (the board ids the user may open, separated by commas, possibly none) must be present or the answer is 400; `X-AnyBoard-Manages` (the ids of the boards the person manages, where they may approve cards) is optional and, absent, says none; `X-AnyBoard-People` (the handles of the space's members, separated by commas) is optional and, absent, leaves the list empty; `X-AnyBoard-Person` (the handle of the person, when the user is one of their keys) is optional too and, absent, is the user; `X-AnyBoard-Agent: 1` says a program of the person asks, and not the page.
fn guest(token: &str, h: &HeaderMap) -> std::result::Result<Guest, Response> {
    let header = |k: &str| h.get(k).and_then(|v| v.to_str().ok()).map(str::trim);
    let sent = header("authorization").and_then(|a| a.strip_prefix("Bearer ")).unwrap_or("");
    if !same(sent, token) {
        return Err(err(401, "missing or wrong token"));
    }
    let user = header("x-anyboard-user").filter(|u| !u.is_empty()).map(crate::model::ids::check_by);
    let Some(Ok(user)) = user else { return Err(err(400, "X-AnyBoard-User required")) };
    let role = match header("x-anyboard-role") {
        Some("viewer") => Role::Viewer,
        Some("commenter") => Role::Commenter,
        Some("editor") => Role::Editor,
        _ => return Err(err(400, "X-AnyBoard-Role must be viewer, commenter or editor")),
    };
    let Some(list) = header("x-anyboard-boards") else { return Err(err(400, "X-AnyBoard-Boards required")) };
    let boards = list.split(',').map(str::trim).filter(|b| !b.is_empty()).map(str::to_string).collect();
    let manages = header("x-anyboard-manages").unwrap_or("").split(',').map(str::trim).filter(|b| !b.is_empty()).map(str::to_string).collect();
    let people = header("x-anyboard-people").unwrap_or("").split(',').map(str::trim).filter(|p| !p.is_empty()).map(str::to_string).collect();
    let person = header("x-anyboard-person").filter(|p| !p.is_empty()).map_or_else(|| Ok(user.clone()), crate::model::ids::check_by);
    let Ok(person) = person else { return Err(err(400, "bad X-AnyBoard-Person")) };
    Ok(Guest { user, person, agent: header("x-anyboard-agent") == Some("1"), role, boards, manages, people })
}

/// Returns the embedded page file name and content type for a static path: `/` and `/index.html` give `index.html`; `/favicon.svg` and any file under `/pkg/` (the page compiled to WebAssembly), `/css/`, `/fonts/` or `/backgrounds/` give that file, typed by its extension (text types in UTF-8); anything else is None.
fn static_file(path: &str) -> Option<(String, String)> {
    let name = match path {
        "/" | "/index.html" => "index.html",
        "/favicon.svg" => "favicon.svg",
        p if ["/pkg/", "/css/", "/fonts/", "/backgrounds/"].iter().any(|d| p.starts_with(d)) && !p.contains("..") => &p[1..],
        _ => return None,
    };
    let mime = mime_guess::from_path(name).first_or_octet_stream();
    let ctype = if mime.type_() == "text" || mime.subtype() == "javascript" { format!("{}; charset=utf-8", mime.essence_str().replace("application/javascript", "text/javascript")) } else { mime.essence_str().to_string() };
    Some((name.to_string(), ctype))
}

/// Returns the `Content-Security-Policy` of the page `html`: scripts, styles, fonts and requests only from this server, besides the inline scripts `html` itself carries, named by their SHA-256; styles written in the elements, which the page uses for colors; images also from `data:`, `blob:` and https, where an attachment of a connected platform lives; no plugins, no other base address, and no frame of another site around the page.
fn policy(html: &str) -> String {
    use base64::Engine;
    use sha2::{Digest, Sha256};
    let inline: String = html
        .split("<script").skip(1)
        .filter_map(|s| s.split_once('>')?.1.split_once("</script>").map(|(code, _)| code))
        .filter(|code| !code.is_empty())
        .map(|code| format!(" 'sha256-{}'", base64::engine::general_purpose::STANDARD.encode(Sha256::digest(code))))
        .collect();
    format!("default-src 'self'; script-src 'self' 'wasm-unsafe-eval'{inline}; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob: https:; object-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'self'")
}

/// Returns the instructions served at `/setup`, written for the agent the person pasted the page's message into: add the AnyBoard marketplace and install the `devboard` plugin with the `claude plugin` commands, add this server's MCP at `<origin>/mcp` for every project of the person, check it with `claude mcp list`, and tell the person to open a new conversation and ask for the project's board. They hold no key nor secret.
fn setup_text(origin: &str) -> String {
    format!(
        "# Set up AnyBoard in Claude Code

You are an agent reading this at the person's request. Follow the steps, then answer them in a few lines, in their language.

1. Install the AnyBoard plugin:

   ```
   claude plugin marketplace add mindtec-victorf/anyboard
   claude plugin install devboard@devboard
   ```

   If either command says it is already there, go on.

2. Add the MCP of the AnyBoard running on this computer, for every project of the person:

   ```
   claude mcp add --transport http --scope user anyboard {origin}/mcp
   ```

   If the command says `anyboard` already exists, go on.

3. Check with `claude mcp list` that `anyboard` is on the list.

4. Tell the person:
   - open a new Claude Code conversation, because the AnyBoard only shows up in a new conversation;
   - the AnyBoard page or app must be open for the MCP to answer;
   - in the new conversation, ask for the board of the project.

No key nor password is needed: the AnyBoard runs on this computer ({origin}).
"
    )
}

/// Returns the page languages: `en` first, then the other embedded `i18n/<lang>.json` names sorted.
fn languages() -> Vec<String> {
    let mut found: Vec<String> = Web::iter()
        .filter_map(|f| f.strip_prefix("i18n/").and_then(|n| n.strip_suffix(".json")).map(str::to_string))
        .filter(|n| n != "en")
        .collect();
    found.sort();
    let mut out = vec!["en".to_string()];
    out.extend(found);
    out
}

/// Returns what the page needs first: the UI language (DEVBOARD_LANG matched exactly ignoring case, else by its primary subtag, else `en`), the languages available, the data folder with the home folder written as `~`, `key`, what every write of this computer sends back in `X-Board-Key` (see `App::refused`; absent behind AnyBoard Cloud), `me`, the name who uses the page writes as (empty when unknown), and `behind: true` when the server runs behind AnyBoard Cloud (`behind`; the field is absent otherwise) with `people`, the handles of `X-AnyBoard-People` when the Cloud sent any, where the page hides what a guest cannot do (move a card to another board).
fn config(home: &std::path::Path, key: &str, behind: Option<&Guest>) -> Value {
    let langs = languages();
    let want = std::env::var("DEVBOARD_LANG").unwrap_or_else(|_| "en".into()).to_lowercase();
    let primary = want.split('-').next().unwrap_or("").to_string();
    let lang = langs
        .iter()
        .find(|l| l.to_lowercase() == want)
        .or_else(|| langs.iter().find(|l| l.split('-').next().unwrap_or("").to_lowercase() == primary))
        .cloned()
        .unwrap_or_else(|| "en".into());
    let data = home.to_string_lossy().into_owned();
    let h = crate::model::paths::home_dir().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    let shown = if !h.is_empty() && data.starts_with(&h) { format!("~{}", &data[h.len()..]) } else { data };
    let mut v = json!({"lang": lang, "langs": langs, "home": shown});
    if let Some(g) = behind {
        v["behind"] = json!(true);
        v["me"] = json!(g.person);
        if !g.people.is_empty() {
            v["people"] = json!(g.people);
        }
    } else {
        v["key"] = json!(key);
        v["me"] = json!(ro(home).ok().and_then(|db| crate::store::owner::me(&db.conn)).unwrap_or_default());
    }
    v
}

/// Decodes `%XX` escapes of a URL part (invalid escapes are kept as is; the result is read as UTF-8 with replacement).
fn unquote(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 3 <= b.len() {
            let hex = std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok());
            if let Some(v) = hex {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Returns a JSON response with devboard's headers: compact JSON, `application/json; charset=utf-8`, `Cache-Control: no-store` and `X-Content-Type-Options: nosniff`.
fn json_resp(code: u16, v: &Value) -> Response {
    Response::builder()
        .status(code)
        .header("Content-Type", "application/json; charset=utf-8")
        .header("Cache-Control", "no-store")
        .header("X-Content-Type-Options", "nosniff")
        .body(Body::from(json_text(v)))
        .expect("response")
}

/// Answers one MCP JSON-RPC message posted to `/mcp` (Streamable HTTP without sessions): 200 with the JSON answer, 202 for a notification. Refuses with 403 a request whose `Origin` is not a page of this same server and with 415 a body that is not `application/json`, 400 when the body is not JSON. With a guest (`serve --behind`), the tools run as that guest: its user signs the writes, only its boards are reachable, and its role decides which tools work (see `mcp::Remote`).
async fn mcp(req: Request, who: Option<Arc<Guest>>) -> Response {
    let h = req.headers();
    let port = h.get("host").and_then(|v| v.to_str().ok()).and_then(|v| v.rsplit_once(':')).map_or("", |(_, p)| p);
    let own = |o: &str| ["127.0.0.1", "localhost"].iter().any(|a| o == format!("http://{a}:{port}"));
    if h.get("origin").is_some_and(|v| !v.to_str().is_ok_and(own)) {
        return err(403, "origin not allowed");
    }
    if !h.get("content-type").and_then(|v| v.to_str().ok()).is_some_and(|c| c.starts_with("application/json")) {
        return err(415, "send Content-Type: application/json");
    }
    let Ok(bytes) = axum::body::to_bytes(req.into_body(), MAX_BODY).await else { return err(413, "body too large") };
    let Ok(msg) = serde_json::from_slice::<Value>(&bytes) else { return err(400, "body is not JSON") };
    let mut session = crate::mcp::Session::default();
    session.web = true;
    session.remote = who.map(|g| crate::mcp::Remote { by: g.user.clone(), person: g.person.clone(), boards: g.boards.clone(), edit: g.role == Role::Editor, talk: g.role != Role::Viewer });
    match tokio::task::spawn_blocking(move || crate::mcp::handle(&msg, &mut session)).await {
        Ok(Some(v)) => json_resp(200, &v),
        Ok(None) => Response::builder().status(202).body(axum::body::Body::empty()).unwrap_or_default(),
        Err(_) => err(500, "the request crashed"),
    }
}

/// Returns `{"error": msg}` with the given status, plus `code` and `what` when the message is one the page has words for (see `codes::add`).
fn err(code: u16, msg: &str) -> Response {
    json_resp(code, &codes::add(json!({"error": msg}), msg))
}

/// Returns whether error `e` says that another program kept the board busy for too long: nothing was written, and the same request may work in a moment.
fn is_busy(e: &BoardError) -> bool {
    codes::of(&e.message()) == Some("busy")
}

/// Maps an error to its HTTP answer: a stale etag is 409 with the current card, read-only boards 405 (writes only), a board another program keeps busy 503 (see `is_busy`), missing things 404, other devboard errors 400, and anything else (I/O, malformed data) 500 `<Type>: <message>`.
fn error_resp(e: BoardError, post: bool) -> Response {
    match e {
        e if is_busy(&e) => err(503, &e.message()),
        BoardError::Conflict(m, card) => json_resp(409, &codes::add(json!({"error": m, "card": card}), &m)),
        BoardError::ReadOnly(m) if post => err(405, &m),
        BoardError::NotFound(m) => err(404, &m),
        BoardError::Io(_) => err(500, &e.row_message()),
        other => err(400, &other.message()),
    }
}

/// Runs blocking database work on the blocking pool and turns its result into a response; an `error` it answers itself gets its code too (see `codes::add`).
async fn blocking(f: impl FnOnce() -> Result<(u16, Value)> + Send + 'static, post: bool) -> Response {
    match tokio::task::spawn_blocking(f).await {
        Ok(Ok((code, v))) => match v["error"].as_str().map(str::to_string) {
            Some(m) if code >= 400 => json_resp(code, &codes::add(v, &m)),
            _ => json_resp(code, &v),
        },
        Ok(Err(e)) => error_resp(e, post),
        Err(e) => err(500, &format!("RuntimeError: {e}")),
    }
}

/// Opens the data root read-only (an empty in-memory database when it has none yet).
fn ro(home: &std::path::Path) -> Result<Db> {
    match Db::open_ro(home)? {
        Some(d) => Ok(d),
        None => Db::empty(home),
    }
}

/// Opens the data root like `ro`; with a guest, For you is limited to the boards it may open and the answer is the one that person may see (see `owner::admit`).
fn ro_as(home: &std::path::Path, who: &Option<Arc<Guest>>) -> Result<Db> {
    let mut db = ro(home)?;
    admit(&mut db, who.as_ref().map(|g| g.caller()).as_ref())?;
    Ok(db)
}

/// Returns the value of a query parameter (percent-decoded).
fn query(q: &str, key: &str) -> Option<String> {
    q.split('&').find_map(|kv| {
        let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
        (unquote(k) == key).then(|| unquote(&v.replace('+', " ")))
    })
}

/// Returns an integer query parameter clamped at 0, or `default` when missing or not an integer.
fn int_query(q: &str, key: &str, default: i64) -> i64 {
    match query(q, key) {
        Some(v) => v.trim().parse::<i64>().map(|n| n.max(0)).unwrap_or(default),
        None => default,
    }
}

/// Serves the page and the JSON API on 127.0.0.1:`port` (0 picks a free port), first dropping from its environment the agent session it may have been started from (`DEVBOARD_SESSION`, `CLAUDE_CODE_HOST_SESSION_ID`, `CLAUDE_CODE_REMOTE_SESSION_ID`), so no write it serves names that session; printing `board: serving http://127.0.0.1:<port>/ (Ctrl+C stops)` and, with `open`, opening the browser; keeps the git backup current (`backup::watch`) and blocks until stopped. With `behind` (the token AnyBoard Cloud sends), every request goes through `guest`: it sees only its boards, its role limits its writes, its user signs them, `/mcp` serves its agents with the same limits, and the agent terminal is refused.
pub fn serve(home: PathBuf, port: u16, open: Option<&str>, behind: Option<String>) -> Result<()> {
    for k in ["DEVBOARD_SESSION", "CLAUDE_CODE_HOST_SESSION_ID", "CLAUDE_CODE_REMOTE_SESSION_ID"] {
        std::env::remove_var(k);
    }
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
    rt.block_on(async move {
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
        let port = listener.local_addr()?.port();
        let url = format!("http://127.0.0.1:{port}/");
        crate::cli::fmt::out(&format!("board: serving {url} (Ctrl+C stops)\n"));
        if let Some(hash) = open {
            open_browser(&format!("{url}{hash}"));
        }
        crate::backup::watch(home.clone());
        if behind.is_none() {
            mark_person(&home)?;
            crate::sync::pump(home.clone());
        }
        answer(listener, Arc::new(App::new(home, port, behind)?)).await?;
        Ok(())
    })
}

impl Connected<IncomingStream<'_, tokio::net::TcpListener>> for peer::Peer {
    /// Returns who opened the connection `stream`, asked once, when it is accepted (see `Peer::of`).
    fn connect_info(stream: IncomingStream<'_, tokio::net::TcpListener>) -> Self {
        stream.io().local_addr().map_or(peer::Peer::Gone, |here| peer::Peer::of(*stream.remote_addr(), here))
    }
}

/// Answers the requests that reach `listener` with the state `app` until the process ends, each with who opened its connection (see `peer::Peer`), which is not looked for behind AnyBoard Cloud.
async fn answer(listener: tokio::net::TcpListener, app: Arc<App>) -> std::io::Result<()> {
    let behind = app.behind.is_some();
    let routes = Router::new().fallback(handle).with_state(app);
    if behind {
        return axum::serve(listener, routes).await;
    }
    axum::serve(listener, routes.into_make_service_with_connect_info::<peer::Peer>()).await
}

/// Returns whether the data folder `home` was used by the person of this computer: it has their mark (see `mark_person`), their name, or a board that synced with a Cloud.
fn is_marked(home: &std::path::Path) -> bool {
    crate::store::db::Db::open_ro(home).ok().flatten().is_some_and(|db| db.conn.query_row("SELECT 1 FROM meta WHERE key IN ('person', 'me', 'cloud.trusted') OR key LIKE 'sync.%.url'", [], |_| Ok(())).is_ok())
}

/// Returns whether data folder `home` holds the boards of the person of this computer: it is the `.devboard` of their home folder, however either path is written, or it is marked as theirs (see `mark_person`).
pub fn is_of_person(home: &std::path::Path) -> bool {
    let real = |p: &std::path::Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    crate::model::paths::home_dir().is_some_and(|h| real(&h.join(".devboard")) == real(home)) || is_marked(home)
}

/// Marks the data folder `home` as the one of the person of this computer, so it is never served as the data of AnyBoard Cloud (see `is_of_person`).
fn mark_person(home: &std::path::Path) -> Result<()> {
    if is_marked(home) {
        return Ok(());
    }
    let mut db = crate::store::db::Db::open_rw(home)?;
    db.write(|ctx| ctx.tx.execute("INSERT OR REPLACE INTO meta (key, value) VALUES ('person', '1')", []).map(|_| ()).map_err(crate::store::db::sql_err))
}

/// Marks the data folder `home`, just used by a command of the terminal, as `mark_person` does; leaves alone one without boards yet and one AnyBoard Cloud writes in, which records who sent each event. A folder that cannot be written stays as it is.
pub fn mark_used(home: &std::path::Path) {
    let theirs = |db: &Db| db.conn.query_row("SELECT 1 FROM sqlite_schema WHERE name = 'senders'", [], |_| Ok(())).is_err();
    if !is_marked(home) && Db::open_ro(home).ok().flatten().is_some_and(|db| theirs(&db)) {
        let _ = mark_person(home);
    }
}

/// Serves the page and the JSON API for the data root `home` on a free port of 127.0.0.1 from a thread of its own, for an app that embeds the board, keeping the git backup current (`backup::watch`): returns the port once it listens and the key its window sends in `X-Board-Window` (see `App::by_window`), which the app hands to that window alone, and the server runs until the process ends. Fails when no runtime can start or no port can be bound.
pub fn spawn(home: PathBuf) -> Result<(u16, String)> {
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
    let listener = rt.block_on(tokio::net::TcpListener::bind(("127.0.0.1", 0)))?;
    let port = listener.local_addr()?.port();
    mark_person(&home)?;
    let state = Arc::new(App::new(home.clone(), port, None)?);
    let window = state.window.clone();
    crate::backup::watch(home.clone());
    crate::sync::pump(home);
    std::thread::spawn(move || rt.block_on(answer(listener, state)));
    Ok((port, window))
}

/// Returns whether the page of data folder `home` is served on 127.0.0.1:`port`: asks it for `/api/config`, waiting at most half a second to connect and for each read, and compares the data folder it answers. Another program on the port, a page of another folder or one behind AnyBoard Cloud is not it.
pub fn answers(home: &std::path::Path, port: u16) -> bool {
    use std::io::{Read, Write};
    let wait = std::time::Duration::from_millis(500);
    let ask = || -> std::io::Result<String> {
        let mut s = std::net::TcpStream::connect_timeout(&std::net::SocketAddr::from(([127, 0, 0, 1], port)), wait)?;
        s.set_read_timeout(Some(wait))?;
        write!(s, "GET /api/config HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n")?;
        let mut text = String::new();
        s.take(65_536).read_to_string(&mut text)?;
        Ok(text)
    };
    let Ok(text) = ask() else { return false };
    let body = text.split_once("\r\n\r\n").map(|p| p.1).unwrap_or_default();
    serde_json::from_str::<Value>(body).is_ok_and(|v| v["home"].is_string() && v["home"] == config(home, "", None)["home"])
}

/// Opens a URL in the browser without waiting: the command of `BROWSER` (split on whitespace, the URL added last) when set, else the default browser: xdg-open, open, or on Windows `rundll32 url.dll,FileProtocolHandler`, which hands the URL to the shell without a command interpreter, so characters such as `&`, `|` or `^` in it stay part of the address.
pub fn open_browser(url: &str) {
    let browser = std::env::var("BROWSER").unwrap_or_default();
    let mut words = browser.split_whitespace();
    let mut c = if let Some(first) = words.next() {
        let mut c = std::process::Command::new(first);
        c.args(words).arg(url);
        c
    } else if cfg!(windows) {
        let mut c = std::process::Command::new("rundll32");
        c.args(["url.dll,FileProtocolHandler", url]);
        c
    } else if cfg!(target_os = "macos") {
        let mut c = std::process::Command::new("open");
        c.arg(url);
        c
    } else {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(url);
        c
    };
    let _ = c.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn();
}

/// Returns whether the desktop app may hand `url`, asked for in a new window, to the system: any `http` or `https` address, and a `claude` link only when it is exactly the way back to an agent session, `claude://code/continue?session=local_<id>`, `claude://code/session_<id>` or `claude://code/cse_<id>`, with an id of ASCII letters, digits, `_` and `-`. The session comes from a field stored on the board, so anything else in a `claude` link (another path or parameter, a user, a port, a fragment) is refused, as is every other scheme.
pub fn may_open(url: &str) -> bool {
    if url.split_once(':').is_some_and(|(s, _)| s.eq_ignore_ascii_case("http") || s.eq_ignore_ascii_case("https")) {
        return true;
    }
    let id = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    ["claude://code/continue?session=local_", "claude://code/session_", "claude://code/cse_"]
        .into_iter()
        .any(|p| url.strip_prefix(p).is_some_and(id))
}

/// Answers one request: 403 when another account of this computer opened its connection (see `peer::Peer::refused`; never asked behind AnyBoard Cloud); the Host must be `127.0.0.1:<port>` or `localhost:<port>` (403 otherwise); behind AnyBoard Cloud the request must also name its guest (see `guest`); GET serves static files, translations and reads; POST (which needs `X-Board: 1` and, on this computer, the key of `App::refused`; `/mcp` needs neither) serves writes; other methods are 501.
async fn handle(State(app): State<Arc<App>>, req: Request) -> Response {
    if req.extensions().get::<ConnectInfo<peer::Peer>>().is_some_and(|c| c.0.refused()) {
        return err(403, "AnyBoard is open for another account of this computer: only programs of the account that opened it may use it");
    }
    let host = req.headers().get("host").and_then(|h| h.to_str().ok()).unwrap_or("").to_string();
    if host != format!("127.0.0.1:{}", app.port) && host != format!("localhost:{}", app.port) {
        return err(403, "bad Host header");
    }
    let who = match &app.behind {
        Some(token) => match guest(token, req.headers()) {
            Ok(g) => Some(Arc::new(g)),
            Err(r) => return r,
        },
        None => None,
    };
    let path = req.uri().path().to_string();
    let q = req.uri().query().unwrap_or("").to_string();
    let parts: Vec<String> = path.split('/').filter(|p| !p.is_empty()).map(unquote).collect();
    match *req.method() {
        Method::GET => get(app, &path, parts, &q, req.headers().clone(), who).await,
        Method::POST => post(app, parts, req, who).await,
        _ => Response::builder().status(501).body(Body::from("Unsupported method")).expect("response"),
    }
}

/// Serves GET routes (see the HTTP API section of the compatibility contract), and `/setup`, the Claude Code instructions of `setup_text` for the origin of the request's Host, in Markdown. With a guest, a board it may not open answers 404, a board other than For you answers `readonly: true` to a viewer (the page then offers no writes; a commenter keeps the page as an editor sees it and gets 403 on the writes it may not make), the board list, Today (`/api/today`, see `today::gather`, with what waits for the person under `mine`, see `mine::gather`), what waits for too long (`/api/cleanup`, see `mine::cleanup`), the search and the live events leave those boards out, and For you (`user`) shows only cards of the boards it may open (a card of another board answers 404); `/api/board-templates` (the board templates of this machine, or of the space behind AnyBoard Cloud, see `board_templates::list`) lists to a guest only the templates saved from a board it may open.
async fn get(app: Arc<App>, path: &str, parts: Vec<String>, q: &str, headers: HeaderMap, who: Option<Arc<Guest>>) -> Response {
    let hidden = |bid: &str| who.as_ref().is_some_and(|g| !g.sees(bid));
    let board_of = match parts.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["api", "b" | "sync", bid, ..] => Some(bid.to_string()),
        ["api", "rev"] => Some(query(q, "board").unwrap_or_default()),
        _ => None,
    };
    if board_of.is_some_and(|b| hidden(&b)) {
        return err(404, "not found");
    }
    if let Some(name) = path.strip_prefix("/backgrounds/").filter(|n| n.ends_with(".jpg") && !n.contains('/')) {
        let (home, name) = (app.home.clone(), name.to_string());
        return match tokio::task::spawn_blocking(move || builtin_background(&home, &name)).await {
            Ok(Some(bytes)) => Response::builder().status(200).header("Content-Type", "image/jpeg").header("X-Content-Type-Options", "nosniff").header("Cache-Control", "max-age=86400").body(Body::from(bytes)).expect("response"),
            _ => err(404, "not found"),
        };
    }
    if let Some((name, ctype)) = static_file(path) {
        if let Some(f) = Web::get(&name) {
            let mut r = Response::builder().status(200).header("Content-Type", ctype).header("X-Content-Type-Options", "nosniff").header("Cache-Control", "no-store");
            if name == "index.html" {
                r = r.header("Content-Security-Policy", policy(&String::from_utf8_lossy(&f.data)));
            }
            return r.body(Body::from(f.data.into_owned())).expect("response");
        }
    }
    if let Some(lang) = path.strip_prefix("/i18n/").and_then(|p| p.strip_suffix(".json")) {
        let ok = lang.len() <= 8 && is_lang(lang);
        return match Web::get(&format!("i18n/{lang}.json")).filter(|_| ok) {
            Some(f) => Response::builder().status(200).header("Content-Type", "application/json; charset=utf-8").header("X-Content-Type-Options", "nosniff").body(Body::from(f.data.into_owned())).expect("response"),
            None => err(404, "not found"),
        };
    }
    if path == "/setup" {
        let host = headers.get("host").and_then(|h| h.to_str().ok()).unwrap_or_default();
        return Response::builder().status(200).header("Content-Type", "text/markdown; charset=utf-8").header("Cache-Control", "no-store").body(Body::from(setup_text(&format!("http://{host}")))).expect("response");
    }
    let home = app.home.clone();
    let p: Vec<&str> = parts.iter().map(String::as_str).collect();
    match p.as_slice() {
        ["api", "config"] => {
            let key = app.key.clone();
            blocking(move || Ok((200, config(&home, &key, who.as_deref()))), false).await
        },
        ["api", "cloud"] if who.is_none() => blocking(move || cloud::status(&home), false).await,
        ["api", "sync"] => blocking(move || Ok((200, crate::sync::list(&ro_as(&home, &who)?)?)), false).await,
        ["api", "sync", bid] => {
            let (bid, since) = (bid.to_string(), query(q, "since").and_then(|s| s.trim().parse::<i64>().ok()).unwrap_or(0));
            blocking(move || Ok((200, crate::sync::changes(&ro_as(&home, &who)?, &bid, since, &mut { crate::sync::ROOM })?)), false).await
        }
        ["api", "events"] => events(home, query(q, "since").and_then(|s| s.trim().parse::<i64>().ok()), who),
        ["api", "search"] => {
            let (text, deep) = (query(q, "q").unwrap_or_default(), query(q, "deep").is_some_and(|d| d == "1"));
            blocking(move || {
                let parsed = crate::query::parse(&text)?;
                let sees = |b: &str| who.as_ref().is_none_or(|g| g.sees(b));
                if deep {
                    let found = crate::query::search_deep(&ro_as(&home, &who)?, &parsed)?;
                    return Ok((200, Value::Array(found.into_iter().filter(|(b, ..)| sees(b)).map(|(b, c, f)| json!({"board": b, "card": c, "found": f})).collect())));
                }
                let found = crate::query::search(&ro_as(&home, &who)?, &parsed)?;
                Ok((200, Value::Array(found.into_iter().filter(|(b, _)| sees(b)).map(|(b, c)| json!({"board": b, "card": c})).collect())))
            }, false)
            .await
        }
        ["api", "boards"] => blocking(move || {
            let rows = crate::store::admin::page_overview(Some(&ro_as(&home, &who)?))?;
            let seen: Vec<_> = rows.into_iter().filter(|r| who.as_ref().is_none_or(|g| r.get("id").and_then(Value::as_str).is_some_and(|id| g.sees(id)))).collect();
            Ok((200, json!(seen)))
        }, false)
        .await,
        ["api", "today"] => blocking(move || {
            let db = ro_as(&home, &who)?;
            let mut day = crate::special::today::gather(&db, None)?;
            day["mine"] = mine::gather(&db, who.as_ref().map(|g| g.user.as_str()))?;
            Ok((200, day))
        }, false)
        .await,
        ["api", "cleanup"] => blocking(move || Ok((200, mine::cleanup(&ro_as(&home, &who)?, who.as_ref().map(|g| g.user.as_str()), who.is_none())?)), false).await,
        ["api", "board-templates"] => blocking(move || {
            let all = crate::cli::board_templates::list(&ro(&home)?)?;
            let seen: Vec<_> = all.into_iter().filter(|t| who.as_ref().is_none_or(|g| t.get("board").and_then(Value::as_str).is_some_and(|b| g.sees(b)))).collect();
            Ok((200, json!(seen)))
        }, false)
        .await,
        ["api", "templates"] => blocking(move || {
            let sees = |b: &str| who.as_ref().is_none_or(|g| g.sees(b));
            Ok((200, json!(crate::cli::column_templates::list(&ro(&home)?, &sees)?)))
        }, false)
        .await,
        ["api", "rev"] => {
            let bid = query(q, "board").unwrap_or_default();
            blocking(move || {
                let db = ro_as(&home, &who)?;
                Ok((200, json!({"rev": crate::special::open(&db, &bid)?.rev(&db)?})))
            }, false)
            .await
        }
        ["api", "b", bid, "background"] => {
            let bid = bid.to_string();
            match tokio::task::spawn_blocking(move || background_file(&home, &bid)).await {
                Ok(Some((bytes, ext))) => Response::builder().status(200).header("Content-Type", format!("image/{}", ext.replace("jpg", "jpeg"))).header("X-Content-Type-Options", "nosniff").header("Cache-Control", "no-store").body(Body::from(bytes)).expect("response"),
                _ => err(404, "not found"),
            }
        }
        ["api", "b", bid, rest @ ..] => {
            let bid = bid.to_string();
            let rest: Vec<String> = rest.iter().map(|s| s.to_string()).collect();
            if rest.len() == 4 && rest[0] == "cards" && rest[2] == "files" {
                return download(home, bid, rest[1].clone(), rest[3].clone(), headers, who).await;
            }
            let (limit, since) = (int_query(q, "limit", 200), int_query(q, "since", 0));
            let events = int_query(q, "events", 0);
            let reader = bid != crate::store::board::USER_BOARD && who.as_ref().is_some_and(|g| g.role == Role::Viewer);
            blocking(move || {
                let db = ro_as(&home, &who)?;
                let b = crate::special::open(&db, &bid)?;
                let r: Vec<&str> = rest.iter().map(String::as_str).collect();
                let arr = |v: Vec<Map<String, Value>>| Value::Array(v.into_iter().map(Value::Object).collect());
                Ok((200, match r.as_slice() {
                    [] => json!({"board": b.meta(&db), "kind": b.kind(), "readonly": b.readonly() || reader, "rev": b.rev(&db)?, "next_id": b.next_id(&db)?, "cards": arr(b.cards(&db)?)}),
                    ["history"] => arr(b.history(&db, limit)?),
                    ["changes"] => feed::since(&db, &bid, since)?,
                    ["pending"] => arr(b.pending(&db)?),
                    ["timeline"] => arr(b.timeline(&db)?),
                    ["archived"] => b.archived(&db)?,
                    ["inbox"] => arr(b.inbox(&db, "agent")?),
                    ["requests"] => arr(b.inbox(&db, "user")?),
                    ["claims"] => arr(b.claims(&db)?),
                    ["cards", cid, "decision", n] => {
                        let (tb, tc, _) = b.target(&db, cid)?;
                        mine::decision(&db, &tb, &tc, n.parse().unwrap_or(0), who.as_ref().map(|g| g.user.as_str()))?
                    }
                    ["cards", cid] => {
                        let mut v = b.detail(&db, cid, events)?;
                        if v.contains_key("candidate") && who.as_ref().is_none_or(|g| !g.agent) {
                            let (tb, tc) = crate::cli::apply::locate(&db, &b, cid)?;
                            v.extend(tb.approval_request(&db.conn, &tc)?.map(|r| ("approval_request".to_string(), r)));
                        }
                        Value::Object(v)
                    }
                    _ => return Err(BoardError::NotFound("not found".into())),
                }))
            }, false)
            .await
        }
        _ => err(404, "not found"),
    }
}

/// Streams changes as Server-Sent Events (`text/event-stream`), checking every 500 ms for events after `since` (None = from now) and every 5 s for edited card texts (see `live::Watch::poll`), with a `: ping` comment every 15 s; a failed check ends the stream. With a guest, events and card texts of boards it may not open are left out.
fn events(home: PathBuf, since: Option<i64>, who: Option<Arc<Guest>>) -> Response {
    use futures_util::stream;
    let state = (home, since, None::<live::Watch>, 0u32);
    let s = stream::unfold(Some(state), move |state| {
        let who = who.clone();
        async move {
            let (home, since, watch, tick) = state?;
            if tick > 0 {
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            }
            let dir = home.clone();
            let polled = tokio::task::spawn_blocking(move || -> Result<(live::Watch, String)> {
                let db = ro_as(&dir, &who)?;
                let mut w = match watch {
                    Some(w) => w,
                    None => live::Watch::new(&db, since)?,
                };
                let mut c = w.poll(&db)?;
                if let Some(g) = &who {
                    c.events.retain(|e| e["board"].as_str().is_some_and(|b| g.sees(b)));
                    c.md.retain(|(b, _)| g.sees(b));
                }
                Ok((w, live::sse_text(&c)))
            })
            .await;
            let Ok(Ok((w, mut text))) = polled else { return None };
            if tick % 30 == 29 {
                text.push_str(": ping\n\n");
            }
            Some((Ok::<_, std::io::Error>(axum::body::Bytes::from(text)), Some((home, since, Some(w), tick + 1))))
        }
    });
    Response::builder()
        .status(200)
        .header("Content-Type", "text/event-stream")
        .header("Cache-Control", "no-cache")
        .body(Body::from_stream(s))
        .expect("response")
}

/// Returns whether a language code looks like `xx`, `xxx` or `xx-YYYY` (letters, then an optional 2–4 letters/digits region).
fn is_lang(l: &str) -> bool {
    let (main, region) = l.split_once('-').map(|(a, b)| (a, Some(b))).unwrap_or((l, None));
    (2..=3).contains(&main.len())
        && main.chars().all(|c| c.is_ascii_alphabetic())
        && region.is_none_or(|r| (2..=4).contains(&r.len()) && r.chars().all(|c| c.is_ascii_alphanumeric()))
}

/// Returns whether `path`, with links and `..` resolved, is a file the data root keeps for a card: `<home>/<board>/files/<card>/<name>`.
fn stored(home: &std::path::Path, path: &std::path::Path) -> bool {
    let (Ok(home), Ok(path)) = (home.canonicalize(), path.canonicalize()) else { return false };
    path.strip_prefix(home).is_ok_and(|rest| rest.iter().count() == 4 && rest.iter().nth(1).is_some_and(|d| d == "files"))
}

/// Returns the origin of `url` when it is https: `https://<host>[:<port>]` in lowercase; None for another scheme, without a host, or with a user name before the host.
fn origin(url: &str) -> Option<String> {
    let host = url.strip_prefix("https://")?.split(['/', '?', '#', '\\']).next().filter(|h| !h.is_empty() && !h.contains('@'))?;
    Some(format!("https://{}", host.strip_suffix(":443").unwrap_or(host).to_lowercase()))
}

/// Returns the page shown instead of opening `url`, the address of an attachment outside the platforms this machine knows: what it is and the whole address, which opens only when the person clicks it, in Portuguese or English as `login::portuguese` says for the browser's Accept-Language `accept`.
fn away_page(url: &str, accept: &str) -> Response {
    let lang = if crate::login::portuguese(accept) { "pt-BR" } else { "en" };
    let words: Value = Web::get(&format!("i18n/{lang}.json")).and_then(|f| serde_json::from_slice(&f.data).ok()).unwrap_or_default();
    let (title, text) = (words["away.title"].as_str().unwrap_or_default(), words["away.text"].as_str().unwrap_or_default());
    let url = crate::login::esc(url);
    let html = format!("<!doctype html><html lang=\"{lang}\"><meta charset=utf-8><meta name=color-scheme content=\"light dark\"><title>AnyBoard</title><h1>{title}</h1><p>{text}</p><p><a rel=\"noopener noreferrer\" href=\"{url}\">{url}</a></p></html>");
    Response::builder()
        .status(200)
        .header("Content-Type", "text/html; charset=utf-8")
        .header("Content-Security-Policy", "default-src 'none'; base-uri 'none'; form-action 'none'; frame-ancestors 'self'")
        .header("X-Content-Type-Options", "nosniff")
        .header("Cache-Control", "no-store")
        .body(Body::from(html))
        .expect("response")
}

/// Redirects to the address of an attachment that lives on a platform and is not on this machine, when it is https on a platform connected to the account of this machine (see `cloud::origins`), and shows the address in a page of its own otherwise (see `away_page`), always behind AnyBoard Cloud; serves any other attachment's bytes inline with a single byte range when asked (`bytes=a-b`, `a-`, `-z`; an empty or inverted range is 416 with `Content-Range: bytes */<size>`), text formats as UTF-8 plain text, other types by extension, every type sandboxed by CSP but PDF, which the viewer of the browser opens with nothing else to load (see `PDF_POLICY`). With a guest of AnyBoard Cloud (`who`), only a file stored in the data root is served (see `stored`): a linked file answers 404, and so does a For you card of a board the guest may not open.
async fn download(home: PathBuf, bid: String, cid: String, name: String, headers: HeaderMap, who: Option<Arc<Guest>>) -> Response {
    let root = home.clone();
    let behind = who.is_some();
    let found = tokio::task::spawn_blocking(move || -> Result<(PathBuf, Option<(String, bool)>)> {
        let db = ro_as(&home, &who)?;
        let path = crate::special::open(&db, &bid)?.file_path(&db, &cid, &name)?;
        if who.is_none() && !path.exists() {
            let _ = crate::sync::fetch(&home, &bid, &cid, &name);
        }
        let lives = if path.exists() { None } else { crate::special::open(&db, &bid)?.files(&db, &cid)?.iter().find(|f| f.get("name").and_then(Value::as_str) == Some(name.as_str()) && f.get("mode").is_some_and(|m| m == "remote")).and_then(|f| f.get("url")?.as_str().filter(|u| crate::sync::opens(u)).map(str::to_string)) };
        let known = |u: &str| who.is_none() && origin(u).is_some_and(|o| cloud::origins(&home).contains(&o));
        Ok((path, lives.map(|u| (u.clone(), known(&u)))))
    })
    .await;
    let (path, away) = match found {
        Ok(Ok(p)) => p,
        Ok(Err(e)) => return error_resp(e, false),
        Err(e) => return err(500, &e.to_string()),
    };
    if let Some((at, known)) = away {
        if !known {
            return away_page(&at, headers.get("accept-language").and_then(|l| l.to_str().ok()).unwrap_or_default());
        }
        return Response::builder().status(302).header("Location", at).header("Cache-Control", "no-store").body(Body::empty()).expect("response");
    }
    if behind && !stored(&root, &path) {
        return err(404, "not found");
    }
    let Ok(meta) = tokio::fs::metadata(&path).await.map_err(|_| ()).and_then(|m| if m.is_file() { Ok(m) } else { Err(()) }) else {
        return err(404, &format!("attachment file is missing: {}", path.display()));
    };
    let size = meta.len();
    let (mut start, mut end, mut code) = (0u64, size.saturating_sub(1), 200u16);
    let range = headers.get("range").and_then(|r| r.to_str().ok()).unwrap_or("");
    if let Some(spec) = range.strip_prefix("bytes=") {
        if let Some((a, z)) = spec.split_once('-') {
            let digits = |s: &str| s.bytes().all(|c| c.is_ascii_digit());
            if size > 0 && digits(a) && digits(z) {
                start = if a.is_empty() { size.saturating_sub(z.parse().unwrap_or(0)) } else { a.parse().unwrap_or(0) };
                end = if !a.is_empty() && !z.is_empty() { z.parse::<u64>().unwrap_or(0).min(size - 1) } else { size - 1 };
                if a.is_empty() && z.is_empty() {
                    start = size;
                }
                if start > end {
                    return Response::builder().status(416).header("Content-Range", format!("bytes */{size}")).body(Body::empty()).expect("response");
                }
                code = 206;
            }
        }
    }
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let ctype = if TEXT_EXT.contains(&ext.as_str()) {
        "text/plain; charset=utf-8".to_string()
    } else {
        mime_guess::from_path(&path).first_raw().unwrap_or("application/octet-stream").to_string()
    };
    let len = if size == 0 { 0 } else { end - start + 1 };
    let mut b = Response::builder()
        .status(code)
        .header("Content-Type", &ctype)
        .header("Content-Length", len.to_string())
        .header("Accept-Ranges", "bytes")
        .header("X-Content-Type-Options", "nosniff")
        .header("Cache-Control", "no-store");
    if code == 206 {
        b = b.header("Content-Range", format!("bytes {start}-{end}/{size}"));
    }
    b = b.header("Content-Security-Policy", if ctype == "application/pdf" { PDF_POLICY } else { "sandbox" });
    use tokio::io::{AsyncReadExt, AsyncSeekExt};
    let Ok(mut f) = tokio::fs::File::open(&path).await else { return err(404, &format!("attachment file is missing: {}", path.display())) };
    if f.seek(std::io::SeekFrom::Start(start)).await.is_err() {
        return err(500, "IoError: seek failed");
    }
    let stream = tokio_util::io::ReaderStream::new(f.take(len));
    b.body(Body::from_stream(stream)).expect("response")
}

/// Serves POST routes: MCP at `/mcp`, the Cloud sign-in of this machine (`/api/cloud/...`, see `cloud::post`; 404 behind AnyBoard Cloud), board creation (`/api/boards` with {id, title, template?}: 201 {id}; with `template`, from that board template of this machine (of the space behind AnyBoard Cloud), see `board_templates::create`), a terminal with the agent on a card (`/api/b/<board>/cards/<card>/agent`: 202 {dir, prompt}, see `agent::launch`), the home group (`/api/boards/<id>/group` with {group}: 200 with the metadata), the sync of several boards in one request (`/api/sync`, see `sync_batch`), the archive switch and every card write, signed `human`; rollout and user boards answer 405. With a guest (`serve --behind`), writes are signed with its user; `/mcp` runs as the guest (see `mcp`) and the agent route answers 403; a board it may not open answers 404; a viewer gets 403 on every write, a commenter on everything but card messages, replies and reactions (also inside `/api/ops`), a guest creates a board from a template only when it may open the board the template was saved from (404 otherwise); an editor saves a board as a template (`save_board_template`, in the data folder of the space, where every member creates boards from it) like any editor, and gets 403 on `move_board` (a card never leaves its board for a guest), and anyone on For you (`user`), whose cards are written on their own board.
async fn post(app: Arc<App>, parts: Vec<String>, req: Request, who: Option<Arc<Guest>>) -> Response {
    let by = who.as_ref().map_or_else(|| "human".to_string(), |g| g.user.clone());
    if let Some(g) = &who {
        let p: Vec<&str> = parts.iter().map(String::as_str).collect();
        if p == ["mcp"] {
            return mcp(req, Some(g.clone())).await;
        }
        if matches!(p.as_slice(), ["api", "b", _, "cards", _, "agent"]) {
            return err(403, "not available behind AnyBoard Cloud");
        }
        if let ["api", "b" | "boards" | "sync", bid, ..] = p.as_slice() {
            if !g.sees(bid) {
                return err(404, "not found");
            }
        }
        let comment = matches!(p.as_slice(), ["api", "b", _, "cards", _, "message" | "reply"] | ["api", "ops"]);
        let for_you = matches!(p.as_slice(), ["api", "b" | "boards" | "sync", crate::store::board::USER_BOARD, ..]);
        if p != ["api", "sync"] && (g.role == Role::Viewer || (g.role == Role::Commenter && !comment) || for_you) {
            return err(403, "your role cannot do this on this board");
        }
    }
    if parts == ["mcp"] {
        return mcp(req, None).await;
    }
    if let Some(no) = app.refused(req.headers()) {
        return no;
    }
    let n: i64 = match req.headers().get("content-length").map(|v| v.to_str().unwrap_or("x").trim().parse::<i64>()) {
        None => 0,
        Some(Ok(n)) if n >= 0 => n,
        _ => return err(400, "bad Content-Length"),
    };
    let (home, window) = (app.home.clone(), app.by_window(req.headers()));
    let p: Vec<String> = parts;
    if p.len() == 6 && p[0] == "api" && p[1] == "b" && p[3] == "cards" && p[5] == "agent" {
        let (bid, cid) = (p[2].clone(), p[4].clone());
        return blocking(move || crate::agent::launch(&home, &bid, &cid), true).await;
    }
    if p.len() == 4 && p[0] == "api" && p[1] == "b" && p[3] == "background" {
        if n as usize > MAX_BACKGROUND {
            return err(413, "background image too large (10 MB at most)");
        }
        let name = unquote(req.headers().get("x-filename").and_then(|v| v.to_str().ok()).unwrap_or(""));
        let Ok(bytes) = axum::body::to_bytes(req.into_body(), MAX_BACKGROUND).await else { return err(413, "background image too large (10 MB at most)") };
        let bid = p[2].clone();
        return blocking(move || save_background(&home, &bid, &name, &bytes, &by), true).await;
    }
    if p.len() > 1 && p[0] == "api" && p[1] == "sync" && who.is_none() && !cfg!(debug_assertions) {
        return err(403, "boards sync through AnyBoard Cloud: run devboard sync");
    }
    if p == ["api", "sync"] {
        let Ok(bytes) = axum::body::to_bytes(req.into_body(), MAX_SYNC).await else { return err(413, "body too large") };
        let Ok(body) = serde_json::from_slice::<Value>(&bytes) else { return err(400, "body is not JSON") };
        let Some(boards) = body.get("boards").and_then(Value::as_object).cloned() else { return err(400, "body needs boards") };
        return blocking(move || sync_batch(&home, boards, who.as_deref()), true).await;
    }
    if p.len() == 3 && p[0] == "api" && p[1] == "sync" {
        let Ok(bytes) = axum::body::to_bytes(req.into_body(), MAX_SYNC).await else { return err(413, "body too large") };
        let Ok(mut body) = serde_json::from_slice::<Value>(&bytes) else { return err(400, "body is not JSON") };
        if let (Some(g), Some(links)) = (&who, body.pointer_mut("/board/links").and_then(Value::as_array_mut)) {
            links.retain(|l| l.as_str().and_then(|l| l.split_once(':')).is_some_and(|(b, _)| g.sees(b)));
        }
        let bid = p[2].clone();
        return blocking(move || {
            let mut db = Db::open_rw(&home)?;
            admit(&mut db, who.as_ref().map(|g| g.caller()).as_ref())?;
            let since = body.get("since").and_then(Value::as_i64).unwrap_or(0);
            if let Some(answer) = crate::sync::rolled(&db, &body)? {
                return Ok((200, answer));
            }
            crate::sync::merge(&mut db, &bid, &body, since)?;
            let mut answer = crate::sync::changes(&db, &bid, since, &mut { crate::sync::ROOM })?;
            crate::sync::tell_refused(&db, &bid, &body, &mut answer)?;
            Ok((200, answer))
        }, true)
        .await;
    }
    if p.len() > 2 && p[0] == "api" && p[1] == "cloud" {
        if who.is_some() {
            return err(404, "not found");
        }
        let Ok(bytes) = axum::body::to_bytes(req.into_body(), MAX_BODY).await else { return err(400, "body is not JSON") };
        let body = match serde_json::from_slice::<Value>(if bytes.is_empty() { b"{}" } else { &bytes }) {
            Ok(Value::Object(o)) => o,
            Ok(_) => return err(400, "body must be an object"),
            Err(_) => return err(400, "body is not JSON"),
        };
        let rest = p[2..].to_vec();
        return blocking(move || cloud::post(home, &rest, body, window), true).await;
    }
    if p == ["api", "ops"] {
        if n as usize > MAX_BODY {
            return err(413, "body too large");
        }
        let Ok(bytes) = axum::body::to_bytes(req.into_body(), MAX_BODY).await else { return err(400, "body is not JSON") };
        return match serde_json::from_slice::<Value>(&bytes) {
            Ok(Value::Object(mut body)) => {
                if let Some(g) = &who {
                    if !body.get("board").and_then(Value::as_str).is_some_and(|b| g.sees(b)) {
                        return err(404, "not found");
                    }
                    let only_comments = body.get("ops").and_then(Value::as_array).is_some_and(|ops| {
                        ops.iter().all(|o| matches!(o.get("op").and_then(Value::as_str), Some("message" | "reply" | "react" | "reword")))
                    });
                    let archives = body.get("ops").and_then(Value::as_array).into_iter().flatten().any(|o| matches!(o.get("op").and_then(Value::as_str), Some("archive" | "unarchive")));
                    if archives {
                        return err(403, "only admins of the board archive it");
                    }
                    let personal = body.get("ops").and_then(Value::as_array).into_iter().flatten().any(|o| matches!(o.get("op").and_then(Value::as_str), Some("move_board")));
                    if (g.role == Role::Commenter && !only_comments) || personal || body.get("board").and_then(Value::as_str) == Some(crate::store::board::USER_BOARD) {
                        return err(403, "your role cannot do this on this board");
                    }
                    let from_unseen = body.get("ops").and_then(Value::as_array).into_iter().flatten().filter_map(|o| o.pointer("/from/board").and_then(Value::as_str)).any(|b| !g.sees(b));
                    if from_unseen {
                        return err(404, "not found");
                    }
                    body.insert("by".into(), Value::String(by));
                }
                blocking(move || ops::batch(&home, body, who.as_ref().map(|g| g.caller()).as_ref(), window), true).await
            }
            Ok(_) => err(400, "body must be an object"),
            Err(_) => err(400, "body is not JSON"),
        };
    }
    if p == ["api", "boards"] {
        let Ok(bytes) = axum::body::to_bytes(req.into_body(), MAX_BODY).await else { return err(400, "body is not JSON") };
        let Ok(Value::Object(o)) = serde_json::from_slice::<Value>(&bytes) else { return err(400, "body must be an object") };
        let text = |k: &str| o.get(k).and_then(Value::as_str).map(str::trim).unwrap_or("").to_string();
        let (id, title, template) = (text("id"), text("title"), text("template"));
        if id.is_empty() || title.is_empty() {
            return err(400, "id and title are required");
        }
        return blocking(move || {
            let mut db = Db::open_rw(&home)?;
            admit(&mut db, who.as_ref().map(|g| g.caller()).as_ref())?;
            if let Some(g) = &who {
                let from = crate::cli::board_templates::list(&db)?.into_iter().find(|t| t.get("name").and_then(Value::as_str) == Some(template.as_str())).and_then(|t| t.get("board").and_then(Value::as_str).map(str::to_string));
                if !template.is_empty() && !from.is_some_and(|b| g.sees(&b)) {
                    return Ok((404, json!({"error": "not found"})));
                }
            }
            let b = if template.is_empty() { crate::store::board::Board::init(&mut db, &id, &title, &[], None, &home)? } else { crate::cli::board_templates::create(&mut db, &id, &title, &template, &by)? };
            Ok((201, json!({"id": b.id})))
        }, true)
        .await;
    }
    if p.len() == 4 && p[0] == "api" && p[1] == "boards" && p[3] == "group" {
        let bid = p[2].clone();
        let Ok(bytes) = axum::body::to_bytes(req.into_body(), MAX_BODY).await else { return err(400, "body is not JSON") };
        let group = match serde_json::from_slice::<Value>(&bytes) {
            Ok(Value::Object(o)) => match o.get("group") {
                Some(Value::String(s)) => Some(s.clone()),
                None | Some(Value::Null) => None,
                Some(_) => return err(400, "group must be text or null"),
            },
            _ => return err(400, "body must be an object"),
        };
        return blocking(move || {
            let mut db = Db::open_rw(&home)?;
            admit(&mut db, who.as_ref().map(|g| g.caller()).as_ref())?;
            Ok((200, Value::Object(crate::store::admin::set_home_group(&mut db, &bid, group.as_deref(), &by)?)))
        }, true)
        .await;
    }
    if p.len() == 4 && p[0] == "api" && p[1] == "boards" && p[3] == "archive" {
        let bid = p[2].clone();
        let Ok(bytes) = axum::body::to_bytes(req.into_body(), MAX_BODY).await else { return err(400, "body is not JSON") };
        let on = match serde_json::from_slice::<Value>(if bytes.is_empty() { b"{}" } else { &bytes }) {
            Ok(Value::Object(o)) => o.get("archived").and_then(Value::as_bool),
            Ok(_) => None,
            Err(_) => return err(400, "body is not JSON"),
        };
        let Some(on) = on else { return err(400, "archived must be true/false") };
        return blocking(move || {
            let mut db = Db::open_rw(&home)?;
            admit(&mut db, who.as_ref().map(|g| g.caller()).as_ref())?;
            Ok((200, Value::Object(crate::store::admin::set_archived(&mut db, &bid, on, &by)?)))
        }, true)
        .await;
    }
    if p.len() < 4 || p[0] != "api" || p[1] != "b" || p[3] != "cards" {
        return err(404, "not found");
    }
    let bid = p[2].clone();
    let rest: Vec<String> = p[4..].to_vec();
    let board_check = {
        let home = home.clone();
        let bid = bid.clone();
        tokio::task::spawn_blocking(move || -> Result<bool> {
            let db = ro(&home)?;
            Ok(crate::special::open(&db, &bid)?.readonly())
        })
        .await
    };
    match board_check {
        Ok(Ok(true)) => return err(405, &format!("board {} is read-only", crate::model::text::quoted(&bid))),
        Ok(Ok(false)) => {}
        Ok(Err(e)) => return error_resp(e, true),
        Err(e) => return err(500, &e.to_string()),
    }
    if rest.len() == 2 && rest[1] == "files" && !req.headers().contains_key("content-length") {
        return err(411, "Content-Length is required");
    }
    if rest.len() == 2 && rest[1] == "files" {
        return upload(home, bid, rest[0].clone(), n as u64, req, by, who).await;
    }
    if n as usize > MAX_BODY {
        return err(413, "body too large");
    }
    let Ok(bytes) = axum::body::to_bytes(req.into_body(), MAX_BODY).await else { return err(400, "body is not JSON") };
    let body = match serde_json::from_slice::<Value>(if bytes.is_empty() { b"{}" } else { &bytes }) {
        Ok(Value::Object(o)) => o,
        Ok(_) => return err(400, "body must be an object"),
        Err(_) => return err(400, "body is not JSON"),
    };
    blocking(move || write(&home, &bid, &rest, body, &by, who.as_ref().map(|g| g.caller()).as_ref(), window), true).await
}

/// Answers `POST /api/sync` with `boards` = {<board>: a push of `/api/sync/<board>`}: each board is merged in its own transaction and answered like that route, under `boards` of the answer {seq: the newest event number after all of them, boards}. With a guest (`who`), each board goes through the checks of that route: a board it may not open is {error, status: 404} and For you (`user`) is {error, status: 403}; a viewer or commenter gets the board's changes without its push merged, as a read of the route would give, with `read`: true; the push's links to boards it may not open are dropped. A board that fails is {error, status} with the status its own route would answer, and the others go on.
fn sync_batch(home: &std::path::Path, boards: Map<String, Value>, who: Option<&Guest>) -> Result<(u16, Value)> {
    let mut db = Db::open_rw(home)?;
    admit(&mut db, who.map(Guest::caller).as_ref())?;
    let mut room = crate::sync::ROOM;
    let mut out = Map::new();
    for (bid, mut push) in boards {
        let refused = match who {
            Some(g) if !g.sees(&bid) => Some((404, "not found")),
            Some(_) if bid == crate::store::board::USER_BOARD => Some((403, "your role cannot do this on this board")),
            _ => None,
        };
        if let Some((status, error)) = refused {
            out.insert(bid, json!({"error": error, "status": status}));
            continue;
        }
        if let (Some(g), Some(links)) = (who, push.pointer_mut("/board/links").and_then(Value::as_array_mut)) {
            links.retain(|l| l.as_str().and_then(|l| l.split_once(':')).is_some_and(|(b, _)| g.sees(b)));
        }
        let since = push.get("since").and_then(Value::as_i64).unwrap_or(0);
        if let Some(answer) = crate::sync::rolled(&db, &push)? {
            out.insert(bid, answer);
            continue;
        }
        let writes = who.is_none_or(|g| g.role == Role::Editor);
        let done = if writes { crate::sync::merge(&mut db, &bid, &push, since).map(|_| ()) } else { Ok(()) };
        let told = done.and_then(|_| crate::sync::changes(&db, &bid, since, &mut room)).and_then(|mut a| {
            if writes {
                crate::sync::tell_refused(&db, &bid, &push, &mut a)?;
            }
            Ok(a)
        });
        let mut answer = told.unwrap_or_else(|e| {
            let status = match e {
                _ if is_busy(&e) => 503,
                BoardError::NotFound(_) => 404,
                BoardError::ReadOnly(_) => 405,
                BoardError::Conflict(..) => 409,
                BoardError::Io(_) => 500,
                _ => 400,
            };
            json!({"error": e.message(), "status": status})
        });
        if !writes && answer.get("error").is_none() {
            answer["read"] = json!(true);
        }
        out.insert(bid, answer);
    }
    Ok((200, json!({"seq": crate::sync::max_seq(&db.conn)?, "boards": out})))
}

/// Runs one card write from the page on the open board, written as a person, or as an agent when `who` is one (see `Db::person`; linked cards are written on their source board and answered with their linked id; with `who`, a guest, as that person, and a linked card of a board they may not open is not found, see `owner::admit`), in one transaction: a write that fails leaves nothing.
fn write(home: &std::path::Path, bid: &str, rest: &[String], body: Map<String, Value>, by: &str, who: Option<&Caller>, window: bool) -> Result<(u16, Value)> {
    let mut db = Db::open_rw(home)?;
    db.person = !who.is_some_and(|w| w.agent);
    db.window = window;
    admit(&mut db, who)?;
    db.batch(|db| card_write(db, bid, rest, body, by))
}

/// Does the card write `write` says in the open transaction of `db`.
fn card_write(db: &mut Db, bid: &str, rest: &[String], body: Map<String, Value>, by: &str) -> Result<(u16, Value)> {
    let b = crate::special::open(db, bid)?;
    let text = |k: &str| body.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let r: Vec<&str> = rest.iter().map(String::as_str).collect();
    match r.as_slice() {
        [cid, "message"] => {
            let (tb, tc, _) = b.target(db, cid)?;
            return Ok((201, Value::Object(tb.message(db, &tc, &text("text"), by, None)?)));
        }
        [cid, "reply"] => {
            let n = match body.get("n") {
                Some(Value::Number(n)) if !n.is_f64() => n.as_i64().unwrap_or(0),
                _ => return Err(BoardError::Usage("n must be the message number".into())),
            };
            let (tb, tc, _) = b.target(db, cid)?;
            return Ok((200, Value::Object(tb.reply(db, &tc, n, &text("text"), by, None)?)));
        }
        [cid, "detach"] => {
            let (tb, tc, linked) = b.target(db, cid)?;
            let v = tb.detach(db, &tc, &text("name"), by, None)?;
            return Ok((200, Value::Object(if linked { link_view(&tb, v) } else { v })));
        }
        [] => {
            let id = match body.get("id") {
                Some(Value::String(s)) => s.clone(),
                other => {
                    let shown = other.map(crate::model::text::json_text).unwrap_or_else(|| "null".into());
                    return Err(BoardError::Usage(format!("invalid card id {shown}: lowercase letters, digits and '-', max 41 chars")));
                }
            };
            let fields = body.get("fields").and_then(Value::as_object).cloned().unwrap_or_default();
            let md = match body.get("md") {
                None | Some(Value::Null) => None,
                Some(Value::String(s)) => Some(s.clone()),
                Some(_) => return Err(BoardError::Usage("md must be text".into())),
            };
            let title = body.get("title").and_then(Value::as_str).unwrap_or("").to_string();
            return Ok((201, Value::Object(b.writable()?.add(db, &id, &title, fields, md, by, None)?)));
        }
        _ => {}
    }
    if !body.contains_key("etag") {
        return Err(BoardError::Usage("etag required".into()));
    }
    let etag = body.get("etag").and_then(Value::as_str).map(str::to_string);
    let shown = |tb: &crate::store::board::Board, linked: bool, v: Map<String, Value>| Value::Object(if linked { link_view(tb, v) } else { v });
    match r.as_slice() {
        [cid] => {
            let (tb, tc, linked) = b.target(db, cid)?;
            let changes = body.get("changes").and_then(Value::as_object).cloned().unwrap_or_default();
            let note = body.get("note").and_then(Value::as_str).map(str::to_string);
            let (v, _) = tb.set(db, &tc, changes, note.as_deref(), by, etag.as_deref(), None)?;
            Ok((200, shown(&tb, linked, v)))
        }
        [cid, "check"] => {
            let index = match body.get("index") {
                Some(Value::Number(n)) if !n.is_f64() => n.as_i64().unwrap_or(0),
                _ => return Err(BoardError::Usage("item must be an integer (1 = first checklist line)".into())),
            };
            let done = match body.get("done") {
                None => true,
                Some(Value::Bool(d)) => *d,
                _ => return Err(BoardError::Usage("done must be true/false".into())),
            };
            let (tb, tc, linked) = b.target(db, cid)?;
            let v = tb.check(db, &tc, index, done, by, etag.as_deref(), None)?;
            Ok((200, shown(&tb, linked, v)))
        }
        [cid, "move"] => {
            let (tb, tc, linked) = b.target(db, cid)?;
            let rank = if linked { None } else { body.get("rank").filter(|r| !r.is_null()).cloned() };
            let v = tb.move_(db, &tc, &text("status"), by, etag.as_deref(), None, rank)?;
            Ok((200, shown(&tb, linked, v)))
        }
        _ => Err(BoardError::NotFound("not found".into())),
    }
}

/// Streams an upload of exactly `n` bytes into card `cid` as a copy named by the percent-decoded `X-Filename` header (required, 400 when blank; 413 above 2 GiB); answers 201 with the file record. With a guest (`who`), a linked card of a board it may not open answers 404.
async fn upload(home: PathBuf, bid: String, cid: String, n: u64, req: Request, by: String, who: Option<Arc<Guest>>) -> Response {
    let name = unquote(req.headers().get("x-filename").and_then(|v| v.to_str().ok()).unwrap_or(""));
    if name.trim().is_empty() {
        return err(400, "X-Filename header required");
    }
    if n > MAX_UPLOAD {
        return err(413, "file too large for upload; use devboard attach --link");
    }
    use futures_util::TryStreamExt;
    let stream = req.into_body().into_data_stream().map_err(std::io::Error::other);
    let reader = tokio_util::io::StreamReader::new(stream);
    let mut sync = tokio_util::io::SyncIoBridge::new(reader);
    blocking(move || {
        let mut db = Db::open_rw(&home)?;
        db.person = !who.as_ref().is_some_and(|w| w.agent);
        admit(&mut db, who.as_ref().map(|g| g.caller()).as_ref())?;
        let b = crate::special::open(&db, &bid)?;
        let (tb, tc, _) = b.target(&db, &cid)?;
        Ok((201, Value::Object(tb.attach_stream(&mut db, &tc, &name, &mut sync, n, &by, None)?)))
    }, true)
    .await
}

#[cfg(test)]
mod tests {
    use super::{away_page, image_ext, may_open, origin, policy};

    #[test]
    fn a_background_is_known_by_its_first_bytes() {
        for (bytes, ext) in [(&b"\x89PNG\r\n\x1a\n.."[..], Some("png")), (b"\xff\xd8\xff\xe0", Some("jpg")), (b"GIF89a", Some("gif")), (b"RIFF\0\0\0\0WEBPVP8 ", Some("webp")), (b"\0\0\0\x20ftypavif", Some("avif")), (b"<html>", None), (b"", None)] {
            assert_eq!(image_ext(bytes), ext);
        }
    }

    #[test]
    fn only_an_https_host_has_an_origin_and_any_address_shows_in_a_page() {
        assert_eq!(origin("https://A.test:443/x?y").as_deref(), Some("https://a.test"));
        assert_eq!(origin("https://a.test\\@b.test/"), Some("https://a.test".into()));
        for no in ["https://a.test@b.test/", "http://a.test/", "https:///x", "https://"] {
            assert_eq!(origin(no), None, "{no}");
        }
        assert_eq!(away_page("https://a.test/\"><b>", "pt-BR").status(), 200);
    }

    #[test]
    fn another_account_of_the_computer_gets_no_route() {
        use super::peer::Peer;
        use super::{handle, App, Arc, Body, ConnectInfo, Request, State};
        let t = tempfile::tempdir().unwrap();
        let app = Arc::new(App::new(t.path().to_path_buf(), 8765, None).unwrap());
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let ask = |method: &str, path: &str, who: Peer| {
            let ping = Body::from(r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#);
            let req = Request::builder().method(method).uri(path).header("host", "127.0.0.1:8765").header("content-type", "application/json").extension(ConnectInfo(who)).body(ping).unwrap();
            rt.block_on(handle(State(app.clone()), req)).status().as_u16()
        };
        for (method, path) in [("GET", "/"), ("GET", "/api/config"), ("POST", "/mcp")] {
            let got = [Peer::Same, Peer::Unknown, Peer::Other, Peer::Gone].map(|who| ask(method, path, who));
            assert_eq!(got, [200, 200, 403, 403], "{path}");
        }
    }

    #[test]
    fn the_policy_names_each_inline_script() {
        let p = policy("<script src=\"/a.js\"></script><script type=\"module\">abc</script>");
        assert!(p.contains("script-src 'self' 'wasm-unsafe-eval' 'sha256-ungWv48Bz+pBQUDeXa4iI7ADYaOWF3qctBD/YfIAFa0=';"), "{p}");
    }

    #[test]
    fn only_web_addresses_and_session_links_leave_the_app() {
        for url in [
            "http://example.com/",
            "https://example.com/a?b=c&d=e#f",
            "HTTPS://example.com/",
            "claude://code/continue?session=local_0a1b-2c_3D",
            "claude://code/session_01H",
            "claude://code/cse_01H-x",
        ] {
            assert!(may_open(url), "{url}");
        }
        for url in [
            "",
            "about:blank",
            "file:///etc/passwd",
            "httpx://example.com/",
            "claude://outro",
            "claude://code/new?q=x",
            "claude://code/continue",
            "claude://code/continue?session=local_",
            "claude://code/continue?session=abc",
            "claude://code/continue?session=local_abc&q=x",
            "claude://code/continue?q=x&session=local_abc",
            "claude://code/continue?session=local_abc#x",
            "claude://code/continue?session=local_a%20b",
            "claude://code/continue?session=local_a/b",
            "claude://code/continue?session=local_é",
            "claude://user@code/continue?session=local_abc",
            "claude://code:80/continue?session=local_abc",
            "claude://code/session_",
            "claude://code/session_01H?q=x",
            "claude://code/session_01H/x",
            "claude://code/cse_01H#x",
        ] {
            assert!(!may_open(url), "{url}");
        }
    }
}
