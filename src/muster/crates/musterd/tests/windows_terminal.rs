//! Requires an ordinary interactive Windows session. Only exercise disposable tabs.
#![cfg(windows)]

use muster_terminal::Terminal;
use std::{path::PathBuf, time::Duration};

fn service() -> std::sync::Arc<Terminal> {
    Terminal::new(musterd::windows_terminal::adapter(PathBuf::from(env!(
        "CARGO_BIN_EXE_musterd"
    ))))
}

async fn wait_for(terminal: &Terminal, id: &str, marker: &str) {
    tokio::time::timeout(Duration::from_secs(12), async {
        loop {
            if terminal
                .history(id, 100)
                .await
                .unwrap()
                .iter()
                .any(|line| line.text.trim() == marker)
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("Expected computed console output");
}

#[tokio::test]
async fn foreign_or_stale_console_identity_cannot_receive_input() {
    let terminal = service();
    assert!(terminal.input("0-0-0", b"invalid").await.is_err());
    assert!(terminal.history("0-0-0", 10).await.is_err());
}

#[tokio::test]
#[ignore = "opens disposable tabs in the installed Windows Terminal"]
async fn new_and_existing_tabs_are_distinct_and_reject_stale_input() {
    let terminal = service();
    assert!(terminal.available());
    let first = terminal.create(None, false).await.unwrap();
    let second = terminal.create(None, false).await.unwrap();
    assert_ne!(first.id, second.id);
    // An independent adapter must also find and operate these existing consoles.
    let observer = service();
    let listed = observer.sessions().await.unwrap();
    assert!(listed.iter().any(|s| s.id == first.id));
    assert!(listed.iter().any(|s| s.id == second.id));
    let (tx, mut rx) = tokio::sync::mpsc::channel(8);
    let view = observer.clone();
    let id = first.id.clone();
    let reader = tokio::spawn(async move { view.attach(&id, 0, tx).await });
    assert!(rx.recv().await.unwrap().full);
    for (session, command, answer) in [
        (&first, "Write-Output (60000+51)\r", "60051"),
        (&second, "Write-Output (70000+62)\r", "70062"),
    ] {
        observer
            .input(&session.id, command.as_bytes())
            .await
            .unwrap();
        wait_for(&observer, &session.id, answer).await;
    }
    assert!(
        !observer
            .history(&first.id, 100)
            .await
            .unwrap()
            .iter()
            .any(|line| line.text.trim() == "70062")
    );
    observer.input(&first.id, b"exit\r").await.unwrap();
    let mut seen = false;
    tokio::time::timeout(Duration::from_secs(10), async {
        while let Some(frame) = rx.recv().await {
            seen |= frame.lines.iter().any(|line| line.text.trim() == "60051");
            if frame.ended {
                return;
            }
        }
        panic!("missing end frame")
    })
    .await
    .unwrap();
    reader.await.unwrap().unwrap();
    assert!(seen);
    assert!(observer.input(&first.id, b"invalid").await.is_err());
    observer.input(&second.id, b"exit\r").await.unwrap();
}
