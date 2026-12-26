//! Cua Driver's Accessibility core and the way into it. `batch`,
//! `bindings`, `enablement`, `menu_reads` and `responsiveness` are upstream's
//! files with the changes UPSTREAM.md lists and nothing else; `facade` and
//! this file are Muster's.

/// Upstream's own style, and code for callers Muster does not have.
macro_rules! upstream {
    ($($name:ident)*) => { $(
        #[allow(clippy::all, dead_code)]
        pub(crate) mod $name;
    )* };
}
upstream! { batch bindings enablement menu_reads responsiveness }

pub(crate) mod facade;

/// Upstream raises its own windows on the AppKit main queue here. Muster
/// raises none: every such call fails before it reaches an app.
pub(crate) mod main_thread {
    pub(crate) struct Refused;

    pub(crate) fn run_ax_mutation<T: Send + 'static>(
        _pid: i32,
        _timeout: std::time::Duration,
        _raise: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, Refused> {
        Err(Refused)
    }
}

/// Upstream maps an element to its WindowServer window here, for pointer and
/// global keyboard input. Muster sends neither, so no window is ever found.
pub(crate) mod exact_target {
    pub(crate) struct AxWindowId;

    pub(crate) unsafe fn owning_window_id(
        _element: super::bindings::AXUIElementRef,
    ) -> Option<AxWindowId> {
        None
    }
}
