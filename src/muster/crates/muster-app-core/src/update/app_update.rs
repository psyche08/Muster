//! The phone update reminder's reducer steps (ADR 0417): ask the download
//! page at launch and on return to the foreground, show the dialog, and open
//! the page if the person chooses to update.
use super::*;
use crate::app_update::{Release, local_day, now_secs};

pub(super) fn launch(state: &mut State, ctx: &Ctx) {
    let now = now_secs();
    if !state.app_update.should_check(now, local_day(now as i64)) {
        return;
    }
    let Some(platform) = state.app_update.platform else {
        return;
    };
    state.app_update.begin_check(now);
    spawn(ctx, async move {
        Msg::AppUpdateChecked(crate::app_update::fetch(platform).await)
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
    if let Some(url) = state.app_update.answer(action) {
        effect(
            state,
            ctx,
            EffectKind::Other,
            app::effect::Ef::OpenUrl(app::OpenUrl { url }),
        );
    }
}
