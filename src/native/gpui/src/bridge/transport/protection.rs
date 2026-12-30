use super::*;

#[test]
fn standalone_policy_editor_uses_appcore_and_never_claims_to_apply() {
    policy_session(None)
}

#[test]
#[ignore = "requires a disposable HOME under TMPDIR with no Downloads directory"]
fn standalone_policy_export_in_private_home() {
    let home = std::env::home_dir().unwrap().canonicalize().unwrap();
    let temp = std::env::temp_dir().canonicalize().unwrap();
    assert_eq!(home.parent(), Some(temp.as_path()));
    assert!(
        home.file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("muster-policy-")
    );
    let downloads = home.join("Downloads");
    std::fs::create_dir(&downloads).unwrap();
    policy_session(Some(&downloads));
}

fn policy_session(downloads: Option<&std::path::Path>) {
    use app::{FileGuardAction, file_guard_action::Action};
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let temp = tempfile::tempdir().unwrap();
    let socket = temp.path().join("policy.sock");
    let listener = runtime.block_on(async { tokio::net::UnixListener::bind(&socket).unwrap() });
    let (client, rx) = Connection::connect(socket, temp.path().join("cache"))
        .unwrap_or_else(|_| panic!("connect"));
    let (stream, _) = runtime.block_on(listener.accept()).unwrap();
    runtime.spawn(muster_rpc::serve(
        stream,
        Principal::Local,
        Arc::new(Fixture::default()),
    ));
    let initial = wait_for(&client, &rx, |v| {
        v.self_.is_some() && v.file_guard.is_some()
    })
    .file_guard
    .unwrap();
    assert!(initial.can_edit && initial.shows_rules);
    assert!(!initial.can_apply && !initial.can_install && !initial.can_install_profile);
    let send = |kind: Action, rule| {
        client.core().intent(app::Intent {
            it: Some(It::FileGuard(FileGuardAction {
                action: kind as i32,
                rule,
                ..Default::default()
            })),
        })
    };
    send(Action::Edit, None);
    let mut rule = wait_for(&client, &rx, |v| {
        v.file_guard.as_ref().is_some_and(|g| g.editor.is_some())
    })
    .file_guard
    .unwrap()
    .editor
    .unwrap();
    rule.name = "Example policies".into();
    send(Action::SaveRule, Some(rule.clone()));
    let error = wait_for(&client, &rx, |v| {
        v.file_guard
            .as_ref()
            .is_some_and(|g| g.editor_field == "paths")
    })
    .file_guard
    .unwrap();
    assert_eq!(error.editor.unwrap().name, rule.name);
    rule.paths.push(app::FileGuardPathView {
        path: temp.path().display().to_string(),
        subtree: true,
    });
    rule.operations = vec!["write".into()];
    rule.others_blocked = true;
    rule.audit = true;
    send(Action::SaveRule, Some(rule));
    let saved = wait_for(&client, &rx, |v| {
        v.file_guard.as_ref().is_some_and(|g| g.can_export_policy)
    })
    .file_guard
    .unwrap();
    assert!(saved.dirty && saved.editor.is_none() && saved.rules[0].audit);
    assert!(!saved.can_apply && !saved.can_install_profile && saved.event_groups.is_empty());
    if let Some(dir) = downloads {
        use std::os::unix::fs::PermissionsExt;
        send(Action::ExportPolicy, None);
        wait_for(&client, &rx, |v| {
            v.file_guard
                .as_ref()
                .is_some_and(|g| !g.dirty && !g.message.is_empty())
        });
        let file = std::fs::read_dir(dir)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        let data = muster_app_core::read_policy_document(&file).unwrap();
        client.core().intent(app::Intent {
            it: Some(It::FileGuard(FileGuardAction {
                action: Action::Remove as i32,
                rule_id: saved.rules[0].id.clone(),
                ..Default::default()
            })),
        });
        wait_for(&client, &rx, |v| {
            v.file_guard
                .as_ref()
                .is_some_and(|g| g.rules.is_empty() && g.dirty)
        });
        client.core().intent(app::Intent {
            it: Some(It::FileGuard(FileGuardAction {
                action: Action::Import as i32,
                data,
                ..Default::default()
            })),
        });
        let imported = wait_for(&client, &rx, |v| {
            v.file_guard
                .as_ref()
                .is_some_and(|g| !g.rules.is_empty() && g.dirty)
        })
        .file_guard
        .unwrap();
        assert_eq!(imported.rules, saved.rules);
        assert!(!imported.can_apply);
        return;
    }
    send(Action::Discard, None);
    wait_for(&client, &rx, |v| {
        v.file_guard
            .as_ref()
            .is_some_and(|g| g.rules.is_empty() && !g.dirty)
    });
}

#[test]
#[ignore = "Read-only. Requires the installed local desktop service."]
fn installed_policy_page_without_writes() {
    let (client, rx) = Connection::open().unwrap_or_else(|_| panic!("desktop IPC unavailable"));
    wait_for(&client, &rx, |v| v.self_.is_some() && v.network.is_some());
    let section = app::SettingsSection::FileProtection;
    client.core().intent(app::Intent {
        it: Some(It::OpenSettings(app::OpenSettings {
            section: section as i32,
        })),
    });
    let vm = wait_for(&client, &rx, |v| {
        v.screen() == app::Screen::Settings
            && v.settings_section
                .as_ref()
                .is_some_and(|s| s.section() == section)
    });
    let page = vm.file_guard.as_ref().unwrap();
    assert!(page.visible && page.shows_rules && page.can_edit && !page.operations.is_empty());
    assert!(page.rules.is_empty() && page.event_groups.is_empty() && !page.dirty);
    assert!(
        !page.can_apply && !page.can_install_profile && !page.can_install && !page.can_uninstall
    );
    println!("Local policy editor available without extension actions");
}
