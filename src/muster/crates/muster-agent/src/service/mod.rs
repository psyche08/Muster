//! `AgentService`'s methods, one module per concern (ADR 0341). The struct
//! and its state stay at the crate root, so every module reads the same
//! private fields.

mod chats;
mod cloud;
mod control;
mod controllers;
#[cfg(target_os = "macos")]
mod end_process;
mod files;
mod history;
mod interactions;
mod lifecycle;
mod poll;
mod prediction;
mod projection;
mod runtime;
mod scan;
mod titles;
mod watch;

#[cfg(target_os = "macos")]
pub use end_process::EndDeps;
