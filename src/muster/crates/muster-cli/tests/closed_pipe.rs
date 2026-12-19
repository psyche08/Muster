//! The command's output to a reader that has gone away, as in
//! `muster info | head -1`.
#![cfg(unix)]

use std::process::{Command, Stdio};

#[test]
fn output_to_a_closed_pipe_ends_quietly() {
    // `schema` needs no daemon, and its 100 KiB do not fit in a pipe, so the
    // write is still waiting when the reader goes.
    let mut child = Command::new(env!("CARGO_BIN_EXE_muster"))
        .arg("schema")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdout.take());
    let out = child.wait_with_output().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{:?}: {stderr}", out.status);
    assert!(stderr.is_empty(), "{stderr}");
}
