//! Which build this is: the source commit build.rs compiled in, and the
//! release version of the installed package. Display only; never an
//! authorization or compatibility input.

/// `git rev-parse --short HEAD` when compiled; "unknown" outside a checkout.
pub const COMMIT: &str = env!("MUSTER_GIT_COMMIT");

/// The installed package's version (Velopack's `sq.version` beside the
/// executable), the enclosing macOS app version, or the standalone crate version.
pub fn installed_version() -> String {
    if let Some(version) = option_env!("MUSTER_WINDOWS_VERSION") {
        return version.to_owned();
    }
    std::env::current_exe()
        .ok()
        .and_then(|exe| {
            let packaged = std::fs::read_to_string(exe.with_file_name("sq.version"))
                .ok()
                .and_then(|manifest| package_version(&manifest));
            #[cfg(target_os = "macos")]
            let packaged = packaged.or_else(|| mac_app_version(&exe));
            packaged
        })
        .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string())
}

#[cfg(target_os = "macos")]
fn mac_app_version(executable: &std::path::Path) -> Option<String> {
    use core_foundation::{bundle::CFBundle, string::CFString, url::CFURL};

    let bundle_path = executable.parent()?.parent()?.parent()?;
    if !executable.ends_with("Contents/MacOS/musterd") || bundle_path.extension()? != "app" {
        return None;
    }
    let bundle = CFBundle::new(CFURL::from_path(bundle_path, true)?)?;
    let info = bundle.info_dictionary();
    let version = info.find(&CFString::new("CFBundleShortVersionString"))?;
    checked_version(&version.downcast::<CFString>()?.to_string())
}

/// `<version>…</version>` of a Velopack nuspec manifest.
fn package_version(manifest: &str) -> Option<String> {
    let start = manifest.find("<version>")? + "<version>".len();
    let end = start + manifest[start..].find("</version>")?;
    checked_version(manifest[start..end].trim())
}

fn checked_version(version: &str) -> Option<String> {
    (!version.is_empty()
        && version.len() <= 64
        && version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || ".-+".contains(c)))
    .then(|| version.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn local_install_reads_the_enclosing_app_version() {
        let dir = tempfile::tempdir().unwrap();
        let contents = dir.path().join("Example.app/Contents");
        std::fs::create_dir_all(contents.join("MacOS")).unwrap();
        std::fs::write(
            contents.join("Info.plist"),
            r#"<plist version="1.0"><dict><key>CFBundleShortVersionString</key><string>1.2.3</string></dict></plist>"#,
        )
        .unwrap();
        assert_eq!(
            mac_app_version(&contents.join("MacOS/musterd")).as_deref(),
            Some("1.2.3")
        );
        assert_eq!(mac_app_version(&dir.path().join("musterd")), None);
    }

    #[test]
    fn reads_the_velopack_package_version() {
        let manifest = r#"<?xml version="1.0" encoding="utf-8"?>
<package><metadata><id>Muster</id><version>1.0.20</version><channel>osx-arm64</channel></metadata></package>"#;
        assert_eq!(package_version(manifest).as_deref(), Some("1.0.20"));
        assert_eq!(package_version("<version> </version>"), None);
        assert_eq!(package_version("<version>1.0<b></version>"), None);
        assert_eq!(package_version(r#"<?xml version="1.0"?>"#), None);
        assert!(!COMMIT.is_empty());
    }
}
