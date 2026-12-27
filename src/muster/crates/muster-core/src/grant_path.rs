//! The folders a local grant names (ADR 0004), as the granting device writes
//! them. The daemon resolves a folder before it is granted and before a
//! request is checked; a spelling these rules refuse is never matched.

/// Whether `path` is absolute and normalized on this system, so that comparing
/// text compares folders.
pub(crate) fn normalized_absolute(path: &str) -> bool {
    if cfg!(windows) {
        windows(path)
    } else {
        posix(path)
    }
}

/// Whether `directory` is `root` or lies below it, both normalized.
pub(crate) fn within(directory: &str, root: &str) -> bool {
    directory == root
        || directory
            .strip_prefix(root)
            .is_some_and(|rest| rest.starts_with(std::path::MAIN_SEPARATOR))
}

fn posix(path: &str) -> bool {
    path.starts_with('/')
        && (path == "/"
            || (!path.ends_with('/')
                && path[1..]
                    .split('/')
                    .all(|part| !part.is_empty() && part != "." && part != "..")))
        && !path.contains('\0')
}

/// A folder below the root of a drive: `C:\work`. A drive's root, a path
/// relative to a drive (`C:work`, `\work`), a share and a verbatim path
/// (`\\?\C:\work`) are refused, and so is a name Win32 would read as another
/// one: with a slash, a stream (`a:b`), a wildcard, or a dot or space at its
/// end, `.` and `..` among them.
fn windows(path: &str) -> bool {
    let b = path.as_bytes();
    b.len() > 3
        && b[0].is_ascii_alphabetic()
        && b[1..3] == *b":\\"
        && path[3..].split('\\').all(|part| {
            !part.is_empty()
                && !part.ends_with(['.', ' '])
                && !part
                    .chars()
                    .any(|c| c < ' ' || matches!(c, '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_windows_folder_is_a_plain_path_below_a_drive() {
        for path in [
            r"C:\work",
            r"d:\Example Projects\app.v2",
            r"D:\work\.config\..hidden",
            r"C:\工作\項目",
        ] {
            assert!(windows(path), "{path}");
        }
        for path in [
            "",
            "C:",
            r"C:\",
            "C:work",
            "C:work\\app",
            r"\work",
            "/work",
            "C:/work",
            r"C:\work/app",
            r"C:\work\",
            r"C:\\work",
            r"C:\work\\app",
            r"C:\work\.",
            r"C:\work\..",
            r"C:\work\..\other",
            r"C:\work\.\app",
            r"C:\work.",
            r"C:\work \app",
            r"C:\work:stream",
            r"C:\work\*",
            "C:\\work\0",
            r"\\server\share\work",
            r"\\?\C:\work",
            r"\\?\UNC\server\share\work",
            r"\\.\C:\work",
            r"\??\C:\work",
            r"1:\work",
            "é:\\work",
            r"work\app",
        ] {
            assert!(!windows(path), "{path:?}");
        }
    }

    #[test]
    fn a_posix_folder_has_no_empty_or_dot_part() {
        for path in ["/", "/work", "/work/.config/app"] {
            assert!(posix(path), "{path}");
        }
        for path in [
            "",
            "work",
            "/work/",
            "//work",
            "/work//app",
            "/work/.",
            "/work/../other",
            "/work\0",
            r"C:\work",
        ] {
            assert!(!posix(path), "{path:?}");
        }
    }

    #[test]
    fn this_systems_rule_accepts_the_folders_it_names() {
        let (root, below, beside) = if cfg!(windows) {
            (r"C:\work", r"C:\work\app", r"C:\workshop")
        } else {
            ("/work", "/work/app", "/workshop")
        };
        assert!([root, below, beside].into_iter().all(normalized_absolute));
        assert!(within(root, root) && within(below, root));
        assert!(!within(beside, root) && !within(root, below));
        // The other system's spelling is no folder here.
        let foreign = if cfg!(windows) { "/work" } else { r"C:\work" };
        assert!(!normalized_absolute(foreign));
    }
}
