//! This Mac's display brightness as the shells show it (ADR 0432). musterd
//! reports flags in `MonitorsStatus`; the text for them comes from here.

use muster_i18n::t;
use muster_proto::v1;

/// The notice above the display rows, if any. While Flowbar runs with its
/// brightness sync on, musterd writes only what a person asks for.
pub fn notice(status: &v1::MonitorsStatus) -> Option<String> {
    status
        .flowbar_brightness_sync
        .then(|| t!(monitors::FLOWBAR_BRIGHTNESS_SYNC))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flowbar_brightness_sync_has_a_notice() {
        let mut status = v1::MonitorsStatus::default();
        assert_eq!(notice(&status), None);
        status.flowbar_brightness_sync = true;
        assert!(notice(&status).is_some_and(|text| text.contains("Flowbar")));
    }
}
