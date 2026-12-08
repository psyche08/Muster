//! LocalSystem helper started by the `MusterStream` service (ADR 0397).
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod helper;

#[cfg(windows)]
fn main() {
    let code = match helper::run(std::env::args_os().skip(1).collect()) {
        Ok(()) => 0,
        Err(_) => 1,
    };
    std::process::exit(code);
}

#[cfg(not(windows))]
fn main() {
    eprintln!("The secure surface helper requires Windows.");
    std::process::exit(1);
}
