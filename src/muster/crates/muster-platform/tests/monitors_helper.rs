// Portions of this file are ported from Flowbar's
// Tests/FlowbarTests/DisplayControllerTests.swift (enumeratesTheLiveDisplays,
// describesBuiltInAndExternalDisplaysAlike) and
// Tests/FlowbarTests/DisplayDisconnectTests.swift (theSymbolIsThere) under
// the MIT License; the copyright notice and license text are in
// docs/third-party/flowbar-MIT.txt.

//! The monitors helper against this Mac's real displays (ADR 0432, ADR
//! 0434): the built `muster-panel --monitors`, driven through musterd's
//! client. No test sends a DDC request: listing finds DDC channels in the
//! I/O Registry only. No test disconnects or reconnects a display: the only
//! configuration requests sent name a display no Mac has, and are refused
//! before any display call (ADR 0448 adds a recovery's reconnect, refused
//! the same way). Each test skips when no display is online (a
//! headless host).

#![cfg(target_os = "macos")]

mod monitors_helper {
    use std::collections::BTreeSet;
    use std::path::Path;
    use std::time::Duration;

    use muster_monitors::inventory::{DetailPart, Words, detail_line, display_name};
    use muster_platform::macos::monitors_client::{
        Configuration, Display, MonitorsClient, Notice, Refusal,
    };
    use muster_platform::monitors_wire::{Body, PING_DEADLINE};

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGGetOnlineDisplayList(capacity: u32, displays: *mut u32, count: *mut u32) -> i32;
        fn CGDisplayMirrorsDisplay(display: u32) -> u32;
    }

    fn online_displays() -> Vec<u32> {
        let mut displays = [0u32; 32];
        let mut count = 0u32;
        // SAFETY: `displays` holds 32 entries.
        let error = unsafe { CGGetOnlineDisplayList(32, displays.as_mut_ptr(), &mut count) };
        if error != 0 {
            return Vec::new();
        }
        displays[..count.min(32) as usize].to_vec()
    }

    async fn start() -> (MonitorsClient, tokio::sync::mpsc::UnboundedReceiver<Notice>) {
        MonitorsClient::spawn(Path::new(env!("CARGO_BIN_EXE_muster-panel")))
            .await
            .expect("the monitors helper starts")
    }

    async fn listed(client: &MonitorsClient) -> Vec<Display> {
        client.list().await.expect("the helper lists the displays")
    }

    /// Plain English words, as the Settings line would read.
    struct English;

    impl Words for English {
        fn part(&self, part: DetailPart) -> String {
            match part {
                DetailPart::Kind { built_in: true } => "Built-in".into(),
                DetailPart::Kind { built_in: false } => "External".into(),
                DetailPart::Diagonal { inches } => format!("{inches}-inch"),
                DetailPart::Main => "Main".into(),
                DetailPart::Resolution(size) => format!("{} × {}", size.width, size.height),
                DetailPart::Refresh { hz } => format!("{hz} Hz"),
            }
        }

        fn separator(&self) -> &str {
            " · "
        }

        fn unnamed(&self, built_in: bool, id: u32) -> String {
            if built_in {
                "Built-in Display".into()
            } else {
                format!("Display {id}")
            }
        }
    }

    /// DC4 (Flowbar's `enumeratesTheLiveDisplays`): the helper lists every
    /// online display once, registers its callback while it runs, answers
    /// pings from its main thread, and removes the callback when stopped.
    #[tokio::test]
    async fn enumerates_live_displays() {
        let online = online_displays();
        if online.is_empty() {
            eprintln!("skipped: no online display");
            return;
        }
        let (client, mut notices) = start().await;
        assert!(
            client.ready().watching,
            "the reconfiguration callback is registered"
        );
        assert!(client.ping().await.expect("pong") < PING_DEADLINE);

        let displays = listed(&client).await;
        assert_eq!(displays.len(), online.len(), "one entry per online display");
        let ids: BTreeSet<u32> = displays.iter().map(|display| display.id).collect();
        assert_eq!(ids, online.iter().copied().collect(), "the same displays");
        let uuids: BTreeSet<&str> = displays
            .iter()
            .map(|display| display.uuid.as_str())
            .collect();
        assert_eq!(uuids.len(), displays.len(), "UUIDs are distinct");
        assert!(
            displays
                .iter()
                .all(|display| muster_monitors::valid_uuid(&display.uuid))
        );
        let mains = displays.iter().filter(|display| display.main).count();
        assert!(mains <= 1, "at most one main display");
        for display in &displays {
            // The built-in panel never goes over DDC/CI.
            assert!(!(display.built_in && display.ddc), "{display:?}");
            if let Some(level) = display.level {
                assert!(display.display_services && (0.0..=1.0).contains(&level));
            }
            // The records the service keeps carry the same identity.
            let record = display.record();
            assert_eq!(
                (record.uuid.as_str(), record.id),
                (display.uuid.as_str(), display.id)
            );
        }

        // A second list reads the same displays again.
        let again = listed(&client).await;
        let again: BTreeSet<&str> = again.iter().map(|display| display.uuid.as_str()).collect();
        assert_eq!(again, uuids);

        // Closing stdin stops the helper in order: the callback is removed
        // before it exits.
        client.stop().await;
        let mut stopped = None;
        while let Ok(Some(notice)) =
            tokio::time::timeout(Duration::from_secs(5), notices.recv()).await
        {
            match notice {
                Notice::Stopped { watching } => stopped = Some(watching),
                Notice::Exited => break,
                _ => {}
            }
        }
        assert_eq!(stopped, Some(false), "the callback was removed at shutdown");
    }

    /// DD1 (Flowbar's `theSymbolIsThere`): the helper finds the display
    /// configuration call on this macOS, and a configuration request reaches
    /// its main thread and is answered. The requests name a UUID no display
    /// has, with no last ID, so each is refused before any display call. As
    /// a second guard, every display listed is named gone, so even a
    /// disconnect that resolved to a real display would be refused as the
    /// last one. A recovery's reconnect for that UUID is refused too
    /// (ADR 0448).
    #[tokio::test]
    async fn configuration_symbol_resolves() {
        if online_displays().is_empty() {
            eprintln!("skipped: no online display");
            return;
        }
        let (client, _notices) = start().await;
        assert!(
            client.ready().configuration,
            "the display configuration call is gone from this macOS"
        );
        const NOWHERE: &str = "7FFF0001-0000-4000-8000-7FFF00000001";
        let gone: Vec<String> = listed(&client)
            .await
            .into_iter()
            .map(|display| display.uuid)
            .collect();
        assert!(!gone.iter().any(|uuid| uuid == NOWHERE));
        for enabled in [false, true] {
            let request = Configuration {
                uuid: NOWHERE.into(),
                enabled,
                last_id: 0,
                gone: gone.clone(),
                recover: false,
            };
            assert_eq!(
                client.configure(&request).await,
                Ok(Body::Refused(Refusal::UnknownDisplay)),
                "enabled: {enabled}"
            );
        }
        // ADR 0448: a recovery's reconnect is refused while any display is
        // active, before the helper even looks for the display; with none
        // active, the UUID no display has is refused as unknown. Either way
        // no display call is made.
        let any_active = listed(&client).await.iter().any(|display| display.active);
        let recovery = Configuration {
            uuid: NOWHERE.into(),
            enabled: true,
            last_id: 0,
            gone: Vec::new(),
            recover: true,
        };
        assert_eq!(
            client.configure(&recovery).await,
            Ok(Body::Refused(if any_active {
                Refusal::DisplayActive
            } else {
                Refusal::UnknownDisplay
            }))
        );
        client.stop().await;
    }

    /// DC7, live half (Flowbar's `describesBuiltInAndExternalDisplaysAlike`):
    /// every online display has a name and a point size, built-in and
    /// external alike, and its Settings line names its kind.
    #[tokio::test]
    async fn reports_name_and_point_size_for_every_online_display() {
        if online_displays().is_empty() {
            eprintln!("skipped: no online display");
            return;
        }
        let (client, _notices) = start().await;
        let displays = listed(&client).await;
        assert!(!displays.is_empty());
        for display in &displays {
            let record = display.record();
            let name = display_name(&record, &English);
            assert!(
                !name.trim().is_empty(),
                "display {} has no name",
                display.id
            );
            // AppKit names every screen it draws to; a display mirroring
            // another has no screen of its own.
            // SAFETY: a plain CoreGraphics query.
            let mirroring = unsafe { CGDisplayMirrorsDisplay(display.id) } != 0;
            if display.active && !mirroring {
                assert!(
                    display.name.is_some(),
                    "AppKit gave display {} no name",
                    display.id
                );
            }
            let [width, height] = display.points;
            assert!(width > 0 && height > 0, "{display:?}");
            let [pixel_width, pixel_height] = display.pixels;
            assert!(
                pixel_width >= width && pixel_height >= height,
                "{display:?}"
            );
            let line = detail_line(&record, &English);
            let kind = if display.built_in {
                "Built-in"
            } else {
                "External"
            };
            assert!(line.starts_with(kind), "{line}");
            assert!(line.contains(&format!("{width} × {height}")), "{line}");
        }
        client.stop().await;
    }
}
