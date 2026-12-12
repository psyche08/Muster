//! The permissions musterd needs to share this keyboard and mouse (ADR 0436
//! §7; menu-bar-ui §4.10). musterd reads every grant for itself and sends
//! codes; this module names them, says which are required, and offers the
//! fixes. No Screen Recording row: nothing in sharing needs it.

use muster_i18n::t;
use muster_proto::app::{self, ActionRole, PermissionKind, PermissionState, Tone};
use muster_proto::v1::{self, DeskAccess};

use super::{COPY_PATH, OPEN_SETTINGS, REQUEST, panel_action, sharing_on};
use crate::state::State;
use crate::update::menu_bar::RESTART_SERVICE;

/// The program System Settings lists for these grants.
const HOLDER: &str = "musterd"; // i18n: a program's name, never translated

const ACCESSIBILITY_PANE: &str =
    "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility";
const INPUT_MONITORING_PANE: &str =
    "x-apple.systempreferences:com.apple.preference.security?Privacy_ListenEvent";

/// Accessibility, then Input Monitoring (hidden while unknown), then Post
/// Event, while musterd's adapter has read them.
pub(super) fn rows(state: &State, status: &v1::DeskStatus) -> Vec<app::PermissionRow> {
    let Some(read) = &status.permissions else {
        return Vec::new();
    };
    let required = sharing_on(status);
    let input_monitoring = worse(read.input_monitoring(), read.listen_event());
    [
        (PermissionKind::Accessibility, read.accessibility()),
        (PermissionKind::InputMonitoring, input_monitoring),
        (PermissionKind::PostEvent, read.post_event()),
    ]
    .into_iter()
    .filter(|(kind, access)| {
        *kind != PermissionKind::InputMonitoring || *access != DeskAccess::Unknown
    })
    .map(|(kind, access)| row(state, read, kind, access, required))
    .collect()
}

/// The worse of two reads, judged on those that were read: unknown only
/// while neither was.
fn worse(a: DeskAccess, b: DeskAccess) -> DeskAccess {
    let rank = |x: &DeskAccess| match x {
        DeskAccess::NotDetermined => 0,
        DeskAccess::Denied => 1,
        DeskAccess::Granted => 2,
        DeskAccess::Unknown => 3,
    };
    [a, b]
        .into_iter()
        .min_by_key(rank)
        .unwrap_or(DeskAccess::Unknown)
}

fn state_of(access: DeskAccess, restart_required: bool) -> PermissionState {
    match access {
        DeskAccess::Granted if restart_required => PermissionState::RestartRequired,
        DeskAccess::Granted => PermissionState::Granted,
        DeskAccess::Denied | DeskAccess::NotDetermined => PermissionState::Missing,
        DeskAccess::Unknown => PermissionState::Unknown,
    }
}

fn row(
    state: &State,
    read: &v1::DeskPermissions,
    kind: PermissionKind,
    access: DeskAccess,
    required: bool,
) -> app::PermissionRow {
    let permission = state_of(access, read.restart_required);
    let (slug, title, needed_for) = match kind {
        PermissionKind::InputMonitoring => (
            "input_monitoring",
            t!(desk::PERM_INPUT_MONITORING),
            t!(desk::NEEDED_INPUT_MONITORING),
        ),
        PermissionKind::PostEvent => (
            "post_event",
            t!(desk::PERM_POST_EVENT),
            t!(desk::NEEDED_POST_EVENT),
        ),
        PermissionKind::Accessibility | PermissionKind::Unspecified => (
            "accessibility",
            t!(desk::PERM_ACCESSIBILITY),
            t!(desk::NEEDED_ACCESSIBILITY),
        ),
    };
    let state_text = match permission {
        PermissionState::Granted => t!(desk::PERM_GRANTED),
        PermissionState::Missing => t!(desk::PERM_MISSING),
        PermissionState::RestartRequired => t!(desk::PERM_RESTART),
        PermissionState::Unknown => t!(desk::PERM_UNKNOWN),
    };
    let mut fixes = Vec::new();
    if access == DeskAccess::NotDetermined {
        fixes.push(panel_action(
            REQUEST,
            t!(desk::PERM_REQUEST),
            ActionRole::Secondary,
        ));
    }
    fixes.push(panel_action(
        OPEN_SETTINGS,
        t!(desk::PERM_OPEN_SETTINGS),
        ActionRole::Secondary,
    ));
    if permission == PermissionState::RestartRequired {
        let can_restart = state.can_restart_desktop();
        let mut restart = panel_action(
            RESTART_SERVICE,
            t!(menu::RESTART_SERVICE),
            ActionRole::Secondary,
        );
        restart.enabled = can_restart;
        if !can_restart {
            restart.disabled_reason = t!(network::FINISH_BEFORE_RESTART);
        }
        fixes.push(restart);
    }
    if !read.holder_path.is_empty() {
        fixes.push(panel_action(
            COPY_PATH,
            t!(desk::COPY_PATH),
            ActionRole::Secondary,
        ));
    }
    // The first fix is the one to try.
    fixes[0].role = ActionRole::Primary as i32;
    app::PermissionRow {
        key: format!("{}{slug}", super::PERMISSION),
        kind: kind as i32,
        state: permission as i32,
        tone: tone(permission, required) as i32,
        title,
        state_text,
        needed_for,
        holder_name: HOLDER.into(),
        holder_path: read.holder_path.clone(),
        instruction: t!(desk::PERM_INSTRUCTION),
        required,
        fixes,
    }
}

/// How a permission reads (menu-bar-ui §4.10): a missing one is a problem
/// only while sharing needs it, and one waiting for a restart asks for
/// attention only then; one that no enabled feature needs stays plain.
fn tone(permission: PermissionState, required: bool) -> Tone {
    match permission {
        PermissionState::Granted => Tone::Success,
        PermissionState::Missing if required => Tone::Failed,
        PermissionState::RestartRequired if required => Tone::Attention,
        PermissionState::Missing | PermissionState::RestartRequired | PermissionState::Unknown => {
            Tone::Plain
        }
    }
}

/// The `DeskRequest.request_permission` code: 0 Accessibility, 1 Input
/// Monitoring, 2 Listen Event, 3 Post Event. Input Monitoring asks for the
/// half that was never asked.
pub(super) fn request_code(status: &v1::DeskStatus, kind: PermissionKind) -> Option<u32> {
    let read = status.permissions.as_ref()?;
    match kind {
        PermissionKind::Accessibility => Some(0),
        PermissionKind::InputMonitoring
            if read.input_monitoring() != DeskAccess::NotDetermined
                && read.listen_event() == DeskAccess::NotDetermined =>
        {
            Some(2)
        }
        PermissionKind::InputMonitoring => Some(1),
        PermissionKind::PostEvent => Some(3),
        PermissionKind::Unspecified => None,
    }
}

/// The System Settings pane for a permission: macOS lists Post Event under
/// Accessibility.
pub(super) fn settings_url(kind: PermissionKind) -> &'static str {
    match kind {
        PermissionKind::InputMonitoring => INPUT_MONITORING_PANE,
        PermissionKind::Accessibility | PermissionKind::PostEvent | PermissionKind::Unspecified => {
            ACCESSIBILITY_PANE
        }
    }
}
