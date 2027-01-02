use crate::error::{BoardError, Result};
use crate::store::lock::HomeLock;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use ureq::tls::{RootCerts, TlsConfig};

pub const DEFAULT_CLOUD: &str = "https://anyboard.ocerne.org";

/// Returns the login file of data root `home`, `<home>/cloud.json`, readable only by this user: {url, client_id, token_endpoint, access_token, refresh_token, expires_at (epoch seconds)}.
fn file(home: &Path) -> PathBuf {
    home.join("cloud.json")
}

/// Returns `bytes` as base64url without padding.
pub(crate) fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// Installs the TLS crypto provider of the HTTP client once per process; later calls do nothing.
pub fn tls() {
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
}

/// Returns `n` bytes from the operating system's secure random source as base64url. Fails when that source cannot be read.
#[allow(deprecated)]
pub(crate) fn random(n: usize) -> Result<String> {
    let mut b = vec![0u8; n];
    rustls::crypto::ring::default_provider().secure_random.fill(&mut b).map_err(|_| BoardError::Io("no secure random source".into()))?;
    Ok(b64(&b))
}

/// Returns a new PKCE verifier: 43 base64url characters from 32 secure random bytes. Fails when no secure random source can be read.
pub fn verifier() -> Result<String> {
    random(32)
}

/// Returns the PKCE S256 challenge of `verifier`: the base64url SHA-256 of its bytes, without padding.
pub fn challenge(verifier: &str) -> String {
    b64(&Sha256::digest(verifier.as_bytes()))
}

/// Returns `s` percent-encoded for a URL query or a form body: every byte except the unreserved `A-Z a-z 0-9 - . _ ~` becomes `%XX`.
fn enc(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// Returns the pairs of query string `q` decoded: `+` is a space and `%XX` a byte, read as UTF-8 with invalid bytes replaced.
fn query(q: &str) -> Vec<(String, String)> {
    let dec = |s: &str| {
        let s = s.replace('+', " ");
        let (b, mut out, mut i) = (s.as_bytes(), Vec::new(), 0);
        while i < b.len() {
            match (b[i], s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())) {
                (b'%', Some(v)) => {
                    out.push(v);
                    i += 3;
                }
                (c, _) => {
                    out.push(c);
                    i += 1;
                }
            }
        }
        String::from_utf8_lossy(&out).into_owned()
    };
    q.split('&').filter(|p| !p.is_empty()).map(|p| p.split_once('=').unwrap_or((p, ""))).map(|(k, v)| (dec(k), dec(v))).collect()
}

/// Fails with a usage error unless `url` is https, or http to a loopback host (127.0.0.1, localhost or [::1]).
fn check_url(url: &str) -> Result<()> {
    let loopback = url.strip_prefix("http://").map(|r| {
        let auth = r.split(['/', '?', '#']).next().unwrap_or("");
        let host = if auth.starts_with('[') { auth.split(']').next().map(|h| format!("{h}]")).unwrap_or_default() } else { auth.split(':').next().unwrap_or("").to_string() };
        ["127.0.0.1", "localhost", "[::1]"].contains(&host.as_str())
    });
    if url.starts_with("https://") || loopback == Some(true) {
        Ok(())
    } else {
        Err(BoardError::Usage(format!("{url}: the Cloud must be https (http only on 127.0.0.1)")))
    }
}

/// Returns `e` as a `cloud: …` error.
fn fail(e: impl std::fmt::Display) -> BoardError {
    BoardError::Io(format!("cloud: {e}"))
}

/// Returns whose certificates the HTTP client trusts: those of the operating system, checked by Windows or macOS itself, so an antivirus or a company proxy that inspects TLS works once its certificate is installed there. On Linux they are read from the CA files of the system (or `SSL_CERT_FILE` and `SSL_CERT_DIR`); a machine with none gets the Mozilla list built into the program. A server certificate is always validated.
fn roots() -> RootCerts {
    #[cfg(all(unix, not(target_vendor = "apple")))]
    {
        static NONE: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| rustls::RootCertStore::empty().add_parsable_certificates(rustls_native_certs::load_native_certs().certs).0 == 0);
        if *NONE {
            return RootCerts::WebPki;
        }
    }
    RootCerts::PlatformVerifier
}

/// Returns the settings every HTTP client of devboard starts from, with the certificates of `roots`; installs the TLS crypto provider first (see `tls`).
pub(crate) fn client() -> ureq::config::ConfigBuilder<ureq::typestate::AgentScope> {
    tls();
    ureq::Agent::config_builder().tls_config(TlsConfig::builder().root_certs(roots()).build())
}

/// Returns an HTTP client whose every request gives up after 20 seconds.
fn http() -> ureq::Agent {
    client().timeout_global(Some(Duration::from_secs(20))).build().into()
}

/// Reads the JSON body of a Cloud answer.
fn body(mut r: ureq::http::Response<ureq::Body>) -> Result<Value> {
    r.body_mut().read_json().map_err(fail)
}

/// Posts form `f` to token endpoint `at` and returns the JSON answer; a refusal by the Cloud is `Err((Some(status), message))`, a failure to reach it `Err((None, message))`.
fn token_call(at: &str, f: &[(&str, &str)]) -> std::result::Result<Value, (Option<u16>, String)> {
    tls();
    let form: String = f.iter().map(|(k, v)| format!("{}={}", enc(k), enc(v))).collect::<Vec<_>>().join("&");
    match http().post(at).header("Content-Type", "application/x-www-form-urlencoded").send(form) {
        Ok(r) => body(r).map_err(|e| (None, e.message())),
        Err(ureq::Error::StatusCode(s)) => Err((Some(s), format!("http status: {s}"))),
        Err(e) => Err((None, e.to_string())),
    }
}

/// Returns the epoch in whole seconds.
fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// Writes login `v` to `<home>/cloud.json` through a temporary file that is made private (mode 0600 on Unix; on Windows inheritance is removed and only this user gets access) before the tokens go into it, then renamed over the old file. Fails when the file cannot be written or made private.
fn save(home: &Path, v: &Value) -> Result<()> {
    crate::store::db::make_home(home)?;
    let tmp = home.join("cloud.json.tmp");
    let _ = std::fs::remove_file(&tmp);
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    drop(o.open(&tmp)?);
    restrict(&tmp)?;
    std::fs::write(&tmp, v.to_string())?;
    std::fs::rename(&tmp, file(home))?;
    Ok(())
}

/// Removes inherited access from file `p` and gives full control to the signed-in Windows user alone, with `icacls`. Fails when `icacls` cannot run or refuses.
#[cfg(windows)]
fn restrict(p: &Path) -> Result<()> {
    let user = std::env::var("USERNAME").map_err(|_| BoardError::Io("USERNAME is not set: cannot make cloud.json private".into()))?;
    let user = match std::env::var("USERDOMAIN") {
        Ok(d) if !d.is_empty() => format!("{d}\\{user}"),
        _ => user,
    };
    let ok = std::process::Command::new("icacls")
        .arg(p)
        .args(["/inheritance:r", "/grant:r", &format!("{user}:F")])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if ok {
        Ok(())
    } else {
        Err(BoardError::Io(format!("icacls could not make {} private", p.display())))
    }
}

/// Does nothing: on Unix the file is created with mode 0600.
#[cfg(not(windows))]
fn restrict(_: &Path) -> Result<()> {
    Ok(())
}

/// Returns the saved login of data root `home`, None when there is none. Fails when the file cannot be read or is not JSON.
pub fn saved(home: &Path) -> Result<Option<Value>> {
    match std::fs::read(file(home)) {
        Ok(b) => serde_json::from_slice(&b).map(Some).map_err(|e| BoardError::Io(format!("{}: {e}", file(home).display()))),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// Removes the saved login, after its account is marked on the boards it synced (see `sync::adopt`), under the data root's lock, so that a renewal in course (see `access`) ends first and does not write the login back, and returns the Cloud it was for and whether that Cloud ended the access, None when there was none. The refresh token is then revoked at the Cloud (`POST <url>/oauth/revoke`, RFC 7009), waiting at most 5 s; a Cloud that has no such route, refuses or cannot be reached changes nothing here, and honours the token until it expires or is revoked in the account page.
pub fn logout(home: &Path) -> Result<Option<(String, bool)>> {
    if saved(home)?.is_none() {
        return Ok(None);
    }
    crate::sync::adopt(home);
    let lock = HomeLock::acquire(home)?;
    let Some(v) = saved(home)? else { return Ok(None) };
    std::fs::remove_file(file(home))?;
    drop(lock);
    let mut ended = false;
    if let (Some(url), Some(token), Some(id)) = (v["url"].as_str().filter(|u| check_url(u).is_ok()), v["refresh_token"].as_str(), v["client_id"].as_str()) {
        tls();
        let http: ureq::Agent = client().timeout_global(Some(Duration::from_secs(5))).build().into();
        let form = format!("token={}&token_type_hint=refresh_token&client_id={}", enc(token), enc(id));
        ended = http.post(&format!("{}/oauth/revoke", base(url))).header("Content-Type", "application/x-www-form-urlencoded").send(form).is_ok();
    }
    Ok(Some((v["url"].as_str().unwrap_or_default().to_string(), ended)))
}

/// Returns `url` without trailing slashes.
fn base(url: &str) -> &str {
    url.trim_end_matches('/')
}

/// Builds the login from token answer `t` of the Cloud at `url` and saves it; fails with `cloud: …` when the answer lacks the access or refresh token.
fn keep(home: &Path, url: &str, client_id: &str, token_endpoint: &str, t: &Value) -> Result<Value> {
    let (Some(access), Some(refresh)) = (t["access_token"].as_str(), t["refresh_token"].as_str()) else { return Err(fail("the token answer has no access_token or refresh_token")) };
    let v = json!({
        "url": base(url), "client_id": client_id, "token_endpoint": token_endpoint,
        "access_token": access, "refresh_token": refresh, "expires_at": now() + t["expires_in"].as_i64().unwrap_or(3600),
    });
    save(home, &v)?;
    Ok(v)
}

/// Fails with a usage error unless data root `home` may talk to the Cloud at `url`: the one of AnyBoard (`DEFAULT_CLOUD`), or the one the person connected in the window of the app (see `login_until`), kept as `cloud.trusted` in table `meta`. A debug build also takes this computer itself.
pub(crate) fn trust(home: &Path, url: &str) -> Result<()> {
    let kept = || crate::store::db::Db::open_ro(home).ok().flatten().is_some_and(|db| db.conn.query_row("SELECT 1 FROM meta WHERE key = 'cloud.trusted' AND value = ?1", [base(url)], |_| Ok(())).is_ok());
    if base(url) == DEFAULT_CLOUD || (cfg!(debug_assertions) && url.starts_with("http://") && check_url(url).is_ok()) || kept() {
        return Ok(());
    }
    Err(BoardError::Usage(if crate::cli::fmt::portuguese() {
        format!("{} não é uma Nuvem conectada pela janela do AnyBoard, e nada foi enviado. Abra o aplicativo e conecte por lá; o devboard login do terminal não basta", base(url))
    } else {
        format!("{} is not a Cloud connected in the window of AnyBoard, and nothing was sent. Open the app and connect there; devboard login in the terminal is not enough", base(url))
    }))
}

/// Signs in to the Cloud at `url`: reads its OAuth metadata (`/.well-known/oauth-authorization-server`), registers devboard as a public client whose redirect is `http://127.0.0.1:<free port>/callback`, and calls `open` with `http://127.0.0.1:<port>/`, which sends the browser on to the Cloud's consent page with a PKCE S256 challenge and a random state. Waits up to five minutes for the redirect back, trades its code (with the verifier and the same redirect) for the tokens and saves them in `<home>/cloud.json`, readable only by this user. Fails with a usage error when `url` or an endpoint is not https (http only to a loopback host), when the redirect carries another state, an `error` or no code, or when nobody answers in time; with `cloud: …` when the Cloud cannot be reached or refuses. A failed login keeps the login saved before it.
pub fn login(home: &Path, url: &str, open: &dyn Fn(&str)) -> Result<()> {
    login_until(home, url, open, &|| false, false)
}

/// Does what `login` does, and also gives up quietly while waiting for the browser as soon as `stop` returns true: it then fails with a usage error saying the sign-in was canceled, and nothing is saved. With `window`, asked for in the window of the app, any Cloud will do, which `trust` then takes, and the request carries the public key of that window (see `window::public`), when there is one, as `window_key`; without it, only a Cloud `trust` takes already.
pub fn login_until(home: &Path, url: &str, open: &dyn Fn(&str), stop: &dyn Fn() -> bool, window: bool) -> Result<()> {
    tls();
    let url = base(url);
    check_url(url)?;
    if !window {
        trust(home, url)?;
    }
    let meta = http().get(&format!("{url}/.well-known/oauth-authorization-server")).call().map_err(fail).and_then(body)?;
    let end = |k: &str| -> Result<String> {
        let e = meta[k].as_str().ok_or_else(|| fail(format!("the OAuth metadata has no {k}")))?;
        check_url(e)?;
        Ok(e.to_string())
    };
    crate::sync::adopt(home);
    let (authorize, token, register) = (end("authorization_endpoint")?, end("token_endpoint")?, end("registration_endpoint")?);
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let port = listener.local_addr()?.port();
    let redirect = format!("http://127.0.0.1:{port}/callback");
    let reg = http().post(&register).send_json(json!({"client_name": "devboard", "redirect_uris": [redirect], "token_endpoint_auth_method": "none"})).map_err(fail).and_then(body)?;
    let client_id = reg["client_id"].as_str().ok_or_else(|| fail("the registration answer has no client_id"))?.to_string();
    let (verifier, state) = (verifier()?, random(16)?);
    let sep = if authorize.contains('?') { '&' } else { '?' };
    let key = if window { crate::window::public(home) } else { None }.map(|k| format!("&window_key={k}")).unwrap_or_default();
    let auth = format!(
        "{authorize}{sep}response_type=code&client_id={}&redirect_uri={}&code_challenge={}&code_challenge_method=S256&state={}{key}",
        enc(&client_id),
        enc(&redirect),
        challenge(&verifier),
        state
    );
    open(&format!("http://127.0.0.1:{port}/"));
    listener.set_nonblocking(true)?;
    let deadline = Instant::now() + Duration::from_secs(300);
    let code = loop {
        match listener.accept() {
            Ok((s, _)) => {
                if let Some(code) = callback(s, &auth, &state)? {
                    break code;
                }
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                if stop() {
                    return Err(BoardError::Usage("the sign-in was canceled".into()));
                }
                if Instant::now() > deadline {
                    return Err(BoardError::Usage("nobody signed in within 5 minutes: run devboard login again".into()));
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(e) => return Err(e.into()),
        }
    };
    let t = token_call(&token, &[("grant_type", "authorization_code"), ("code", &code), ("client_id", &client_id), ("redirect_uri", &redirect), ("code_verifier", &verifier)]).map_err(|(_, m)| fail(m))?;
    if window {
        crate::store::db::Db::open_rw(home)?.write(|ctx| ctx.tx.execute("INSERT OR REPLACE INTO meta (key, value) VALUES ('cloud.trusted', ?1)", [url]).map(|_| ()).map_err(crate::store::db::sql_err))?;
    }
    let _lock = HomeLock::acquire(home)?;
    keep(home, url, &client_id, &token, &t).map(|_| ())
}

/// What the browser is told when it comes back from the Cloud.
enum Outcome {
    Signed,
    Other,
    Refused(String),
    NoCode,
}

/// Returns whether the final page speaks Portuguese: `DEVBOARD_LANG` when it is set and not empty (it starts with `pt`, any case), else the first language of the browser's `Accept-Language` header `accept`.
pub(crate) fn portuguese(accept: &str) -> bool {
    let want = std::env::var("DEVBOARD_LANG").ok().filter(|l| !l.trim().is_empty()).unwrap_or_else(|| accept.split([',', ';']).next().unwrap_or("").to_string());
    want.trim().to_lowercase().starts_with("pt")
}

/// Returns `s` safe to put inside HTML text: `&`, `<`, `>` and `"` become entities.
pub(crate) fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Returns the page the browser lands on: the AnyBoard mark, a round green check (`ok`) or red cross, `title`, `body` (HTML, already escaped), the button `back` that closes this tab and `note`, light or dark as the system is. It takes the sign-in's `code` and `state` out of the address bar, and a success page also tries to close the tab by itself after a moment.
fn page(pt: bool, ok: bool, title: &str, body: &str, note: &str, back: &str) -> String {
    let (bg, mark) = if ok { ("#16a34a", "<path d=\"M5 12l5 5L20 7\"/>") } else { ("#d92d20", "<path d=\"M6 6l12 12M18 6L6 18\"/>") };
    let close = if ok { ";setTimeout(function(){window.close()},1500)" } else { "" };
    format!(
        "<!doctype html><html lang=\"{lang}\"><meta charset=utf-8><meta name=viewport content=\"width=device-width,initial-scale=1\"><meta name=color-scheme content=\"light dark\"><title>AnyBoard</title>\
<style>body{{margin:0;min-height:100vh;display:grid;place-items:center;font:14px/1.55 Inter,system-ui,\"Segoe UI\",sans-serif;background:linear-gradient(160deg,#0e7490,#2b3a42);color:#1a2330}}\
.card{{width:min(440px,92vw);box-sizing:border-box;background:#fff;border-radius:16px;box-shadow:0 30px 80px rgba(0,0,0,.45);padding:32px 32px 26px;text-align:center}}\
.brand{{display:flex;align-items:center;justify-content:center;gap:10px;font-weight:700;font-size:16px;margin-bottom:18px}}.brand svg{{width:34px;height:34px}}\
.mark{{width:52px;height:52px;border-radius:50%;display:grid;place-items:center;margin:0 auto 14px;color:#fff;background:{bg}}}.mark svg{{width:26px;height:26px;fill:none;stroke:currentColor;stroke-width:2;stroke-linecap:round;stroke-linejoin:round}}\
h1{{font-size:21px;margin:0 0 8px}}p{{margin:0 0 20px;color:#5b6573}}button{{height:38px;padding:0 18px;border:0;border-radius:8px;background:#2563eb;color:#fff;font:inherit;font-weight:600;cursor:pointer}}small{{display:block;margin-top:14px;color:#5b6573;font-size:12px}}\
@media(prefers-color-scheme:dark){{body{{background:linear-gradient(160deg,#0b3b47,#14191d);color:#e6eaf0}}.card{{background:#22272b}}p,small{{color:#9fadbc}}}}</style>\
<div class=card><div class=brand>{logo}AnyBoard</div><div class=mark><svg viewBox=\"0 0 24 24\">{mark}</svg></div><h1>{title}</h1><p>{body}</p><button onclick=\"window.close()\">{back}</button><small>{note}</small></div><script>history.replaceState(null,\"\",location.pathname){close}</script>",
        lang = if pt { "pt-BR" } else { "en" },
        logo = include_str!("../skills/devboard/web/favicon.svg"),
    )
}

/// Returns the final page for `outcome` in Portuguese when `pt`, else English: signed in (AnyBoard is connected, this tab closes itself) or "Failed to connect" with why (another attempt, the Cloud's refusal, no code), how to try again, and that nothing left this computer.
fn final_page(pt: bool, outcome: &Outcome) -> String {
    let t = |en: &'static str, pt_: &'static str| if pt { pt_ } else { en };
    let back = t("Back to AnyBoard", "Voltar ao AnyBoard");
    let again = t("Go back to AnyBoard and click Connect to the Cloud again, or run devboard login.", "Volte ao AnyBoard e clique em Conectar ao Cloud de novo, ou rode devboard login.");
    let sent = t("Nothing was sent from this computer.", "Nada foi enviado deste computador.");
    let failed = t("Failed to connect", "Falha ao conectar");
    match outcome {
        Outcome::Signed => page(pt, true, t("You are signed in", "Pronto, você entrou"), t("AnyBoard on this computer is connected to the Cloud and your boards can sync. Go back to the app, the terminal or the chat.", "O AnyBoard deste computador está conectado ao Cloud e os quadros já podem sincronizar. Volte ao aplicativo, ao terminal ou ao chat."), t("This tab closes by itself. If it does not, you can close it.", "Esta aba fecha sozinha. Se não fechar, pode fechar."), back),
        Outcome::Other => page(pt, false, failed, &format!("{} {again}", t("This answer belongs to another connection attempt.", "Este retorno pertence a outra tentativa de conexão.")), sent, back),
        Outcome::Refused(why) => page(pt, false, failed, &format!("{} {}. {again}", t("The Cloud did not sign you in:", "O Cloud não concluiu a entrada:"), esc(why.trim_end_matches('.'))), sent, back),
        Outcome::NoCode => page(pt, false, failed, &format!("{} {again}", t("The Cloud sent no sign-in code.", "O Cloud não devolveu o código de entrada.")), sent, back),
    }
}

/// Answers one request to the loopback server: `/` redirects to consent page `auth`; `/callback` with state `state` and a `code` gets the final page (see `final_page`, in the language of `DEVBOARD_LANG` or of the browser's Accept-Language) saying AnyBoard is connected and returns the code; any other path gets 404 and returns None. Fails with a usage error when the callback carries another state, an `error` (with its `error_description`) or no code, after answering the same page with "Failed to connect".
fn callback(mut s: TcpStream, auth: &str, state: &str) -> Result<Option<String>> {
    s.set_nonblocking(false)?;
    s.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut req = Vec::new();
    let mut buf = [0u8; 4096];
    while !req.windows(4).any(|w| w == b"\r\n\r\n") && req.len() < 16384 {
        match s.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => req.extend_from_slice(&buf[..n]),
        }
    }
    let head = String::from_utf8_lossy(&req);
    let target = head.split_whitespace().nth(1).unwrap_or("");
    let accept = head.lines().find_map(|l| l.split_once(':').filter(|(k, _)| k.eq_ignore_ascii_case("accept-language")).map(|(_, v)| v.trim().to_string())).unwrap_or_default();
    let (path, q) = target.split_once('?').unwrap_or((target, ""));
    let reply = |s: &mut TcpStream, status: &str, extra: &str, page: String| {
        let _ = write!(s, "HTTP/1.1 {status}\r\n{extra}Content-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}", page.len());
    };
    let pt = portuguese(&accept);
    let plain = |text: &str| format!("<!doctype html><meta charset=utf-8><title>AnyBoard</title><p style=\"font:16px system-ui;margin:3em\">{text}</p>");
    match path {
        "/" => {
            reply(&mut s, "302 Found", &format!("Location: {auth}\r\n"), plain("Opening AnyBoard Cloud…"));
            Ok(None)
        }
        "/callback" => {
            let p = query(q);
            let get = |k: &str| p.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
            let refuse = |s: &mut TcpStream, o: Outcome, m: String| {
                reply(s, "400 Bad Request", "", final_page(pt, &o));
                Err(BoardError::Usage(m))
            };
            if get("state") != Some(state) {
                return refuse(&mut s, Outcome::Other, "the sign-in answer belongs to another login (state differs): run devboard login again".into());
            }
            if let Some(e) = get("error") {
                let why = format!("{e} {}", get("error_description").unwrap_or("")).trim_end().to_string();
                return refuse(&mut s, Outcome::Refused(why.clone()), format!("the Cloud did not sign in: {why}"));
            }
            let Some(code) = get("code").filter(|c| !c.is_empty()) else { return refuse(&mut s, Outcome::NoCode, "the sign-in answer has no code: run devboard login again".into()) };
            reply(&mut s, "200 OK", "", final_page(pt, &Outcome::Signed));
            Ok(Some(code.to_string()))
        }
        _ => {
            reply(&mut s, "404 Not Found", "", plain("Not found."));
            Ok(None)
        }
    }
}

/// Returns the saved login when it is for the Cloud at `url`; fails with a usage error when there is none or it is for another Cloud.
fn signed_in(home: &Path, url: &str) -> Result<Value> {
    let v = saved(home)?.ok_or_else(|| BoardError::Usage("not signed in to AnyBoard Cloud: run devboard login".into()))?;
    let at = v["url"].as_str().unwrap_or_default();
    if at != base(url) {
        return Err(BoardError::Usage(format!("signed in to {at}, not {}: run devboard login --cloud {}", base(url), base(url))));
    }
    Ok(v)
}

/// Returns whether the access token of login `v` is good for at least another minute.
fn fresh(v: &Value) -> bool {
    v["expires_at"].as_i64().unwrap_or(0) > now() + 60
}

/// Returns the access token of the saved login for the Cloud at `url`. When it expires within a minute, or `renew` is set, renews it with the refresh token (which the Cloud replaces on each use, so the new pair is saved): under the data root's lock and after reading the file again, so a renewal another process made meanwhile is used instead of spending the refresh token twice. Fails with a usage error when not signed in to that Cloud or when the Cloud refuses the refresh token (expired or revoked), and with `cloud: …` when it cannot be reached; both keep the saved login. Fails like `trust` for a Cloud it does not take.
pub fn access(home: &Path, url: &str, renew: bool) -> Result<String> {
    trust(home, url)?;
    let first = signed_in(home, url)?;
    let tok = |v: &Value| v["access_token"].as_str().unwrap_or_default().to_string();
    if !renew && fresh(&first) {
        return Ok(tok(&first));
    }
    let _lock = HomeLock::acquire(home)?;
    let v = signed_in(home, url)?;
    if fresh(&v) && (!renew || tok(&v) != tok(&first)) {
        return Ok(tok(&v));
    }
    let s = |k: &str| v[k].as_str().unwrap_or_default().to_string();
    let (token, client_id) = (s("token_endpoint"), s("client_id"));
    let t = token_call(&token, &[("grant_type", "refresh_token"), ("refresh_token", &s("refresh_token")), ("client_id", &client_id)]).map_err(|e| match e {
        (Some(400 | 401), _) => BoardError::Usage(format!("the AnyBoard Cloud login expired or was revoked: run devboard login --cloud {}", base(url))),
        (_, m) => fail(m),
    })?;
    Ok(tok(&keep(home, url, &client_id, &token, &t)?))
}

#[cfg(test)]
mod tests {
    use super::http;
    use ureq::tls::RootCerts;

    #[test]
    fn the_client_trusts_the_system_and_still_validates() {
        let agent = http();
        let tls = agent.config().tls_config();
        assert!(!tls.disable_verification());
        if cfg!(any(windows, target_vendor = "apple")) {
            assert!(matches!(tls.root_certs(), RootCerts::PlatformVerifier));
        }
    }
}
