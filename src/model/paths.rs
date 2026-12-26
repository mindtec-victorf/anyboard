use std::path::{Component, Path, PathBuf};

/// Returns `p` with a leading `~` or `~/` replaced by the user's home directory (`HOME`, or `USERPROFILE` on Windows); in a Windows build started from WSL (`DEVBOARD_WSL_DISTRO` set) an absolute POSIX path becomes its Windows form (see `from_wsl`); other paths are returned unchanged.
pub fn expand_user(p: &str) -> PathBuf {
    if cfg!(windows) {
        if let Some(w) = from_wsl(p, std::env::var("DEVBOARD_WSL_DISTRO").ok().as_deref()) {
            return w;
        }
    }
    if p == "~" || p.starts_with("~/") || p.starts_with("~\\") {
        if let Some(h) = home_dir() {
            return if p.len() == 1 { h } else { h.join(&p[2..]) };
        }
    }
    PathBuf::from(p)
}

/// Returns the user's home directory from `HOME`, else `USERPROFILE`, else None.
pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .or_else(|| std::env::var_os("USERPROFILE").filter(|h| !h.is_empty()))
        .map(PathBuf::from)
}

/// Returns the absolute form of `p` without requiring it to exist: `~` is expanded and a WSL path translated (see `expand_user`), a relative path is joined to `cwd`, the longest existing prefix is canonicalised (symlinks resolved) and the remaining components are appended with `.` dropped and `..` removing the previous component.
pub fn resolve_path(p: &str, cwd: &Path) -> PathBuf {
    let expanded = expand_user(p);
    let abs = if expanded.is_absolute() { expanded } else { cwd.join(expanded) };
    let mut lexical = PathBuf::new();
    for c in abs.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                lexical.pop();
            }
            other => lexical.push(other.as_os_str()),
        }
    }
    let mut existing = lexical.clone();
    let mut rest: Vec<std::ffi::OsString> = Vec::new();
    loop {
        if let Ok(real) = std::fs::canonicalize(&existing) {
            let mut out = strip_verbatim(real);
            for part in rest.iter().rev() {
                out.push(part);
            }
            return out;
        }
        match existing.file_name() {
            Some(name) => {
                rest.push(name.to_os_string());
                existing.pop();
            }
            None => return lexical,
        }
    }
}

/// Returns `p` without the Windows verbatim prefix that `canonicalize` adds: `\\?\C:\x` becomes `C:\x` and `\\?\UNC\server\share\x` becomes `\\server\share\x`; other paths are returned unchanged.
pub fn strip_verbatim(p: PathBuf) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\") {
        return match rest.strip_prefix("UNC\\") {
            Some(unc) => PathBuf::from(format!(r"\\{unc}")),
            None => PathBuf::from(rest),
        };
    }
    p
}

/// Returns whether `child` equals `parent` or lies inside it, comparing whole path components (case-insensitively on Windows), so `/x/proj` does not contain `/x/project`.
pub fn is_within(child: &Path, parent: &Path) -> bool {
    let norm = |p: &Path| -> Vec<String> {
        p.components()
            .map(|c| {
                let s = c.as_os_str().to_string_lossy().into_owned();
                if cfg!(windows) { s.to_lowercase() } else { s }
            })
            .collect()
    };
    let (c, p) = (norm(child), norm(parent));
    c.len() >= p.len() && c[..p.len()] == p[..]
}

/// Returns path `p` as the shell of the caller takes it, with forward slashes: in a Windows build started from WSL (`distro` set) `C:\rest` becomes `/mnt/c/rest` and `\\wsl.localhost\<distro>\rest` becomes `/rest`.
pub fn in_shell(p: &Path, distro: Option<&str>) -> String {
    let p = p.to_string_lossy().replace('/', "\\");
    let p = p.strip_prefix(r"\\?\").unwrap_or(&p);
    let slashed = |s: &str| s.replace('\\', "/");
    let Some(distro) = distro.filter(|d| !d.is_empty()) else { return slashed(p) };
    if let Some(rest) = p.strip_prefix(&format!(r"\\wsl.localhost\{distro}\")) {
        return format!("/{}", slashed(rest));
    }
    match p.split_once(r":\") {
        Some((drive, rest)) if drive.len() == 1 => format!("/mnt/{}/{}", drive.to_ascii_lowercase(), slashed(rest)),
        _ => slashed(p),
    }
}

/// Returns the Windows form of the WSL path `p` for the distro `distro`: `/mnt/<drive>/rest` becomes `<DRIVE>:\rest`, any other absolute POSIX path becomes `\\wsl.localhost\<distro>\rest`; None when `distro` is None or empty, or `p` does not start with `/`.
pub fn from_wsl(p: &str, distro: Option<&str>) -> Option<PathBuf> {
    let distro = distro.filter(|d| !d.is_empty())?;
    let rest = p.strip_prefix('/')?;
    let mut parts = rest.split('/').filter(|s| !s.is_empty());
    if parts.next() == Some("mnt") {
        if let Some(drive) = parts.next().filter(|d| d.len() == 1 && d.chars().all(|c| c.is_ascii_alphabetic())) {
            return Some(PathBuf::from(format!(r"{}:\{}", drive.to_ascii_uppercase(), parts.collect::<Vec<_>>().join("\\"))));
        }
    }
    Some(PathBuf::from(format!(r"\\wsl.localhost\{distro}\{}", rest.replace('/', "\\"))))
}

#[cfg(test)]
mod tests {
    use super::{from_wsl, in_shell};

    #[test]
    fn a_path_is_told_as_the_shell_takes_it() {
        let p = |p: &str, distro| in_shell(std::path::Path::new(p), distro);
        assert_eq!(p(r"C:\Users\Ana\1.md", None), "C:/Users/Ana/1.md");
        assert_eq!(p(r"C:\Users\Ana\1.md", Some("Ubuntu")), "/mnt/c/Users/Ana/1.md");
        assert_eq!(p(r"\\wsl.localhost\Ubuntu\home\ana\1.md", Some("Ubuntu")), "/home/ana/1.md");
        assert_eq!(p("/home/ana/1.md", None), "/home/ana/1.md");
    }

    use std::path::PathBuf;

    /// Checks that WSL paths become Windows paths: a drive under /mnt, a Linux path with a space, a bare drive, and the cases that are left alone (relative, no distro, already Windows).
    #[test]
    fn posix_paths_translate_on_windows() {
        assert_eq!(from_wsl("/mnt/c/Users/Ana/x.md", Some("Ubuntu")), Some(PathBuf::from(r"C:\Users\Ana\x.md")));
        assert_eq!(from_wsl("/home/a b/x", Some("Ubuntu")), Some(PathBuf::from(r"\\wsl.localhost\Ubuntu\home\a b\x")));
        assert_eq!(from_wsl("/mnt/c", Some("Ubuntu")), Some(PathBuf::from(r"C:\")));
        assert_eq!(from_wsl("rel/x", Some("Ubuntu")), None);
        assert_eq!(from_wsl("/home/a", None), None);
        assert_eq!(from_wsl(r"C:\x", Some("Ubuntu")), None);
    }
}
