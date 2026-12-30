//! State → ViewModel. Pure projection: nothing here decides anything.

use muster_proto::Message as _;
use muster_proto::{app, v1};
use std::collections::{HashMap, HashSet};

use crate::Ctx;
use crate::state::State;
use muster_agent::route::Capability;
use muster_agent::session_ref::Domain;
use muster_i18n::{k, t};

#[cfg(any(test, feature = "conversation-preview"))]
pub fn view_model(state: &State) -> app::ViewModel {
    let mut vm = project(state, true);
    crate::daemon_text::view(&mut vm);
    vm
}

/// Only the list badge combines descendant activity. Stored sessions and the
/// chat's send/interrupt decisions keep the parent's own state.
fn session_row(session: &muster_proto::v1::AgentSession) -> muster_proto::v1::AgentSession {
    let mut row = session.clone();
    row.state = match (shown_state(session), session.descendant_activity.as_str()) {
        ("waiting_approval", _) | (_, "waiting_approval") => "waiting_approval",
        ("running", _) | (_, "running") => "running",
        (state, _) => state,
    }
    .into();
    row
}

/// The Subagents tab's groups, in the order shown: waiting, working, done,
/// then unknown, each with its subagents in `rows` order (rows as
/// `session_row` shows them). A group without a subagent is left out.
fn subagent_groups(rows: &[muster_proto::v1::AgentSession]) -> Vec<app::SubagentGroup> {
    [
        ("waiting", k::render::SUBAGENTS_WAITING),
        ("working", k::render::SUBAGENTS_WORKING),
        ("done", k::render::SUBAGENTS_DONE),
        ("unknown", k::render::SUBAGENTS_UNKNOWN),
    ]
    .into_iter()
    .filter_map(|(key, title)| {
        let session_ids: Vec<_> = rows
            .iter()
            .filter(|row| subagent_group(row) == key)
            .map(|row| row.id.clone())
            .collect();
        (!session_ids.is_empty()).then(|| app::SubagentGroup {
            key: key.into(),
            session_ids,
            title: muster_i18n::text(title).into(),
        })
    })
    .collect()
}

/// A subagent waits when it or a descendant needs the person, works while
/// a turn runs, and is done once its turn completed, was interrupted, or its
/// worker exited. Without such evidence its state is unknown.
fn subagent_group(row: &muster_proto::v1::AgentSession) -> &'static str {
    match row.state.as_str() {
        "waiting_approval" => "waiting",
        "running" => "working",
        "idle" | "ended" => "done",
        _ => "unknown",
    }
}

/// The state a shell prints. Only a side chat ends (ADR 0007): an ordinary
/// session whose app or worker process exited is idle until a send resumes
/// it. `process_state` keeps that evidence, and Rust's own decisions read the
/// unprojected state.
fn shown_state(session: &muster_proto::v1::AgentSession) -> &str {
    match session.state.as_str() {
        "ended" if !muster_agent::side_chat::is_child(&session.id) => "idle",
        state => state,
    }
}

/// Why the composer takes no new message, or empty when it does.
fn composer_disabled_reason(state: &State, session: &muster_proto::v1::AgentSession) -> String {
    if muster_agent::side_chat::ended(session) {
        t!(render::SIDE_CHAT_ENDED_READ_ONLY)
    } else if session.archived {
        t!(render::ARCHIVED_READ_ONLY)
    } else if session.read_only {
        t!(render::READ_ONLY)
    } else {
        exited_on_older_host(state, session).unwrap_or_default()
    }
}

/// Whether `device` resumes an ordinary session whose app or worker
/// process exited, and starts a side chat on it (ADR 0007). An older host
/// refuses both as ended and does not advertise
/// [`muster_proto::AGENT_SEND_EXITED`]. This device's own daemon, and a host
/// this client has not heard from, are taken to resume it: the host still
/// decides every send.
pub(crate) fn host_resumes_exited(state: &State, device: &str) -> bool {
    state.is_self(device)
        || host_services(state, device).is_none_or(|(_, services)| {
            services
                .iter()
                .any(|s| s == muster_proto::AGENT_SEND_EXITED)
        })
}

/// Why a send to this session would be refused by its older host: there an
/// exited process still makes an ordinary session read-only. The composer,
/// voice, Side chat and the send gate keep that host's rule rather than
/// promising a resume it refuses.
pub(crate) fn exited_on_older_host(
    state: &State,
    session: &muster_proto::v1::AgentSession,
) -> Option<String> {
    let exited = session.state == "ended" || session.process_state == "ended";
    if !exited
        || muster_agent::side_chat::is_child(&session.id)
        || host_resumes_exited(state, &session.device_id)
    {
        return None;
    }
    Some(if session.device_name.is_empty() {
        t!(render::EXITED_ON_OLDER_UNNAMED_HOST)
    } else {
        t!(render::EXITED_ON_OLDER_HOST, host = session.device_name)
    })
}

/// A send this client made that the conversation does not account for yet,
/// shown in the reading flow so nothing the user wrote is invisible. The title
/// states exactly what is known; it never claims delivery.
fn admitted_block(send: &crate::state::AdmittedSend) -> app::ChatBlock {
    app::ChatBlock {
        id: format!("admitted:{}", send.op_id),
        kind: "admitted_send".into(),
        title: if send.unknown {
            t!(render::ADMITTED_UNKNOWN)
        } else if send.user_confirmed {
            t!(render::ADMITTED_USER_CONFIRMED)
        } else if !send.error.is_empty() {
            t!(render::ADMITTED_FAILED, error = send.error)
        } else if send.sending {
            t!(render::ADMITTED_SENDING)
        } else if send.queued {
            t!(render::ADMITTED_QUEUED)
        } else {
            t!(render::ADMITTED_SUBMITTED)
        },
        tone: if send.unknown {
            "attention"
        } else if send.user_confirmed {
            ""
        } else if !send.error.is_empty() {
            "failed"
        } else if send.sending || send.queued {
            ""
        } else {
            "attention"
        }
        .into(),
        message: Some(muster_proto::v1::AgentMessage {
            id: format!("admitted:{}", send.op_id),
            role: "user".into(),
            kind: "text".into(),
            text: send.text.clone(),
            ..Default::default()
        }),
        completed: false,
        ..Default::default()
    }
}

/// Every block kind a timeline carries, the list each shell's tests mirror.
#[cfg(test)]
mod block_kinds;

fn session_timeline(
    chat: &crate::state::Chat,
    admitted: &[crate::state::AdmittedSend],
    display: app::WorkDisplay,
) -> Vec<app::ChatBlock> {
    let mut blocks = chat.timeline_index.borrow_mut().window(
        &chat.messages,
        chat.history_start_index(),
        chat.history_end_index(),
        matches!(chat.session.state.as_str(), "running" | "waiting_approval"),
        matches!(chat.session.mode.as_str(), "cli" | "orca"),
        &chat.work,
    );
    crate::timeline::apply_display(
        &mut blocks,
        display,
        chat.visible_messages(),
        &chat.session.provider,
    );
    crate::timeline::activity_indicator(
        &mut blocks,
        &chat.session.state,
        &chat.session.descendant_activity,
    );
    fn decorate(blocks: &mut [app::ChatBlock], allowed: bool) {
        for b in blocks {
            if let Some(m) = &mut b.message {
                crate::daemon_text::message(m);
                // Older hosts return the full upload instructions. Match
                // the host projection without reading a remote file locally.
                if m.role == "user"
                    && m.kind == "text"
                    && let std::borrow::Cow::Owned(visible) =
                        muster_agent::attachments::display(&m.text)
                {
                    m.text = visible;
                }
                b.parts = muster_terminal::commands::parts(m, allowed);
            }
            decorate(&mut b.children, allowed);
        }
    }
    decorate(&mut blocks, crate::update::code_runs::eligible(chat));
    blocks.extend(admitted.iter().map(admitted_block));
    blocks
}

fn project(state: &State, content: bool) -> app::ViewModel {
    let service_devices = state.service_devices();
    let network_advanced = state
        .network
        .as_ref()
        .is_some_and(|n| n.access_mode == "advanced");
    let mut vm = app::ViewModel {
        session_load: state.chat.as_ref().and_then(|chat| {
            chat.load_trace
                .as_ref()
                .map(|trace| app::SessionLoadMarker {
                    trace_id: trace.id().into(),
                    history_ready: trace.history_ready(),
                })
        }),
        browser: Some(state.browser.clone()),
        desktop_setup: Some(desktop_setup(state)),
        desktop_update: Some(state.desktop_update.clone()),
        app_update: state.app_update.prompt(),
        multica: Some(state.multica.clone()),
        multica_workspace: Some(crate::update::multica::view(state)),
        multica_page: Some(state.multica_page.clone()),
        ax_agent: Some(state.ax_agent.clone()),
        file_guard: crate::update::file_guard::view(state),
        menu_bar: crate::update::menu_bar::view(state),
        desk: crate::update::desk::view(state).map(Box::new),
        monitors: crate::update::monitors::view(state),
        settings_section: state.settings_section,
        report: crate::update::report::view(state),
        gateway: Some(state.translation.view.clone()),
        translation_preferences: Some(state.translation.preferences),
        work_display: Some(crate::merge_groups::project(&state.work_display)),
        group_preview: state.group_preview.clone(),
        voice_input: Some(state.voice_input.clone()),
        selected_device_has_services: service_devices
            .iter()
            .any(|m| m.device_id == state.target()),
        local_device_has_services: service_devices.iter().any(|m| m.is_self),
        device_picker: Some(device_picker(&service_devices)),
        service_devices,
        screen: state.screen as i32,
        can_go_back: state.can_go_back(),
        navigation_path: state.navigation_path(),
        workspace: state.workspace() as i32,
        toasts: state.toasts.clone(),
        busy: state.busy > 0,
        self_: state.self_info.clone(),
        network: state.network.clone(),
        pending: state.pending.clone(),
        selected_device: state.target(),
        can_rename_devices: state.can_invite(),
        can_invite: state.can_invite(),
        invite: state.invite.clone().filter(|_| state.can_invite()),
        join: Some(app::JoinView {
            message: join_text(&state.join),
            ..state.join.clone()
        }),
        // Presence may have changed since the list loaded.
        agents: Some(app::AgentsView {
            create_hosts: state
                .reachable_service_devices()
                .into_iter()
                .map(|m| muster_proto::v1::MemberView {
                    device_id: m.device_id,
                    name: m.name,
                    kind: m.kind,
                    is_self: m.is_self,
                    ..Default::default()
                })
                .collect(),
            create_agents: muster_core::apps::NATIVE_CLIS
                .iter()
                .map(|cli| cli.provider.into())
                .collect(),
            create_agent_labels: muster_core::apps::NATIVE_CLIS
                .iter()
                .map(|cli| (cli.provider.into(), cli.label.into()))
                .collect(),
            native_create_hosts: crate::update::native_create::hosts(state)
                .into_iter()
                .map(|m| muster_proto::v1::MemberView {
                    device_id: m.device_id,
                    name: m.name,
                    kind: m.kind,
                    is_self: m.is_self,
                    ..Default::default()
                })
                .collect(),
            native_create_apps: crate::update::native_create::apps()
                .into_iter()
                .map(Into::into)
                .collect(),
            new_session: Some(crate::update::new_session::view(state)),
            device_id: state.agents.device_id.clone(),
            native_sections: state.agents.native_sections.clone(),
            errors: state.agents.errors.clone(),
            loading: state.agents.loading,
            creating: state.agents.creating,
            query: state.agents.query.clone(),
            searching: state.agents.searching,
            search_has_more: state.agents.search_has_more,
            search_notices: state.agents.search_notices.clone(),
            native_creating: state.agents.native_creating,
            native_create_draft: state.agents.native_create_draft.clone(),
            sessions: Vec::new(),
            sections: Vec::new(),
            launch_labels: Vec::new(),
        }),
        desktop_chats: Some(app::DesktopChatsView {
            choices: muster_agent::desktop_chat::ChatApp::ALL
                .iter()
                .map(|app| app::ChatProvider {
                    id: app.provider().as_str().into(),
                    label: app.name().into(),
                })
                .collect(),
            ..state.desktop_chats.clone()
        }),
        chat: None,
        terminals: Some(app::TerminalsView {
            sessions: state
                .terminals
                .sessions
                .iter()
                .filter(|s| !state.offline(&s.device_id))
                .cloned()
                .collect(),
            authorization: terminal_authorization(state),
            ..state.terminals.clone()
        }),
        terminal: None,
        policy: state.policy.clone(),
        receiver: crate::update::receiver::view(state).map(Box::new),
        application_access: state
            .policy
            .as_ref()
            .filter(|_| state.screen == app::Screen::Settings)
            .map(|policy| {
                let bundles = state
                    .application_access_draft
                    .as_ref()
                    .unwrap_or(&policy.ax_allowlist);
                let orca = &muster_agent::profile::ORCA_IDE_APP;
                app::ApplicationAccessView {
                    agents: muster_core::apps::providers()
                        .map(|p| {
                            let bundle = match p.kind {
                                muster_core::apps::ProviderKind::DesktopApp(app) => app.bundle_id,
                                muster_core::apps::ProviderKind::NativeCli(_) => "",
                            };
                            app::AgentControlChoice {
                                scope: format!("agents:{}", p.provider),
                                label: p.label.into(),
                                bundle_id: bundle.into(),
                                enabled: !bundle.is_empty()
                                    && bundles.iter().any(|id| id == bundle),
                            }
                        })
                        .collect(),
                    bundles: bundles.clone(),
                    orca_bundle_id: orca.app.bundle_id.into(),
                    orca_separate_history: state.orca_separate_history,
                    changed: bundles != &policy.ax_allowlist,
                }
            }),
        embedded: state.embedded,
        require_locked_use_auth: state.locked_use_auth.as_ref().is_some_and(|p| p.required()),
        files: state.files.clone(),
        file: state
            .file
            .as_ref()
            .filter(|f| !f.transcript_image || state.screen == app::Screen::File)
            .cloned(),
        git: state.git.clone(),
        device_access: state
            .network
            .as_ref()
            .and_then(|n| n.members.iter().find(|m| m.device_id == state.target()))
            // A Linux device is controlled only and holds no access to edit
            // (ADR 0003).
            .filter(|m| m.kind != "server")
            .map(|m| crate::access::view(&m.scopes, network_advanced)),
        join_access: Some(crate::access::join_defaults(network_advanced)),
        remote_workspace: (state.screen == app::Screen::Remote).then(|| remote_workspace(state)),
        device_actions: Some(device_actions(state)),
        device_locked_use: crate::update::manual_locked_use::views(state),
        device_blackout: crate::update::device_blackout::views(state),
    };
    if content {
        let agents = vm.agents.as_mut().unwrap();
        (agents.sessions, agents.sections) = catalog_rows(state);
        agents.launch_labels = crate::catalog::launch_labels(&agents.sessions);
    }
    if state.screen == app::Screen::Chat
        && let Some(chat) = &state.chat
    {
        // Desktop chats take text only: no attachments offered.
        let attachments = !matches!(
            chat.session.mode.as_str(),
            "chat" | "cli" | "orca" | "sidechat"
        );
        // A card is offered only where its answer can be carried out: a
        // Windows host's desktop agent sessions take prompts only (ADR 0005).
        let limit = host_limit(state, &chat.session);
        let disabled = composer_disabled_reason(state, &chat.session);
        let (queued, interactions): (Vec<_>, Vec<_>) =
            muster_agent::queue::ordered_interactions(&chat.interactions)
                .into_iter()
                .filter(|i| {
                    !chat.session.read_only
                        && limit.offers(match i.kind.as_str() {
                            muster_agent::queue::KIND => Capability::Queue,
                            "question" => Capability::Questions,
                            _ => Capability::Respond,
                        })
                })
                .partition(|i| i.kind == muster_agent::queue::KIND);
        let suggestion = chat.suggestion().to_owned();
        let (handoff_peer, handoff_save, handoff_receive) =
            crate::update::handoff::labels(state, chat);
        let session = {
            let mut session = chat.session.clone();
            session.state = shown_state(&chat.session).into();
            for child in session
                .subagents
                .iter_mut()
                .chain(session.subsessions.iter_mut())
            {
                *child = session_row(child);
            }
            session
        };
        vm.chat = Some(app::ChatView {
            handoff_peer,
            handoff_save,
            handoff_receive,
            handoff_busy: chat.handoff.is_some(),
            handoff_previous_revision: chat.handoff_previous_revision.clone(),
            device_id: chat.device.clone(),
            subagent_groups: subagent_groups(&session.subagents),
            session: Some(session),
            message_count: chat.messages.len() as u32,
            content_revision: chat.content_revision,
            timeline: if content {
                let mut timeline = session_timeline(
                    chat,
                    crate::update::admitted::open(state),
                    state.work_display.clone(),
                );
                crate::update::translation::annotate(state, chat, &mut timeline);
                crate::timeline::turn_progress(&mut timeline, &chat.session, &chat.messages);
                timeline
            } else {
                Vec::new()
            },
            trace: if content {
                crate::trace::spans(chat.visible_messages(), &chat.session.state)
            } else {
                Vec::new()
            },
            compact_wrap_up_ids: interactions
                .iter()
                .filter(|i| {
                    chat.session.provider == "claude"
                        && matches!(chat.session.mode.as_str(), "" | "code")
                        && i.kind == "question"
                        && i.optional
                        && muster_agent::claude_cards::is_wrap(i)
                        && !i.questions[0].multi_select
                        && !i.questions[0].options.is_empty()
                })
                .map(|i| i.id.clone())
                .collect(),
            interactions,
            queue: Some(app::QueuedMessagesView {
                messages: queued,
                submitting: chat.sending || chat.loading || !chat.responding_interaction.is_empty(),
                error: if chat.response_interaction.starts_with("queued:") {
                    chat.response_error.clone()
                } else {
                    String::new()
                },
                outcome_unknown: chat.response_unknown,
            }),
            has_earlier: chat.has_earlier || chat.history_start_index() > 0,
            has_newer: chat.history_end_index() < chat.messages.len(),
            auto_translation: crate::update::translation::chat_switch(state, chat),
            translation_enabled: crate::update::translation::enabled(state, chat),
            translating: crate::update::translation::translating(state, chat),
            translation_revision: state.translation.revision,
            sending: chat.sending
                || crate::update::translation::translating(state, chat)
                || chat.loading
                || chat.side_request.is_some()
                || (chat.session.mode == "sidechat" && chat.session.state == "running"),
            responding_interaction: chat.responding_interaction.clone(),
            response_error: chat.response_error.clone(),
            response_unknown: chat.response_unknown,
            loading: chat.loading,
            load_error: chat.load_error.clone(),
            sent_draft_id: chat.sent_draft_id.clone(),
            unconfirmed: chat.unconfirmed.clone().filter(|notice| {
                notice.token != crate::update::admitted::op_of(&chat.pending_draft_id)
                    || !crate::update::admitted::advanced(chat, chat.pending_turn_anchor.as_deref())
            }),
            draft: Some(chat.draft.clone()),
            attachment_bytes_limit: if attachments {
                muster_proto::attachments::MAX_BYTES as u64
            } else {
                0
            },
            attachment_count_limit: if attachments {
                muster_proto::attachments::MAX_COUNT as u32
            } else {
                0
            },
            locked_use_status: if state.locked.is_some() {
                if state.presence.is_some() {
                    muster_i18n::text(k::render::LOCKED_USE_CONFIRM)
                } else {
                    muster_i18n::text(k::render::LOCKED_USE_RELOCKING)
                }
            } else {
                ""
            }
            .into(),
            can_cancel_locked_use: state.locked.is_some(),
            chat_options: chat.options.clone(),
            chat_options_busy: chat.options_busy,
            chat_options_error: chat.options_error.clone(),
            // A cloud session (`mode = "cloud"`) takes prompts only: its
            // approvals, interrupts and files stay with the provider's web app.
            can_interrupt: matches!(chat.session.state.as_str(), "running" | "waiting_approval")
                && chat.session.mode != "cloud"
                && chat.session.mode != "sidechat"
                && offers(state, &chat.session, Capability::Interrupt),
            can_choose_model: chooses_model(state, &chat.session),
            current_model: current_model(chat),
            current_effort: chat
                .options
                .as_ref()
                .map(|o| o.effort.clone())
                .unwrap_or_default(),
            model_editable: chooses_model(state, &chat.session)
                && !chat.options.as_ref().is_some_and(|o| o.model_fixed),
            voice: Some(app::ComposerVoiceView {
                available: crate::update::voice::available(state) && disabled.is_empty(),
                setup: crate::update::voice::needs_setup(state) && disabled.is_empty(),
                on_device: crate::update::voice::on_device(state),
                gateway_asr: crate::update::voice::gateway_asr(state),
                ..chat.voice.clone()
            }),
            can_browse_files: can_browse_files(state, &chat.session),
            provider_label: provider_label(&chat.session),
            // The empty composer shows it as ghost text (ADR 0010).
            composer_placeholder: if suggestion.is_empty() {
                composer_placeholder(
                    &chat.session,
                    chat.session.message_count > 0 || !chat.messages.is_empty(),
                )
            } else {
                suggestion.clone()
            },
            composer_suggestion: suggestion,
            // An older host refuses a side chat on an exited parent.
            can_create_side_chat: muster_agent::side_chat::available(&chat.session)
                && disabled.is_empty()
                && chat.side_request.is_none(),
            can_end_side_chat: muster_agent::side_chat::is_child(&chat.session.id)
                && !chat.session.read_only
                && !muster_agent::side_chat::ended(&chat.session)
                && chat.side_request.is_none(),
            end_process_key: end_process_key(state, chat),
            composer_disabled_reason: disabled,
            can_complete: matches!(chat.session.provider.as_str(), "claude" | "codex")
                && chat.session.mode == "code"
                && !chat.session.read_only
                && !chat.sending
                && !matches!(chat.session.state.as_str(), "running" | "waiting_approval")
                && offers(state, &chat.session, Capability::Inspect),
            terminal: Some(app::SessionTerminalView {
                available: !chat.session.cwd.is_empty() && chat.session.mode != "chat",
                cwd: chat.session.cwd.clone(),
                busy: state.session_terminal.busy,
                error: state.session_terminal.error.clone(),
                attached: state.session_terminal.active
                    && state.terminal.as_ref().is_some_and(|t| !t.ended),
                can_end: state.session_terminal.active && !state.session_terminal.busy,
                can_restart: !chat.session.cwd.is_empty()
                    && chat.session.mode != "chat"
                    && !state.session_terminal.busy,
            }),
            code_preview: crate::update::code_runs::preview(state),
            code_runs: crate::update::code_runs::views(state, &chat.device, &chat.session.id),
            code_error: state
                .code
                .errors
                .get(&crate::update::code_runs::origin(
                    &chat.device,
                    &chat.session.id,
                ))
                .cloned()
                .unwrap_or_default(),
            completing: chat.completing,
            completion_error: chat.completion_error.clone(),
        });
    }
    // Frames stream at up to 60 Hz: only the terminal's own screen shows them.
    if let Some(terminal) = state.terminal.as_ref().filter(|_| {
        state.screen == app::Screen::Terminal
            || (state.screen == app::Screen::Chat && state.session_terminal.active)
    }) {
        let history_token = crate::update::terminal_history::token(state);
        let history = (history_token != 0)
            .then(|| terminal.history.view())
            .flatten();
        let paste_review = (history_token != 0)
            .then(|| terminal.paste_review.clone())
            .flatten();
        let live = history.is_none() && paste_review.is_none();
        vm.terminal = Some(app::TerminalView {
            device_id: terminal.device.clone(),
            session: terminal.session.clone(),
            source: terminal.source.clone(),
            resizable: live && terminal.resizable(),
            cols: terminal.cols,
            rows: terminal.rows,
            lines: if live {
                terminal.lines.clone()
            } else {
                Vec::new()
            },
            cursor_x: terminal.cursor.0,
            cursor_y: terminal.cursor.1,
            ended: terminal.ended,
            status: terminal.status.clone(),
            can_paste: terminal.accepts_input(),
            input_modes: terminal.input_modes(),
            paste_review,
            mouse: terminal.mouse.view(),
            desktop_attach_command: terminal.desktop_attach_command.clone(),
            iterm2_attach_command: terminal.iterm2_attach_command.clone(),
            native_sources: terminal.native_sources.clone(),
            theme: terminal.theme.clone(),
            cursor_hidden: !live || terminal.cursor_hidden,
            history_token,
            history,
        });
    }
    vm
}

/// Compare small presentation metadata before cloning, rebuilding or encoding
/// the transcript. Shells continue to receive complete, authoritative snapshots.
/// A member's link label without its RTT ("relay · 47 ms" → "relay"). The
/// daemon refreshes the RTT with every keepalive; the path is what a list
/// or chat screen shows changing.
fn strip_rtt(link: &mut String) {
    if let Some((path, rtt)) = link.rsplit_once(" · ")
        && rtt
            .strip_suffix(" ms")
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    {
        link.truncate(path.len());
    }
}

fn catalog_rows(state: &State) -> (Vec<v1::AgentSession>, Vec<app::AgentCatalogSection>) {
    let visible = |rows: &[v1::AgentSession]| {
        rows.iter()
            .filter(|s| !state.offline(&s.device_id))
            .map(session_row)
            .collect::<Vec<_>>()
    };
    let sessions = visible(&state.agents.sessions);
    let sections = if state.agents.query.trim().is_empty() {
        crate::catalog::project(state, &sessions)
    } else {
        crate::catalog::project(state, &visible(&state.agents_search_sessions))
    };
    (sessions, sections)
}

#[derive(Default)]
struct CatalogCache {
    sessions: Vec<v1::AgentSession>,
    search: Vec<v1::AgentSession>,
    native_sections: Vec<v1::AgentSection>,
    groups: Vec<v1::AgentCatalogGroup>,
    device: String,
    searching: bool,
    offline: Vec<String>,
    disclosures: HashMap<String, bool>,
    limits: HashMap<String, usize>,
    pending: HashMap<String, usize>,
    organizing: HashSet<String>,
    ending: HashSet<String>,
    hosts: u64,
    rows: Option<(Vec<v1::AgentSession>, Vec<app::AgentCatalogSection>)>,
}

/// The hosts' own reports, which rows read (a Windows host's Organize
/// limit, whether a host resumes an exited session), as one key: a report
/// arriving after the sessions refreshes the rows.
fn host_reports(state: &State) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut reports: Vec<_> = state
        .manual_devices
        .iter()
        .map(|(id, info)| (id.as_str(), info.platform.as_str(), &info.services[..]))
        .chain(
            state
                .known_hosts
                .iter()
                .map(|(id, host)| (id.as_str(), host.platform.as_str(), &host.services[..])),
        )
        .collect();
    reports.sort_unstable();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    reports.hash(&mut hasher);
    state
        .self_info
        .as_ref()
        .map(|info| (&info.platform, &info.services))
        .hash(&mut hasher);
    hasher.finish()
}

impl CatalogCache {
    fn refresh(&mut self, state: &State) -> bool {
        let offline: Vec<_> = state
            .network
            .iter()
            .flat_map(|n| &n.members)
            .filter(|m| crate::state::member_offline(m))
            .map(|m| m.device_id.clone())
            .collect();
        let hosts = host_reports(state);
        let searching = !state.agents.query.trim().is_empty();
        let search = if searching {
            state.agents_search_sessions.as_slice()
        } else {
            &[]
        };
        if self.rows.is_some()
            && self.sessions == state.agents.sessions
            && self.search == search
            && self.native_sections == state.agents.native_sections
            && self.groups == state.agent_catalog_groups
            && self.device == state.agents.device_id
            && self.searching == searching
            && self.offline == offline
            && self.disclosures == state.agent_disclosures
            && self.limits == state.agent_catalog_limits
            && self.pending == state.agent_catalog_pending
            && self.organizing == state.agent_organizing
            && self.ending == state.agent_ending
            && self.hosts == hosts
        {
            return false;
        }
        self.hosts = hosts;
        self.sessions.clone_from(&state.agents.sessions);
        self.search = search.to_vec();
        self.native_sections
            .clone_from(&state.agents.native_sections);
        self.groups.clone_from(&state.agent_catalog_groups);
        self.device.clone_from(&state.agents.device_id);
        self.searching = searching;
        self.offline = offline;
        self.disclosures.clone_from(&state.agent_disclosures);
        self.limits.clone_from(&state.agent_catalog_limits);
        self.pending.clone_from(&state.agent_catalog_pending);
        self.organizing.clone_from(&state.agent_organizing);
        self.ending.clone_from(&state.agent_ending);
        let rows = catalog_rows(state);
        if self.rows.as_ref() == Some(&rows) {
            return false;
        }
        self.rows = Some(rows);
        true
    }
}

#[derive(Default)]
pub(crate) struct Renderer {
    previous: Option<app::ViewModel>,
    catalog: CatalogCache,
    content_key: Option<(u64, String, String, bool, app::WorkDisplay, String)>,
    timeline: Vec<app::ChatBlock>,
    trace: Vec<app::TraceSpan>,
    /// The display locale the caches above were rendered in (ADR 0018).
    locale: Option<muster_i18n::Locale>,
    #[cfg(test)]
    timeline_builds: usize,
}
impl Renderer {
    fn prepare(&mut self, state: &State) -> Option<Vec<u8>> {
        if state.embedded && !state.foreground {
            return None;
        }
        let locale = muster_i18n::locale();
        if self.locale != Some(locale) {
            // Cached rows and timeline blocks carry text in the old language.
            self.locale = Some(locale);
            self.content_key = None;
            self.catalog = CatalogCache::default();
        }
        let mut vm = project(state, false);
        let key = state.chat.as_ref().filter(|_| vm.chat.is_some()).map(|c| {
            (
                c.content_revision,
                c.session.state.clone(),
                c.session.descendant_activity.clone(),
                matches!(c.session.mode.as_str(), "cli" | "orca"),
                state.work_display.clone(),
                c.session.provider.clone(),
            )
        });
        let mut comparison = vm.clone();
        // RTT and uptime aren't displayed in the agent/chat workspaces. Keep
        // authoritative values in State and emit them when opening details.
        // Lock, cover, permissions, membership and connection changes always render.
        if matches!(
            state.screen,
            app::Screen::Agents | app::Screen::Home | app::Screen::Chat | app::Screen::DesktopChats
        ) {
            if let Some(info) = &mut comparison.self_
                && let Some(device) = &mut info.state
            {
                device.uptime_secs = 0;
            }
            if let Some(network) = &mut comparison.network {
                for member in &mut network.members {
                    member.rtt_ms = 0;
                    strip_rtt(&mut member.link);
                }
            }
            for member in &mut comparison.service_devices {
                member.rtt_ms = 0;
                strip_rtt(&mut member.link);
            }
        }
        let catalog_changed = self.catalog.refresh(state);
        if !catalog_changed
            && self.content_key == key
            && self.previous.as_ref() == Some(&comparison)
        {
            return None;
        }
        if self.content_key != key {
            self.timeline.clear();
            self.trace.clear();
            if let Some(chat) = state.chat.as_ref().filter(|_| key.is_some()) {
                self.timeline = session_timeline(
                    chat,
                    crate::update::admitted::open(state),
                    state.work_display.clone(),
                );
                self.trace = crate::trace::spans(chat.visible_messages(), &chat.session.state);
                #[cfg(test)]
                {
                    self.timeline_builds += 1;
                }
            }
            self.content_key = key;
        }
        self.previous = Some(comparison);
        if let Some(chat) = &mut vm.chat {
            chat.timeline = self.timeline.clone();
            chat.trace = self.trace.clone();
            // Progress changes far more often than the content; it is set on
            // the cached timeline, never rebuilt into it (ADR 0010).
            if let Some(source) = &state.chat {
                crate::update::translation::annotate(state, source, &mut chat.timeline);
                crate::timeline::turn_progress(
                    &mut chat.timeline,
                    &source.session,
                    &source.messages,
                );
            }
        }
        let agents = vm.agents.as_mut().unwrap();
        (agents.sessions, agents.sections) = self.catalog.rows.as_ref().unwrap().clone();
        agents.launch_labels = crate::catalog::launch_labels(&agents.sessions);
        crate::daemon_text::view(&mut vm);
        Some(vm.encode_to_vec())
    }
    pub fn push(&mut self, state: &State, ctx: &Ctx) {
        if let Some(bytes) = self.prepare(state) {
            if let Some(chat) = &state.chat
                && let Some(trace) = &chat.load_trace
            {
                trace.published(trace.history_ready(), bytes.len());
            }
            ctx.shell.on_view(&bytes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use muster_proto::v1;

    /// Opt-in bridge for the macOS layout replay. The caller supplies a private
    /// directory containing only the selected session's AgentMessage array.
    #[cfg(unix)]
    #[test]
    #[ignore = "requires a private transcript fixture"]
    fn project_local_transcript_for_layout_replay() {
        use std::io::Write;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let dir = std::path::PathBuf::from(std::env::var_os("MUSTER_TRANSCRIPT_REPLAY").unwrap());
        assert_eq!(dir.metadata().unwrap().permissions().mode() & 0o077, 0);
        let messages: Vec<v1::AgentMessage> =
            serde_json::from_slice(&std::fs::read(dir.join("messages.json")).unwrap())
                .expect("expected local AgentMessage array");
        assert!(!messages.is_empty());
        let provider = std::env::var("MUSTER_REPLAY_PROVIDER").unwrap();
        assert!(matches!(
            provider.as_str(),
            "codex" | "claude" | "deepseek" | "codex-cli" | "claude-cli"
        ));
        let cli = provider.ends_with("-cli");
        let chat = crate::state::Chat {
            session: v1::AgentSession {
                provider,
                mode: if cli { "cli".into() } else { String::new() },
                state: "running".into(),
                ..Default::default()
            },
            history_browsing: true,
            history_start: Some(messages[0].id.clone()),
            messages,
            ..Default::default()
        };
        assert_eq!(
            chat.visible_messages().len(),
            chat.messages.len(),
            "supply one history window"
        );
        let mut display = crate::update::default_work_display();
        if std::env::var_os("MUSTER_REPLAY_MERGE").is_some() {
            use app::work_display::Merge;
            let merging = display.rows.as_mut().unwrap().merging.as_mut().unwrap();
            merging.set_commands(Merge::GroupA);
            merging.set_reasoning(Merge::GroupA);
            merging.set_searches(Merge::GroupB);
            merging.set_reads(Merge::GroupB);
            merging.set_updates(Merge::GroupC);
            merging.set_tools(Merge::GroupC);
            display.groups[0].name = "Build".into();
            display.groups[0].heading =
                "{if commands}{name} · {commands} / {count}{else}{types}{end}".into();
            display.groups[1].heading = "{types} · {count}".into();
            display.groups[2].heading = "Progress".into();
        }
        let timeline = session_timeline(&chat, &[], display);
        let page = app::ChatView {
            timeline,
            message_count: chat.messages.len() as u32,
            ..Default::default()
        };
        std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(dir.join("timeline.pb"))
            .unwrap()
            .write_all(&page.encode_to_vec())
            .unwrap();
        println!(
            "records={} rows={}",
            chat.messages.len(),
            page.timeline.len()
        );
    }

    #[test]
    fn session_list_reflects_descendants_without_changing_chat_control_state() {
        let mut state = State::new(false, Some("local".into()));
        state.screen = app::Screen::Chat;
        for (own, descendant, expected) in [
            ("idle", "running", "running"),
            ("unknown", "running", "running"),
            ("ended", "running", "running"),
            ("running", "waiting_approval", "waiting_approval"),
            ("waiting_approval", "running", "waiting_approval"),
            ("idle", "", "idle"),
            ("running", "", "running"),
            ("idle", "unknown", "idle"),
            // Only a side chat ends (ADR 0007): an exited process is idle.
            ("ended", "", "idle"),
        ] {
            let session = v1::AgentSession {
                id: "parent".into(),
                provider: "codex".into(),
                state: own.into(),
                descendant_activity: descendant.into(),
                ..Default::default()
            };
            state.agents.sessions = vec![session.clone()];
            state.chat = Some(crate::state::Chat {
                session,
                ..Default::default()
            });
            let vm = view_model(&state);
            assert_eq!(vm.agents.unwrap().sessions[0].state, expected);
            let chat = vm.chat.unwrap();
            let shown = if own == "ended" { "idle" } else { own };
            assert_eq!(chat.session.unwrap().state, shown);
            assert_eq!(
                chat.can_interrupt,
                matches!(own, "running" | "waiting_approval")
            );
            assert_eq!(state.agents.sessions[0].state, own);
        }
    }

    /// End process in a chat (ADR 0008) names the listed row it acts on,
    /// under the same rule as that row, and never a side chat.
    #[test]
    fn the_open_chat_offers_end_process_by_its_row_key() {
        let endable = v1::AgentSession {
            id: "claude-cli:00:01".into(),
            provider: "claude-cli".into(),
            mode: "cli".into(),
            device_id: "local".into(),
            state: "idle".into(),
            process_state: "running".into(),
            process_endable: true,
            ..Default::default()
        };
        let open = |listed: &[v1::AgentSession], session: v1::AgentSession, sending: bool| {
            let mut state = State::new(false, Some("local".into()));
            state.screen = app::Screen::Chat;
            state.agents.sessions = listed.to_vec();
            state.chat = Some(crate::state::Chat {
                device: "local".into(),
                // A list update can leave the chat's own copy without one.
                session: v1::AgentSession {
                    device_id: String::new(),
                    ..session
                },
                sending,
                ..Default::default()
            });
            state
        };
        let key = |state: &State| view_model(state).chat.unwrap().end_process_key;
        let listed = [endable.clone()];
        let state = open(&listed, endable.clone(), false);
        assert_eq!(key(&state), crate::catalog::row_key(&endable));
        // While this chat sends, and while the row's End is in flight.
        assert!(key(&open(&listed, endable.clone(), true)).is_empty());
        let mut ending = open(&listed, endable.clone(), false);
        ending
            .agent_ending
            .insert(crate::catalog::row_key(&endable));
        assert!(key(&ending).is_empty());
        // The row the intent would act on is gone.
        assert!(key(&open(&[], endable.clone(), false)).is_empty());
        // An older host, or a session this client may not act on, in the
        // chat's copy or in the listed row.
        for change in [
            (|s: &mut v1::AgentSession| s.process_endable = false) as fn(&mut v1::AgentSession),
            |s| s.state = "running".into(),
            |s| s.read_only = true,
            |s| s.archived = true,
        ] {
            let mut changed = endable.clone();
            change(&mut changed);
            assert!(key(&open(&listed, changed.clone(), false)).is_empty());
            assert!(key(&open(&[changed], endable.clone(), false)).is_empty());
        }
        // The host is offline.
        let mut offline = open(&listed, endable.clone(), false);
        offline.network = Some(v1::NetworkStatus {
            members: vec![v1::MemberView {
                device_id: "local".into(),
                presence: "unreachable".into(),
                ..Default::default()
            }],
            ..Default::default()
        });
        assert!(key(&offline).is_empty());
        // A side chat keeps End side chat.
        let side = v1::AgentSession {
            id: format!("btw:{}:{:032x}", "11111111-2222-4333-8444-555555555555", 1),
            mode: "sidechat".into(),
            ..endable.clone()
        };
        let state = open(std::slice::from_ref(&side), side.clone(), false);
        let chat = view_model(&state).chat.unwrap();
        assert!(chat.end_process_key.is_empty());
    }

    #[test]
    fn subagents_are_grouped_by_what_each_one_is_doing() {
        let mut state = State::new(false, Some("local".into()));
        state.screen = app::Screen::Chat;
        let child = |id: &str, own: &str, descendant: &str| v1::AgentSession {
            id: id.into(),
            provider: "claude".into(),
            state: own.into(),
            descendant_activity: descendant.into(),
            read_only: true,
            relationship: "subagent".into(),
            ..Default::default()
        };
        state.chat = Some(crate::state::Chat {
            session: v1::AgentSession {
                id: "parent".into(),
                provider: "claude".into(),
                state: "idle".into(),
                subagents: vec![
                    child("done-1", "idle", ""),
                    child("working-1", "running", ""),
                    child("unknown-1", "unknown", ""),
                    child("waiting-1", "waiting_approval", ""),
                    // Its worker exited: over, whatever its turn was.
                    child("done-2", "ended", ""),
                    // A descendant's activity is the row's, as the list shows it.
                    child("waiting-2", "idle", "waiting_approval"),
                    child("working-2", "unknown", "running"),
                ],
                subsessions: vec![child("subsession", "running", "")],
                ..Default::default()
            },
            ..Default::default()
        });
        let groups = |state: &State| -> Vec<(String, Vec<String>)> {
            view_model(state)
                .chat
                .unwrap()
                .subagent_groups
                .into_iter()
                .map(|g| (g.key, g.session_ids))
                .collect()
        };
        let group = |key: &str, ids: &[&str]| {
            (
                key.to_owned(),
                ids.iter().map(|id| id.to_string()).collect::<Vec<_>>(),
            )
        };
        assert_eq!(
            groups(&state),
            [
                group("waiting", &["waiting-1", "waiting-2"]),
                group("working", &["working-1", "working-2"]),
                group("done", &["done-1", "done-2"]),
                group("unknown", &["unknown-1"]),
            ]
        );
        // Rust writes each heading in the app's language.
        let titles: Vec<_> = view_model(&state)
            .chat
            .unwrap()
            .subagent_groups
            .into_iter()
            .map(|g| g.title)
            .collect();
        assert_eq!(
            titles,
            [
                t!(render::SUBAGENTS_WAITING),
                t!(render::SUBAGENTS_WORKING),
                t!(render::SUBAGENTS_DONE),
                t!(render::SUBAGENTS_UNKNOWN),
            ]
        );
        // Each row keeps the state its badge shows.
        let session = view_model(&state).chat.unwrap().session.unwrap();
        let shown: Vec<_> = session.subagents.iter().map(|s| s.state.as_str()).collect();
        assert_eq!(
            shown,
            [
                "idle",
                "running",
                "unknown",
                "waiting_approval",
                "idle",
                "waiting_approval",
                "running"
            ]
        );
        // An empty group is left out, and no subagent means no group.
        let subagents = &mut state.chat.as_mut().unwrap().session.subagents;
        subagents.retain(|s| s.id.starts_with("done"));
        assert_eq!(groups(&state), [group("done", &["done-1", "done-2"])]);
        state.chat.as_mut().unwrap().session.subagents.clear();
        assert!(groups(&state).is_empty());
    }

    /// ADR 0020: the switcher lists this device, then the online ones, then
    /// the offline ones, and turns into a list past four devices.
    #[test]
    fn the_device_picker_orders_by_presence_and_overflows() {
        let member = |id: &str, name: &str, presence: &str, is_self: bool| v1::MemberView {
            device_id: id.into(),
            name: name.into(),
            kind: "desktop".into(),
            presence: presence.into(),
            version: "1.5.0".into(),
            is_self,
            ..Default::default()
        };
        let devices = vec![
            member("d1", "zeta", "online", false),
            member("d2", "Alpha", "offline", false),
            member("d3", "mac", "", true),
            member("d4", "beta", "reconnecting", false),
        ];
        let picker = device_picker(&devices);
        let order: Vec<_> = picker
            .devices
            .iter()
            .map(|d| d.device_id.as_str())
            .collect();
        assert_eq!(order, ["d3", "d4", "d1", "d2"]);
        assert_eq!(picker.online, 3);
        assert!(!picker.overflow);
        assert_eq!(
            picker.devices[0].detail,
            format!("{} · 1.5.0", t!(render::DEVICE_THIS))
        );
        assert_eq!(
            picker.devices[1].detail,
            format!("{} · 1.5.0", t!(render::DEVICE_RECONNECTING))
        );
        assert_eq!(picker.devices[3].detail, t!(render::DEVICE_OFFLINE));
        assert!(!picker.devices[3].online);

        let mut more = devices.clone();
        more.push(member("d5", "gamma", "unreachable", false));
        let picker = device_picker(&more);
        assert!(picker.overflow);
        assert_eq!(picker.online, 3);
        assert_eq!(picker.devices.last().unwrap().device_id, "d5");
    }

    #[test]
    fn only_a_side_chat_is_shown_ended() {
        let mut state = State::new(false, Some("local".into()));
        state.screen = app::Screen::Chat;
        let parent = "11111111-1111-4111-8111-111111111111";
        let side = v1::AgentSession {
            id: format!("btw:{parent}:{:032x}", 1),
            provider: "claude".into(),
            mode: "sidechat".into(),
            relationship: "sidechat".into(),
            parent_session_id: parent.into(),
            state: "ended".into(),
            read_only: true,
            ..Default::default()
        };
        let subsession = v1::AgentSession {
            id: "22222222-2222-4222-8222-222222222222".into(),
            provider: "claude".into(),
            relationship: "subsession".into(),
            parent_session_id: parent.into(),
            state: "ended".into(),
            process_state: "ended".into(),
            ..Default::default()
        };
        state.chat = Some(crate::state::Chat {
            session: v1::AgentSession {
                id: parent.into(),
                provider: "claude".into(),
                mode: "code".into(),
                state: "ended".into(),
                process_state: "ended".into(),
                subsessions: vec![side.clone(), subsession],
                ..Default::default()
            },
            ..Default::default()
        });
        let chat = view_model(&state).chat.unwrap();
        let session = chat.session.unwrap();
        assert_eq!(session.state, "idle");
        assert_eq!(session.process_state, "ended");
        let children: Vec<_> = session
            .subsessions
            .iter()
            .map(|s| s.state.as_str())
            .collect();
        assert_eq!(children, ["ended", "idle"]);
        assert!(chat.composer_disabled_reason.is_empty());
        // Rust's own decisions keep the unprojected state.
        assert_eq!(state.chat.as_ref().unwrap().session.state, "ended");
        state.chat.as_mut().unwrap().session = side;
        let chat = view_model(&state).chat.unwrap();
        assert_eq!(chat.session.unwrap().state, "ended");
        assert_eq!(
            chat.composer_disabled_reason,
            t!(render::SIDE_CHAT_ENDED_READ_ONLY)
        );
    }

    #[test]
    fn child_completion_clears_list_and_content_in_the_same_projection() {
        let mut state = State::new(false, None);
        state.screen = app::Screen::Chat;
        let mut renderer = Renderer::default();
        for descendant in ["running", "", "running", "waiting_approval", ""] {
            let session = v1::AgentSession {
                id: "parent".into(),
                state: "idle".into(),
                descendant_activity: descendant.into(),
                ..Default::default()
            };
            state.agents.sessions = vec![session.clone()];
            if let Some(chat) = state.chat.as_mut() {
                chat.session = session;
            } else {
                state.chat = Some(crate::state::Chat {
                    session,
                    ..Default::default()
                });
            }
            let bytes = renderer.prepare(&state).unwrap();
            let vm = app::ViewModel::decode(bytes.as_slice()).unwrap();
            assert_eq!(
                vm.agents.unwrap().sessions[0].state,
                if descendant.is_empty() {
                    "idle"
                } else {
                    descendant
                }
            );
            let chat = vm.chat.unwrap();
            assert!(!chat.can_interrupt);
            assert_eq!(
                chat.timeline.iter().any(|b| b.id == "session-activity"),
                !descendant.is_empty()
            );
        }
    }

    #[test]
    fn completed_reply_keeps_its_history_while_worker_or_children_continue() {
        let mut state = State::new(false, None);
        state.screen = app::Screen::Chat;
        let message = |id: &str, kind: &str, phase: &str| v1::AgentMessage {
            id: id.into(),
            role: "assistant".into(),
            kind: kind.into(),
            text: id.into(),
            phase: phase.into(),
            ..Default::default()
        };
        state.chat = Some(crate::state::Chat {
            session: v1::AgentSession {
                provider: "claude".into(),
                state: "running".into(),
                ..Default::default()
            },
            messages: vec![
                message("tool", "tool_call", ""),
                message("reply", "text", "final_answer"),
                message("summary", "turn_summary", ""),
            ],
            ..Default::default()
        });
        let mut renderer = Renderer::default();
        let mut render = |state: &State| {
            let bytes = renderer.prepare(state).unwrap();
            app::ViewModel::decode(bytes.as_slice())
                .unwrap()
                .chat
                .unwrap()
                .timeline
        };
        // Exercise the saved summary styles independently of fresh-install defaults.
        state
            .work_display
            .set_worked(app::work_display::Style::OneLine);
        state
            .work_display
            .set_working(app::work_display::Style::LatestStep);
        let running = render(&state);
        assert_eq!(running[0].title, t!(timeline::TOOL_CALL, count = 1));
        assert!(!running[0].default_expanded);
        state
            .work_display
            .set_worked(app::work_display::Style::CollapseCommands);
        assert_eq!(render(&state)[0].title, t!(timeline::WORKED));
        state
            .work_display
            .set_worked(app::work_display::Style::OneLine);
        assert_eq!(render(&state), running);
        assert!(running[0].completed);
        assert_eq!(running[1].message.as_ref().unwrap().id, "reply");
        assert_eq!(running.last().unwrap().title, t!(timeline::WORKING));
        assert!(running.last().unwrap().children.is_empty());
        let session = &mut state.chat.as_mut().unwrap().session;
        session.state = "idle".into();
        session.descendant_activity = "running".into();
        let children = render(&state);
        assert_eq!(
            children.last().unwrap().title,
            t!(timeline::SUBAGENTS_WORKING)
        );
        assert!(!children.last().unwrap().completed, "work in progress");
        assert_eq!(children[..children.len() - 1], running[..running.len() - 1]);
        state.chat.as_mut().unwrap().session.descendant_activity = "waiting_approval".into();
        let attention = render(&state);
        assert_eq!(
            attention.last().unwrap().title,
            t!(timeline::SUBAGENTS_NEED_ATTENTION)
        );
        assert!(
            attention.last().unwrap().completed,
            "waiting on someone is not work in progress"
        );
        state
            .chat
            .as_mut()
            .unwrap()
            .session
            .descendant_activity
            .clear();
        let finished = render(&state);
        assert!(finished.iter().all(|b| b.id != "session-activity"));
        assert_eq!(finished, running[..running.len() - 1]);
        let chat = state.chat.as_mut().unwrap();
        chat.session.state = "running".into();
        chat.messages = vec![message("live", "tool_call", "")];
        chat.content_revision += 1;
        let live = render(&state);
        assert_eq!(
            live.len(),
            1,
            "ongoing work groups need no duplicate marker"
        );
        assert_eq!(live[0].title, t!(timeline::WORKING));
        assert_eq!(live[0].step_preview[0].id, "live");
        let chat = state.chat.as_mut().unwrap();
        chat.messages.clear();
        chat.content_revision += 1;
        assert_eq!(
            render(&state)[0].title,
            t!(timeline::WORKING),
            "waiting for the first message is still active"
        );
    }

    /// A host's new token count re-renders the Working block's progress
    /// without rebuilding the timeline (ADR 0010).
    #[test]
    fn turn_progress_updates_without_rebuilding_the_timeline() {
        let mut state = State::new(false, None);
        state.screen = app::Screen::Chat;
        state.chat = Some(crate::state::Chat {
            session: v1::AgentSession {
                provider: "claude".into(),
                state: "running".into(),
                ..Default::default()
            },
            messages: vec![v1::AgentMessage {
                id: "tool".into(),
                role: "assistant".into(),
                kind: "tool_call".into(),
                ..Default::default()
            }],
            ..Default::default()
        });
        let mut renderer = Renderer::default();
        let mut progress = |state: &State| {
            let bytes = renderer.prepare(state)?;
            let chat = app::ViewModel::decode(bytes.as_slice())
                .unwrap()
                .chat
                .unwrap();
            Some(chat.timeline.last().unwrap().progress.clone())
        };
        assert_eq!(progress(&state), Some(None), "nothing known yet");
        for tokens in [900, 1_500] {
            state.chat.as_mut().unwrap().session.turn_progress = Some(v1::TurnProgress {
                started_unix: 1_700_000_000,
                output_tokens: tokens,
                tokens_known: true,
            });
            let shown = progress(&state).unwrap().unwrap();
            assert_eq!(shown.started_unix, 1_700_000_000);
            assert_eq!(shown.tokens_label, crate::timeline::tokens_label(tokens));
        }
        assert_eq!(renderer.timeline_builds, 1);
    }

    /// The 2026-10-04 iPhone heat finding: the daemon refreshes a member's
    /// RTT, and its link label with it, about once a second. On a list or
    /// chat screen that alone must not re-render; a path change must.
    #[test]
    fn rtt_in_link_labels_does_not_rerender_lists_but_a_path_change_does() {
        let mut state = State::new(true, Some("phone".into()));
        state.screen = app::Screen::Agents;
        let member = |link: &str, rtt: u32| v1::MemberView {
            device_id: "mac".into(),
            link: link.into(),
            rtt_ms: rtt,
            ..Default::default()
        };
        state.network = Some(v1::NetworkStatus {
            members: vec![member("relay · 47 ms", 47)],
            ..Default::default()
        });
        let mut renderer = Renderer::default();
        assert!(renderer.prepare(&state).is_some());
        state.network.as_mut().unwrap().members[0] = member("relay · 52 ms", 52);
        assert!(renderer.prepare(&state).is_none());
        state.network.as_mut().unwrap().members[0] = member("direct · 3 ms", 3);
        assert!(renderer.prepare(&state).is_some());
    }

    #[test]
    fn only_the_rtt_is_stripped_from_a_link_label() {
        for (label, path) in [
            ("relay · 47 ms", "relay"),
            ("direct · 3 ms", "direct"),
            ("connected", "connected"),
            ("relay · fast ms", "relay · fast ms"),
            ("relay ·  ms", "relay ·  ms"),
        ] {
            let mut link = label.to_string();
            strip_rtt(&mut link);
            assert_eq!(link, path);
        }
    }

    /// Terminal frames arrive at up to 60 Hz: they are part of the view only
    /// on the terminal's own screen.
    #[test]
    fn a_terminal_is_shown_only_on_its_screen() {
        let mut state = State::new(true, Some("phone".into()));
        state.terminal = Some(crate::state::Terminal {
            device: "mac".into(),
            session: "s".into(),
            kind: crate::state::TerminalKind::Remote {
                _attach: None,
                lease: None,
                leased: false,
                input: Default::default(),
            },
            source: "iterm2".into(),
            cols: 80,
            rows: 24,
            lines: Vec::new(),
            cursor: (0, 0),
            ended: false,
            status: String::new(),
            rev: 0,
            desktop_attach_command: String::new(),
            iterm2_attach_command: String::new(),
            native_sources: Vec::new(),
            theme: None,
            cursor_hidden: false,
            history: Default::default(),
            paste_review: None,
            mouse: Default::default(),
        });
        state.screen = app::Screen::Agents;
        assert!(project(&state, false).terminal.is_none());
        state.screen = app::Screen::Terminal;
        assert!(project(&state, false).terminal.is_some());
    }

    #[test]
    fn hidden_phone_defers_views_until_foreground_without_losing_changes() {
        let mut state = State::new(true, None);
        let mut renderer = Renderer::default();
        assert!(renderer.prepare(&state).is_some());
        state.foreground = false;
        state.screen = app::Screen::Settings;
        assert!(renderer.prepare(&state).is_none());
        state.foreground = true;
        let bytes = renderer.prepare(&state).unwrap();
        assert_eq!(
            app::ViewModel::decode(bytes.as_slice()).unwrap().screen,
            app::Screen::Settings as i32
        );
        assert!(renderer.prepare(&state).is_none());
    }

    #[test]
    fn chat_noops_skip_encoding_and_reuse_timeline_without_hiding_permission_changes() {
        let mut state = State::new(false, Some("local".into()));
        state.screen = app::Screen::Chat;
        state.stack = vec![app::Screen::Agents];
        state.self_info = Some(v1::DeviceInfo {
            state: Some(v1::DeviceState {
                accessibility: "granted".into(),
                ..Default::default()
            }),
            ..Default::default()
        });
        state.network = Some(v1::NetworkStatus {
            has_network: true,
            members: vec![v1::MemberView {
                device_id: "local".into(),
                kind: "desktop".into(),
                ..Default::default()
            }],
            ..Default::default()
        });
        state.chat = Some(crate::state::Chat {
            content_revision: crate::state::next_content_revision(),
            session: v1::AgentSession {
                id: "s".into(),
                state: "idle".into(),
                ..Default::default()
            },
            messages: (0..1000)
                .map(|i| v1::AgentMessage {
                    id: i.to_string(),
                    kind: "text".into(),
                    role: "assistant".into(),
                    text: "long message ".repeat(128),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        });
        let mut renderer = Renderer::default();
        let first = renderer.prepare(&state).unwrap();
        let chat = app::ViewModel::decode(first.as_slice())
            .unwrap()
            .chat
            .unwrap();
        let initial_revision = chat.content_revision;
        assert_eq!(chat.message_count, 1000);
        assert_eq!(
            chat.timeline.len(),
            200,
            "each visible reply is its own block"
        );
        for i in 1..=100 {
            state
                .self_info
                .as_mut()
                .unwrap()
                .state
                .as_mut()
                .unwrap()
                .uptime_secs = i;
            state.network.as_mut().unwrap().members[0].rtt_ms = i as u32;
            assert!(renderer.prepare(&state).is_none());
        }
        assert_eq!(renderer.timeline_builds, 1);
        eprintln!(
            "100 unchanged chat updates: 0 encodes/callbacks; avoided {} bytes of full snapshots",
            first.len() * 100
        );
        state
            .self_info
            .as_mut()
            .unwrap()
            .state
            .as_mut()
            .unwrap()
            .accessibility = "missing".into();
        let permissions = renderer.prepare(&state).unwrap();
        let shown = app::ViewModel::decode(permissions.as_slice()).unwrap();
        assert_eq!(shown.self_.unwrap().state.unwrap().accessibility, "missing");
        assert_eq!(renderer.timeline_builds, 1);
        let chat = state.chat.as_mut().unwrap();
        chat.messages.last_mut().unwrap().text = "updated streaming reply".into();
        chat.content_revision = crate::state::next_content_revision();
        let updated = renderer.prepare(&state).unwrap();
        let updated_chat = app::ViewModel::decode(updated.as_slice())
            .unwrap()
            .chat
            .unwrap();
        assert_eq!(updated_chat.message_count, 1000);
        assert_ne!(updated_chat.content_revision, initial_revision);
        let timeline = updated_chat.timeline;
        assert_eq!(
            timeline.last().unwrap().message.as_ref().unwrap().text,
            "updated streaming reply"
        );
        assert_eq!(renderer.timeline_builds, 2);
        state.screen = app::Screen::Agents;
        let hidden = renderer.prepare(&state).unwrap();
        assert!(
            app::ViewModel::decode(hidden.as_slice())
                .unwrap()
                .chat
                .is_none()
        );
        state.screen = app::Screen::Settings;
        renderer.prepare(&state).unwrap();
        state
            .self_info
            .as_mut()
            .unwrap()
            .state
            .as_mut()
            .unwrap()
            .uptime_secs += 1;
        assert!(
            renderer.prepare(&state).is_some(),
            "details keep live metrics"
        );
    }

    #[test]
    fn legacy_home_routes_to_agents_and_chat_keeps_the_agents_workspace() {
        let mut state = State::new(false, Some("local".into()));
        state.go(app::Screen::Home);
        assert_eq!(state.screen, app::Screen::Agents);
        assert_eq!(state.workspace(), app::Screen::Agents);
        state.go(app::Screen::Chat);
        assert_eq!(view_model(&state).workspace, app::Screen::Agents as i32);
        state.back();
        assert_eq!(state.screen, app::Screen::Agents);
        assert!(!state.can_go_back());
    }

    #[test]
    fn back_availability_and_target_come_from_the_core_stack() {
        use app::Screen;
        let mut state = State::new(true, Some("phone".into()));
        assert!(!view_model(&state).can_go_back);
        state.screen = Screen::Agents;
        state.go(Screen::Chat);
        assert!(view_model(&state).can_go_back);
        state.go(Screen::Files);
        state.go(Screen::File);
        assert_eq!(
            view_model(&state).navigation_path,
            vec![
                Screen::Agents as i32,
                Screen::Chat as i32,
                Screen::Files as i32,
                Screen::File as i32
            ]
        );
        state.back();
        assert_eq!(state.screen, Screen::Files);
        state.back();
        assert_eq!(state.screen, Screen::Chat);
        state.back();
        assert_eq!(state.screen, Screen::Agents);
        assert!(!view_model(&state).can_go_back);
        state.back();
        assert_eq!(state.screen, Screen::Agents);
    }

    #[test]
    fn desktop_actions_follow_the_local_platform_and_selected_peer() {
        let mut state = State::new(false, None);
        state.network = Some(v1::NetworkStatus {
            members: vec![v1::MemberView {
                device_id: "peer".into(),
                kind: "desktop".into(),
                ..Default::default()
            }],
            ..Default::default()
        });
        state.selected = "peer".into();
        for (platform, show_share, show_view) in [
            ("macos", true, false),
            ("windows", false, true),
            ("ios", false, false),
        ] {
            state.self_info = Some(v1::DeviceInfo {
                platform: platform.into(),
                state: Some(v1::DeviceState {
                    desktop_host_available: show_share,
                    desktop_viewer_available: show_view,
                    ..Default::default()
                }),
                ..Default::default()
            });
            let actions = device_actions(&state);
            assert_eq!(
                (actions.can_share_desktop, actions.can_view_desktop),
                (show_share, show_view)
            );
        }
        state.network.as_mut().unwrap().members[0].is_self = true;
        assert!(!device_actions(&state).can_view_desktop);
    }

    #[test]
    fn mobile_members_stay_in_network_settings_but_are_not_service_targets() {
        let mut state = State::new(true, Some("phone".into()));
        state.network = Some(v1::NetworkStatus {
            has_network: true,
            members: ["desktop", "server", "phone", "tablet", "unknown"]
                .into_iter()
                .map(|kind| v1::MemberView {
                    device_id: kind.into(),
                    kind: kind.into(),
                    is_self: kind == "phone",
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        });
        let vm = view_model(&state);
        assert_eq!(vm.network.unwrap().members.len(), 5);
        assert_eq!(
            vm.service_devices
                .iter()
                .map(|m| m.device_id.as_str())
                .collect::<Vec<_>>(),
            ["desktop", "server"]
        );
        assert!(!vm.local_device_has_services);
        assert!(!vm.selected_device_has_services);
        state.selected = "desktop".into();
        assert!(view_model(&state).selected_device_has_services);
    }

    fn member(id: &str, kind: &str, role: &str, is_self: bool) -> v1::MemberView {
        v1::MemberView {
            device_id: id.into(),
            kind: kind.into(),
            role: role.into(),
            is_self,
            ..Default::default()
        }
    }

    #[test]
    fn blackout_switch_requires_live_status_from_the_selected_mac() {
        let mut phone = State::new(true, Some("phone".into()));
        let mut mac = member("mac", "desktop", "member", false);
        mac.connected = true;
        phone.network = Some(v1::NetworkStatus {
            members: vec![mac],
            ..Default::default()
        });
        phone.selected = "mac".into();
        assert!(device_actions(&phone).blackout.is_none());
        let mode = v1::DisplayBlackout {
            enabled: true,
            status: "active".into(),
            status_text: None,
        };
        phone.manual_devices.insert(
            "mac".into(),
            v1::DeviceInfo {
                device_id: "mac".into(),
                platform: "macos".into(),
                state: Some(v1::DeviceState {
                    blackout: Some(mode.clone()),
                    ..Default::default()
                }),
                ..Default::default()
            },
        );
        assert_eq!(device_actions(&phone).blackout, Some(mode));
        phone.embedded = false;
        assert!(device_actions(&phone).blackout.is_none());
        phone.embedded = true;
        phone.network.as_mut().unwrap().members[0].connected = false;
        assert!(device_actions(&phone).blackout.is_none());
    }

    #[test]
    fn device_page_actions_follow_role_kind_and_mode() {
        let mut phone = State::new(true, Some("phone".into()));
        phone.network = Some(v1::NetworkStatus {
            has_network: true,
            members: vec![
                member("phone", "phone", "admin", true),
                member("mac", "desktop", "member", false),
            ],
            ..Default::default()
        });
        phone.selected = "mac".into();
        let mac = view_model(&phone).device_actions.unwrap();
        assert!(mac.can_cover && mac.can_ssh && mac.show_access);
        assert!(mac.can_edit_access && mac.can_remove);
        phone.selected = "phone".into();
        let own = view_model(&phone).device_actions.unwrap();
        assert!(own.can_edit_access);
        assert!(!own.can_cover && !own.can_ssh && !own.can_remove);
        assert!(own.show_access, "an admin's own page summarises access");

        let mut desktop = State::new(false, Some("mac".into()));
        desktop.network = Some(v1::NetworkStatus {
            has_network: true,
            members: vec![
                member("mac", "desktop", "member", true),
                member("phone", "phone", "admin", false),
            ],
            ..Default::default()
        });
        desktop.selected = "phone".into();
        let phone_page = view_model(&desktop).device_actions.unwrap();
        assert!(!phone_page.can_cover, "only desktops are covered");
        assert!(!phone_page.can_ssh, "in-app SSH is a phone core's");
        assert!(!phone_page.can_edit_access && !phone_page.can_remove);
        assert!(
            !phone_page.show_access,
            "a member without grants shows nothing"
        );
    }

    #[test]
    fn compact_wrap_ups_require_an_optional_claude_choice() {
        let mut state = State::new(false, Some("local".into()));
        state.screen = app::Screen::Chat;
        let args = serde_json::json!({
            "recap": "Checks passed.", "ask": "Continue?",
            "actions": [{"label": "Continue"}, {"label": "Later"}]
        });
        let wrap = muster_agent::claude_cards::wrap_up(&args, "wrap", "s").unwrap();
        let mut blocked = wrap.clone();
        blocked.id = "blocked".into();
        blocked.optional = false;
        let mut generic = wrap.clone();
        generic.id = "generic".into();
        generic.questions[0].id = "ordinary".into();
        state.chat = Some(crate::state::Chat {
            session: v1::AgentSession {
                provider: "claude".into(),
                ..Default::default()
            },
            interactions: vec![generic, wrap.clone(), blocked],
            ..Default::default()
        });
        assert_eq!(
            view_model(&state).chat.unwrap().compact_wrap_up_ids,
            [wrap.id]
        );
        state.chat.as_mut().unwrap().session.provider = "codex".into();
        assert!(
            view_model(&state)
                .chat
                .unwrap()
                .compact_wrap_up_ids
                .is_empty()
        );
    }

    #[test]
    fn chat_view_carries_the_decisions_and_lists_queued_messages_once() {
        let mut state = State::new(false, Some("local".into()));
        state.screen = app::Screen::Chat;
        let interaction = |id: &str, kind: &str| v1::PendingInteraction {
            id: id.into(),
            kind: kind.into(),
            ..Default::default()
        };
        state.chat = Some(crate::state::Chat {
            session: v1::AgentSession {
                provider: "codex".into(),
                mode: "chat".into(),
                state: "running".into(),
                ..Default::default()
            },
            interactions: vec![
                interaction("q", muster_agent::queue::KIND),
                interaction("a", "approval"),
            ],
            ..Default::default()
        });
        let chat = view_model(&state).chat.unwrap();
        assert_eq!(chat.interactions.len(), 1);
        assert_eq!(chat.interactions[0].id, "a");
        assert_eq!(chat.queue.unwrap().messages.len(), 1);
        assert!(chat.can_interrupt && chat.can_choose_model && !chat.can_browse_files);
        assert_eq!(chat.provider_label, "ChatGPT");
        assert_eq!(
            chat.composer_placeholder,
            t!(render::PLACEHOLDER_ASK_CHATGPT)
        );

        let session = &mut state.chat.as_mut().unwrap().session;
        session.mode = String::new();
        session.state = "idle".into();
        // A session whose record gives no directory has no files to show.
        assert!(!view_model(&state).chat.unwrap().can_browse_files);
        state.chat.as_mut().unwrap().session.cwd = "/Users/example/project".into();
        let chat = view_model(&state).chat.unwrap();
        assert!(!chat.can_interrupt && chat.can_choose_model && chat.can_browse_files);
        assert_eq!(chat.provider_label, "Codex");
        assert_eq!(
            chat.composer_placeholder,
            t!(render::PLACEHOLDER_DO_ANYTHING)
        );
        let session = &mut state.chat.as_mut().unwrap().session;
        session.message_count = 3;
        assert_eq!(
            view_model(&state).chat.unwrap().composer_placeholder,
            t!(render::PLACEHOLDER_WORK_WITH_CODEX)
        );
        let session = &mut state.chat.as_mut().unwrap().session;
        session.composer_suggestion = "Commit and install it".into();
        assert_eq!(
            view_model(&state).chat.unwrap().composer_suggestion,
            "Commit and install it"
        );
        // The suggestion is the empty composer's ghost text (ADR 0010).
        assert_eq!(
            view_model(&state).chat.unwrap().composer_placeholder,
            "Commit and install it"
        );
        // Never while a turn runs: the app's own hint comes back.
        state.chat.as_mut().unwrap().session.state = "running".into();
        let chat = view_model(&state).chat.unwrap();
        assert!(chat.composer_suggestion.is_empty());
        assert_eq!(chat.composer_placeholder, "Work with Codex");
        state.chat.as_mut().unwrap().session.state = "idle".into();
        // A CLI session has no hint of its own but shows the CLI's.
        state.chat.as_mut().unwrap().session.mode = "cli".into();
        assert_eq!(
            view_model(&state).chat.unwrap().composer_placeholder,
            "Commit and install it"
        );
        state.chat.as_mut().unwrap().session.mode = String::new();
        state.chat.as_mut().unwrap().session.read_only = true;
        assert_eq!(
            view_model(&state).chat.unwrap().composer_placeholder,
            t!(render::PLACEHOLDER_WORK_WITH_CODEX)
        );
        assert!(
            view_model(&state)
                .chat
                .unwrap()
                .composer_suggestion
                .is_empty()
        );
        state.chat.as_mut().unwrap().session.read_only = false;
        let session = &mut state.chat.as_mut().unwrap().session;
        session.composer_suggestion.clear();
        session.provider = "claude".into();
        assert_eq!(
            view_model(&state).chat.unwrap().composer_placeholder,
            t!(render::PLACEHOLDER_CLAUDE)
        );
        state.chat.as_mut().unwrap().session.provider = "codex".into();

        state.chat.as_mut().unwrap().session.read_only = true;
        state.chat.as_mut().unwrap().session.state = "running".into();
        let readonly = view_model(&state).chat.unwrap();
        assert!(
            !readonly.can_interrupt && !readonly.can_choose_model && !readonly.can_browse_files
        );
        assert!(readonly.interactions.is_empty());
        assert!(readonly.queue.unwrap().messages.is_empty());
        state.chat.as_mut().unwrap().session.read_only = false;

        // A cloud session: the provider's cloud label, prompts only.
        let session = &mut state.chat.as_mut().unwrap().session;
        session.mode = "cloud".into();
        session.state = "running".into();
        let chat = view_model(&state).chat.unwrap();
        assert!(!chat.can_interrupt && !chat.can_choose_model && !chat.can_browse_files);
        assert_eq!(chat.provider_label, "Codex Cloud");
        assert_eq!(chat.composer_placeholder, "");
        state.chat.as_mut().unwrap().session.provider = "claude".into();
        assert_eq!(
            view_model(&state).chat.unwrap().provider_label,
            "Claude Cloud"
        );
    }

    #[test]
    fn workspace_follows_the_native_cli_owner_and_directory() {
        let mut state = State::new(false, Some("local".into()));
        state.screen = app::Screen::Chat;
        let mut browse = |id: &str, provider: &str, mode: &str, cwd: &str, read_only| {
            state.chat = Some(crate::state::Chat {
                device: "remote".into(),
                session: v1::AgentSession {
                    device_id: "remote".into(),
                    id: id.into(),
                    provider: provider.into(),
                    mode: mode.into(),
                    cwd: cwd.into(),
                    read_only,
                    ..Default::default()
                },
                ..Default::default()
            });
            view_model(&state).chat.unwrap().can_browse_files
        };
        let root = "/workspace";
        for provider in ["codex-cli", "claude-cli"] {
            let id = format!("{provider}:00:01");
            assert!(browse(&id, provider, "cli", root, false));
            assert!(browse("orca:00:01", provider, "cli", r"C:\work", false));
            assert!(!browse(&id, provider, "cli", "", false));
            assert!(!browse(&id, provider, "cli", root, true));
            assert!(!browse("native", provider, "cli", root, false));
            for mode in ["", "orca", "chat", "cloud", "sidechat"] {
                assert!(!browse(&id, provider, mode, root, false));
            }
        }
        assert!(!browse("codex-cli:00:01", "claude-cli", "cli", root, false));
        assert!(!browse("orca:00:01", "codex", "cli", root, false));
        assert!(!browse("orca:00:01", "unknown", "cli", root, false));
    }

    /// ADR 0010: the composer names the model (the selected option, else
    /// the transcript's last), offers a choice only where one can be made,
    /// and shows the microphone only once voice input is configured.
    #[test]
    fn the_composer_names_the_model_and_offers_choices_and_voice() {
        let mut state = State::new(false, Some("local".into()));
        state.screen = app::Screen::Chat;
        let usage = |id: &str, model: &str| v1::AgentMessage {
            id: id.into(),
            kind: "turn_summary".into(),
            usage: Some(v1::TurnUsage {
                model: model.into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        state.chat = Some(crate::state::Chat {
            session: v1::AgentSession {
                id: "codex-cli:00:01".into(),
                provider: "codex-cli".into(),
                mode: "cli".into(),
                ..Default::default()
            },
            messages: vec![usage("t1", "model-old"), usage("t2", "model-recorded")],
            ..Default::default()
        });
        let chat = view_model(&state).chat.unwrap();
        // A CLI session on a host whose daemon is not yet known may choose;
        // the transcript names the model until the options are read.
        assert!(chat.can_choose_model && chat.model_editable);
        assert_eq!(chat.current_model, "model-recorded");
        assert!(chat.current_effort.is_empty());
        assert!(!chat.voice.as_ref().unwrap().available);
        // Nothing known about voice yet: no microphone at all.
        assert!(!chat.voice.as_ref().unwrap().setup);

        state.chat.as_mut().unwrap().options = Some(v1::AgentChatOptions {
            models: vec![
                v1::AgentChatOption {
                    name: "Model A".into(),
                    ..Default::default()
                },
                v1::AgentChatOption {
                    name: "Model B".into(),
                    selected: true,
                    ..Default::default()
                },
            ],
            effort: "High".into(),
            ..Default::default()
        });
        let chat = view_model(&state).chat.unwrap();
        assert_eq!(chat.current_model, "Model B");
        assert_eq!(chat.current_effort, "High");

        // A fixed model is shown, never offered.
        state
            .chat
            .as_mut()
            .unwrap()
            .options
            .as_mut()
            .unwrap()
            .model_fixed = true;
        let chat = view_model(&state).chat.unwrap();
        assert!(chat.can_choose_model && !chat.model_editable);

        // A daemon that does not advertise CLI choices offers none.
        state.self_info = Some(v1::DeviceInfo {
            device_id: "local".into(),
            services: vec!["agent".into()],
            ..Default::default()
        });
        state.chat.as_mut().unwrap().session.device_id = "local".into();
        assert!(!view_model(&state).chat.unwrap().can_choose_model);
        state
            .self_info
            .as_mut()
            .unwrap()
            .services
            .push(muster_proto::CLI_MODEL_OPTIONS.into());
        assert!(view_model(&state).chat.unwrap().can_choose_model);

        // The legacy CLI group and a cloud session choose nothing.
        state.chat.as_mut().unwrap().session.mode = "orca".into();
        assert!(!view_model(&state).chat.unwrap().can_choose_model);
        state.chat.as_mut().unwrap().session.mode = "cli".into();

        // ADR 0020: a device that can record but has no service yet still
        // shows the microphone, as the way into the voice settings.
        state.voice_input = v1::VoiceInputStatus {
            supported: true,
            ..Default::default()
        };
        let voice = view_model(&state).chat.unwrap().voice.unwrap();
        assert!(voice.setup && !voice.available);
        state.voice_input.enabled = true;
        assert!(view_model(&state).chat.unwrap().voice.unwrap().setup);

        state.voice_input = v1::VoiceInputStatus {
            supported: true,
            enabled: true,
            key_stored: true,
            ..Default::default()
        };
        let voice = view_model(&state).chat.unwrap().voice.unwrap();
        assert!(voice.available && !voice.setup && !voice.on_device);
        // ADR 0010: Apple's on-device recognizer needs no key, and the
        // shell is told to ask for the Speech Recognition permission.
        state.voice_input = v1::VoiceInputStatus {
            supported: true,
            enabled: true,
            api_format: "apple".into(),
            ..Default::default()
        };
        let voice = view_model(&state).chat.unwrap().voice.unwrap();
        let apple = muster_agent::voice::ON_DEVICE;
        assert_eq!(
            (voice.available, voice.on_device, voice.setup),
            (apple, apple, !apple)
        );
        state.voice_input.key_stored = true;
        state.chat.as_mut().unwrap().session.read_only = true;
        let voice = view_model(&state).chat.unwrap().voice.unwrap();
        assert!(!voice.available && !voice.setup);
    }

    #[test]
    fn join_text_names_each_phase() {
        let text = |phase: &str, message: &str| {
            join_text(&app::JoinView {
                phase: phase.into(),
                message: message.into(),
            })
        };
        assert_eq!(text("connecting", ""), t!(render::JOIN_CONNECTING));
        assert_eq!(text("failed", ""), t!(render::JOIN_FAILED));
        assert_eq!(text("failed", "invite expired"), "invite expired");
        assert_eq!(text("idle", ""), "");
    }
}

/// What the join screen says for its phase.
fn join_text(join: &app::JoinView) -> String {
    match join.phase.as_str() {
        "connecting" => muster_i18n::text(k::render::JOIN_CONNECTING),
        "waiting_approval" => muster_i18n::text(k::render::JOIN_WAITING_APPROVAL),
        "joined" => muster_i18n::text(k::render::JOIN_JOINED),
        "failed" if join.message.is_empty() => muster_i18n::text(k::render::JOIN_FAILED),
        _ => return join.message.clone(),
    }
    .into()
}

/// Show the workspace of this session only. The daemon resolves its root
/// from the session ID on each read, including pre-migration CLI IDs.
fn can_browse_files(state: &State, session: &v1::AgentSession) -> bool {
    use muster_agent::session_ref::{LEGACY_CLI_NAMESPACE, SessionRef};
    if session.read_only || session.cwd.is_empty() {
        return false;
    }
    match (session.mode.as_str(), SessionRef::parse(&session.id)) {
        ("cli", SessionRef::Cli { namespace, .. }) => {
            (namespace == session.provider || namespace == LEGACY_CLI_NAMESPACE)
                && muster_agent::route::capabilities(&session.provider, Domain::Cli)
                    .is_some_and(|set| set.offers(Capability::Files))
        }
        ("cli" | "orca" | "sidechat" | "chat" | "cloud", _) => false,
        (_, SessionRef::App { .. }) => offers(state, session, Capability::Files),
        _ => false,
    }
}

/// Whether the composer offers a model and effort choice for `session`
/// (ADR 0010): a desktop app or Orca session whose profile declares one, or
/// a Codex / Claude Code CLI session on a Mac whose daemon chooses them.
pub(crate) fn chooses_model(state: &State, session: &muster_proto::v1::AgentSession) -> bool {
    match session.mode.as_str() {
        "cloud" | "orca" | "sidechat" => false,
        "cli" => {
            let host = if state.is_self(&session.device_id) {
                state.self_info.as_ref()
            } else {
                state.manual_devices.get(&session.device_id)
            };
            !session.read_only
                && muster_agent::route::capabilities(&session.provider, Domain::Cli)
                    .is_some_and(|set| set.offers(Capability::ModelOptions))
                && host.is_none_or(|info| {
                    info.services
                        .iter()
                        .any(|s| s == muster_proto::CLI_MODEL_OPTIONS)
                })
        }
        _ => offers(state, session, Capability::ModelOptions),
    }
}

/// The model the composer names: the selected option once read, else the
/// model the transcript last recorded for a turn.
fn current_model(chat: &crate::state::Chat) -> String {
    if let Some(selected) = chat
        .options
        .as_ref()
        .and_then(|o| o.models.iter().find(|m| m.selected))
    {
        return selected.name.clone();
    }
    chat.messages
        .iter()
        .rev()
        .filter_map(|m| m.usage.as_ref())
        .map(|u| u.model.trim())
        .find(|model| !model.is_empty())
        .unwrap_or_default()
        .to_owned()
}

/// The platform and services `device` last reported: this device's own,
/// or a member's from its latest DeviceInfo poll that succeeded. A failed
/// poll or a reconnect does not forget them; they go when the member leaves
/// the network (`State::known_hosts`, ADR 0005). `None` for a host this
/// client has not heard from.
pub(crate) fn host_services<'a>(state: &'a State, device: &str) -> Option<(&'a str, &'a [String])> {
    if state.is_self(device) {
        return state
            .self_info
            .as_ref()
            .map(|info| (info.platform.as_str(), info.services.as_slice()));
    }
    state
        .manual_devices
        .get(device)
        .map(|info| (info.platform.as_str(), info.services.as_slice()))
        .or_else(|| {
            state
                .known_hosts
                .get(device)
                .map(|host| (host.platform.as_str(), host.services.as_slice()))
        })
}

/// What the adapter of the session's host implements, apart from what the
/// provider's profile declares: a Windows host's desktop agent sessions
/// take prompts only (ADR 0005). The host is judged by what it last
/// reported, so the limit holds while it reconnects. A host this client
/// has never heard from is not limited.
pub(crate) fn host_limit(
    state: &State,
    session: &muster_proto::v1::AgentSession,
) -> muster_agent::route::CapabilitySet {
    let (platform, services) = host_services(state, &session.device_id).unwrap_or(("", &[]));
    muster_agent::route::host_limit(
        &session.provider,
        Domain::of(&session.id),
        platform,
        services,
    )
}

/// The open chat's catalog row key when End process is offered for it (ADR
/// 0008), empty otherwise. End acts on the listed row with this key, so
/// that row and the chat's own session must both pass the catalog's rule,
/// and the chat must not be sending.
fn end_process_key(state: &State, chat: &crate::state::Chat) -> String {
    if chat.sending || !crate::catalog::ends_process(&chat.session) {
        return String::new();
    }
    state
        .agents
        .sessions
        .iter()
        .chain(&state.agents_search_sessions)
        .find(|s| {
            s.device_id == chat.device
                && s.provider == chat.session.provider
                && s.id == chat.session.id
        })
        .filter(|s| crate::catalog::can_end_process(state, s))
        .map(crate::catalog::row_key)
        .unwrap_or_default()
}

/// Whether the session's app declares a capability in its profile
/// (`muster_agent::route`) and the adapter of its host implements it.
/// Orca's control needs no owner's switch (ADR 0011), so no machine's
/// services narrow its profile. A provider this build has no profile for
/// (a newer daemon's app) is not hidden: the target still decides every
/// call.
fn offers(state: &State, session: &muster_proto::v1::AgentSession, capability: Capability) -> bool {
    !session.read_only
        && host_limit(state, session).offers(capability)
        && muster_agent::route::capabilities(&session.provider, Domain::App)
            .is_none_or(|offered| offered.offers(capability))
}

/// The provider as the user knows it: a Chat-mode conversation is the
/// desktop app's (ChatGPT for codex), a cloud session the provider's cloud
/// (Claude Cloud), an agent session the agent's (Claude Code, DeepSeek
/// Harness); an unknown provider shows its own name.
fn provider_label(session: &muster_proto::v1::AgentSession) -> String {
    if let Some(cli) = muster_core::apps::native_cli(&session.provider) {
        return cli.label.into();
    }
    if session.mode == "orca" {
        return "CLI".into();
    }
    let Some(app) = muster_core::apps::app(&session.provider) else {
        return session.provider.clone();
    };
    if session.mode == "cloud"
        && let Some(cloud) = muster_agent::profile::cloud(&session.provider)
    {
        return cloud.label.into();
    }
    match &app.chat {
        Some(chat) if session.mode == "chat" => chat.label,
        _ => app.agent_label,
    }
    .into()
}

/// What the provider's own app shows in an empty composer. Codex names its
/// home and follow-up composers differently (its `homePage.composer.
/// placeholder.askAnything.v2` and `composer.placeholder.workWithCodex`) and
/// its Chat mode `Ask ChatGPT`; Claude is Claude.app's new-chat text. Empty
/// leaves the shell's own.
fn composer_placeholder(session: &muster_proto::v1::AgentSession, has_messages: bool) -> String {
    match (session.provider.as_str(), session.mode.as_str()) {
        (_, "cli" | "orca" | "cloud") => "",
        ("codex", "chat") => muster_i18n::text(k::render::PLACEHOLDER_ASK_CHATGPT),
        ("codex", _) if has_messages => muster_i18n::text(k::render::PLACEHOLDER_WORK_WITH_CODEX),
        ("codex", _) => muster_i18n::text(k::render::PLACEHOLDER_DO_ANYTHING),
        ("claude", _) => muster_i18n::text(k::render::PLACEHOLDER_CLAUDE),
        _ => "",
    }
    .into()
}

/// What the selected device's page offers (ARCHITECTURE §3.7: decided here,
/// rendered by the shells; the target still authorizes every call).
/// Chips for up to this many devices; more get a searchable list (ADR 0020).
const DEVICE_CHIPS: usize = 4;

/// The device switcher above Agents and Terminals: this device first, then
/// the others online, then the offline ones, each by name.
fn device_picker(devices: &[muster_proto::v1::MemberView]) -> app::DevicePickerView {
    let mut choices: Vec<app::DeviceChoice> = devices
        .iter()
        .map(|m| {
            let online = m.is_self || !crate::state::member_offline(m);
            let status = if m.is_self {
                muster_i18n::text(k::render::DEVICE_THIS)
            } else if !online {
                muster_i18n::text(k::render::DEVICE_OFFLINE)
            } else if m.presence == "reconnecting" {
                muster_i18n::text(k::render::DEVICE_RECONNECTING)
            } else if m.presence == "connecting" {
                muster_i18n::text(k::render::DEVICE_CONNECTING)
            } else {
                muster_i18n::text(k::render::DEVICE_ONLINE)
            };
            let detail = if m.version.is_empty() || !online {
                status.to_owned()
            } else {
                format!("{status} · {}", m.version)
            };
            app::DeviceChoice {
                device_id: m.device_id.clone(),
                name: m.name.clone(),
                kind: m.kind.clone(),
                online,
                is_self: m.is_self,
                detail,
            }
        })
        .collect();
    choices.sort_by(|a, b| {
        (!a.is_self, !a.online, a.name.to_lowercase(), &a.device_id).cmp(&(
            !b.is_self,
            !b.online,
            b.name.to_lowercase(),
            &b.device_id,
        ))
    });
    app::DevicePickerView {
        online: choices.iter().filter(|c| c.online).count() as u32,
        overflow: choices.len() > DEVICE_CHIPS,
        devices: choices,
    }
}

pub(crate) fn remote_workspace(state: &State) -> app::RemoteWorkspaceView {
    let session = state.desktop_session.as_ref();
    let devices: Vec<_> = state
        .network
        .iter()
        .flat_map(|n| &n.members)
        .filter(|m| m.kind == "desktop" && !m.is_self)
        .map(|m| app::RemoteDevice {
            device_id: m.device_id.clone(),
            name: m.name.clone(),
            connected: m.connected,
        })
        .collect();
    let requested = session.map(|s| &s.device).unwrap_or(&state.remote_selected);
    let selected = devices.iter().find(|d| d.device_id == *requested);
    let can_connect = session.is_none()
        && selected.is_some_and(|d| d.connected)
        && state
            .self_info
            .as_ref()
            .and_then(|i| i.state.as_ref())
            .is_some_and(|s| s.desktop_viewer_available);
    let selected_device = if session.is_some() || selected.is_some() {
        requested.clone()
    } else {
        String::new()
    };
    app::RemoteWorkspaceView {
        settings: Some(state.desktop_preferences.settings),
        devices,
        selected_device,
        can_connect,
        mouse: session.is_some_and(|s| s.mouse),
        keyboard: session.is_some_and(|s| s.keyboard),
        native_session: session.filter(|s| s.pointer.is_some()).map_or(0, |s| s.id),
        jpeg: session.map_or_else(Vec::new, |s| s.jpeg.clone()),
        session_open: session.is_some(),
        status: session.map(|s| s.status.clone()).unwrap_or_default(),
        takeover: session.and_then(|s| s.takeover.clone()),
    }
}

pub(crate) fn device_actions(state: &State) -> app::DeviceActions {
    let Some(network) = &state.network else {
        return app::DeviceActions::default();
    };
    let target = state.target();
    let Some(member) = network.members.iter().find(|m| m.device_id == target) else {
        return app::DeviceActions::default();
    };
    let admin = network
        .members
        .iter()
        .any(|m| m.is_self && m.role == "admin");
    let other = !member.is_self;
    let session = state
        .desktop_session
        .as_ref()
        .filter(|s| s.device == target);
    let desktop_pair =
        other && member.kind == "desktop" && !state.embedded && state.desktop_session.is_none();
    let capabilities = state.self_info.as_ref().and_then(|i| i.state.as_ref());
    app::DeviceActions {
        can_share_desktop: desktop_pair && capabilities.is_some_and(|s| s.desktop_host_available),
        can_view_desktop: desktop_pair && capabilities.is_some_and(|s| s.desktop_viewer_available),
        desktop_session_open: session.is_some(),
        desktop_takeover: session.and_then(|s| s.takeover.clone()),
        desktop_session_text: session.map(|s| s.status.clone()).unwrap_or_default(),
        blackout: state
            .manual_devices
            .get(&target)
            .filter(|i| {
                state.embedded
                    && other
                    && member.connected
                    && member.kind == "desktop"
                    && i.device_id == target
                    && i.platform == "macos"
            })
            .and_then(|i| i.state.as_ref()?.blackout.clone()),
        can_cover: other && member.kind == "desktop",
        can_ssh: other && state.embedded,
        show_access: !member.scopes.is_empty() || admin,
        can_edit_access: admin,
        presence_enrolled: member.presence_enrolled.filter(|_| admin),
        can_remove: admin && other,
        can_rename: admin,
    }
}

/// This Mac's own state, or `None` wherever the setup dialog does not apply
/// (a phone's embedded daemon, a shell on another platform).
fn local_mac(state: &State) -> Option<muster_proto::v1::DeviceState> {
    let info = state.self_info.as_ref()?;
    if state.embedded || info.platform != "macos" {
        return None;
    }
    Some(info.state.clone().unwrap_or_default())
}

/// The page opens by itself only while Accessibility is missing, or once
/// its grant lands in this session and the restart that makes it take is
/// offered, and it stays closed once the owner closed it. With
/// Accessibility granted, Screen Recording and the Locked Use plugin wait
/// in Settings, which opens the same page (ADR 0018).
fn setup_page_open(state: &State, device: &muster_proto::v1::DeviceState) -> bool {
    !state.desktop_setup_dismissed
        && (device.accessibility == "missing" || state.desktop_accessibility_granted)
}

/// Whether the main window shows this Mac's setup page by itself. The menu
/// bar's service card sends the person there, so it follows the same rule
/// (ADR 0017).
pub(crate) fn desktop_setup_visible(state: &State) -> bool {
    local_mac(state).is_some_and(|device| setup_page_open(state, &device))
}

fn desktop_setup(state: &State) -> app::DesktopSetupView {
    let Some(device) = local_mac(state) else {
        return app::DesktopSetupView::default();
    };
    let accessibility_ready = device.accessibility == "granted";
    // Screen Recording belongs to musterd: the daemon is what captures, and
    // the app cannot hold the permission for it. An OS with no such
    // permission reports nothing, which is not something to ask for.
    let screen_recording_ready = device.screen_recording != "missing";
    let plugin_ready = device.locked_use_setup == "ready";
    let checking = device.locked_use_setup == "checking";
    app::DesktopSetupView {
        ready: accessibility_ready && screen_recording_ready && plugin_ready,
        // A new Screen Recording grant reaches only a new process: macOS
        // answers this daemon's preflight from what it cached at launch, in
        // both directions, so the app never sees the grant land and no
        // transition can be waited for. The restart is offered from the
        // moment the grant is missing, and it is what makes one take.
        restart_required: state.desktop_restart_required || !screen_recording_ready,
        can_restart: state.can_restart_desktop(),
        error: state.desktop_setup_error.clone(),
        visible: setup_page_open(state, &device),
        accessibility_ready,
        screen_recording_ready,
        plugin_ready,
        checking,
        screen_recording_message: if screen_recording_ready {
            muster_i18n::text(k::render::SCREEN_RECORDING_READY)
        } else {
            muster_i18n::text(k::render::SCREEN_RECORDING_MISSING)
        }
        .into(),
        can_install: matches!(
            device.locked_use_setup.as_str(),
            "checking" | "needs_installation"
        ),
        plugin_message: match device.locked_use_setup.as_str() {
            "ready" => muster_i18n::text(k::render::PLUGIN_READY),
            "checking" => muster_i18n::text(k::render::PLUGIN_CHECKING),
            "needs_installation" => muster_i18n::text(k::render::PLUGIN_NEEDS_INSTALLATION),
            _ => muster_i18n::text(k::render::PLUGIN_UNVERIFIED),
        }
        .into(),
    }
}

/// The terminal Automation this Mac still needs, for the Terminals page.
/// One authorized source is all the Mac offers terminals through, so the
/// other app's Automation is never asked for: a Mac driving iTerm2 has no
/// use for a Ghostty grant, and being asked for one reads as a fault.
/// Ghostty needs Automation only (it has no API to enable); iTerm2 also
/// needs its Python API. `None` means there is no terminal app to
/// authorize, here or on any other platform.
fn terminal_authorization(state: &State) -> Option<app::TerminalAuthorizationView> {
    let device = local_mac(state)?;
    let iterm_installed = device.iterm2_automation != "not_installed";
    let ghostty_installed =
        !device.ghostty_automation.is_empty() && device.ghostty_automation != "not_installed";
    if !iterm_installed && !ghostty_installed {
        return None;
    }
    let iterm_ready = device.iterm2_automation == "granted" && device.iterm2_api_available;
    let ghostty_ready = device.ghostty_automation == "granted";
    let ready = iterm_ready || ghostty_ready;
    // Which app the section speaks about: the authorized one once the Mac
    // has terminals, otherwise the source Rust picked, or whichever of the
    // two is installed at all.
    let ghostty = if ready {
        ghostty_ready && !iterm_ready
    } else if device.terminal_source == "ghostty" {
        ghostty_installed
    } else {
        !iterm_installed
    };
    Some(app::TerminalAuthorizationView {
        app: if ghostty { "Ghostty" } else { "iTerm2" }.into(),
        ready,
        busy: state.busy > 0,
        message: if ghostty {
            match device.ghostty_automation.as_str() {
                "granted" => muster_i18n::text(k::render::GHOSTTY_READY),
                "not_running" => muster_i18n::text(k::render::GHOSTTY_NOT_RUNNING),
                _ => muster_i18n::text(k::render::GHOSTTY_MISSING),
            }
        } else {
            match device.iterm2_automation.as_str() {
                "granted" if device.iterm2_api_available => {
                    muster_i18n::text(k::render::ITERM_READY)
                }
                "granted" => muster_i18n::text(k::render::ITERM_API_MISSING),
                "not_running" => muster_i18n::text(k::render::ITERM_NOT_RUNNING),
                _ => muster_i18n::text(k::render::ITERM_MISSING),
            }
        }
        .into(),
    })
}

#[cfg(test)]
mod host_capability_tests {
    use super::*;
    use muster_proto::v1;

    /// The host decides control at admission (ADR 0011). Operations are offered
    /// for a session of any Mac, whether or not the Mac advertises the
    /// service an older build used for its owner's switch, and also of one
    /// this client knows nothing of. A read-only session offers none.
    #[test]
    fn an_orca_session_offers_control_on_every_mac() {
        let mut state = State::new(true, Some("phone".into()));
        let info = |services: &[&str]| v1::DeviceInfo {
            services: services.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        };
        state.manual_devices.insert(
            "advertised".into(),
            info(&["agent", muster_proto::ORCA_IDE_CONTROL]),
        );
        state
            .manual_devices
            .insert("older".into(), info(&["agent"]));
        let session = |provider: &str, device: &str| v1::AgentSession {
            provider: provider.into(),
            device_id: device.into(),
            ..Default::default()
        };
        for capability in [
            Capability::Send,
            Capability::Interrupt,
            Capability::ModelOptions,
            Capability::Files,
        ] {
            for device in ["advertised", "older", "unknown", "phone", ""] {
                assert!(
                    offers(&state, &session("orca-ide", device), capability),
                    "{device} {capability:?}"
                );
            }
        }
        let mut read_only = session("orca-ide", "advertised");
        read_only.read_only = true;
        assert!(!offers(&state, &read_only, Capability::Interrupt));
    }

    /// A Windows host's Codex desktop thread offers a prompt and its files,
    /// and its question cards where the host advertises it answers them,
    /// and nothing the host's adapter would refuse; its Chat-mode
    /// conversations and a Mac's threads keep their controls (ADR 0005).
    #[test]
    fn a_windows_hosts_desktop_threads_offer_only_a_prompt() {
        let mut state = State::new(true, Some("phone".into()));
        let info = |platform: &str, services: &[&str]| v1::DeviceInfo {
            platform: platform.into(),
            services: services.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        };
        state
            .manual_devices
            .insert("pc".into(), info("windows", &["agent", "agent.chat"]));
        state.manual_devices.insert(
            "new-pc".into(),
            info("windows", &["agent", muster_proto::APP_QUESTIONS]),
        );
        state.manual_devices.insert("mac".into(), {
            let mut mac = info("macos", &["agent"]);
            mac.services.push(muster_proto::APP_CONTROL.into());
            mac
        });
        // An older Mac advertises no control service; it keeps its controls.
        state
            .manual_devices
            .insert("old-mac".into(), info("macos", &["agent"]));
        let thread = |device: &str| v1::AgentSession {
            id: "10000000-0000-4000-8000-000000000001".into(),
            provider: "codex".into(),
            mode: "code".into(),
            device_id: device.into(),
            ..Default::default()
        };
        let declared = muster_agent::route::capabilities("codex", Domain::App).unwrap();
        for capability in Capability::ALL {
            assert_eq!(
                offers(&state, &thread("pc"), capability),
                matches!(capability, Capability::Send | Capability::Files),
                "{capability:?}"
            );
            assert_eq!(
                offers(&state, &thread("new-pc"), capability),
                matches!(
                    capability,
                    Capability::Send | Capability::Files | Capability::Questions
                ),
                "{capability:?}"
            );
            for device in ["mac", "old-mac", "unknown"] {
                assert_eq!(
                    offers(&state, &thread(device), capability),
                    declared.offers(capability),
                    "{device} {capability:?}"
                );
            }
        }
        assert!(declared.offers(Capability::Interrupt) && declared.offers(Capability::Organize));
        let chat = v1::AgentSession {
            id: "codex-chat-example".into(),
            mode: "chat".into(),
            ..thread("pc")
        };
        assert!(offers(&state, &chat, Capability::Interrupt));
        assert!(!crate::catalog::can_organize(&state, &thread("pc")));
        assert!(crate::catalog::can_organize(&state, &thread("mac")));
    }
}

#[cfg(test)]
mod desktop_setup_tests {
    use super::*;
    use muster_proto::v1;
    fn ready() -> State {
        let mut state = State::new(false, None);
        state.self_info = Some(v1::DeviceInfo {
            platform: "macos".into(),
            state: Some(v1::DeviceState {
                accessibility: "granted".into(),
                screen_recording: "granted".into(),
                locked_use_setup: "ready".into(),
                iterm2_automation: "granted".into(),
                iterm2_api_available: true,
                ..Default::default()
            }),
            ..Default::default()
        });
        state
    }
    fn device(state: &mut State) -> &mut v1::DeviceState {
        state.self_info.as_mut().unwrap().state.as_mut().unwrap()
    }
    #[test]
    fn ready_needs_every_permission_and_installation() {
        let mut state = ready();
        assert!(desktop_setup(&state).ready);
        device(&mut state).locked_use_setup = "needs_installation".into();
        assert!(!desktop_setup(&state).ready);
        device(&mut state).locked_use_setup = "ready".into();
        device(&mut state).screen_recording = "missing".into();
        assert!(!desktop_setup(&state).ready);
    }

    #[test]
    fn startup_prompt_requires_current_local_permission_observations() {
        let mut state = ready();
        assert!(!desktop_setup(&state).visible);
        device(&mut state).accessibility = "missing".into();
        assert!(desktop_setup(&state).visible);
        state.desktop_setup_dismissed = true;
        assert!(!desktop_setup(&state).visible);
        state.desktop_setup_dismissed = false;
        state.embedded = true;
        assert!(!desktop_setup(&state).visible);
    }

    /// A missing Screen Recording grant is shown and its restart offered in
    /// the page, but with Accessibility granted it no longer opens the page
    /// by itself (ADR 0018). An OS that has no such permission reports
    /// nothing and is never asked.
    #[test]
    fn missing_screen_recording_waits_in_the_page_while_accessibility_is_granted() {
        let mut state = ready();
        device(&mut state).screen_recording = "missing".into();
        let view = desktop_setup(&state);
        assert!(!view.visible && !view.screen_recording_ready && !view.ready);
        assert_eq!(
            view.screen_recording_message,
            t!(render::SCREEN_RECORDING_MISSING)
        );
        // The grant only reaches a new process, so the restart that makes it
        // take is offered straight away rather than waited for.
        assert!(view.restart_required);
        device(&mut state).accessibility = "missing".into();
        assert!(desktop_setup(&state).visible);
        device(&mut state).accessibility = "granted".into();
        device(&mut state).screen_recording = String::new();
        let view = desktop_setup(&state);
        assert!(view.screen_recording_ready && !view.visible && !view.restart_required);
    }

    /// The page opens by itself for a missing Accessibility grant and for
    /// the restart once that grant lands; never again once it is granted,
    /// whatever else is outstanding, and never on an unknown answer.
    #[test]
    fn a_granted_accessibility_never_brings_the_page_back() {
        let mut state = ready();
        device(&mut state).screen_recording = "missing".into();
        device(&mut state).locked_use_setup = "needs_installation".into();
        state.desktop_restart_required = true;
        assert!(!desktop_setup(&state).visible);
        device(&mut state).accessibility = String::new();
        assert!(!desktop_setup(&state).visible);
        device(&mut state).accessibility = "missing".into();
        let view = desktop_setup(&state);
        assert!(view.visible && !view.accessibility_ready);
        // The grant lands while the app runs: the page stays (or comes back)
        // to offer the restart that makes it take.
        state.desktop_setup_dismissed = true;
        device(&mut state).accessibility = "granted".into();
        state.desktop_accessibility_granted = true;
        state.desktop_setup_dismissed = false;
        let view = desktop_setup(&state);
        assert!(view.visible && view.accessibility_ready && view.restart_required);
    }

    /// Terminal Automation left the setup dialog: it no longer decides
    /// whether the dialog appears, and `ready` no longer waits on it.
    #[test]
    fn terminal_automation_no_longer_drives_the_setup_dialog() {
        let mut state = ready();
        device(&mut state).iterm2_automation = "missing".into();
        device(&mut state).iterm2_api_available = false;
        let view = desktop_setup(&state);
        assert!(view.ready && !view.visible);
        let authorization = terminal_authorization(&state).unwrap();
        assert_eq!(authorization.app, "iTerm2");
        assert!(!authorization.ready);
    }

    #[test]
    fn absent_terminal_app_has_nothing_to_authorize_but_a_stopped_one_does() {
        let mut state = ready();
        device(&mut state).iterm2_automation = "not_installed".into();
        device(&mut state).iterm2_api_available = false;
        assert!(terminal_authorization(&state).is_none());
        device(&mut state).iterm2_automation = "not_running".into();
        let authorization = terminal_authorization(&state).unwrap();
        assert!(!authorization.ready && !authorization.message.is_empty());
    }

    /// One authorized source is all the Mac needs. A Ghostty that is
    /// installed but not authorized must not be asked for while iTerm2
    /// already drives this Mac's terminals, and the reverse holds too.
    #[test]
    fn an_authorized_source_never_asks_for_the_other_app() {
        let mut state = ready();
        device(&mut state).ghostty_automation = "not_running".into();
        let authorization = terminal_authorization(&state).unwrap();
        assert!(authorization.ready);
        assert_eq!(authorization.app, "iTerm2");
        // The other way round: Ghostty drives this Mac, iTerm2 is installed
        // but unauthorized, and nothing asks for it.
        device(&mut state).ghostty_automation = "granted".into();
        device(&mut state).terminal_source = "ghostty".into();
        device(&mut state).iterm2_automation = "missing".into();
        device(&mut state).iterm2_api_available = false;
        let authorization = terminal_authorization(&state).unwrap();
        assert!(authorization.ready);
        assert_eq!(authorization.app, "Ghostty");
    }

    /// With nothing authorized yet, the section names the source Rust picked,
    /// and falls back to whichever app is installed at all.
    #[test]
    fn an_outstanding_grant_names_the_source_in_use() {
        let mut state = ready();
        device(&mut state).iterm2_automation = "missing".into();
        device(&mut state).iterm2_api_available = false;
        device(&mut state).ghostty_automation = "not_running".into();
        let authorization = terminal_authorization(&state).unwrap();
        assert!(!authorization.ready);
        assert_eq!(authorization.app, "iTerm2"); // terminal_source is iterm2
        device(&mut state).terminal_source = "ghostty".into();
        assert_eq!(terminal_authorization(&state).unwrap().app, "Ghostty");
        // Only Ghostty is installed: it is named whatever the source says.
        device(&mut state).terminal_source = String::new();
        device(&mut state).iterm2_automation = "not_installed".into();
        assert_eq!(terminal_authorization(&state).unwrap().app, "Ghostty");
    }

    /// The Terminals page belongs to the Mac itself; a phone's embedded
    /// daemon and other platforms get no authorization section.
    #[test]
    fn terminal_authorization_is_offered_on_this_mac_only() {
        let mut state = ready();
        assert!(terminal_authorization(&state).is_some());
        state.embedded = true;
        assert!(terminal_authorization(&state).is_none());
        state.embedded = false;
        state.self_info.as_mut().unwrap().platform = "ios".into();
        assert!(terminal_authorization(&state).is_none());
    }

    /// Ghostty needs Automation only; iTerm2 also needs its Python API, so
    /// an iTerm2 that is authorized but has no API does not count as a
    /// working source — and a Ghostty grant then makes the Mac ready.
    #[test]
    fn an_iterm2_without_its_api_is_not_a_working_source() {
        let mut state = ready();
        device(&mut state).iterm2_api_available = false;
        let authorization = terminal_authorization(&state).unwrap();
        assert_eq!(authorization.app, "iTerm2");
        assert!(!authorization.ready);
        device(&mut state).ghostty_automation = "granted".into();
        let authorization = terminal_authorization(&state).unwrap();
        assert!(authorization.ready);
        assert_eq!(authorization.app, "Ghostty");
    }

    #[test]
    fn helper_registration_or_socket_alone_does_not_mean_ready() {
        let mut state = ready();
        device(&mut state).locked_use_setup = "needs_installation".into();
        let view = desktop_setup(&state);
        // Offered in the page Settings opens, not by itself (ADR 0018).
        assert!(!view.visible && view.can_install && !view.plugin_ready && !view.ready);
        device(&mut state).locked_use_setup = "ready".into();
        assert!(desktop_setup(&state).ready);
    }
}

#[cfg(test)]
mod history_projection_tests {
    use super::*;
    use crate::state::Chat;
    use muster_proto::v1;

    #[test]
    fn catalog_reuse_tracks_edits_search_controls_and_reachability() {
        let mut state = State::new(false, None);
        state.agents.sessions.push(v1::AgentSession {
            id: "a".into(),
            device_id: "device-a".into(),
            provider: "codex".into(),
            title: "old".into(),
            ..Default::default()
        });
        let mut renderer = Renderer::default();
        let check = |renderer: &mut Renderer, state: &State| {
            let emitted = renderer.prepare(state).unwrap();
            assert_eq!(
                app::ViewModel::decode(emitted.as_slice()).unwrap().agents,
                view_model(state).agents
            );
            assert!(!renderer.catalog.refresh(state));
        };
        check(&mut renderer, &state);
        state
            .agent_disclosures
            .insert("missing-group".into(), false);
        assert!(renderer.prepare(&state).is_none());
        state.busy += 1;
        assert!(!renderer.catalog.refresh(&state));
        check(&mut renderer, &state);
        state.agents.sessions[0].title = "new".into();
        check(&mut renderer, &state);
        // A host's report arriving after its sessions changes their rows:
        // an older host does not resume an exited session (ADR 0007).
        state.agents.sessions[0].state = "ended".into();
        state.agents.sessions[0].process_state = "ended".into();
        check(&mut renderer, &state);
        state.known_hosts.insert(
            "device-a".into(),
            crate::state::KnownHost {
                platform: "macos".into(),
                services: vec!["agent".into()],
            },
        );
        check(&mut renderer, &state);
        state
            .agent_disclosures
            .insert("catalog:recent".into(), false);
        check(&mut renderer, &state);
        state.agents.query = "term".into();
        state.agents_search_sessions = state.agents.sessions.clone();
        check(&mut renderer, &state);
        state.network = Some(v1::NetworkStatus {
            members: vec![v1::MemberView {
                device_id: "device-a".into(),
                presence: "offline".into(),
                ..Default::default()
            }],
            ..Default::default()
        });
        check(&mut renderer, &state);
        assert!(renderer.catalog.rows.as_ref().unwrap().0.is_empty());
    }

    #[test]
    fn large_cached_transcript_projects_the_latest_turns_without_losing_history_or_cards() {
        let mut state = State::new(true, Some("phone".into()));
        state.screen = app::Screen::Chat;
        state.chat = Some(Chat {
            messages: (0..1500)
                .map(|i| v1::AgentMessage {
                    id: format!("message-{i}"),
                    role: "user".into(),
                    kind: "text".into(),
                    text: format!("message {i}: {}", "synthetic content ".repeat(100)),
                    ..Default::default()
                })
                .collect(),
            interactions: vec![v1::PendingInteraction {
                id: "question:active".into(),
                kind: "question".into(),
                ..Default::default()
            }],
            ..Default::default()
        });
        state.chat.as_mut().unwrap().reconcile_history_start();
        let mut renderer = Renderer::default();
        let small = renderer.prepare(&state).unwrap();
        let projected = app::ViewModel::decode(small.as_slice())
            .unwrap()
            .chat
            .unwrap();
        // Every record is a prompt, so each is a turn: the window holds ten.
        assert_eq!(projected.timeline.len(), crate::state::CHAT_HISTORY_TURNS);
        assert_eq!(
            projected.timeline[0].message.as_ref().unwrap().id,
            "message-1490"
        );
        assert_eq!(projected.message_count, 1500);
        assert!(projected.has_earlier);
        assert_eq!(projected.interactions.len(), 1);
        let chat = state.chat.as_mut().unwrap();
        assert!(chat.reveal_history(false));
        assert_eq!(chat.visible_messages().len(), 20);
        let middle = renderer
            .prepare(&state)
            .expect("local reveal invalidates renderer");
        assert_eq!(
            app::ViewModel::decode(middle.as_slice())
                .unwrap()
                .chat
                .unwrap()
                .timeline
                .len(),
            20
        );
        let chat = state.chat.as_mut().unwrap();
        assert!(chat.reveal_history(true));
        let full = renderer.prepare(&state).unwrap();
        assert!(
            !app::ViewModel::decode(full.as_slice())
                .unwrap()
                .chat
                .unwrap()
                .has_earlier
        );
        // The limit is 100 times the ten-turn window; all 1,500 would be 150.
        assert!(
            full.len() < small.len() * 120,
            "oldest window remains bounded"
        );
        let view = app::ViewModel::decode(full.as_slice())
            .unwrap()
            .chat
            .unwrap();
        assert!(view.has_newer);
        assert_eq!(view.timeline.len(), crate::state::CHAT_HISTORY_LIMIT);
        assert_eq!(state.chat.as_ref().unwrap().messages.len(), 1500);
        eprintln!(
            "history snapshot: recent={} bytes full={} bytes",
            small.len(),
            full.len()
        );
    }
}
