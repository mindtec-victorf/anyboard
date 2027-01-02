use std::time::Duration;

pub const PAGE: &str = "https://github.com/mindtec-victorf/anyboard/releases/latest";

/// Returns the newest published version when it is above the running one, as `1.24.0`. It asks only which version the release page points to and sends nothing about the person or their boards. None when there is none, when the page does not answer within 10 seconds or when `DEVBOARD_NO_UPDATE` is set to anything but `0`.
pub fn newer() -> Option<String> {
    if std::env::var("DEVBOARD_NO_UPDATE").is_ok_and(|v| !v.is_empty() && v != "0") {
        return None;
    }
    let http: ureq::Agent = crate::login::client().timeout_global(Some(Duration::from_secs(10))).max_redirects(0).max_redirects_will_error(false).build().into();
    let answer = http.get(PAGE).call().ok()?;
    above(answer.headers().get("location")?.to_str().ok()?, env!("CARGO_PKG_VERSION"))
}

/// Returns the version of the release address `url` (`…/tag/v1.24.0`) when it is three numbers and above `current`.
fn above(url: &str, current: &str) -> Option<String> {
    let version = url.rsplit_once("/tag/v")?.1;
    (numbers(version)? > numbers(current)?).then(|| version.to_string())
}

/// Returns the three numbers of version `v`, None when it is anything else.
fn numbers(v: &str) -> Option<Vec<u32>> {
    v.split('.').map(|n| n.parse().ok()).collect::<Option<Vec<_>>>().filter(|n| n.len() == 3)
}

/// Returns the highest version above `current` among the binaries the plugin launcher downloaded next to this one, `names` being the files of its folder: `devboard-<version>`, with or without `.exe`. A version that is not three numbers does not count, and the part of `current` after a `-` is left out.
pub fn beside(names: impl Iterator<Item = String>, current: &str) -> Option<String> {
    let mine = numbers(current.split('-').next()?)?;
    names.filter_map(|n| n.strip_prefix("devboard-").map(|v| v.trim_end_matches(".exe").to_string())).filter(|v| numbers(v).is_some_and(|n| n > mine)).max_by_key(|v| numbers(v))
}

#[cfg(test)]
mod tests {
    use super::{above, beside};

    #[test]
    fn a_newer_binary_beside_this_one_is_found() {
        let of = |names: &[&str], at: &str| beside(names.iter().map(|n| n.to_string()), at);
        let all = ["devboard-1.9.0.exe", "devboard-1.23.0.exe", "devboard-1.100.0", "devboard-2.0.0-local.1.exe", "versoes-antigas"];
        assert_eq!(of(&all, "1.22.1").as_deref(), Some("1.100.0"));
        assert_eq!(of(&all, "1.20.0-local.2").as_deref(), Some("1.100.0"));
        assert_eq!(of(&all, "1.100.0"), None);
        assert_eq!(of(&[], "1.22.1"), None);
    }

    #[test]
    fn only_a_higher_version_is_new() {
        let at = |v: &str| above(&format!("https://x/releases/tag/v{v}"), "1.22.1");
        assert_eq!(at("1.23.0").as_deref(), Some("1.23.0"));
        assert_eq!(at("1.100.0").as_deref(), Some("1.100.0"));
        for old in ["1.22.1", "1.9.9", "2.0", "2.0.0-rc1", "2.0.0\n"] {
            assert_eq!(at(old), None, "{old}");
        }
        assert_eq!(above("https://x/login", "1.22.1"), None);
    }
}
