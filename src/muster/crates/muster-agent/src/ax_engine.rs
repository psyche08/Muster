//! The Accessibility engine's decisions (ADR 0343). Nothing here reads or
//! drives the OS: the platform adapter reports facts and performs bounded
//! actions, and these modules decide order, pacing and outcome.
pub mod capture;
pub mod controls;
pub mod failure;
pub mod frame;
pub mod host;
pub mod observe;
pub mod plan;
pub mod port;
pub mod question;
pub mod ring;
pub mod settle;
pub mod sidebar;
pub mod surface;
pub mod trust;
