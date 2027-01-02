//! Real AppCore, IPC framing and cache. Isolated test services only.
use super::*;
use app::intent::It;
use muster_proto::v1;
use muster_rpc::{Context, EventSink, Handler, HandlerFuture, Principal};
use std::time::{Duration, Instant};
mod desk;
#[cfg(target_os = "macos")]
mod locked_use;
mod presence;
#[cfg(target_os = "macos")]
mod protection;
mod receiver;
mod remote;
mod terminal_history;
mod translation_preferences;

// First-party test pixels exercise the old-host thumbnail fallback and
// distinguish swapped red/blue channels during native window inspection.
fn sample_thumbnail() -> Vec<u8> {
    let pixels = image::RgbImage::from_fn(320, 180, |x, y| {
        let colors = [[32, 92, 87], [61, 144, 131], [223, 173, 98], [188, 87, 66]];
        let lane = (((x + y / 2) / 80) % 4) as usize;
        image::Rgb(colors[lane])
    });
    let mut data = std::io::Cursor::new(Vec::new());
    pixels
        .write_to(&mut data, image::ImageFormat::Jpeg)
        .unwrap();
    data.into_inner()
}

#[derive(Default)]
struct Fixture {
    question: bool,
    approved: Option<Vec<u8>>,
    legacy_presence: bool,
    remote: Option<remote::Service>,
    desk: desk::Service,
    receiver: receiver::Service,
    reports: Mutex<Vec<v1::ReportSubmitRequest>>,
    sends: Mutex<Vec<(String, String)>>,
    keys: Mutex<Vec<u8>>,
    history_reads: Mutex<Vec<v1::TerminalHistoryRequest>>,
    translations: Mutex<usize>,
}

impl Handler for Fixture {
    fn call(&self, _: Context, req: v1::request::Req, events: EventSink) -> HandlerFuture<'_> {
        use v1::{request::Req, response::Resp};
        Box::pin(async move {
            match req {
                Req::DesktopSession(request) => self.remote.as_ref().expect("viewer disabled").handle(request,events).await,
                Req::Desk(r)=>self.desk.handle(r,events).await,
                Req::DeviceInfo(_) => Resp::DeviceInfo(v1::DeviceInfo {
                    device_id: "local".into(),
                    name: "Studio".into(),
                    kind: "desktop".into(),
                    version: "0.1.0".into(),
                    platform: "macos".into(),
                    relay: "relay.example.org:9443".into(),
                    services: vec!["agent".into(), muster_proto::REPORTS.into()],
                    state: Some(v1::DeviceState {
                        desktop_viewer_available: self.remote.is_some(),
                        vip: "192.0.2.12".into(),
                        relay: "registered".into(),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                Req::NetworkStatus(_) => Resp::NetworkStatus(v1::NetworkStatus {
                    has_network: true,
                    self_id: "local".into(),
                    network_id: "studio-network".into(),
                    access_mode: "advanced".into(),
                    name: "Design Lab".into(),
                    vnet_cidr: "192.0.2.0/24".into(),
                    relay: "relay.example.org:9443".into(),
                    members: vec![v1::MemberView {
                        device_id: "local".into(),
                        name: "Studio".into(),
                        kind: "desktop".into(),
                        is_self: true,
                        fingerprint: "ABCD-1234".into(),
                        role: "admin".into(),
                        scopes: vec!["agents".into(), "agents:codex".into()],
                        ..Default::default()
                    }, v1::MemberView {
                        device_id: "phone".into(),
                        name: "Studio Mobile".into(),
                        fingerprint: "ABCD-5678".into(),
                        kind: "phone".into(),
                        role: "member".into(),
                        ..Default::default()
                    }].into_iter().chain(self.remote.iter().flat_map(|_| remote::devices())).collect(),
                    ..Default::default()
                }),
                Req::NetworkInvite(_) => Resp::InviteText(v1::InviteText {
                    text: "Muster synthetic invitation".into(),
                    expires_unix: std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap()
                        .as_secs()
                        + 300,
                }),
                Req::NetworkPending(_) => Resp::PendingJoins(Default::default()),
                Req::DevicePresence(registration) => {
                    assert!(registration.public_key.is_empty());
                    assert!(registration.register_if_absent.is_empty());
                    Resp::PresenceInfo(v1::PresenceInfo {
                        supports_register_if_absent: !self.legacy_presence,
                        public_key: self.approved.clone().unwrap_or_default(),
                        enrolled: self.approved.is_some(),
                        ..Default::default()
                    })
                }
                Req::PolicyGet(_) => Resp::Policy(self.receiver.policy.lock().unwrap().clone()),
                Req::PolicySet(r) => Resp::Policy(self.receiver.save(r)),
                Req::BrowserSetup(r) => {
                    assert!(!r.install);
                    Resp::BrowserStatus(v1::BrowserStatus{
                        connected:true,installed:true,..Default::default()
                    })
                }
                Req::BrowserCall(r) if r.json==r#"{"op":"ping"}"# => Resp::OpResult(v1::OpResult{
                    status:v1::op_result::Status::Applied as i32,result_id:"Pong".into(),..Default::default()
                }),
                Req::ReportPrepare(_) => Resp::ReportPrepared(v1::ReportPrepared {
                    report:"fixture-preview".into(),
                    files:vec![v1::ReportFile {
                        name:"session-1.md".into(),bytes:32,excerpt:"Workshop note. Device [redacted].".into()
                    }], ..Default::default()
                }),
                Req::ReportSubmit(r) => {
                    self.reports.lock().unwrap().push(r);
                    Resp::ReportFiled(v1::ReportFiled {issue_url:"https://example.invalid/issues/1".into()})
                }
                Req::VoiceInput(_) => Resp::VoiceInput(v1::VoiceInputStatus {
                    supported: true,
                    enabled: true,
                    api_format: "openai".into(),
                    language: "zh".into(),
                    base_url: "https://example.invalid/v1".into(),
                    model: "Studio ASR".into(),
                    key_stored: true,
                    presets: muster_agent::voice::offered(cfg!(target_os = "macos"))
                        .map(|p| v1::VoiceInputPreset {
                            id: p.id.into(),
                            api_format: p.format.name().into(),
                            on_device: p.format.on_device(),
                            base_url: p.base_url.into(),
                            model: p.model.into(),
                            label: p.id.into(),
                            hint: "".into(),
                            label_text: p.label_text().display_text(),
                            hint_text: p.hint_text().display_text(),
                        })
                        .collect(),
                    ..Default::default()
                }),
                Req::Transcribe(r)
                    if r.media_type == "audio/wav"
                        && r.audio == muster_agent::voice::silence_wav(100) =>
                {
                    Resp::Transcript(v1::Transcript {
                        text: "Workshop notes".into(),
                    })
                }
                Req::AxAgent(r) if r == v1::AxAgentRequest::default() => {
                    Resp::AxAgent(v1::AxAgentStatus {
                        supported: true,
                        allowlist_enabled: Some(true),
                        recovery_images: Some(false),
                        apps: vec!["com.example.Workshop".into()],
                        ..Default::default()
                    })
                }
                Req::Monitors(r) => {
                    use v1::monitors_request::Op;
                    let mut status = v1::MonitorsStatus {
                        listed:true, rev:1, ask_before_dim:true,
                        panels:vec![
                            v1::MonitorPanel {
                                uuid:"internal".into(), name:"Retina".into(), built_in:true, main:true,
                                method:v1::MonitorMethod::DisplayServices as i32,
                                has_level:true, level:0.65, pixels_w:3024,pixels_h:1964,refresh_hz:120.,
                                disconnect:v1::MonitorDisconnect::Allowed as i32,..Default::default()
                            },
                            v1::MonitorPanel {
                                uuid:"desk".into(),name:"Studio".into(),
                                method:v1::MonitorMethod::Ddc as i32,ddc_available:true,ddc_enabled:true,
                                has_level:true, level:0.42, pixels_w:5120,pixels_h:2880,refresh_hz:60.,
                                disconnect:v1::MonitorDisconnect::Allowed as i32,..Default::default()
                            },
                        ], ..Default::default()
                    };
                    if let Some(Op::SetLevel(level))=&r.op
                        && level.commit
                        && let Some(panel)=status.panels.iter_mut().find(|p|p.uuid==level.uuid)
                    {
                        panel.level=level.level;
                        status.rev+=1;
                    }
                    if matches!(r.op,Some(Op::Watch(true))) {
                        let _=events.send(v1::event::Ev::Monitors(status.clone())).await;
                        events.cancelled().cancelled().await;
                    }
                    Resp::Monitors(status)
                }
                Req::Llm(r) if matches!(r.action(),
                    v1::llm_request::Action::Translate | v1::llm_request::Action::TranslateDraft |
                    v1::llm_request::Action::TranslateToChinese | v1::llm_request::Action::TranslateToEnglish |
                    v1::llm_request::Action::TranslateDraftToChinese) => {
                    *self.translations.lock().unwrap()+=1;
                    Resp::Llm(Default::default())
                }
                Req::Llm(_) => Resp::Llm(v1::LlmReply {
                    config: Some(Box::new(v1::LlmConfig {
                        gateways: vec![v1::LlmGateway {
                            id: "studio".into(),
                            name: "Studio".into(),
                            ..Default::default()
                        }],
                        ax_gateway: "studio".into(),
                        translation_gateway: "studio".into(),
                        ax_model: "Vision".into(),
                        translation_model: "Translate".into(),
                        asr_model: "Transcribe".into(),
                        tts_model: "Speech".into(),
                        revision: "sample".into(),
                        ..Default::default()
                    })),
                    ..Default::default()
                }),
                Req::Multica(_) => Resp::Multica(v1::MulticaStatus {
                    supported: true,
                    installed: true,
                    running: true,
                    version: "1.0".into(),
                    container_name: "studio".into(),
                    ..Default::default()
                }),
                Req::MulticaService(_) => Resp::MulticaService(v1::MulticaService {
                    version: 1,
                    can_view: true,
                    can_manage: true,
                    ..Default::default()
                }),
                Req::MulticaBrowse(q) => {
                    let sample = v1::MulticaIssue {
                        id: "typeset".into(),
                        identifier: "LAB-12".into(),
                        title: "Check multilingual terminal alignment".into(),
                        description: "Compare full-width characters with the host grid.".into(),
                        status: "In progress".into(),
                        priority: "Normal".into(),
                        revision: "example".into(),
                        ..Default::default()
                    };
                    Resp::MulticaPage(v1::MulticaPage {
                        workspaces: vec![v1::MulticaWorkspace {
                            id: "lab".into(),
                            name: "Design Lab".into(),
                        }],
                        workspace_id: "lab".into(),
                        issues: vec![sample.clone()],
                        issue: (q.issue_id == sample.id).then_some(sample),
                        agents: vec![v1::MulticaAgent {
                            id: "agent".into(),
                            name: "Editor".into(),
                            ..Default::default()
                        }],
                        runtimes: vec![v1::MulticaRuntime {
                            name: "Studio".into(),
                            provider: "CLI".into(),
                            status: "Ready".into(),
                            ..Default::default()
                        }],
                        ..Default::default()
                    })
                }
                Req::TerminalSessions(_) => Resp::TerminalSessions(v1::TerminalSessionList {
                    sessions: vec![v1::TerminalSession {
                        id: "pty:sample".into(),
                        title: "Workshop".into(),
                        source: "pty".into(),
                        cols: 80,
                        rows: 24,
                        ..Default::default()
                    }],
                    ..Default::default()
                }),
                Req::TerminalHistory(r) if r.session == "pty:sample" => {
                    self.history_reads.lock().unwrap().push(r);
                    Resp::TerminalLines(v1::TerminalLines {
                        lines: (1..=152).map(|n|v1::TerminalLine {
                            index:n-1,
                            text:if n%13==0 {format!("Checkpoint {n:03}   ·   编译通过")}
                            else {format!("Build step {n:03}   ·   completed")},
                            ..Default::default()
                        }).collect()
                    })
                }
                Req::TerminalAttach(r) if r.session == "pty:sample" => {
                    use muster_terminal::grid::{Cell, FLAG_BOLD, Style, encode_styles};
                    let lines = [
                        "Muster  ·  Terminal",
                        "",
                        "  English    中文字符    é    1234",
                        "  Ready",
                        "",
                        "$ ",
                    ]
                    .iter()
                    .enumerate()
                    .map(|(index, line)| {
                        let style = Style {
                            fg: 0x0200000a,
                            flags: FLAG_BOLD,
                            ..Default::default()
                        };
                        v1::TerminalLine {
                            index: index as u32,
                            text: line.to_string(),
                            cell_widths: muster_terminal::text_cells(line),
                            styles: if index == 3 {
                                encode_styles(
                                    &line
                                        .chars()
                                        .map(|c| Cell::new(c, style))
                                        .collect::<Vec<_>>(),
                                )
                            } else {
                                vec![]
                            },
                        }
                    })
                    .collect();
                    let _ = events
                        .send(v1::event::Ev::TerminalFrame(v1::TerminalFrame {
                            session: r.session,
                            rev: 1,
                            full: true,
                            cols: 80,
                            rows: 24,
                            lines,
                            cursor_x: 2,
                            cursor_y: 5,
                            input_modes: (std::env::var("MUSTER_GPUI_TEST_PASTE").as_deref() == Ok("bracketed"))
                                .then_some(v1::TerminalInputModes {
                                    application_cursor_keys: true, bracketed_paste: true,
                                    ..Default::default()
                                }),
                            ..Default::default()
                        }))
                        .await;
                    events.cancelled().cancelled().await;
                    Resp::Ack(v1::Ack {})
                }
                Req::TerminalInput(r) if r.session == "pty:sample" && !r.op_id.is_empty() => {
                    self.keys.lock().unwrap().extend(r.bytes);
                    Resp::OpResult(v1::OpResult {
                        status: v1::op_result::Status::Applied as i32,
                        ..Default::default()
                    })
                }
                Req::AgentWatch(r) if r.catalog_only => {
                    let _ = events
                        .send(v1::event::Ev::AgentEvent(v1::AgentEvent {
                            ev: Some(v1::agent_event::Ev::ListChanged(v1::AgentSessionPage {
                                sessions: vec![v1::AgentSession {
                                    id: "example".into(),
                                    provider: "codex".into(),
                                    title: "Workshop".into(),
                                    state: "idle".into(),
                                    ..Default::default()
                                }],
                                ..Default::default()
                            })),
                        }))
                        .await;
                    events.cancelled().cancelled().await;
                    Resp::Ack(v1::Ack {})
                }
                Req::AgentWatch(r) if !r.session.is_empty() => {
                    let session = r.session.clone();
                    let _ = events
                        .send(v1::event::Ev::AgentEvent(v1::AgentEvent {
                            ev: Some(v1::agent_event::Ev::State(v1::AgentSession {
                                id: r.session,
                                title: "Workshop".into(),
                                provider: "codex".into(),
                                subagents: vec![v1::AgentSession {
                                    id: "reviewer".into(),
                                    title: "Review the release notes".into(),
                                    state: "idle".into(),
                                    provider: "codex".into(),
                                    ..Default::default()
                                }],
                                state: "idle".into(),
                                ..Default::default()
                            })),
                        }))
                        .await;
                    if self.question {
                        use v1::agent_event::Ev::{Interaction, InteractionResolved};
                        let item = v1::PendingInteraction {
                            id: "question".into(), session, kind: "question".into(),
                            prompt: "Private question".into(), ..Default::default()
                        };
                        for ev in [Interaction(item.clone()), Interaction(item), InteractionResolved("question".into())] {
                            let _ = events.send(v1::event::Ev::AgentEvent(v1::AgentEvent { ev:Some(ev) })).await;
                        }
                    }
                    events.cancelled().cancelled().await;
                    Resp::Ack(v1::Ack {})
                }
                Req::AgentMessages(r) => Resp::AgentMessages(v1::AgentMessagePage {
                    session: r.session,
                    messages: vec![v1::AgentMessage {
                        id:"question".into(), role:"user".into(),kind:"text".into(),
                        text:"Check the release notes for the desktop preview.".into(),
                        ts_unix:1_800_000_000,
                        ..Default::default()
                    },v1::AgentMessage {
                        id:"read".into(),role:"assistant".into(),kind:"tool_call".into(),
                        tool_name:"Read".into(), tool_call_id:"open".into(),
                        text:"docs/preview.md".into(), ts_unix:1_800_000_001,
                        ..Default::default()
                    },v1::AgentMessage {
                        id:"result".into(),role:"tool".into(),kind:"tool_result".into(),
                        tool_name:"Read".into(), tool_call_id:"open".into(), tool_status:"completed".into(),
                        text:"Preview guide".into(), ts_unix:1_800_000_003,
                        ..Default::default()
                    },v1::AgentMessage {
                        id:"check".into(),role:"assistant".into(),kind:"tool_call".into(),
                        tool_name:"Bash".into(),tool_call_id:"check-release".into(),
                        text:r#"{"command":"wc -l docs/preview.md"}"#.into(),ts_unix:1_800_000_004,
                        ..Default::default()
                    },v1::AgentMessage {
                        id:"checked".into(),role:"tool".into(),kind:"tool_result".into(),
                        tool_name:"Bash".into(),tool_call_id:"check-release".into(),tool_status:"completed".into(),
                        text:"7 docs/preview.md".into(),ts_unix:1_800_000_005,
                        ..Default::default()
                    },v1::AgentMessage {
                        id: "reply".into(),
                        role: "assistant".into(),
                        kind: "text".into(),
                        phase:"final_answer".into(), ts_unix:1_800_000_008,
                        text: "Updated the **desktop preview** notes in [preview.md](docs/preview.md).".into(),
                        preview_jpegs: vec![sample_thumbnail()],
                        ..Default::default()
                    },v1::AgentMessage {
                        id:"summary".into(),role:"system".into(),kind:"turn_summary".into(),
                        ts_unix:1_800_000_009,
                        usage:Some(v1::TurnUsage {
                            tokens_known:true, input_tokens:1650, output_tokens:340,
                            changes:vec![v1::TurnFileChange{
                                path:"docs/preview.md".into(),kind:"update".into(),
                                additions:2,deletions:1, counts_known:true,
                                ..Default::default()
                            }],
                            ..Default::default()
                        }), ..Default::default()
                    }],
                    ..Default::default()
                }),
                Req::AgentSend(r) => {
                    self.sends.lock().unwrap().push((r.session.clone(), r.text));
                    Resp::OpResult(v1::OpResult {
                        status: v1::op_result::Status::Applied as i32,
                        result_id: r.session,
                        ..Default::default()
                    })
                }
                _ => Resp::Ack(v1::Ack {}),
            }
        })
    }
}

fn wait_for(
    client: &Connection,
    rx: &Receiver<Event>,
    test: impl Fn(&app::ViewModel) -> bool,
) -> Box<app::ViewModel> {
    let end = Instant::now() + Duration::from_secs(6);
    while Instant::now() < end {
        match rx.try_recv() {
            Ok(Event::View) => {
                // A completed software video frame wakes the window without
                // publishing another serialized model.
                let Some(vm) = client.take_view() else {
                    continue;
                };
                if test(&vm) {
                    return vm;
                }
            }
            Ok(Event::Effect(id, _)) => client.answer(id, Some("unavailable in fixture")),
            Ok(Event::Alert(_)) => {}
            Ok(Event::Invalid) => panic!("invalid view"),
            Err(_) => std::thread::sleep(Duration::from_millis(5)),
        }
    }
    panic!("projection timeout")
}

#[test]
fn report_preview_never_publishes_until_the_user_submits() {
    use app::{ReportAction, report_action::Kind};
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("report.sock");
    let listener = runtime.block_on(async { tokio::net::UnixListener::bind(&path).unwrap() });
    let (client, rx) =
        Connection::connect(path, temp.path().join("cache")).unwrap_or_else(|_| panic!("connect"));
    let (stream, _) = runtime.block_on(listener.accept()).unwrap();
    let server = Arc::new(Fixture::default());
    runtime.spawn(muster_rpc::serve(stream, Principal::Local, server.clone()));
    wait_for(&client, &rx, |v| v.self_.is_some() && v.network.is_some());
    let dispatch = |a| {
        client.core().intent(app::Intent {
            it: Some(It::Report(a)),
        })
    };
    dispatch(ReportAction {
        kind: Kind::Open as i32,
        ..Default::default()
    });
    let v = wait_for(&client, &rx, |v| v.report.is_some())
        .report
        .unwrap();
    assert_eq!(v.device_id, "local");
    dispatch(ReportAction {
        kind: Kind::Prepare as i32,
        logs: true,
        device_id: v.device_id,
        ..Default::default()
    });
    wait_for(&client, &rx, |v| {
        v.report.as_ref().is_some_and(|r| !r.files.is_empty())
    });
    assert!(server.reports.lock().unwrap().is_empty());
    dispatch(ReportAction {
        kind: Kind::Submit as i32,
        title: "Workshop feedback".into(),
        ..Default::default()
    });
    wait_for(&client, &rx, |v| {
        v.report.as_ref().is_some_and(|r| {
            r.issue_url == "https://example.invalid/issues/1" && r.files.is_empty()
        })
    });
    let writes = server.reports.lock().unwrap();
    assert_eq!(writes.len(), 1);
    assert_eq!(writes[0].report, "fixture-preview");
    assert_eq!(writes[0].title, "Workshop feedback");
}

#[cfg(target_os = "macos")]
#[test]
fn display_slider_commit_reaches_only_the_selected_synthetic_panel() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("displays.sock");
    let listener = runtime.block_on(async { tokio::net::UnixListener::bind(&path).unwrap() });
    let (client, rx) =
        Connection::connect(path, temp.path().join("cache")).unwrap_or_else(|_| panic!("connect"));
    let (stream, _) = runtime.block_on(listener.accept()).unwrap();
    runtime.spawn(muster_rpc::serve(
        stream,
        Principal::Local,
        Arc::new(Fixture::default()),
    ));
    let projected = wait_for(&client, &rx, |v| {
        v.monitors.as_ref().is_some_and(|m| !m.groups.is_empty())
    });
    let displays = &projected.monitors.as_ref().unwrap().groups[0].rows;
    assert_eq!(displays[0].apply(), app::ApplyMode::Continuous);
    assert_eq!(displays[1].apply(), app::ApplyMode::OnRelease);
    assert_eq!(displays[1].applied_percent, 42);
    client.core().intent(app::Intent {
        it: Some(It::Monitors(app::MonitorsIntent {
            op: Some(app::monitors_intent::Op::SetLevel(app::SetLevel {
                key: displays[1].key.clone(),
                percent: 57,
                commit: true,
            })),
        })),
    });
    let echo = wait_for(&client, &rx, |v| {
        v.monitors.as_ref().is_some_and(|m| {
            m.groups
                .iter()
                .flat_map(|g| &g.rows)
                .any(|r| r.key == displays[1].key && r.applied_percent == 57)
        })
    });
    assert_eq!(echo.monitors.unwrap().groups[0].rows[0].applied_percent, 65);
}

#[test]
fn desktop_alerts_survive_view_coalescing_without_exposing_prompts() {
    use desktop_alerts::{Event as Alert, Kind::Question};
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("alerts.sock");
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let listener = runtime.block_on(async { tokio::net::UnixListener::bind(&path).unwrap() });
    let server = Arc::new(Fixture {
        question: true,
        ..Default::default()
    });
    let (client, rx) =
        Connection::connect(path, temp.path().join("viewer")).unwrap_or_else(|_| panic!("connect"));
    let (stream, _) = runtime.block_on(listener.accept()).unwrap();
    runtime.spawn(muster_rpc::serve(stream, Principal::Local, server.clone()));
    wait_for(&client, &rx, |v| {
        v.self_.is_some() && v.screen() == app::Screen::Agents
    });
    client.core().intent(app::Intent {
        it: Some(It::OpenAgent(app::OpenAgent {
            session: "example".into(),
            ..Default::default()
        })),
    });
    let mut events = Vec::new();
    let end = Instant::now() + Duration::from_secs(6);
    while Instant::now() < end && events.len() < 2 {
        match rx.try_recv() {
            Ok(Event::Alert(event)) => events.push(event),
            // Leave the view unread to simulate a blocked UI thread.
            Ok(Event::View) => {}
            Ok(Event::Effect(id, effect)) => {
                assert!(!matches!(effect.ef, Some(app::effect::Ef::Notify(_))));
                client.answer(id, Some("unsupported"));
            }
            Ok(Event::Invalid) => panic!("invalid view"),
            Err(_) => std::thread::sleep(Duration::from_millis(5)),
        }
    }
    assert_eq!(events, [Alert::Show(Question), Alert::Withdraw(Question)]);
    assert!(server.sends.lock().unwrap().is_empty());
}

#[test]
fn connect_send_receive_disconnect_and_reconnect_without_replay() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("fixture.sock");
    let cache = temp.path().join("viewer");
    let open = || Connection::connect(path.clone(), cache.clone());
    assert!(matches!(open(), Err(Fault::Daemon)));
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let listener = runtime.block_on(async { tokio::net::UnixListener::bind(&path).unwrap() });
    let server = Arc::new(Fixture::default());
    let serve = || {
        let (stream, _) = runtime.block_on(listener.accept()).unwrap();
        // serve also owns a separate response writer. Stopping just the
        // reader future leaves that half open and does not simulate EOF.
        let handle = stream.into_std().unwrap();
        let stream = runtime.block_on(async {
            tokio::net::UnixStream::from_std(handle.try_clone().unwrap()).unwrap()
        });
        runtime.spawn(muster_rpc::serve(stream, Principal::Local, server.clone()));
        handle
    };
    let (client, rx) = open().unwrap_or_else(|_| panic!("initial connect"));
    let peer = serve();
    assert!(matches!(open(), Err(Fault::InUse)));
    wait_for(&client, &rx, |v| {
        v.self_.is_some() && v.screen() == app::Screen::Agents
    });
    client.core().intent(app::Intent {
        it: Some(It::OpenAgent(app::OpenAgent {
            session: "example".into(),
            ..Default::default()
        })),
    });
    let view = wait_for(&client, &rx, |v| {
        v.chat.as_ref().is_some_and(|c| {
            !c.loading
                && !c.timeline.is_empty()
                && c.draft.is_some()
                && c.voice.as_ref().is_some_and(|v| v.available)
        })
    });
    let mut draft = view.chat.unwrap().draft.unwrap();
    draft.revision = "revision-voice".into();
    client.core().intent(app::Intent {
        it: Some(It::ComposerAction(Box::new(app::ComposerAction {
            draft: Some(draft.clone()),
            action: Some(Box::new(app::Intent {
                it: Some(It::VoiceTranscribe(app::VoiceTranscribe {
                    id: "voice-1".into(),
                    audio: muster_agent::voice::silence_wav(100),
                    media_type: "audio/wav".into(),
                })),
            })),
        }))),
    });
    let view = wait_for(&client, &rx, |v| {
        v.chat
            .as_ref()
            .and_then(|c| c.voice.as_ref())
            .is_some_and(|r| !r.transcribing && r.transcript_id == "voice-1")
    });
    assert_eq!(view.chat.unwrap().voice.unwrap().text, "Workshop notes");
    assert!(server.sends.lock().unwrap().is_empty());
    draft.revision = "revision-1".into();
    draft.text = "fixture text".into();
    let send = app::AgentSend {
        text: draft.text.clone(),
        draft_id: "send-1".into(),
        ..Default::default()
    };
    client.core().intent(app::Intent {
        it: Some(It::ComposerAction(Box::new(app::ComposerAction {
            draft: Some(draft),
            action: Some(Box::new(app::Intent {
                it: Some(It::AgentSend(send)),
            })),
        }))),
    });
    wait_for(&client, &rx, |v| {
        v.chat
            .as_ref()
            .is_some_and(|c| !c.sending && c.sent_draft_id == "send-1")
    });
    peer.shutdown(std::net::Shutdown::Both).unwrap();
    let end = Instant::now() + Duration::from_secs(3);
    while !client.closed() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(5))
    }
    assert!(client.closed());
    drop(client);
    let (client, rx) = open().unwrap_or_else(|_| panic!("reconnect"));
    let peer = serve();
    wait_for(&client, &rx, |v| {
        v.self_.is_some() && v.screen() == app::Screen::Agents
    });
    let dispatch = |it| client.core().intent(app::Intent { it: Some(it) });
    dispatch(It::OpenTerminals(app::OpenTerminals {
        device_id: "*".into(),
    }));
    wait_for(&client, &rx, |v| {
        v.terminals
            .as_ref()
            .is_some_and(|list| list.sessions.iter().any(|s| s.id == "pty:sample"))
    });
    dispatch(It::OpenTerminal(app::OpenTerminal {
        device_id: "local".into(),
        session: "pty:sample".into(),
    }));
    let attached = wait_for(&client, &rx, |v| {
        v.terminal
            .as_ref()
            .is_some_and(|grid| grid.lines.len() == 6 && grid.cursor_y == 5)
    });
    use app::terminal_history_action::Action as History;
    let history = |token, action: History, query: &str| {
        dispatch(It::TerminalHistory(app::TerminalHistoryAction {
            token,
            action: action as i32,
            query: query.into(),
        }))
    };
    let page = |offset, query: &str| {
        wait_for(&client, &rx, |v| {
            v.terminal
                .as_ref()
                .and_then(|t| t.history.as_ref())
                .is_some_and(|h| !h.rows.is_empty() && h.offset == offset && h.query == query)
        })
        .terminal
        .unwrap()
    };
    let initial_token = attached.terminal.unwrap().history_token;
    history(initial_token, History::Open, "");
    let current = page(128, "");
    assert!(!current.can_paste && current.lines.is_empty());
    let id = current.history_token;
    dispatch(It::TerminalKey(app::TerminalKey {
        key: "enter".into(),
    }));
    history(initial_token, History::Close, "");
    history(id, History::First, "");
    assert_eq!(page(0, "").history.unwrap().rows.len(), 64);
    history(id, History::Search, "checkpoint");
    let filtered = page(0, "checkpoint").history.unwrap();
    assert_eq!(filtered.matches, 11);
    assert_eq!(filtered.rows[0].number, 13);
    {
        let reads = server.history_reads.lock().unwrap();
        assert_eq!(reads.len(), 1);
        assert_eq!(reads[0].session, "pty:sample");
        assert_eq!(reads[0].lines, 2001);
    }
    history(id, History::Refresh, "");
    let refreshed = page(0, "checkpoint");
    assert_ne!(refreshed.history_token, id);
    assert_eq!(server.history_reads.lock().unwrap().len(), 2);
    history(refreshed.history_token, History::Close, "");
    wait_for(&client, &rx, |v| {
        v.terminal
            .as_ref()
            .is_some_and(|t| t.history.is_none() && t.can_paste && t.lines.len() == 6)
    });
    dispatch(It::TerminalText(app::TerminalText {
        text: "你好".into(),
    }));
    dispatch(It::TerminalKey(app::TerminalKey { key: "up".into() }));
    dispatch(It::TerminalPaste(app::TerminalPaste {
        text: "a\nb".into(),
    }));
    let expected = "你好\x1b[Aa\rb".as_bytes();
    let end = Instant::now() + Duration::from_secs(3);
    while server.keys.lock().unwrap().len() < expected.len() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(*server.keys.lock().unwrap(), expected);
    assert_eq!(
        *server.sends.lock().unwrap(),
        [("example".into(), "fixture text".into())]
    );
    peer.shutdown(std::net::Shutdown::Both).unwrap();
}

/// Run the native window against synthetic data for visual inspection.
/// Only the child process inherits this temporary state directory.
#[test]
#[ignore = "launches the GPUI executable specified in MUSTER_GPUI_TEST_APP"]
fn isolated_window() {
    let executable = std::env::var_os("MUSTER_GPUI_TEST_APP").expect("path to the GPUI executable");
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let temp = tempfile::tempdir().unwrap();
    let path = muster_paths::socket_path(temp.path());
    let listener = runtime.block_on(async { tokio::net::UnixListener::bind(&path).unwrap() });
    let fixture = Arc::new(Fixture {
        legacy_presence: std::env::var_os("MUSTER_GPUI_TEST_LEGACY_PRESENCE").is_some(),
        approved: std::env::var_os("MUSTER_GPUI_TEST_PRESENCE").map(|_| {
            use muster_core::{HwSigner, SoftSigner};
            SoftSigner::generate().public_key().raw().to_vec()
        }),
        remote: std::env::var_os("MUSTER_GPUI_TEST_REMOTE").map(|_| remote::Service::default()),
        ..Default::default()
    });
    let server: Arc<dyn Handler> = fixture.clone();
    #[cfg(target_os = "macos")]
    let server = if std::env::var_os("MUSTER_GPUI_TEST_LEASE").is_some() {
        Arc::new(locked_use::Pair::new()) as Arc<dyn Handler>
    } else {
        server
    };
    let service = runtime.spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            tokio::spawn(muster_rpc::serve(stream, Principal::Local, server.clone()));
        }
    });
    let result = std::process::Command::new(executable)
        .env("MUSTER_DIR", temp.path())
        .status()
        .unwrap();
    service.abort();
    assert!(result.success());
    if std::env::var_os("MUSTER_GPUI_TEST_IME").is_some() {
        assert!(
            *fixture.keys.lock().unwrap() == "Rust输入🙂\x1b[A".as_bytes(),
            "expected one UTF-8 commit sequence followed by Up"
        );
    }
    // Manual driver sequence with synthetic clipboard data only. First
    // cancel, then omit trailing returns, then paste the entire sample.
    if let Ok(mode) = std::env::var("MUSTER_GPUI_TEST_PASTE") {
        assert!(matches!(mode.as_str(), "plain" | "bracketed"));
        let mut expected = muster_terminal::paste_bytes(
            "printf 用例一\nprintf 用例二\t--example",
            mode == "bracketed",
        );
        expected.extend(muster_terminal::paste_bytes(
            "printf 用例一\nprintf 用例二\t--example\n",
            mode == "bracketed",
        ));
        assert_eq!(*fixture.keys.lock().unwrap(), expected);
        println!("Verified {mode} paste, cancellation and trailing returns");
    }
    if std::env::var_os("MUSTER_GPUI_TEST_TRANSLATION").is_some() {
        let sent = fixture.sends.lock().unwrap();
        assert_eq!(*fixture.translations.lock().unwrap(), 0);
        assert_eq!(sent.len(), 1);
        let (session, text) = &sent[0];
        assert_eq!(session, "example");
        assert!(
            text.to_lowercase().contains("file")
                && text.contains("`sample.rs`")
                && !text.contains(". `sample.rs`")
                && !text.contains("。 `sample.rs`")
                && !text.contains("打开")
        );
        println!("One translated draft, literal preserved, zero gateway translations");
    }
}
