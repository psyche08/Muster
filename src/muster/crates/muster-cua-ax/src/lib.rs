//! Cua Driver's Accessibility core inside Muster (ADR 0024 §4): how a
//! Chromium app is asked for its web content, how a covered window's page is
//! brought up to date, which menus may be read, and how a request to a
//! blocked app is bounded.
//!
//! `ax/` holds upstream's files (UPSTREAM.md) and `ax::facade`, the only way
//! in; `shim` the few names they need from the rest of the driver. Nothing here
//! activates an app, raises a window, posts input or reads the screen, and
//! nothing decides whether an app may be read or written: that is
//! `muster_agent::ax_agent` and musterd.
#![cfg(target_os = "macos")]

mod ax;
mod shim;

use shim::{apps, browser, input, permissions, windows};

pub use ax::facade::{
    capture, Attributes, CaptureError, Delivered, Element, NotSent, Status, Window, READ_TIMEOUT,
};
