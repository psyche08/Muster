//! macOS: Core Graphics session state, sleep, wake and session signals, the
//! display monitors helper and its client, the desk pasteboard helper and its
//! client, Flowbar's brightness sync, the HID input counter, code signature checks, Accessibility control, the
//! Secure Enclave signer, the NetHelper XPC client, and the network
//! interfaces and kernel events the desk lanes bind to.

pub mod app_keys;
pub mod ax;
pub mod ax_agent;
mod ax_capture;
mod ax_port;
pub mod blackout;
pub mod bundle;
pub mod codesign;
mod cua_ax;
pub mod desk_input;
pub mod events;
pub mod flowbar;
pub mod ghostty;
mod handoff;
pub mod hidden_launch;
pub mod input;
pub mod keychain;
pub mod local_socket;
pub mod lock;
pub mod monitors_client;
pub mod monitors_helper;
pub mod native_app;
pub mod native_chat;
pub mod native_discovery;
pub mod nethelper;
pub mod netif;
pub mod notice;
pub mod orca_terminal;
pub mod pasteboard;
pub mod pasteboard_client;
pub mod procs;
pub mod remote_display;
pub mod screen_recording;
#[cfg(feature = "sep")]
pub mod sep;
pub mod session_signals;
mod session_window;
pub mod terminal_process;
pub mod terminate;

mod cover;
pub mod locked_use;

pub mod automation;

pub mod native_create;

pub mod navigation_restore;
