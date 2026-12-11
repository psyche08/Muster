#if os(macOS)
import Foundation
import MusterCore

/// What one display's brightness slider sends (ADR 0438 §4; menu-bar-ui
/// §4.7). Rust decides how a row applies, never Swift from the method:
///
/// - while the thumb is dragged, a CONTINUOUS row previews
///   (`commit: false`) no faster than its `preview_interval_ms`, and an
///   ON_RELEASE row sends nothing;
/// - every row commits once when the thumb is released;
/// - a change that comes without a drag (a key press) commits at once, and
///   each accessibility step moves 5 % and commits.
///
/// The thumb shows the value the person chose until Rust's next row, so it
/// does not jump back between a release and Rust's echo of the target.
struct DisplayLevelSlider: Equatable {
    /// An accessibility step, in percent.
    static let step = 5

    /// The percent the thumb shows instead of Rust's, from the first move
    /// until Rust's next row; nil follows Rust.
    private(set) var held: UInt32?
    /// Whether the person holds the thumb.
    private(set) var dragging = false
    /// Whether the thumb moved during this drag.
    private var moved = false
    /// When this drag last previewed.
    private var lastPreview: Date?

    /// The level Rust shows: the one waiting or in flight, else the last
    /// verified one.
    static func percent(_ row: Muster_App_MonitorRow) -> UInt32 {
        row.hasTarget_p ? row.targetPercent : row.appliedPercent
    }

    /// Whether the slider takes input: the row has a level and nothing
    /// blocks it (locked, covered, asleep, no control).
    static func adjustable(_ row: Muster_App_MonitorRow) -> Bool {
        row.hasLevel_p && row.block == .none
    }

    /// The percent the thumb shows.
    func shown(_ row: Muster_App_MonitorRow) -> UInt32 {
        held ?? Self.percent(row)
    }

    /// The person took hold of the thumb.
    mutating func begin() {
        dragging = true
        moved = false
        lastPreview = nil
    }

    /// The thumb moved to `value` (0-100). Returns what to send: a preview
    /// while a CONTINUOUS row is dragged and the interval has passed, a
    /// commit when no drag is under way, else nothing.
    mutating func move(to value: Double, row: Muster_App_MonitorRow, now: Date = Date()) -> Muster_App_SetLevel? {
        guard Self.adjustable(row) else { return nil }
        let percent = Self.clamp(value)
        guard percent != shown(row) else { return nil }
        held = percent
        guard dragging else { return Self.level(row, percent, commit: true) }
        moved = true
        guard row.apply == .continuous else { return nil }
        let interval = TimeInterval(row.previewIntervalMs) / 1000
        if let last = lastPreview, now.timeIntervalSince(last) < interval { return nil }
        lastPreview = now
        return Self.level(row, percent, commit: false)
    }

    /// The person let go of the thumb. Returns the commit, if the thumb
    /// moved and the row still takes input.
    mutating func end(row: Muster_App_MonitorRow) -> Muster_App_SetLevel? {
        guard dragging else { return nil }
        dragging = false
        lastPreview = nil
        guard moved, Self.adjustable(row), let percent = held else { return nil }
        return Self.level(row, percent, commit: true)
    }

    /// An accessibility increment or decrement: 5 %, committed at once.
    mutating func step(up: Bool, row: Muster_App_MonitorRow) -> Muster_App_SetLevel? {
        guard Self.adjustable(row), !dragging else { return nil }
        let current = Int(shown(row))
        let next = max(0, min(100, current + (up ? Self.step : -Self.step)))
        guard next != current else { return nil }
        let percent = UInt32(next)
        held = percent
        return Self.level(row, percent, commit: true)
    }

    /// Rust sent a new row: the thumb follows it again unless the person
    /// still holds it.
    mutating func settle() {
        if !dragging { held = nil }
    }

    private static func clamp(_ value: Double) -> UInt32 {
        guard value.isFinite else { return 0 }
        return UInt32(min(100, max(0, value.rounded())))
    }

    private static func level(_ row: Muster_App_MonitorRow, _ percent: UInt32, commit: Bool) -> Muster_App_SetLevel {
        Muster_App_SetLevel.with {
            $0.key = row.key
            $0.percent = percent
            $0.commit = commit
        }
    }
}
#endif
