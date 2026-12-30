//! The executable chooses the product at startup. Neither an Intent nor
//! the untrusted installation manifest can select another feed or key.
use super::{Error, LocationContext, auto_locate_app_manifest, startup};
use velopack::{bundle::Manifest, locator::VelopackLocator};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Product {
    Muster,
    Gpui,
}

impl Product {
    pub(super) fn id(self) -> &'static str {
        match self {
            Self::Muster => "Muster",
            Self::Gpui => "MusterGPUI",
        }
    }

    pub(super) fn channel(self) -> &'static str {
        match (self, std::env::consts::OS, std::env::consts::ARCH) {
            (Self::Muster, "macos", "aarch64") => "osx-arm64",
            (Self::Muster, "macos", "x86_64") => "osx-x64",
            (Self::Muster, "windows", "aarch64") => "win-arm64",
            (Self::Muster, "windows", "x86_64") => "win-x64",
            (Self::Gpui, "macos", "aarch64") => "gpui-osx-arm64",
            (Self::Gpui, "macos", "x86_64") => "gpui-osx-x64",
            (Self::Gpui, "windows", "x86_64") => "gpui-win-x64",
            _ => "unsupported",
        }
    }

    pub(super) fn matches_manifest(self, manifest: &Manifest) -> bool {
        self.channel() != "unsupported"
            && manifest.id == self.id()
            && manifest.channel == self.channel()
            && (self != Self::Gpui || manifest.main_exe == GPUI_EXE)
    }
}

#[cfg(target_os = "macos")]
const GPUI_EXE: &str = "Contents/MacOS/muster-gpui";
#[cfg(windows)]
const GPUI_EXE: &str = "muster-gpui.exe";

pub(super) fn gpui_locator() -> Result<VelopackLocator, Error> {
    let locator = auto_locate_app_manifest(LocationContext::FromCurrentExe)?;
    #[cfg(target_os = "macos")]
    let exe = locator.get_root_dir().join(GPUI_EXE);
    #[cfg(windows)]
    let exe = locator.get_current_bin_dir().join(GPUI_EXE);
    #[cfg(windows)]
    if locator.get_is_msi_install() || !locator.get_is_portable() {
        return Err(Error::NotInstalled(
            "expected portable GPUI installation".into(),
        ));
    }
    if !Product::Gpui.matches_manifest(&locator.get_manifest())
        || !locator.get_update_path().is_file()
        || exe.canonicalize()? != std::env::current_exe()?.canonicalize()?
    {
        return Err(Error::NotInstalled(
            "GPUI package does not match this executable".into(),
        ));
    }
    Ok(locator)
}

/// Display only. Check and apply independently locate the running binary.
pub fn gpui_version() -> Option<&'static str> {
    static VERSION: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    VERSION
        .get_or_init(|| {
            gpui_locator()
                .ok()
                .map(|p| p.get_manifest_version().to_string())
        })
        .as_deref()
}

/// Avoid even Velopack's cached-package cleanup for a different installation.
pub fn startup_gpui() {
    if gpui_version().is_some() {
        startup()
    }
}
