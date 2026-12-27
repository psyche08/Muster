//! Local folder paths in the form people and other programs write them
//! (ADR 0019).
//!
//! On Windows `std::fs::canonicalize` answers with the verbatim form:
//! `\\?\D:\work` or `\\?\UNC\server\share\work`. Windows accepts it, but
//! nobody writes a folder that way, and it reached session headers, recent
//! folders and the directory an agent was started in. A verbatim path turns
//! off Win32 name parsing, so the plain spelling is used only when parsing
//! it gives back the same file: no reserved device name, no trailing dot or
//! space, no character Win32 would read differently, and short enough for
//! programs that still stop at `MAX_PATH`. Other systems have no such form
//! and keep every path unchanged.
use std::path::{Path, PathBuf};

/// The longest path, in UTF-16 units, that programs limited to `MAX_PATH`
/// (260, the terminating NUL included) still accept.
const MAX_PATH: usize = 259;

/// `std::fs::canonicalize`, then [`plain`].
pub fn canonicalize(path: impl AsRef<Path>) -> std::io::Result<PathBuf> {
    std::fs::canonicalize(path).map(plain)
}

/// `path` without Windows' verbatim prefix when the plain spelling names the
/// same file; otherwise, and on other systems, `path` unchanged.
pub fn plain(path: PathBuf) -> PathBuf {
    if !cfg!(windows) {
        return path;
    }
    match path.to_str().and_then(plain_windows) {
        Some(plain) => PathBuf::from(plain),
        None => path,
    }
}

/// [`plain`] for a path already kept as text, such as a stored session
/// directory.
pub fn plain_text(path: &str) -> String {
    if cfg!(windows) {
        plain_windows(path).unwrap_or_else(|| path.to_owned())
    } else {
        path.to_owned()
    }
}

/// The plain spelling of a verbatim drive or UNC path, or `None` when `path`
/// is not one or Win32 parsing could read the plain spelling differently.
fn plain_windows(path: &str) -> Option<String> {
    let rest = path.strip_prefix(r"\\?\")?;
    let (plain, tail) = if rest
        .get(..4)
        .is_some_and(|p| p.eq_ignore_ascii_case(r"UNC\"))
    {
        let unc = &rest[4..];
        let mut parts = unc.splitn(3, '\\');
        let server = parts.next()?;
        let share = parts.next()?;
        if !ordinary(server) || !ordinary(share) {
            return None;
        }
        (format!(r"\\{unc}"), parts.next().unwrap_or_default())
    } else {
        let b = rest.as_bytes();
        if b.len() < 3 || !b[0].is_ascii_alphabetic() || b[1] != b':' || b[2] != b'\\' {
            return None;
        }
        (rest.to_owned(), &rest[3..])
    };
    let names = tail.strip_suffix('\\').unwrap_or(tail);
    let ordinary_names = names.is_empty() || names.split('\\').all(ordinary);
    (ordinary_names && plain.encode_utf16().count() <= MAX_PATH).then_some(plain)
}

/// Whether Win32 parsing keeps `name` as it is: not empty, `.` or `..`, no
/// trailing dot or space, no character it treats specially, and not a
/// device name such as `NUL` or `com1.txt`.
fn ordinary(name: &str) -> bool {
    if name.is_empty() || name.ends_with(['.', ' ']) {
        return false;
    }
    if name
        .chars()
        .any(|c| c < ' ' || matches!(c, '<' | '>' | ':' | '"' | '/' | '|' | '?' | '*'))
    {
        return false;
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ');
    let device = |prefix: &str| {
        stem.len() > prefix.len()
            && stem.is_char_boundary(prefix.len())
            && stem[..prefix.len()].eq_ignore_ascii_case(prefix)
            && matches!(
                &stem[prefix.len()..],
                "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
    };
    let reserved = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"]
        .iter()
        .any(|d| stem.eq_ignore_ascii_case(d));
    !reserved && !device("COM") && !device("LPT")
}

#[cfg(test)]
pub(crate) mod fixture {
    /// An absolute path where the test runs: `/srv/work` here, `C:\srv\work`
    /// on Windows, where a path without a drive is not absolute.
    pub(crate) fn absolute(path: &str) -> String {
        if cfg!(windows) {
            format!("C:{}", path.replace('/', r"\"))
        } else {
            path.to_owned()
        }
    }

    /// `state` with every text that starts with `/` as [`absolute`] writes it.
    pub(crate) fn absolute_json(state: serde_json::Value) -> serde_json::Value {
        use serde_json::Value;
        match state {
            Value::String(text) if text.starts_with('/') => absolute(&text).into(),
            Value::Array(items) => items.into_iter().map(absolute_json).collect(),
            Value::Object(fields) => fields
                .into_iter()
                .map(|(key, value)| (key, absolute_json(value)))
                .collect(),
            other => other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verbatim_paths_are_written_plainly_when_that_names_the_same_file() {
        let plain = |p: &str| plain_windows(p);
        assert_eq!(
            plain(r"\\?\D:\Projects\Muster").as_deref(),
            Some(r"D:\Projects\Muster")
        );
        assert_eq!(plain(r"\\?\c:\").as_deref(), Some(r"c:\"));
        assert_eq!(
            plain(r"\\?\UNC\server\share\work").as_deref(),
            Some(r"\\server\share\work")
        );
        assert_eq!(
            plain(r"\\?\unc\server\share").as_deref(),
            Some(r"\\server\share")
        );
        assert_eq!(
            plain(r"\\?\D:\项目\Muster").as_deref(),
            Some(r"D:\项目\Muster")
        );
        assert_eq!(
            plain(r"\\?\D:\notes.v2\COMMON\console").as_deref(),
            Some(r"D:\notes.v2\COMMON\console")
        );

        // Already plain, or not a drive or share.
        for kept in [
            r"D:\Projects\Muster",
            "/workspace/muster",
            r"\\server\share",
            r"\\?\Volume{0f1e2d3c-0000-0000-0000-000000000000}\work",
            r"\\?\GLOBALROOT\Device\HarddiskVolume1",
            r"\\?\D:",
            r"\\?\UNC\server",
            r"\\?\UNC\\share",
        ] {
            assert_eq!(plain(kept), None, "{kept}");
        }

        // Names Win32 parsing would change or read as a device.
        for kept in [
            r"\\?\D:\work\NUL",
            r"\\?\D:\work\con.txt",
            r"\\?\D:\work\Com1",
            r"\\?\D:\work\lpt9.log",
            r"\\?\D:\work\COM²",
            r"\\?\D:\work\conout$",
            r"\\?\D:\work\trailing.",
            r"\\?\D:\work\trailing ",
            r"\\?\D:\work\..\other",
            r"\\?\D:\work\.\here",
            r"\\?\D:\work\\double",
            r"\\?\D:\work\a/b",
            r"\\?\D:\work\stream:data",
            r"\\?\UNC\server\nul\work",
        ] {
            assert_eq!(plain(kept), None, "{kept}");
        }

        // Too long for programs that stop at MAX_PATH.
        let fits = format!(r"\\?\D:\{}", "a".repeat(MAX_PATH - 3));
        assert_eq!(plain(&fits).map(|p| p.len()), Some(MAX_PATH));
        let long = format!(r"\\?\D:\{}", "a".repeat(MAX_PATH - 2));
        assert_eq!(plain(&long), None);
    }

    #[test]
    fn only_windows_rewrites_a_path() {
        let verbatim = r"\\?\D:\Projects\Muster";
        let expected = if cfg!(windows) {
            r"D:\Projects\Muster"
        } else {
            verbatim
        };
        assert_eq!(plain_text(verbatim), expected);
        assert_eq!(plain(PathBuf::from(verbatim)), PathBuf::from(expected));
        assert_eq!(plain_text("/workspace/muster"), "/workspace/muster");
    }

    #[test]
    fn canonical_folders_carry_no_verbatim_prefix() {
        let dir = std::env::temp_dir();
        let canonical = canonicalize(&dir).unwrap();
        let text = canonical.to_str().unwrap();
        assert!(!text.starts_with(r"\\?\"), "{text}");
        assert!(canonical.is_absolute() && canonical.is_dir());
        assert_eq!(
            std::fs::canonicalize(&canonical).unwrap(),
            std::fs::canonicalize(&dir).unwrap()
        );
        if !cfg!(windows) {
            assert_eq!(canonical, std::fs::canonicalize(&dir).unwrap());
        }
    }
}
