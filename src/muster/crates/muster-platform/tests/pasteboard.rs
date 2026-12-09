// Portions of this file are ported from Flowbar's
// Tests/FlowbarTests/UniversalControlTests.swift
// (copyPreservesRepresentationsAndRemoteWriteDoesNotEcho, on a named
// pasteboard) under the MIT License; the copyright notice and license text
// are in docs/third-party/flowbar-MIT.txt.

//! The desk's pasteboard helper on this Mac's real pasteboard server (ADR
//! 0431): the built `muster-panel --desk-pasteboard`, driven through
//! musterd's client. Every test uses a private pasteboard with a unique name
//! and releases it at the end; none reads or writes the general pasteboard.

#![cfg(target_os = "macos")]

mod pasteboard {
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use muster_desk::clipboard::{
        self, Board, CONCEALED, Clip, Content, HTML, Item, PNG, REMOTE_MARKER, RTF, Representation,
        STRING,
    };
    use muster_platform::macos::pasteboard::{BOARD_FLAG, FLAG, NativeBoard};
    use muster_platform::macos::pasteboard_client::{Notice, PasteboardClient};
    use tokio::process::Command;
    use tokio::sync::mpsc::Receiver;

    /// A private pasteboard, released everywhere when the test ends.
    struct Private {
        name: String,
        board: NativeBoard,
    }

    impl Private {
        fn new(test: &str) -> Private {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos());
            let name = format!(
                "dev.linsheng.muster.test.{test}.{}.{nanos}",
                std::process::id()
            );
            let board = NativeBoard::named(&name).expect("a private pasteboard");
            Private { name, board }
        }
    }

    impl Drop for Private {
        fn drop(&mut self) {
            self.board.release_globally();
        }
    }

    fn item(representations: &[(&str, &[u8])]) -> Item {
        Item::new(
            representations
                .iter()
                .map(|(uti, data)| Representation::new(*uti, *data))
                .collect(),
        )
    }

    fn utis(item: &Item) -> Vec<&str> {
        item.representations
            .iter()
            .map(|r| r.uti.as_str())
            .collect()
    }

    async fn copied(notices: &mut Receiver<Notice>) -> Clip {
        match tokio::time::timeout(Duration::from_secs(3), notices.recv()).await {
            Ok(Some(Notice::Copied(clip))) => clip,
            other => panic!("expected a copy, got {other:?}"),
        }
    }

    /// Nothing is reported for a few polls.
    async fn quiet(notices: &mut Receiver<Notice>) {
        let wait = tokio::time::timeout(Duration::from_millis(700), notices.recv()).await;
        assert!(wait.is_err(), "expected no notice, got {wait:?}");
    }

    /// The client reports the next copy.
    async fn reading(client: &PasteboardClient) {
        let wait = async {
            while !client.reading().await {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(3), wait)
            .await
            .expect("the client reads");
    }

    #[test]
    fn native_board_reads_and_writes_items() {
        let mut private = Private::new("native");
        let board = &mut private.board;
        let before = board.change_count();
        assert!(board.write(&[
            item(&[(STRING, "中文 hello 🌏".as_bytes()), (HTML, b"<b>hi</b>")]),
            item(&[(PNG, b"\x89PNG\r\n"), ("com.example.private", b"")]),
        ]));
        assert_ne!(board.change_count(), before);
        assert_eq!(board.item_count(), 2);
        let first = board.item_types(0);
        assert!(first.iter().any(|t| t == STRING) && first.iter().any(|t| t == HTML));
        assert_eq!(
            board.data(0, STRING).as_deref(),
            Some("中文 hello 🌏".as_bytes())
        );
        assert_eq!(board.data(1, PNG).as_deref(), Some(&b"\x89PNG\r\n"[..]));
        assert_eq!(
            board.data(1, "com.example.private").as_deref(),
            Some(&[][..])
        );
        assert_eq!(board.data(1, RTF), None);
        assert_eq!(board.data(5, STRING), None);
        assert!(board.item_types(5).is_empty());
        // The board's own type list names the first item's types.
        assert!(board.types().iter().any(|t| t == STRING));

        // The watcher over this board: every supported representation kept,
        // and a remote write never sent back.
        let mut watcher = clipboard::Watcher::new(before);
        let clip = watcher.poll(board).expect("the copy is read");
        assert_eq!(clip.items.len(), 2);
        assert_eq!(utis(&clip.items[1]), [PNG]);
        assert!(watcher.apply(board, &clip));
        assert_eq!(watcher.poll(board), None);
        assert_eq!(clipboard::read(board).content, Content::Excluded);
        assert!(board.item_types(0).iter().any(|t| t == REMOTE_MARKER));
    }

    #[tokio::test]
    async fn private_board_round_trip() {
        let mut private = Private::new("round-trip");
        let mut command = Command::new(env!("CARGO_BIN_EXE_muster-panel"));
        command.args([FLAG, BOARD_FLAG, private.name.as_str()]);
        let (client, mut notices) = PasteboardClient::start(command)
            .await
            .expect("the pasteboard helper starts");
        let board = &mut private.board;

        // Reading starts off: a copy is not reported, not even once reading
        // is turned on (ADR 0431).
        assert!(board.write(&[item(&[(STRING, b"before reading")])]));
        quiet(&mut notices).await;
        client.set_reading(true);
        reading(&client).await;
        quiet(&mut notices).await;
        assert_eq!(client.counts().await, (0, 0));

        // A copy, written as an app writes it: every supported
        // representation of every item arrives, other types do not.
        assert!(board.write(&[
            item(&[
                (STRING, "中文 hello 🌏".as_bytes()),
                ("com.example.private", b"x"),
                (HTML, b"<b>hello</b>"),
            ]),
            item(&[(STRING, b"second")]),
        ]));
        let clip = copied(&mut notices).await;
        assert_eq!(clip.items.len(), 2);
        assert_eq!(utis(&clip.items[0]), [STRING, HTML]);
        assert_eq!(clip.items[0].get(STRING), Some("中文 hello 🌏".as_bytes()));
        assert_eq!(clip.items[1].get(STRING), Some(&b"second"[..]));

        // A clip from another Mac is written whole, marked, and never comes
        // back as a copy.
        let remote = Clip::new(vec![item(&[
            (STRING, b"from Mac-B"),
            (RTF, b"{\\rtf1 from Mac-B}"),
        ])]);
        assert_eq!(client.apply(&remote).await, Ok(true));
        assert_eq!(board.data(0, STRING).as_deref(), Some(&b"from Mac-B"[..]));
        assert_eq!(
            board.data(0, RTF).as_deref(),
            Some(&b"{\\rtf1 from Mac-B}"[..])
        );
        assert_eq!(board.data(0, REMOTE_MARKER).as_deref(), Some(&[1u8][..]));
        quiet(&mut notices).await;

        // A concealed copy is never reported.
        assert!(board.write(&[item(&[(STRING, b"secret"), (CONCEALED, b"")])]));
        quiet(&mut notices).await;

        // The next ordinary copy still is.
        assert!(board.write(&[item(&[(STRING, b"after")])]));
        assert_eq!(copied(&mut notices).await, Clip::text("after"));
        assert_eq!(client.counts().await, (2, 1));

        assert!(client.stop().await.is_some());
        loop {
            match tokio::time::timeout(Duration::from_secs(3), notices.recv()).await {
                Ok(Some(Notice::Exited)) | Ok(None) => break,
                Ok(Some(_)) => {}
                Err(_) => panic!("the helper did not exit"),
            }
        }
    }
}
