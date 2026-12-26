//! The vendored files are upstream's plus the recorded patch (UPSTREAM.md).
#![cfg(unix)]

use std::process::Command;

#[test]
fn every_change_to_an_upstream_file_is_in_the_patch() {
    let script = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../scripts/check-cua-upstream.sh"
    );
    let checked = Command::new("sh").arg(script).output().unwrap();
    assert!(checked.status.success(), "{checked:?}");
}
