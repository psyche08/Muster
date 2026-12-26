// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Cua AI, Inc.
// Reduced from Cua Driver's `apps` and `browser::platform` (UPSTREAM.md).

//! The few parts of Cua Driver outside its Accessibility core that the core
//! calls: which processes carry a Chromium engine, and stand-ins for the
//! WindowServer lookups Muster does not make.

/// Which running processes are Chromium apps.
pub(crate) mod apps {
    use std::ffi::c_void;
    use std::path::{Path, PathBuf};

    use core_foundation::{base::TCFType, bundle::CFBundle, string::CFString, url::CFURL};

    /// The executable path of one live pid. `None` when the process has
    /// already exited or its path is not readable.
    fn path_of_pid(pid: i32) -> Option<String> {
        let mut buffer = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
        // SAFETY: the buffer is writable for the length given.
        let length = unsafe {
            libc::proc_pidpath(
                pid,
                buffer.as_mut_ptr().cast::<c_void>(),
                buffer.len() as u32,
            )
        };
        buffer.truncate(usize::try_from(length).ok().filter(|length| *length > 0)?);
        String::from_utf8(buffer).ok()
    }

    /// The innermost `.app` a running executable belongs to: a helper app
    /// inside another app is itself, not the app around it.
    pub(super) fn bundle_root_of_executable(path: &str) -> Option<PathBuf> {
        let at = path.rfind(".app/Contents/MacOS/")?;
        Some(PathBuf::from(&path[..at + ".app".len()]))
    }

    /// Frameworks that put a Chromium web view inside an app bundle.
    const CHROMIUM_RUNTIME_FRAMEWORKS: [&str; 3] = [
        "Chromium Embedded Framework.framework",
        "Electron Framework.framework",
        "MSWebView2.framework",
    ];

    pub(super) fn bundle_has_chromium_runtime(root: &Path) -> bool {
        CHROMIUM_RUNTIME_FRAMEWORKS
            .iter()
            .any(|framework| root.join("Contents/Frameworks").join(framework).exists())
    }

    /// Whether `pid` runs from an app bundle that carries CEF, Electron or
    /// Microsoft's WebView2.
    pub(crate) fn bundles_chromium_runtime(pid: i32) -> bool {
        path_of_pid(pid)
            .and_then(|path| bundle_root_of_executable(&path))
            .is_some_and(|root| bundle_has_chromium_runtime(&root))
    }

    /// The executable's file name. Upstream reads `argv[0]`, which the
    /// process itself chooses; the kernel's path is not its to change.
    pub(crate) fn get_app_name_for_pid(pid: i32) -> Option<String> {
        let path = path_of_pid(pid)?;
        Some(Path::new(&path).file_name()?.to_str()?.to_owned())
    }

    pub(super) fn bundle_id_of(root: &Path) -> Option<String> {
        let info = CFBundle::new(CFURL::from_path(root, true)?)?.info_dictionary();
        let id = info.find(CFString::from_static_string("CFBundleIdentifier"))?;
        // SAFETY: the dictionary owns the value while `info` lives.
        let id = unsafe { core_foundation::base::CFType::wrap_under_get_rule(id.as_CFTypeRef()) };
        crate::ax::bindings::string_of(&id)
    }

    pub(crate) fn bundle_id_for_pid(pid: i32) -> Option<String> {
        bundle_id_of(&bundle_root_of_executable(&path_of_pid(pid)?)?)
    }
}

pub(crate) mod browser {
    pub(crate) mod platform {
        /// Whole words that name a product, in upstream's order of
        /// precedence, and whether its engine is Chromium. A shell such as
        /// Electron comes before the browser its path may also mention.
        const PRODUCTS: &[(&[&str], bool)] = &[
            (&["electron"], true),
            (&["helium"], true),
            (&["firefox"], false),
            (&["safari"], false),
            (&["msedge"], true),
            (&["edgemac"], true),
            (&["edge"], true),
            (&["brave"], true),
            (&["vivaldi"], true),
            (&["opera"], true),
            (&["operasoftware"], true),
            (&["thebrowser", "dia"], true),
            (&["arc"], true),
            (&["chromium"], true),
            (&["chrome"], true),
            // Chromium browsers upstream does not name as products.
            (&["thorium"], true),
            (&["iridium"], true),
            (&["yandex"], true),
            (&["browserclaw"], true),
        ];

        pub(crate) fn is_chromium(name: &str, bundle_id: &str) -> bool {
            let identity = format!("{name} {bundle_id}").to_ascii_lowercase();
            let words: Vec<&str> = identity
                .split(|c: char| !c.is_ascii_alphanumeric())
                .collect();
            PRODUCTS
                .iter()
                .find(|(names, _)| names.iter().all(|name| words.contains(name)))
                .is_some_and(|(_, chromium)| *chromium)
        }
    }
}

pub(crate) mod permissions {
    pub(crate) mod panel {
        /// Upstream turns the AppKit run loop when it is on the main thread.
        /// The AX agent runs on worker threads, where upstream sleeps too.
        pub(crate) fn pump_run_loop_briefly(seconds: f64) {
            std::thread::sleep(std::time::Duration::from_secs_f64(seconds.max(0.0)));
        }
    }
}

pub(crate) mod input {
    pub(crate) mod skylight {
        pub(crate) fn window_parent_id(_window: u32) -> Option<u32> {
            None
        }
    }
}

pub(crate) mod windows {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) struct WindowSpaceView {
        pub(crate) on_current_space: Option<bool>,
        pub(crate) is_on_screen: bool,
    }

    pub(crate) fn window_space_view_by_id(_window: u32) -> Option<WindowSpaceView> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chromium_is_named_by_whole_words_a_shell_before_its_browser() {
        use browser::platform::is_chromium;
        for (name, bundle) in [
            ("Google Chrome", "com.google.Chrome"),
            ("Google Chrome for Testing", "com.google.chrome.for.testing"),
            ("Chromium", "org.chromium.Chromium"),
            ("Microsoft Edge", "com.microsoft.edgemac"),
            ("Arc", "company.thebrowser.Browser"),
            ("Dia", "company.thebrowser.dia"),
            ("Electron", "com.github.Electron"),
        ] {
            assert!(is_chromium(name, bundle), "{name}");
        }
        for (name, bundle) in [
            ("Safari", "com.apple.Safari"),
            ("firefox", "org.mozilla.firefox"),
            ("Search", "com.example.search"),
            ("TextEdit", "com.apple.TextEdit"),
            ("", ""),
        ] {
            assert!(!is_chromium(name, bundle), "{name}");
        }
    }

    #[test]
    fn a_bundle_is_the_innermost_app_and_shows_its_id_and_runtime() {
        let helper = "/A.app/Contents/Frameworks/B Helper.app/Contents/MacOS/B Helper";
        assert_eq!(
            apps::bundle_root_of_executable(helper).unwrap(),
            std::path::Path::new("/A.app/Contents/Frameworks/B Helper.app")
        );
        assert_eq!(apps::bundle_root_of_executable("/usr/bin/true"), None);
        let root = std::path::Path::new("/System/Applications/TextEdit.app");
        assert_eq!(
            apps::bundle_id_of(root).as_deref(),
            Some("com.apple.TextEdit")
        );
        assert!(!apps::bundle_has_chromium_runtime(root));
        let own = std::process::id() as i32;
        assert!(apps::get_app_name_for_pid(own).is_some());
        assert_eq!(apps::bundle_id_for_pid(own), None);
        assert_eq!(apps::get_app_name_for_pid(-1), None);
    }
}
