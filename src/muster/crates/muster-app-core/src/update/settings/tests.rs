//! Settings navigation (archived ADR 0436 §9) on Mac-A's desktop core, and the
//! panel buttons that open a Settings page.

use super::*;
use crate::update::menu_bar::tests as fixtures;
use muster_proto::app::{AttentionKind, Presentation};
use muster_proto::v1::{DeskAvailability, DeskMode, DeskPath, DeskReason};

fn open_section(state: &mut State, ctx: &Ctx, section: SettingsSection) {
    crate::update::intent(
        state,
        ctx,
        app::Intent {
            it: Some(It::OpenSettings(app::OpenSettings {
                section: section as i32,
            })),
        },
    );
}

fn target(state: &State) -> (SettingsSection, u64) {
    let target = crate::render::view_model(state)
        .settings_section
        .expect("a Settings page was asked for");
    (target.section(), target.id)
}

/// Mac-A on its sessions list, sharing with Mac-B over a relay that Mac-A
/// does not allow.
fn sharing() -> State {
    let mut state = fixtures::desktop();
    state.screen = Screen::Agents;
    state.desk.status = Some(v1::DeskStatus {
        policy: Some(v1::DeskPolicy {
            enabled: true,
            grants: vec![
                v1::DeskGrant {
                    device_id: "mac-b".into(),
                    share: true,
                },
                v1::DeskGrant {
                    device_id: "mac-c".into(),
                    share: false,
                },
            ],
            ..Default::default()
        }),
        mode: DeskMode::Ready as i32,
        peers: vec![v1::DeskPeerStatus {
            device_id: "mac-b".into(),
            entry: true,
            linked_out: true,
            linked_in: true,
            availability: DeskAvailability::Available as i32,
            path: DeskPath::Relay as i32,
            ..Default::default()
        }],
        end: Some(v1::DeskEnd {
            device_id: "mac-b".into(),
            reason: DeskReason::GrantRevoked as i32,
            at_unix_ms: super::super::desk::now_ms(),
        }),
        ..Default::default()
    });
    state
}

#[test]
fn settings_section_absent_until_open_settings() {
    let state = fixtures::desktop();
    assert!(crate::render::view_model(&state).settings_section.is_none());
}

#[tokio::test]
async fn both_agent_links_open_one_desktop_page_with_either_service() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = fixtures::context(dir.path()).await;
    let mut state = fixtures::desktop();
    state.screen = Screen::Settings;
    let mut id = 0;
    for (gateways, ax) in [(false, false), (true, false), (false, true), (true, true)] {
        state.translation.view.supported = gateways;
        state.ax_agent.supported = ax;
        let expected = if cfg!(any(target_os = "ios", target_os = "macos")) || gateways || ax {
            SettingsSection::LlmApi
        } else {
            SettingsSection::Unspecified
        };
        for link in [SettingsSection::LlmApi, SettingsSection::AxAgent] {
            open_section(&mut state, &ctx, link);
            id += 1;
            assert_eq!(target(&state), (expected, id));
        }
    }
    let mut phone = State::new(true, Some("phone".into()));
    phone.screen = Screen::Settings;
    phone.translation.view.supported = true;
    phone.ax_agent.supported = true;
    let viewer = if cfg!(any(target_os = "ios", target_os = "macos")) {
        SettingsSection::LlmApi
    } else {
        SettingsSection::Unspecified
    };
    open_section(&mut phone, &ctx, SettingsSection::AxAgent);
    assert_eq!(target(&phone), (viewer, 1));
    open_section(&mut phone, &ctx, SettingsSection::LlmApi);
    assert_eq!(target(&phone), (viewer, 2));
}

/// Each OpenSettings is one request: the id grows even for the same page,
/// and a choice made while Settings shows keeps the screen and its history.
#[tokio::test]
async fn open_settings_navigates_and_sets_one_shot_id() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = fixtures::context(dir.path()).await;
    let mut state = fixtures::desktop();
    state.screen = Screen::Agents;
    let open = It::OpenSettings(app::OpenSettings {
        section: SettingsSection::SharedMacs as i32,
    });
    assert!(
        crate::drafts::saves_before(&open),
        "leaving a screen saves its draft first"
    );

    open_section(&mut state, &ctx, SettingsSection::SharedMacs);
    assert_eq!(state.screen, Screen::Settings);
    assert_eq!(state.stack, [Screen::Agents]);
    assert_eq!(target(&state), (SettingsSection::SharedMacs, 1));

    open_section(&mut state, &ctx, SettingsSection::SharedMacs);
    assert_eq!(target(&state), (SettingsSection::SharedMacs, 2));

    // The sidebar sends OpenSettings too: Rust stays the source.
    open_section(&mut state, &ctx, SettingsSection::Network);
    assert_eq!(target(&state), (SettingsSection::General, 3));
    assert_eq!(state.screen, Screen::Settings);
    assert_eq!(state.stack, [Screen::Agents], "no screen is pushed again");

    // Leaving Settings needs no reset: the next request has a new id.
    crate::update::intent(
        &mut state,
        &ctx,
        app::Intent {
            it: Some(It::Navigate(app::Navigate {
                back: true,
                ..Default::default()
            })),
        },
    );
    assert_eq!(state.screen, Screen::Agents);
    open_section(&mut state, &ctx, SettingsSection::Network);
    assert_eq!(target(&state), (SettingsSection::General, 4));
    assert_eq!(state.screen, Screen::Settings);
}

#[tokio::test]
async fn unsupported_section_falls_back_to_unspecified() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = fixtures::context(dir.path()).await;

    // Appearance is independent of physical monitor support.
    let mut phone = State::new(true, Some("phone".into()));
    phone.screen = Screen::Agents;
    open_section(&mut phone, &ctx, SettingsSection::SharedMacs);
    assert_eq!(target(&phone), (SettingsSection::Unspecified, 1));
    open_section(&mut phone, &ctx, SettingsSection::Displays);
    assert_eq!(target(&phone), (SettingsSection::Unspecified, 2));
    open_section(&mut phone, &ctx, SettingsSection::General);
    assert_eq!(target(&phone), (SettingsSection::General, 3));
    assert_eq!(phone.screen, Screen::Settings);

    open_section(&mut phone, &ctx, SettingsSection::Appearance);
    assert_eq!(target(&phone), (SettingsSection::Appearance, 4));
    // A Mac without monitor control has no Displays page.
    let mut state = fixtures::desktop();
    open_section(&mut state, &ctx, SettingsSection::Displays);
    assert_eq!(target(&state), (SettingsSection::Displays, 1));
    super::super::monitors::open_watch(&mut state, &ctx);
    let epoch = state.monitors.watching().unwrap();
    let ended = Msg::MonitorsWatchEnded {
        epoch,
        unavailable: true,
    };
    crate::update::msg(&mut state, &ctx, ended);
    open_section(&mut state, &ctx, SettingsSection::Displays);
    assert_eq!(target(&state), (SettingsSection::Unspecified, 2));
    open_section(&mut state, &ctx, SettingsSection::SharedMacs);
    assert_eq!(target(&state), (SettingsSection::SharedMacs, 3));
}

/// The panel's buttons that raise the main window open their page: Manage…,
/// Add a Mac…, Allow Over Relay… and Open Settings… on sharing rows open
/// Shared Macs; Open Settings… on a display row opens Displays.
#[tokio::test]
async fn panel_actions_open_their_settings_pages() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = fixtures::context(dir.path()).await;
    let mut state = sharing();
    let attention: Vec<_> =
        super::super::desk::attention_rows(&state, super::super::desk::now_ms())
            .into_iter()
            .map(|item| item.row)
            .collect();
    let relay = attention
        .iter()
        .find(|r| r.kind() == AttentionKind::AttentionRelayBlocked)
        .expect("Mac-B can't come here over a relay");
    let ended = attention
        .iter()
        .find(|r| r.kind() == AttentionKind::AttentionDeskEnded)
        .expect("Mac-B stopped sharing with this Mac");
    let mut asked = Vec::new();
    for (row_key, id) in [
        ("desk", super::super::desk::MANAGE),
        ("desk", super::super::desk::ADD_A_MAC),
        (relay.key.as_str(), super::super::desk::OPEN_MUSTER_SETTINGS),
        (ended.key.as_str(), super::super::desk::OPEN_MUSTER_SETTINGS),
    ] {
        state.screen = Screen::Agents;
        fixtures::act(&mut state, &ctx, row_key, id);
        assert_eq!(state.screen, Screen::Settings, "{row_key} {id}");
        asked.push(target(&state));
    }
    assert_eq!(
        asked,
        [
            (SettingsSection::SharedMacs, 1),
            (SettingsSection::SharedMacs, 2),
            (SettingsSection::SharedMacs, 3),
            (SettingsSection::SharedMacs, 4),
        ]
    );
    for row in [relay, ended] {
        let settings = row
            .actions
            .iter()
            .find(|a| a.id == super::super::desk::OPEN_MUSTER_SETTINGS)
            .unwrap();
        assert_eq!(settings.presentation(), Presentation::RaiseMainWindow);
    }

    // A display fell back to software dimming: its row opens Displays.
    super::super::monitors::open_watch(&mut state, &ctx);
    let epoch = state.monitors.watching().unwrap();
    let status = Box::new(v1::MonitorsStatus {
        panels: vec![v1::MonitorPanel {
            uuid: "STUDIO".into(),
            name: "Studio Display".into(),
            method: v1::MonitorMethod::Software as i32,
            ddc_available: true,
            ddc_enabled: true,
            ..Default::default()
        }],
        listed: true,
        rev: 1,
        ..Default::default()
    });
    crate::update::msg(&mut state, &ctx, Msg::Monitors { epoch, status });
    state.screen = Screen::Agents;
    fixtures::act(
        &mut state,
        &ctx,
        "monitors.failed.STUDIO",
        super::super::desk::OPEN_MUSTER_SETTINGS,
    );
    assert_eq!(state.screen, Screen::Settings);
    assert_eq!(target(&state), (SettingsSection::Displays, 5));
}

/// Settings › Members: "Shared Macs: {count}" counts every added Mac, and
/// Manage… opens Shared Macs.
#[tokio::test]
async fn members_tile_counts_added_macs_and_manage_opens_shared_macs() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = fixtures::context(dir.path()).await;
    let mut state = sharing();
    let view = super::super::desk::view(&state).unwrap();
    assert_eq!(view.members_tile, t!(desk::MEMBERS_TILE, count = 2));
    let manage = view.manage.expect("Manage… beside the tile");
    assert_eq!(manage.id, super::super::desk::MANAGE);
    assert_eq!(manage.label, t!(desk::MANAGE));
    assert!(manage.enabled);
    assert_eq!(manage.presentation(), Presentation::RaiseMainWindow);
    fixtures::act(&mut state, &ctx, &view.key, &manage.id);
    assert_eq!(state.screen, Screen::Settings);
    assert_eq!(target(&state), (SettingsSection::SharedMacs, 1));
}

#[tokio::test]
async fn provider_editor_only_on_local_gateway_host() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = fixtures::context(dir.path()).await;
    let mut host = fixtures::desktop();
    host.screen = Screen::Settings;
    host.translation.view.supported = true;
    open_section(&mut host, &ctx, SettingsSection::ProviderRoutes);
    assert_eq!(target(&host).0, SettingsSection::ProviderRoutes);
    host.embedded = true;
    open_section(&mut host, &ctx, SettingsSection::ProviderRoutes);
    assert_eq!(target(&host).0, SettingsSection::Unspecified);
}
