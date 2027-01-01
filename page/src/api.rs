use crate::guess;
use crate::i18n::{known, tf};
use crate::dom::{enc, now, window};
use crate::val;
use serde_json::{json, Value};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{Blob, Headers, RequestInit, Response};
use std::cell::RefCell;

thread_local! {
    static KEY: RefCell<String> = const { RefCell::new(String::new()) };
    static WINDOW: RefCell<String> = const { RefCell::new(String::new()) };
    static ME: RefCell<Option<String>> = const { RefCell::new(None) };
}

pub struct ApiErr {
    pub status: u16,
    pub body: Value,
}

impl ApiErr {
    /// Returns why the request failed and what to do about it, in the page's language (see `words`).
    pub fn msg(&self) -> String {
        words(self.status, &self.body)
    }
}

/// Returns the words of the page for a failed answer `body` with HTTP `status`: the text of its `code` (`err.<code>`, with `what` it is about), else of its status or text (see `reason`), else a general one. The server's own text goes to the console and is shown only to a page in English that has no words for it.
pub fn words(status: u16, body: &Value) -> String {
    let (error, code, what) = (val::s(body, "error"), val::s(body, "code"), val::s(body, "what"));
    let coded = Some(format!("err.{code}")).filter(|k| !code.is_empty() && known(k));
    if let Some(k) = coded.or_else(|| reason(status, &error).map(String::from)) {
        return tf(&k, &[("n", &status), ("what", &what)]);
    }
    web_sys::console::warn_1(&format!("{status}: {error}").into());
    let english = crate::dom::doc().document_element().and_then(|r| r.get_attribute("lang")).is_some_and(|l| l == "en");
    if english && !error.is_empty() { error } else { tf("err.bad", &[]) }
}

/// Returns the text key that explains a failure with HTTP `status` (0 when the server was not reached) and the server's text `error`, for an answer without a code this page knows; None when only that text says what is wrong with the request.
fn reason(status: u16, error: &str) -> Option<&'static str> {
    Some(match status {
        0 => "err.offline",
        507 => "err.full",
        _ if error.contains("out of room") => "err.full",
        _ if error.contains("sign in to the Cloud first") => "err.sign_in",
        _ if error.contains("turn the Cloud on for this board first") => "err.turn_on",
        _ if error.contains("only admins") => "err.admin",
        _ if error.contains("changed after that") => "err.moved_on",
        _ if error.contains("board exists") => "err.board_taken",
        _ if error.contains("bad board id") => "err.board_id",
        _ if error.contains("cannot create boards") => "err.guest",
        500.. if error.contains("cloud: ") => "err.cloud",
        401 => "err.login",
        403 => "err.role",
        404 => "err.gone",
        409 => "err.stale",
        405 => "err.read_only",
        413 => "err.big",
        429 => "err.wait",
        500.. => "err.server",
        _ => return None,
    })
}

/// Returns `headers` with the key of the page's writes, `X-Board-Key`, at the end and, in the window of the app, its own, `X-Board-Window`.
fn keyed<'a>(headers: &[(&'a str, &'a str)], key: &'a str, own: &'a str) -> Vec<(&'a str, &'a str)> {
    let own: &[(&str, &str)] = if own.is_empty() { &[] } else { &[("X-Board-Window", own)] };
    [headers, &[("X-Board-Key", key)], own].concat()
}

/// Takes the key the window of the app hands to its page as `window.__anyboard`, and removes it from there; a page in a browser finds none.
pub fn take_window() {
    let (w, name) = (window(), JsValue::from("__anyboard"));
    let key = js_sys::Reflect::get(&w, &name).ok().and_then(|v| v.as_string()).unwrap_or_default();
    let _ = js_sys::Reflect::delete_property(&w, &name);
    WINDOW.with(|k| *k.borrow_mut() = key);
}

/// Returns whether an approval given on this page counts: it is in the window of the app or on AnyBoard Cloud.
pub fn decides() -> bool {
    crate::behind() || WINDOW.with(|k| !k.borrow().is_empty())
}

/// Sends a request like `fetch`, a write of this computer (a POST to `/api/`) with the key `GET /api/config` gave in `X-Board-Key`. A server that started again has another key and refuses with code `key`: the key is read again and the write sent once more.
async fn send(method: &str, path: &str, headers: &[(&str, &str)], body: Option<JsValue>) -> Result<Value, ApiErr> {
    if method == "GET" || !path.starts_with("/api/") {
        return fetch(method, path, headers, body).await;
    }
    let (key, own) = (KEY.with(|k| k.borrow().clone()), WINDOW.with(|k| k.borrow().clone()));
    match fetch(method, path, if key.is_empty() { headers.to_vec() } else { keyed(headers, &key, &own) }.as_slice(), body.clone()).await {
        Err(e) if e.status == 403 && val::s(&e.body, "code") == "key" => {
            get("/api/config").await?;
            let key = KEY.with(|k| k.borrow().clone());
            fetch(method, path, &keyed(headers, &key, &own), body).await
        }
        answer => answer,
    }
}

/// Sends a request and returns its JSON body; a 4xx or 5xx answer (or a request that cannot reach the server, status 0) is an `ApiErr` with the parsed body.
async fn fetch(method: &str, path: &str, headers: &[(&str, &str)], body: Option<JsValue>) -> Result<Value, ApiErr> {
    let init = RequestInit::new();
    init.set_method(method);
    if method == "GET" {
        init.set_cache(web_sys::RequestCache::NoStore);
    }
    let h = Headers::new().map_err(|_| ApiErr { status: 0, body: Value::Null })?;
    for (k, v) in headers {
        let _ = h.set(k, v);
    }
    init.set_headers(&h);
    if let Some(b) = body {
        init.set_body(&b);
    }
    let r = JsFuture::from(window().fetch_with_str_and_init(path, &init)).await.map_err(|_| ApiErr { status: 0, body: Value::Null })?;
    let r: Response = r.unchecked_into();
    let text = match r.text() {
        Ok(p) => JsFuture::from(p).await.ok().and_then(|t| t.as_string()).unwrap_or_default(),
        Err(_) => String::new(),
    };
    let body = serde_json::from_str(&text).unwrap_or(Value::Null);
    if !r.ok() {
        return Err(ApiErr { status: r.status(), body });
    }
    Ok(body)
}

/// Reads a JSON route of the server, such as `/api/b/checkout`; the `key` of `/api/config` is kept for the writes (see `send`), and its `me` for `me`.
pub async fn get(path: &str) -> Result<Value, ApiErr> {
    let v = fetch("GET", path, &[], None).await?;
    if path == "/api/config" {
        KEY.with(|k| *k.borrow_mut() = val::s(&v, "key"));
        ME.with(|m| *m.borrow_mut() = Some(val::s(&v, "me")));
    }
    Ok(v)
}

/// Returns the name the server last said the writes of this page go out as, empty when it knows none; None before its first answer.
pub fn me() -> Option<String> {
    ME.with(|m| m.borrow().clone())
}

/// Sends a JSON POST with the `X-Board` header the server requires for writes.
async fn post(path: &str, body: &Value) -> Result<Value, ApiErr> {
    send("POST", path, &[("Content-Type", "application/json"), ("X-Board", "1")], Some(body.to_string().into())).await
}

/// Sends one batch of page ops to `POST /api/ops` for `board` (`user` for For you); the server applies all of them or none. Errors: 400 invalid op, 405 read-only board, 409 conflict with `body.card`.
///
/// The page shows the ops at once (see `crate::foresee`; an op's `shows` is for that alone and is not sent) and takes them back when they are refused; writes go one at a time, in the order they were made.
pub async fn ops(board: &str, mut list: Vec<Value>) -> Result<Value, ApiErr> {
    let before = crate::foresee(board, &list);
    for op in list.iter_mut().filter_map(Value::as_object_mut) {
        op.remove("shows");
    }
    let going = guess::begin();
    let turn = guess::turn().await;
    guess::loosen(board, &mut list);
    let answer = post("/api/ops", &json!({"board": board, "ops": list})).await;
    if answer.is_ok() {
        guess::touched(board, &list);
    }
    drop(turn);
    drop(going);
    if answer.is_err() && guess::idle() {
        crate::take_back(before);
    }
    crate::refresh_own();
    answer
}

/// Opens a terminal with the agent on a card through `POST /api/b/<board>/cards/<card>/agent`, in the board's repository folder; returns `{dir, prompt}`. Errors: 409 when the board has no repository folder here, 500 when no terminal starts.
pub async fn send_to_agent(board: &str, card: &str) -> Result<Value, ApiErr> {
    send("POST", &format!("/api/b/{}/cards/{}/agent", enc(board), enc(card)), &[("X-Board", "1")], None).await
}

/// Creates a board through `POST /api/boards`, from the board template of this machine named `template` when given; a 400 carries `body.error` for an invalid or taken id or an unknown template.
pub async fn create_board(id: &str, title: &str, template: Option<&str>) -> Result<Value, ApiErr> {
    post("/api/boards", &json!({"id": id, "title": title, "template": template})).await
}

/// Archives board `id` (or brings it back with `on` false) through `POST /api/boards/<id>/archive`.
pub async fn archive_board(id: &str, on: bool) -> Result<Value, ApiErr> {
    post(&format!("/api/boards/{}/archive", enc(id)), &json!({"archived": on})).await
}

/// Puts a board in a home-screen group through `POST /api/boards/<id>/group`; None goes back to the automatic group (its repository folder). Returns the board metadata.
pub async fn set_group(id: &str, group: Option<&str>) -> Result<Value, ApiErr> {
    let _going = guess::begin();
    post(&format!("/api/boards/{}/group", enc(id)), &json!({"group": group})).await
}

/// Uploads `file` as an attachment of a card (on its source board) and returns the attachment record; a file without a name is sent as `pasted-<time>.png`.
pub async fn upload(board: &str, card: &str, file: &Blob) -> Result<Value, ApiErr> {
    let name = crate::dom::prop(file, "name").as_string().filter(|n| !n.is_empty()).unwrap_or_else(|| format!("pasted-{}.png", now() as i64));
    let path = format!("/api/b/{}/cards/{}/files", enc(board), enc(card));
    send("POST", &path, &[("X-Board", "1"), ("X-Filename", &enc(&name))], Some(file.into())).await
}

/// Uploads `file` as the background image of a board.
pub async fn upload_background(board: &str, file: &Blob) -> Result<Value, ApiErr> {
    let name = crate::dom::prop(file, "name").as_string().unwrap_or_default();
    send("POST", &format!("/api/b/{}/background", enc(board)), &[("X-Board", "1"), ("X-Filename", &enc(&name))], Some(file.into())).await
}

/// Runs a query of the search language across boards (such as `is:blocked p:high`) and returns `[{board, card}]`; a 400 carries `body.error` for a query it cannot parse.
pub async fn search(q: &str) -> Result<Vec<Value>, ApiErr> {
    let v = get(&format!("/api/search?q={}", enc(q))).await?;
    Ok(v.as_array().cloned().unwrap_or_default())
}

/// Runs a Cloud action of this machine through `POST /api/cloud/<action>` (`login`, `logout`, `sync`, `all` or `boards/<id>`, the last two with `{on}`) and returns the Cloud status (see `GET /api/cloud`); a board that cannot sync is an error with `body.error`.
pub async fn cloud(action: &str, body: &Value) -> Result<Value, ApiErr> {
    post(&format!("/api/cloud/{action}"), body).await
}

/// Runs the deep search of `search --deep` through `GET /api/search?deep=1`: also messages and replies, events and attachment names. Returns `[{board, card, found}]`, `found` saying where each card was found as `[{in, text}]`; a 400 carries `body.error`.
pub async fn deep_search(q: &str) -> Result<Vec<Value>, ApiErr> {
    let v = get(&format!("/api/search?deep=1&q={}", enc(q))).await?;
    Ok(v.as_array().cloned().unwrap_or_default())
}

/// Sends a JSON POST to the AnyBoard Cloud route `/cloud/api/<path>` (only behind the Cloud, which serves it on this page's origin), such as `boards/<b>/people`; returns the JSON answer, null for an empty one (204), or an `ApiErr` with the status (403 when the person is not an admin of the board).
pub async fn cloud_post(path: &str, body: &Value) -> Result<Value, ApiErr> {
    send("POST", &format!("/cloud/api/{path}"), &[("Content-Type", "application/json")], Some(body.to_string().into())).await
}

#[cfg(test)]
mod tests {
    use super::reason;

    #[test]
    fn a_failure_has_words_unless_only_the_server_knows_it() {
        assert_eq!(reason(0, ""), Some("err.offline"));
        assert_eq!(reason(403, "your role cannot do this on this board"), Some("err.role"));
        assert_eq!(reason(403, "only admins of the board archive it"), Some("err.admin"));
        assert_eq!(reason(403, "this space is out of room"), Some("err.full"));
        assert_eq!(reason(503, ""), Some("err.server"));
        assert_eq!(reason(500, "IoError: cloud: io: connection refused"), Some("err.cloud"));
        assert_eq!(reason(409, "board exists"), Some("err.board_taken"));
        assert_eq!(reason(400, "op 1: set needs changes"), None);
    }
}
