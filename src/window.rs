use crate::login::b64;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use ring::signature::{Ed25519KeyPair, KeyPair};
use serde_json::{json, Map, Value};
use std::path::Path;

const LOOSE: [&str; 9] = ["by", "owner", "session", "host", "via", "size", "proof", "unproven", "again"];

/// Returns the name, in the Windows Credential Manager, of the key of the app window of data root `home`: `AnyBoard:` and 16 characters of the SHA-256 of its full path.
#[cfg(windows)]
fn item(home: &Path) -> Vec<u16> {
    let real = std::fs::canonicalize(home).unwrap_or_else(|_| home.to_path_buf());
    let id: String = crate::login::challenge(&real.to_string_lossy()).chars().take(16).collect();
    format!("AnyBoard:{id}").encode_utf16().chain([0]).collect()
}

/// Returns the private key kept for data root `home` (see `item`), None when there is none.
#[cfg(windows)]
fn read(home: &Path) -> Option<Vec<u8>> {
    use windows_sys::Win32::Security::Credentials::{CredFree, CredReadW, CREDENTIALW, CRED_TYPE_GENERIC};
    let (name, mut found): (_, *mut CREDENTIALW) = (item(home), std::ptr::null_mut());
    unsafe {
        if CredReadW(name.as_ptr(), CRED_TYPE_GENERIC, 0, &mut found) == 0 {
            return None;
        }
        let (at, len) = ((*found).CredentialBlob, (*found).CredentialBlobSize as usize);
        let seed = if at.is_null() { Vec::new() } else { std::slice::from_raw_parts(at, len).to_vec() };
        CredFree(found.cast());
        Some(seed)
    }
}

/// Keeps private key `seed` for data root `home` (see `item`), on this computer alone; returns whether Windows took it.
#[cfg(windows)]
fn write(home: &Path, seed: &[u8]) -> bool {
    use windows_sys::Win32::Security::Credentials::{CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC};
    let mut name = item(home);
    let c = CREDENTIALW { Type: CRED_TYPE_GENERIC, TargetName: name.as_mut_ptr(), CredentialBlobSize: seed.len() as u32, CredentialBlob: seed.as_ptr().cast_mut(), Persist: CRED_PERSIST_LOCAL_MACHINE, ..Default::default() };
    unsafe { CredWriteW(&c, 0) != 0 }
}

/// Returns None: only Windows has a place of the system for this key.
#[cfg(not(windows))]
fn read(_: &Path) -> Option<Vec<u8>> {
    None
}

/// Returns false: only Windows has a place of the system for this key.
#[cfg(not(windows))]
fn write(_: &Path, _: &[u8]) -> bool {
    false
}

/// Returns the public half, 32 bytes in base64url, of the Ed25519 key of the app window of data root `home`, made and kept in the Windows Credential Manager the first time; None on a system without such a place, or when it refuses.
pub fn public(home: &Path) -> Option<String> {
    let kept = || Ed25519KeyPair::from_seed_unchecked(&read(home)?).ok();
    let pair = kept().or_else(|| {
        let seed = URL_SAFE_NO_PAD.decode(crate::login::random(32).ok()?).ok()?;
        if write(home, &seed) { kept() } else { None }
    })?;
    Some(b64(pair.public_key().as_ref()))
}

/// Returns `v` with the keys of its objects in order.
fn sorted(v: &Value) -> Value {
    match v {
        Value::Object(m) => {
            let mut l: Vec<_> = m.iter().collect();
            l.sort_by_key(|(k, _)| *k);
            Value::Object(l.into_iter().map(|(k, v)| (k.clone(), sorted(v))).collect())
        }
        Value::Array(l) => l.iter().map(sorted).collect(),
        v => v.clone(),
    }
}

/// Returns the text the window signs for event `ev` of card `card` (empty for the board itself) of board `board`, which AnyBoard Cloud writes the same way to check it: the JSON of [board, card, the quote of its approval or null, the event], with the keys in order and without what the Cloud and each computer write their own way: who signed it, the session, `again`, the rank, progress and estimate and, in an approval, the note, `admin` and `to_confirm`.
pub fn vow(board: &str, card: &str, ev: &Map<String, Value>) -> String {
    let mut ev = ev.clone();
    ev.retain(|k, _| !LOOSE.contains(&k.as_str()));
    if let Some(c) = ev.get_mut("changes").and_then(Value::as_object_mut) {
        c.retain(|k, _| !matches!(k.as_str(), "rank" | "progress" | "estimate"));
    }
    let mut quote = Value::Null;
    if ev.contains_key("approval") {
        ev.remove("note");
        if let Some(a) = ev.get_mut("approval").and_then(Value::as_object_mut) {
            quote = a.remove("quote").unwrap_or_default();
            a.retain(|k, _| k != "admin" && k != "to_confirm");
        }
    }
    sorted(&json!([board, card, quote, ev])).to_string()
}

/// Returns the signature, in base64url, of event `ev` (see `vow`) by the key of the app window of data root `home`; None without that key.
pub fn prove(home: &Path, board: &str, card: &str, ev: &Map<String, Value>) -> Option<String> {
    let pair = Ed25519KeyPair::from_seed_unchecked(&read(home)?).ok()?;
    Some(b64(pair.sign(vow(board, card, ev).as_bytes()).as_ref()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Signature, by the key of seed 7 repeated, of the correction in `a_correction_is_signed_with_its_text_and_its_target`, which `sworn` of the Cloud takes.
    const CLOUD_TAKES: &str = "4lnyfqrWyoS1IH4M_bWvzeoBz8rQFMVWJn88_dmLdRQkBD3mMMLyJ3UjdlEptb7z-nBHuqOnsRD5elWTiWmRBA";

    #[test]
    fn a_correction_is_signed_with_its_text_and_its_target() {
        let pair = Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap();
        let sign = |ev: &Value| b64(pair.sign(vow("site", "1", ev.as_object().unwrap()).as_bytes()).as_ref());
        let ev = json!({"ts": "2026-12-31T10:00:00-03:00", "by": "human", "kind": "reword", "note": "ação nova", "n": 1, "of": {"ts": "2026-12-31T09:00:00-03:00", "by": "human"}, "was": "old", "reply_by": "human", "reply_ts": "2026-12-31T09:30:00-03:00", "owner": "ana"});
        assert_eq!(sign(&ev), CLOUD_TAKES);
        for (k, v) in [("note", json!("x")), ("of", json!({"ts": "2026-12-31T09:00:01-03:00", "by": "human"})), ("of_eid", json!("cerne:1")), ("reply_ts", json!("2026-12-31T09:31:00-03:00")), ("reply_by", json!("bia"))] {
            let mut other = ev.clone();
            other[k] = v;
            assert_ne!(sign(&other), CLOUD_TAKES, "{k}");
        }
    }

    /// Checks the signed text against the one the Cloud writes for the same event, and that what each side writes its own way is not in it.
    #[test]
    fn the_signed_text_is_the_one_the_cloud_writes() {
        let ev = json!({"ts": "2026-12-31T10:00:00-03:00", "by": "human", "kind": "note", "note": "x", "approval": {"quote": "Sim, \"já\"", "covers": "a", "of": {"items": ["b"], "brief": null}, "admin": true}, "owner": "ana", "proof": "p"});
        let mine = vow("site", "1", ev.as_object().unwrap());
        assert_eq!(mine, r#"["site","1","Sim, \"já\"",{"approval":{"covers":"a","of":{"brief":null,"items":["b"]}},"kind":"note","ts":"2026-12-31T10:00:00-03:00"}]"#);
        let mut other = ev.clone();
        other["by"] = json!("user:ana");
        other["note"] = json!("y");
        other["approval"]["to_confirm"] = json!(true);
        assert_eq!(vow("site", "1", other.as_object().unwrap()), mine);
        for (board, card) in [("site", "2"), ("app", "1")] {
            assert_ne!(vow(board, card, ev.as_object().unwrap()), mine);
        }
        let moved = json!({"kind": "set", "changes": {"status": [null, "doing"], "rank": [1, 2.5]}});
        assert_eq!(vow("site", "1", moved.as_object().unwrap()), r#"["site","1",null,{"changes":{"status":[null,"doing"]},"kind":"set"}]"#);
    }
}
