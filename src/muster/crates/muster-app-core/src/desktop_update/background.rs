//! UpdateMac normally activates the new app. Keep Velopack's apply and
//! exit fence, but let Launch Services reopen an inactive app hidden.
use std::process::{Command, Stdio};
use velopack::locator::VelopackLocator;

// Match Velopack 1.2.158's apply arguments. Paths are positional parameters.
// If the updater failed, reopen the installed bundle to restore the daemon
// without claiming a successful update. After the old GUI exits, -n
// keeps the daemon's shared bundle ID from handling an ordinary reopen.
const APPLY: &str = r#"
opener="$6"
bundle="$4"
if "$1" apply --package "$2" --waitPid "$3" --norestart --root "$4" --packageDir "$5"; then
    shift 6
    exec "$opener" -n -g -j "$bundle" --args --muster-updated "$@"
fi
shift 6
if [ "$#" -gt 0 ]; then exec "$opener" -n -g -j "$bundle" --args "$@"; fi
exec "$opener" -n -g -j "$bundle"
"#;

pub(super) fn install(
    locator: &VelopackLocator,
    file: &str,
    product: super::Product,
    menu_bar: bool,
) -> Result<(), String> {
    let packages = locator.get_packages_dir();
    let updater = locator.get_update_path();
    Command::new("/bin/sh")
        .args(["-c", APPLY, "muster-update"])
        .arg(&updater)
        .arg(packages.join(file))
        .arg(std::process::id().to_string())
        .arg(locator.get_root_dir())
        .arg(packages)
        .arg("/usr/bin/open")
        .args((product == super::Product::Gpui).then_some("--muster-background"))
        .args(menu_bar.then_some("--menu-bar"))
        .current_dir(updater.parent().expect("UpdateMac is inside the bundle"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|error| error.to_string())
}

#[test]
fn background_install_waits_for_apply_and_never_activates() {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir().unwrap();
    let stub = temp.path().join("fake updater");
    std::fs::write(
        &stub,
        "#!/bin/sh\nprintf '<%s>' \"$@\"\nif [ \"$1\" = apply ]; then exit \"$status\"; fi\n",
    )
    .unwrap();
    std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o700)).unwrap();
    for (status, viewer, suffix) in [
        ("0", false, "<--args><--muster-updated>"),
        ("1", false, ""),
        (
            "0",
            true,
            "<--args><--muster-updated><--muster-background><--menu-bar>",
        ),
        ("1", true, "<--args><--muster-background><--menu-bar>"),
    ] {
        let output = Command::new("/bin/sh")
            .args(["-c", APPLY, "test"])
            .arg(&stub)
            .args(["one file", "15", "/Apps/My App.app", "a dir"])
            .arg(&stub)
            .args(
                viewer
                    .then_some(["--muster-background", "--menu-bar"])
                    .into_iter()
                    .flatten(),
            )
            .env("status", status)
            .output()
            .unwrap();
        assert!(output.status.success());
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            format!(
                "<apply><--package><one file><--waitPid><15><--norestart><--root></Apps/My App.app><--packageDir><a dir><-n><-g><-j></Apps/My App.app>{suffix}"
            )
        );
    }
}
