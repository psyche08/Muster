#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    muster_app_core::desktop_update::msi::service::run()
}

#[cfg(not(windows))]
fn main() {}
