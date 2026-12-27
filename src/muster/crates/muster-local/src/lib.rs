//! Local transports for the current desktop user, and the choices for this PC
//! that an administrator makes.
#[cfg(unix)]
pub use tokio::net::UnixListener as Listener;
#[cfg(unix)]
pub async fn connect(path: &std::path::Path) -> std::io::Result<tokio::net::UnixStream> {
    tokio::net::UnixStream::connect(path).await
}
#[cfg(windows)]
pub mod admin_switch;
#[cfg(windows)]
mod pipe;
#[cfg(windows)]
pub use pipe::{
    Listener, account_user_sid, connect, connect_named_pipe_owned_by, connect_to_owner,
    create_private_directory, process_user_sid,
};
