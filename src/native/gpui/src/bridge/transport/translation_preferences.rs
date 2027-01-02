use super::*;
use app::translation_preference_change::Setting;

fn edit(client: &Connection, setting: Setting) {
    client.core().intent(app::Intent {
        it: Some(It::TranslationPreferenceChange(
            app::TranslationPreferenceChange {
                setting: Some(setting),
            },
        )),
    });
}

#[test]
fn desktop_edits_round_trip_without_enabling_an_unsupported_engine() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("private.sock");
    let listener = runtime.block_on(async { tokio::net::UnixListener::bind(&path).unwrap() });
    let fixture = Arc::new(Fixture::default());
    let open = || {
        let (client, rx) = Connection::connect(path.clone(), temp.path().join("viewer"))
            .unwrap_or_else(|_| panic!("private connection"));
        let (stream, _) = runtime.block_on(listener.accept()).unwrap();
        runtime.spawn(muster_rpc::serve(stream, Principal::Local, fixture.clone()));
        wait_for(&client, &rx, |v| {
            v.self_.is_some() && v.screen() == app::Screen::Agents
        });
        (client, rx)
    };
    let (client, rx) = open();
    edit(&client, Setting::OnDevice(true));
    edit(&client, Setting::DraftToChinese(true));
    edit(&client, Setting::TranslationOnly(true));
    edit(&client, Setting::ReplyToEnglish(true));
    let prefs = app::TranslationPreferences {
        on_device: cfg!(target_os = "macos"),
        draft_to_chinese: true,
        translation_only: true,
        reply_to_english: true,
        ..Default::default()
    };
    wait_for(&client, &rx, |v| v.translation_preferences == Some(prefs));
    drop(client);
    let (client, rx) = open();
    edit(&client, Setting::DraftToChinese(false));
    wait_for(&client, &rx, |v| {
        v.translation_preferences
            == Some(app::TranslationPreferences {
                draft_to_chinese: false,
                ..prefs
            })
    });
    #[cfg(target_os = "macos")]
    check_failed_draft(&client, &rx);
    assert!(fixture.sends.lock().unwrap().is_empty());
    assert_eq!(*fixture.translations.lock().unwrap(), 0);
}

#[cfg(target_os = "macos")]
fn check_failed_draft(client: &Connection, rx: &Receiver<Event>) {
    client.core().intent(app::Intent {
        it: Some(It::OpenAgent(app::OpenAgent {
            session: "example".into(),
            ..Default::default()
        })),
    });
    let chat = wait_for(client, rx, |v| {
        v.chat.as_ref().is_some_and(|c| {
            !c.loading
                && c.draft.is_some()
                && c.auto_translation
                    .as_ref()
                    .is_some_and(|a| a.enabled && a.on_device)
        })
    });
    let mut draft = chat.chat.unwrap().draft.unwrap();
    let original = "请打开文件 `sample.rs`";
    draft.text = original.into();
    draft.revision = "local-1".into();
    let send = It::AgentSend(app::AgentSend {
        text: original.into(),
        draft_id: "test-1".into(),
        ..Default::default()
    });
    client.core().intent(app::Intent {
        it: Some(It::ComposerAction(Box::new(app::ComposerAction {
            draft: Some(draft),
            action: Some(Box::new(app::Intent { it: Some(send) })),
        }))),
    });
    let mut rejected = false;
    let deadline = Instant::now() + Duration::from_secs(6);
    while Instant::now() < deadline {
        match rx.try_recv() {
            Ok(Event::Effect(id, effect)) => {
                if let Some(app::effect::Ef::TranslateOnDevice(request)) = effect.ef
                    && request.to_english
                    && request.segments.iter().any(|s| s.contains("打开文件"))
                {
                    assert!(!request.segments.iter().any(|s| s.contains("sample.rs")));
                    rejected = true;
                }
                client.answer(id, Some("synthetic failure"));
            }
            Ok(Event::View) => {
                let v = client.take_view().unwrap();
                if rejected
                    && v.toasts.iter().any(|t| t.error)
                    && let Some(c) = v.chat.filter(|c| !c.sending && !c.translating)
                {
                    assert_eq!(c.draft.unwrap().text, original);
                    assert!(c.sent_draft_id.is_empty());
                    return;
                }
            }
            Ok(Event::Alert(_)) => {}
            Ok(Event::Invalid) => panic!("invalid projection"),
            Err(_) => std::thread::sleep(Duration::from_millis(5)),
        }
    }
    panic!("expected a failed device translation and the retained draft, rejected={rejected}")
}
