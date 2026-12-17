use crate::dom::{enc, now, window};
use crate::val;
use serde_json::{json, Value};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{Blob, Headers, RequestInit, Response};

pub struct ApiErr {
    pub status: u16,
    pub body: Value,
}

impl ApiErr {
    /// Returns the server's error text (`body.error`), else the status code as text.
    pub fn msg(&self) -> String {
        let e = val::s(&self.body, "error");
        if e.is_empty() { self.status.to_string() } else { e }
    }
}

/// Sends a request and returns its JSON body; a 4xx or 5xx answer (or a request that cannot reach the server, status 0) is an `ApiErr` with the parsed body.
async fn send(method: &str, path: &str, headers: &[(&str, &str)], body: Option<JsValue>) -> Result<Value, ApiErr> {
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

/// Reads a JSON route of the server, such as `/api/b/checkout`.
pub async fn get(path: &str) -> Result<Value, ApiErr> {
    send("GET", path, &[], None).await
}

/// Sends a JSON POST with the `X-Board` header the server requires for writes.
async fn post(path: &str, body: &Value) -> Result<Value, ApiErr> {
    send("POST", path, &[("Content-Type", "application/json"), ("X-Board", "1")], Some(body.to_string().into())).await
}

/// Sends one batch of page ops to `POST /api/ops` for `board` (`user` for For you); the server applies all of them or none. Errors: 400 invalid op, 405 read-only board, 409 conflict with `body.card`.
pub async fn ops(board: &str, list: Vec<Value>) -> Result<Value, ApiErr> {
    post("/api/ops", &json!({"board": board, "ops": list})).await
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

/// Sends a JSON POST with `X-Board` to `path`, a route of the account panel of the Cloud (`/cloud/api/<route>` behind AnyBoard Cloud, `/api/cloud/api/<route>` on this computer, see `account::base`); returns the JSON answer, null for an empty one (204). Errors: 401 when not signed in to the Cloud (`body.signed` false on this computer), 502 when the Cloud cannot be reached, else the Cloud's own status and `body.error`.
pub async fn panel_post(path: &str, body: &Value) -> Result<Value, ApiErr> {
    post(path, body).await
}

/// Sends file `file` as the body of a POST with `X-Board` to `path`, a route of the account panel of the Cloud such as `…/me/photo`, with the file's own type as its `Content-Type`; answers and errors as `panel_post`.
pub async fn panel_upload(path: &str, file: &web_sys::File) -> Result<Value, ApiErr> {
    let ty = file.type_();
    send("POST", path, &[("Content-Type", ty.as_str()), ("X-Board", "1")], Some(JsValue::from(file.clone()))).await
}

/// Sends a JSON POST to the AnyBoard Cloud route `/cloud/api/<path>` (only behind the Cloud, which serves it on this page's origin), such as `boards/<b>/people`; returns the JSON answer, null for an empty one (204), or an `ApiErr` with the status (403 when the person is not an admin of the board).
pub async fn cloud_post(path: &str, body: &Value) -> Result<Value, ApiErr> {
    send("POST", &format!("/cloud/api/{path}"), &[("Content-Type", "application/json")], Some(body.to_string().into())).await
}
