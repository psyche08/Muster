//! The phone update reminder's reducer steps (ADR 0417, ADR 0535): ask the
//! download page at launch and on return to the foreground, show the dialog,
//! and open the page, or on HarmonyOS the system's installer, if the person
//! chooses to update.
use super::*;
use crate::app_update::{Release, local_day, now_secs};

pub(super) fn launch(state: &mut State, ctx: &Ctx) {
    let now = now_secs();
    if !state.app_update.should_check(now) {
        return;
    }
    let Some(platform) = state.app_update.platform else {
        return;
    };
    let own_version = state.app_update.own_version;
    state.app_update.begin_check(now);
    spawn(ctx, async move {
        Msg::AppUpdateChecked(crate::app_update::fetch(platform, own_version).await)
    });
}

pub(super) fn checked(state: &mut State, result: Result<Release, String>) {
    let today = local_day(now_secs() as i64);
    if state.app_update.checked(result, today) {
        log::info!("update reminder shown");
    }
}

pub(super) fn action(state: &mut State, ctx: &Ctx, action: app::AppUpdateAction) {
    let Ok(action) = app::app_update_action::Action::try_from(action.action) else {
        return;
    };
    let Some(open) = state.app_update.answer(action) else {
        return;
    };
    let kind = match open.fallback {
        Some(_) => EffectKind::InstallUpdate,
        None => EffectKind::Other,
    };
    let id = effect(
        state,
        ctx,
        kind,
        app::effect::Ef::OpenUrl(app::OpenUrl { url: open.url }),
    );
    if let Some(page) = open.fallback {
        state.app_update.opening(id, page);
    }
}

/// The shell's answer to opening the HarmonyOS installer link (ADR 0535): if
/// the system could not open it, the release page opens instead.
pub(super) fn install_opened(state: &mut State, ctx: &Ctx, id: u64, result: &app::EffectResult) {
    let Some(url) = state.app_update.install_opened(id, result.ok) else {
        return;
    };
    log::info!(
        "update reminder: installer link not opened: {}",
        result.error
    );
    effect(
        state,
        ctx,
        EffectKind::Other,
        app::effect::Ef::OpenUrl(app::OpenUrl { url }),
    );
}
