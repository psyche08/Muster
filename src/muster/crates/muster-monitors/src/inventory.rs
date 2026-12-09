// Portions of this file are ported from Flowbar's
// Sources/Flowbar/Displays/DisplayModel.swift (the kind, size and resolution
// description), Sources/Flowbar/Displays/DisplayController.swift (the
// debounced refresh and the reconfiguration flags it acts on) and their tests
// in Tests/FlowbarTests/DisplayControllerTests.swift, under the MIT License;
// the copyright notice and license text are in
// docs/third-party/flowbar-MIT.txt.

//! This Mac's display list: records keyed by UUID, the debounced re-read
//! after a reconfiguration, and the Settings detail line.
//!
//! The reconfiguration callback fires before and after each change, and
//! several times for one cable event, so it only marks the list dirty; the
//! list is re-read from scratch once [`REFRESH_DELAY`] passes with no further
//! callback ([`Coalescer`]). A display is identified by its UUID: its
//! `CGDirectDisplayID` is only the live handle and can change on a replug.
//!
//! The detail line ("Built-in · 14-inch · Main · 1512 × 982 · 120 Hz") is
//! built from typed [`DetailPart`]s. The words come from the caller through
//! [`Words`], so this crate holds no display text; app-core supplies
//! localized words.

use std::collections::BTreeMap;
use std::time::Duration;

use crate::Mono;
use crate::quiet::Screen;

/// How long the list must stay quiet after a reconfiguration callback before
/// it is re-read.
pub const REFRESH_DELAY: Duration = Duration::from_millis(350);

/// `CGDisplayChangeSummaryFlags` bits (CoreGraphics `CGDisplayConfiguration.h`).
pub mod flags {
    pub const BEGIN_CONFIGURATION: u32 = 1 << 0;
    pub const MOVED: u32 = 1 << 1;
    pub const SET_MAIN: u32 = 1 << 2;
    pub const SET_MODE: u32 = 1 << 3;
    pub const ADD: u32 = 1 << 4;
    pub const REMOVE: u32 = 1 << 5;
    pub const ENABLED: u32 = 1 << 8;
    pub const DISABLED: u32 = 1 << 9;
    pub const MIRROR: u32 = 1 << 10;
    pub const UN_MIRROR: u32 = 1 << 11;
    pub const DESKTOP_SHAPE_CHANGED: u32 = 1 << 12;
}

/// Whether a reconfiguration callback with these flags can change the list.
/// A moved display, the "begin" callback alone and mirroring do not.
pub fn interesting(summary: u32) -> bool {
    const WATCHED: u32 = flags::ADD
        | flags::REMOVE
        | flags::ENABLED
        | flags::DISABLED
        | flags::SET_MODE
        | flags::SET_MAIN
        | flags::DESKTOP_SHAPE_CHANGED;
    summary & WATCHED != 0
}

/// A width and height.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Size {
    pub width: u32,
    pub height: u32,
}

/// One online display as the helper describes it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DisplayRecord {
    pub uuid: String,
    /// `CGDirectDisplayID`, the live handle.
    pub id: u32,
    /// `NSScreen.localizedName`, when the screen has one.
    pub name: Option<String>,
    pub built_in: bool,
    pub main: bool,
    /// Drawn to: online, awake and not disconnected.
    pub active: bool,
    pub asleep: bool,
    /// Logical size in points.
    pub points: Size,
    /// Backing size in pixels.
    pub pixels: Size,
    /// The current mode's refresh rate; 0 when unreported.
    pub refresh_hz: f32,
    /// The panel's physical size in millimetres; 0 when unreported.
    pub physical_mm: Size,
}

impl DisplayRecord {
    /// The diagonal in inches, when the panel reports its size.
    pub fn diagonal_inches(&self) -> Option<f64> {
        let Size { width, height } = self.physical_mm;
        if width == 0 || height == 0 {
            return None;
        }
        let (w, h) = (f64::from(width), f64::from(height));
        Some((w * w + h * h).sqrt() / 25.4)
    }

    /// The parts of the Settings detail line, in order.
    pub fn detail_parts(&self) -> Vec<DetailPart> {
        let mut parts = vec![DetailPart::Kind {
            built_in: self.built_in,
        }];
        if let Some(inches) = self.diagonal_inches() {
            parts.push(DetailPart::Diagonal {
                inches: inches.round() as u32,
            });
        }
        if self.main {
            parts.push(DetailPart::Main);
        }
        if self.points.width > 0 && self.points.height > 0 {
            parts.push(DetailPart::Resolution(self.points));
        }
        if self.refresh_hz.is_finite() && self.refresh_hz >= 0.5 {
            parts.push(DetailPart::Refresh {
                hz: self.refresh_hz.round() as u32,
            });
        }
        parts
    }
}

/// One part of the Settings detail line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DetailPart {
    /// "Built-in" or "External".
    Kind { built_in: bool },
    /// "14-inch".
    Diagonal { inches: u32 },
    /// "Main".
    Main,
    /// "1512 × 982", in points.
    Resolution(Size),
    /// "120 Hz".
    Refresh { hz: u32 },
}

/// The words of the detail line and of an unnamed display, in the reader's
/// language.
pub trait Words {
    fn part(&self, part: DetailPart) -> String;
    /// What joins the parts (" · ").
    fn separator(&self) -> &str;
    /// The name of a display the system gives no name.
    fn unnamed(&self, built_in: bool, id: u32) -> String;
}

/// The line under a display's name in Settings › Displays.
pub fn detail_line(display: &DisplayRecord, words: &impl Words) -> String {
    display
        .detail_parts()
        .into_iter()
        .map(|part| words.part(part))
        .collect::<Vec<_>>()
        .join(words.separator())
}

/// The name shown for a display: the system's name, or a fallback that is
/// never empty.
pub fn display_name(display: &DisplayRecord, words: &impl Words) -> String {
    match display.name.as_deref().map(str::trim) {
        Some(name) if !name.is_empty() => name.to_owned(),
        _ => words.unnamed(display.built_in, display.id),
    }
}

/// How the list changed after a re-read.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Change {
    Added(String),
    Removed(String),
    /// Same UUID, something else differs (a new ID, mode, main flag, sleep).
    Updated(String),
}

/// The current display list, in the order the system lists it.
#[derive(Clone, Debug, Default)]
pub struct Inventory {
    displays: Vec<DisplayRecord>,
}

impl Inventory {
    pub fn displays(&self) -> &[DisplayRecord] {
        &self.displays
    }

    pub fn get(&self, uuid: &str) -> Option<&DisplayRecord> {
        self.displays.iter().find(|d| d.uuid == uuid)
    }

    /// Replaces the list with a fresh read. A record without a valid UUID,
    /// or repeating one, is dropped. Returns what changed: removals in the
    /// old order, then additions and updates in the new order.
    pub fn replace(&mut self, snapshot: Vec<DisplayRecord>) -> Vec<Change> {
        let mut seen = std::collections::BTreeSet::new();
        let fresh: Vec<DisplayRecord> = snapshot
            .into_iter()
            .filter(|d| crate::valid_uuid(&d.uuid) && seen.insert(d.uuid.clone()))
            .collect();
        let old: BTreeMap<&str, &DisplayRecord> =
            self.displays.iter().map(|d| (d.uuid.as_str(), d)).collect();
        let mut changes: Vec<Change> = self
            .displays
            .iter()
            .filter(|d| !seen.contains(&d.uuid))
            .map(|d| Change::Removed(d.uuid.clone()))
            .collect();
        for display in &fresh {
            match old.get(display.uuid.as_str()) {
                None => changes.push(Change::Added(display.uuid.clone())),
                Some(before) if *before != display => {
                    changes.push(Change::Updated(display.uuid.clone()));
                }
                Some(_) => {}
            }
        }
        self.displays = fresh;
        changes
    }

    /// The list as [`crate::quiet::Signal::Screens`] wants it.
    pub fn screens(&self) -> Vec<Screen> {
        self.displays
            .iter()
            .map(|d| Screen {
                id: d.id,
                uuid: d.uuid.clone(),
                awake: !d.asleep,
            })
            .collect()
    }

    /// The UUIDs of the active displays.
    pub fn active(&self) -> std::collections::BTreeSet<String> {
        self.displays
            .iter()
            .filter(|d| d.active)
            .map(|d| d.uuid.clone())
            .collect()
    }
}

/// Coalesces reconfiguration callbacks into one re-read.
#[derive(Clone, Debug, Default)]
pub struct Coalescer {
    due: Option<Mono>,
    reading: bool,
    /// Re-reads started, so a test can see one happen.
    generation: u64,
}

impl Coalescer {
    /// A callback with [`interesting`] flags arrived: the re-read moves to
    /// [`REFRESH_DELAY`] after it.
    pub fn changed(&mut self, now: Mono) {
        self.due = Some(now.after(REFRESH_DELAY));
    }

    /// When the next re-read is due, for one wake-up timer.
    pub fn due(&self) -> Option<Mono> {
        self.due
    }

    /// Whether to start a re-read now. One re-read runs at a time; a
    /// callback during it schedules another after it.
    pub fn poll(&mut self, now: Mono) -> bool {
        if self.reading || self.due.is_none_or(|due| now < due) {
            return false;
        }
        self.due = None;
        self.reading = true;
        self.generation += 1;
        true
    }

    /// The re-read finished; apply it with [`Inventory::replace`].
    pub fn finished(&mut self) {
        self.reading = false;
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PANEL: &str = "0B000000-0000-4000-8000-0000000000B1";
    const MONITOR: &str = "0E000000-0000-4000-8000-0000000000E1";
    const SECOND: &str = "0E000000-0000-4000-8000-0000000000E2";

    fn at(ms: u64) -> Mono {
        Mono(ms)
    }

    fn built_in() -> DisplayRecord {
        DisplayRecord {
            uuid: PANEL.into(),
            id: 1,
            name: Some("Built-in Retina Display".into()),
            built_in: true,
            main: true,
            active: true,
            asleep: false,
            points: Size {
                width: 1512,
                height: 982,
            },
            pixels: Size {
                width: 3024,
                height: 1964,
            },
            refresh_hz: 120.0,
            physical_mm: Size {
                width: 302,
                height: 196,
            },
        }
    }

    fn external(uuid: &str, id: u32) -> DisplayRecord {
        DisplayRecord {
            uuid: uuid.into(),
            id,
            name: Some("Studio Display".into()),
            built_in: false,
            main: false,
            active: true,
            asleep: false,
            points: Size {
                width: 2560,
                height: 1440,
            },
            pixels: Size {
                width: 5120,
                height: 2880,
            },
            refresh_hz: 60.0,
            physical_mm: Size {
                width: 597,
                height: 336,
            },
        }
    }

    /// English words, as app-core's `en` catalog would give them.
    struct English;

    impl Words for English {
        fn part(&self, part: DetailPart) -> String {
            match part {
                DetailPart::Kind { built_in: true } => "Built-in".into(),
                DetailPart::Kind { built_in: false } => "External".into(),
                DetailPart::Diagonal { inches } => format!("{inches}-inch"),
                DetailPart::Main => "Main".into(),
                DetailPart::Resolution(Size { width, height }) => format!("{width} × {height}"),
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

    /// Flowbar DC 6: callbacks in quick succession, as one cable event
    /// produces, end in one re-read of the whole list.
    #[test]
    fn refresh_coalesces_and_rereads() {
        let mut coalescer = Coalescer::default();
        let mut inventory = Inventory::default();
        inventory.replace(vec![built_in()]);
        assert!(!interesting(flags::BEGIN_CONFIGURATION));
        assert!(!interesting(flags::MOVED | flags::BEGIN_CONFIGURATION));
        assert!(interesting(flags::ADD | flags::BEGIN_CONFIGURATION));
        assert!(interesting(flags::DESKTOP_SHAPE_CHANGED));

        for ms in [0, 100, 200] {
            coalescer.changed(at(ms));
        }
        assert_eq!(coalescer.due(), Some(at(550)));
        assert!(!coalescer.poll(at(549)));
        assert!(coalescer.poll(at(550)));
        assert!(!coalescer.poll(at(551)), "one re-read at a time");
        assert_eq!(coalescer.generation(), 1, "coalesced to one re-read");

        // A callback during the re-read schedules another after it.
        coalescer.changed(at(560));
        let changes = inventory.replace(vec![built_in(), external(MONITOR, 5)]);
        coalescer.finished();
        assert_eq!(changes, [Change::Added(MONITOR.into())]);
        assert!(!coalescer.poll(at(900)));
        assert!(coalescer.poll(at(910)));
        coalescer.finished();
        assert_eq!(coalescer.generation(), 2);
        assert_eq!(coalescer.due(), None);

        // The re-read sees what the flags never said: the same display
        // under a new ID, a second one, and one gone.
        let changes = inventory.replace(vec![
            external(MONITOR, 9),
            external(SECOND, 6),
            external(SECOND, 7),
            external("bad", 8),
        ]);
        assert_eq!(
            changes,
            [
                Change::Removed(PANEL.into()),
                Change::Updated(MONITOR.into()),
                Change::Added(SECOND.into())
            ]
        );
        assert_eq!(inventory.displays().len(), 2);
        assert_eq!(inventory.get(MONITOR).unwrap().id, 9);
        assert_eq!(inventory.screens()[1].id, 6);
        assert!(inventory.replace(inventory.displays().to_vec()).is_empty());
    }

    /// Flowbar DC 7, the pure half: both kinds get a name and a detail line.
    #[test]
    fn describes_builtin_and_external_alike() {
        let words = English;
        let panel = built_in();
        let monitor = external(MONITOR, 5);
        assert_eq!(display_name(&panel, &words), "Built-in Retina Display");
        assert_eq!(
            detail_line(&panel, &words),
            "Built-in · 14-inch · Main · 1512 × 982 · 120 Hz"
        );
        assert_eq!(display_name(&monitor, &words), "Studio Display");
        assert_eq!(
            detail_line(&monitor, &words),
            "External · 27-inch · 2560 × 1440 · 60 Hz"
        );
        for display in [&panel, &monitor] {
            assert!(!display_name(display, &words).is_empty());
            assert!(display.points.width > 0 && display.points.height > 0);
            assert!(matches!(
                display.detail_parts()[0],
                DetailPart::Kind { built_in } if built_in == display.built_in
            ));
        }

        // What the system does not report is left out, never shown as zero,
        // and a display without a name still has one.
        let bare = DisplayRecord {
            name: Some("  ".into()),
            refresh_hz: 0.0,
            physical_mm: Size::default(),
            ..external(SECOND, 7)
        };
        assert_eq!(display_name(&bare, &words), "Display 7");
        assert_eq!(detail_line(&bare, &words), "External · 2560 × 1440");
        let unnamed_panel = DisplayRecord {
            name: None,
            ..built_in()
        };
        assert_eq!(display_name(&unnamed_panel, &words), "Built-in Display");
        assert_eq!(
            detail_line(&unnamed_panel, &words),
            detail_line(&panel, &words)
        );
    }
}
