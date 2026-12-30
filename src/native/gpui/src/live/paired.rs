//! Opt-in installed-device acceptance using the dedicated workspace already
//! verified by tests/harness/agent_workspace.py. Never pick a session by title.
use super::{Connection, Desktop, Event, It, Screen, app};
use gpui_kit::test::TestWindowExt;
use gpui_kit::{App, AppContext, ElementId, TestAppContext, Window, base, px, size};
use serde_json::{Value, json};
use std::{
    fs::File,
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::PathBuf,
    time::{Duration, Instant},
};

struct Fixture {
    device: String,
    session: String,
    directory: String,
    commit: String,
    reply: String,
    report: PathBuf,
}
impl Fixture {
    fn load() -> Self {
        let input = PathBuf::from(
            std::env::var_os("MUSTER_GPUI_PAIRED_EVIDENCE")
                .expect("workspace harness report required"),
        );
        let lines: Vec<Value> = std::fs::read_to_string(&input)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert!(lines.last().is_some_and(|line| line["result"] == "pass"));
        let get = |key: &str| {
            lines
                .iter()
                .find_map(|line| line[key].as_str())
                .unwrap()
                .to_string()
        };
        let directory = lines[0]["fixture"]["directory"]
            .as_str()
            .unwrap()
            .to_owned();
        let name = lines[0]["fixture"]["marker"].as_str().unwrap();
        let commit = lines[0]["fixture"]["commit"].as_str().unwrap();
        assert!(matches!(commit.len(), 40 | 64) && commit.bytes().all(|c| c.is_ascii_hexdigit()));
        assert!(
            name.starts_with("muster-agent-qa-")
                && directory == format!("/private/tmp/{name}")
                && !name.contains('/')
        );
        let reply = get("expected_reply");
        assert!(
            reply.starts_with("QA-")
                && reply.len() == 15
                && reply[3..].bytes().all(|b| b.is_ascii_hexdigit())
        );
        Self {
            device: get("target"),
            session: get("session"),
            directory,
            commit: commit.to_owned(),
            reply,
            report: input.with_extension("gpui.jsonl"),
        }
    }

    fn matches(&self, chat: &app::ChatView) -> bool {
        chat.device_id == self.device
            && chat.session.as_ref().is_some_and(|s| {
                s.id == self.session && s.provider == "codex-cli" && s.cwd == self.directory
            })
    }
}

fn has_reply(chat: &app::ChatView, expected: &str) -> bool {
    chat.timeline.iter().any(|block| {
        block
            .message
            .as_ref()
            .is_some_and(|m| m.role == "assistant" && m.text.trim() == expected)
    })
}

#[gpui_kit::test]
#[ignore = "requires an authorized paired QA workspace, can send one synthetic message"]
fn paired_workspace_through_gpui(cx: &mut TestAppContext) {
    let fixture = Fixture::load();
    let send = std::env::var("MUSTER_GPUI_ALLOW_SEND").as_deref() == Ok("once");
    let (connection, rx) =
        Connection::open().unwrap_or_else(|_| panic!("installed viewer unavailable"));
    cx.update(crate::init);
    let mut view = None;
    let window = cx.open_window(size(px(1080.), px(760.)), |w, cx| {
        let desktop = cx.new(|cx| Desktop::empty(w, cx));
        view = Some(desktop.clone());
        base::Root::new(desktop, w, cx)
    });
    let desktop = view.unwrap();
    let wait = |test: &dyn Fn(&app::ViewModel) -> bool,
                stage: &str,
                w: &mut Window,
                cx: &mut App,
                mut evidence: Option<&mut File>| {
        let deadline = Instant::now() + Duration::from_secs(95);
        while Instant::now() < deadline {
            match rx.try_recv() {
                Ok(Event::View) => {
                    desktop.update(cx, |d, cx| d.receive(Event::View, w, cx));
                    w.render_frame(cx);
                    let vm = &desktop.read(cx).vm;
                    if test(vm) {
                        println!("Verified {stage}");
                        return;
                    }
                }
                Ok(Event::Effect(id, request)) => {
                    if let Some(app::effect::Ef::SendDiagnostic(event)) = request.ef {
                        if let Some(file) = evidence.as_deref_mut()
                            && let Ok(row) = serde_json::from_slice::<Value>(&event.json)
                            && row["operation"] == "send"
                            && row["op_id"].is_string()
                        {
                            writeln!(
                                file,
                                "{}",
                                json!({"operation":row["op_id"],"event":row["event"]})
                            )
                            .unwrap();
                        }
                    } else if id != 0 {
                        desktop
                            .read(cx)
                            .connection
                            .as_ref()
                            .unwrap()
                            .answer(id, Some("Unavailable in paired harness"));
                    }
                }
                Ok(Event::Alert(_)) => {}
                Ok(Event::Invalid) => panic!("invalid projection"),
                Err(_) => std::thread::sleep(Duration::from_millis(20)),
            }
        }
        panic!("timed out waiting for {stage}")
    };
    let draft = |cx: &App| {
        desktop
            .read(cx)
            .composer
            .as_ref()
            .unwrap()
            .input
            .read(cx)
            .value()
    };
    let filter = |w: &mut Window, cx: &mut App, text: &str| {
        let field = desktop
            .read(cx)
            .workspace_filter
            .as_ref()
            .unwrap()
            .query
            .clone();
        w.click(ElementId::from(("input", field.entity_id())), cx);
        w.input(text, cx);
        assert!(field.read(cx).value().as_ref() == text);
    };
    let marker = fixture.directory.rsplit('/').next().unwrap();
    cx.update_window(window.into(), |_, w, cx| {
        desktop.update(cx, |d, _| d.connection = Some(connection));
        wait(
            &|v| {
                v.screen() == Screen::Agents
                    && v.self_.is_some()
                    && v.agents.as_ref().is_some_and(|a| {
                        a.sessions.iter().any(|s| {
                            s.id == fixture.session
                                && s.device_id == fixture.device
                                && s.provider == "codex-cli"
                                && s.cwd == fixture.directory
                        })
                    })
                    && v.network.as_ref().is_some_and(|n| {
                        n.members
                            .iter()
                            .any(|m| m.device_id == fixture.device && !m.is_self)
                    })
            },
            "paired host and exact session in the catalog",
            w,
            cx,
            None,
        );
        desktop.update(cx, |d, cx| {
            d.dispatch(
                It::OpenAgent(app::OpenAgent {
                    session: fixture.session.clone(),
                    device_id: fixture.device.clone(),
                }),
                cx,
            )
        });
        wait(
            &|v| {
                v.screen() == Screen::Chat
                    && v.chat
                        .as_ref()
                        .is_some_and(|c| !c.loading && has_reply(c, &fixture.reply))
            },
            "original provider reply",
            w,
            cx,
            None,
        );
        let chat = desktop.read(cx).vm.chat.as_ref().unwrap();
        assert!(
            fixture.matches(chat),
            "session does not match approved host, provider and directory"
        );
        assert!(
            chat.can_browse_files && w.try_find("files").is_some(),
            "the verified CLI workspace must be reachable from the conversation"
        );
        if send {
            assert!(
                !chat.sending
                    && !chat.translating
                    && chat.unconfirmed.is_none()
                    && chat.composer_disabled_reason.is_empty()
            );
            let input = desktop
                .read(cx)
                .composer
                .as_ref()
                .expect("no editor")
                .input
                .clone();
            assert!(input.read(cx).value().is_empty(), "existing draft");
            let expected = format!("GPUI-{}", uuid::Uuid::new_v4().simple());
            let prompt = format!("Reply with only {expected}. Do not use tools.");
            // Reserve before the one click. A timeout must never become another send.
            let mut evidence = File::options()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&fixture.report)
                .expect("already attempted or cannot reserve private report");
            writeln!(
                evidence,
                "{}",
                json!({"expected_reply":expected,"session":fixture.session,"target":fixture.device})
            )
            .unwrap();
            evidence.sync_all().unwrap();
            w.click(ElementId::from(("input", input.entity_id())), cx);
            w.input(&prompt, cx);
            assert!(input.read(cx).value().as_ref() == prompt);
            w.click("send", cx);
            wait(
                &|v| {
                    v.chat.as_ref().is_some_and(|c| {
                        fixture.matches(c)
                            && has_reply(c, &expected)
                            && !c.sent_draft_id.is_empty()
                            && !c.sending
                    })
                },
                "GPUI receipt and new provider reply",
                w,
                cx,
                Some(&mut evidence),
            );
            assert!(input.read(cx).value().is_empty());
            writeln!(
                evidence,
                "{}",
                json!({"result":"pass","editor_cleared":true})
            )
            .unwrap();
        }
    })
    .unwrap();
    let (before, ix) = cx
        .update_window(window.into(), |_, w, cx| {
            let before = draft(cx);
            w.click("files", cx);
            wait(
                &|v| {
                    v.screen() == Screen::Files
                        && v.files.as_ref().is_some_and(|f| {
                            !f.loading
                                && f.path.is_empty()
                                && f.session == fixture.session
                                && f.device_id == fixture.device
                                && f.entries.iter().any(|e| !e.dir && e.name == "sample.txt")
                        })
                },
                "workspace listing",
                w,
                cx,
                None,
            );
            let ix = desktop
                .read(cx)
                .vm
                .files
                .as_ref()
                .unwrap()
                .entries
                .iter()
                .position(|e| e.name == "sample.txt")
                .unwrap();
            filter(w, cx, "SAMPLE.TXT");
            (before, ix)
        })
        .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, w, cx| {
        w.render_frame(cx);
        assert!(w.try_find(("path", ix)).is_some());
        if ix != 0 {
            assert!(w.try_find(("path", 0usize)).is_none());
        }
        w.click(("path", ix), cx);
        wait(
            &|v| {
                v.screen() == Screen::File
                    && v.file.as_ref().is_some_and(|f| {
                        !f.loading
                            && f.session == fixture.session
                            && f.device_id == fixture.device
                            && f.path == "sample.txt"
                            && !f.truncated
                            && f.error.is_empty()
                            && f.content == format!("{marker}\n").as_bytes()
                    })
            },
            "file bytes",
            w,
            cx,
            None,
        );
        assert!(matches!(
            desktop.read(cx).reader,
            Some(super::files::Reader::Text(_))
        ));
        w.click("back", cx);
        wait(
            &|v| v.screen() == Screen::Files,
            "return to folder",
            w,
            cx,
            None,
        );
        assert!(w.try_find(("path", ix)).is_some());
        w.click("git", cx);
        wait(
            &|v| {
                v.screen() == Screen::Git
                    && v.git.as_ref().is_some_and(|g| {
                        !g.loading
                            && g.device_id == fixture.device
                            && g.session == fixture.session
                            && g.diff_commit.is_empty()
                            && g.commits
                                .first()
                                .is_some_and(|c| c.hash == fixture.commit && c.subject == marker)
                    })
            },
            "workspace commit",
            w,
            cx,
            None,
        );
        filter(w, cx, &fixture.commit[..10]);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(window.into(), |_, w, cx| {
        w.render_frame(cx);
        w.click(("commit", 0usize), cx);
        let addition = format!("+{marker}");
        wait(
            &|v| {
                v.screen() == Screen::Git
                    && v.git.as_ref().is_some_and(|g| {
                        !g.loading
                            && g.device_id == fixture.device
                            && g.session == fixture.session
                            && g.diff_commit == fixture.commit
                            && g.diff.lines().any(|line| line == addition)
                    })
            },
            "workspace diff",
            w,
            cx,
            None,
        );
        assert!(matches!(
            desktop.read(cx).reader,
            Some(super::files::Reader::Text(_))
        ));
        w.click("back", cx);
        wait(
            &|v| v.screen() == Screen::Files,
            "return from Git",
            w,
            cx,
            None,
        );
        w.click("back", cx);
        wait(
            &|v| {
                v.screen() == Screen::Chat
                    && v.chat
                        .as_ref()
                        .is_some_and(|c| fixture.matches(c) && has_reply(c, &fixture.reply))
            },
            "original conversation after workspace",
            w,
            cx,
            None,
        );
        assert!(before == draft(cx), "workspace changed the composer");
        println!("Verified unchanged composer");
    })
    .unwrap();
}
