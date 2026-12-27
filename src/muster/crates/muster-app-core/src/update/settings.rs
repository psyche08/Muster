//! Settings navigation (archived ADR 0436 §9): which Settings page the shell shows.
//!
//! Rust is the source. `OpenSettings` comes from the panel's buttons that
//! raise the main window and from the shell's own sidebar; each one sets
//! `ViewModel.settings_section` with a new id, and the shell selects the
//! page once per id, so the same page asked twice in a row is still two
//! requests and nothing needs a reset when the page is left.

#[cfg(test)]
mod tests;

use super::*;
use muster_proto::app::SettingsSection;

/// Shows a Settings page: sets the one-shot `settings_section` and, unless
/// Settings is already the screen, goes there. A page this core does not
/// show falls back to no choice,
/// which shows General on macOS and the list on iOS.
pub(super) fn open(state: &mut State, ctx: &Ctx, open: app::OpenSettings) {
    let section = match open.section() {
        // Keep the gateway section's wire value for Agent. Both old links
        // open the same page, which also holds the translation languages
        // where the app offers them.
        SettingsSection::LlmApi | SettingsSection::AxAgent => {
            if cfg!(any(target_os = "ios", target_os = "macos"))
                || !state.embedded
                    && (cfg!(windows)
                        || state.translation.view.supported
                        || state.ax_agent.supported)
            {
                SettingsSection::LlmApi
            } else {
                SettingsSection::Unspecified
            }
        }
        SettingsSection::Displays if !super::monitors::shown(state) => SettingsSection::Unspecified,
        SettingsSection::SharedMacs if !super::desk::shown(state) => SettingsSection::Unspecified,
        // Older launchers link to the former relay-only page. The Windows app
        // still has a page of that kind.
        SettingsSection::Network if !cfg!(windows) => SettingsSection::General,
        section => section,
    };
    let id = state
        .settings_section
        .as_ref()
        .map_or(0, |target| target.id)
        + 1;
    state.settings_section = Some(app::SettingsTarget {
        section: section as i32,
        id,
    });
    if state.screen != Screen::Settings {
        super::intent_navigate(
            state,
            ctx,
            app::Navigate {
                screen: Screen::Settings as i32,
                ..Default::default()
            },
        );
    }
}
