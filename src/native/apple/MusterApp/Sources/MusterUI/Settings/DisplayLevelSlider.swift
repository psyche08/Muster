#if os(macOS)
import Foundation
import MusterCore

/// What one display's brightness slider sends (archived ADR 0438 §4; menu-bar-ui
/// §4.7). Rust decides how a row applies, never Swift from the method:
///
/// - while the thumb is dragged, a CONTINUOUS row previews
///   (`commit: false`) no faster than its `preview_interval_ms`, and an
///   ON_RELEASE row sends nothing;
/// - every row commits once when the thumb is released;
/// - a change that comes without a drag (a key press) commits at once, and
///   each accessibility step moves 5 % and commits.
///
/// The thumb shows the value the person chose until Rust's row shows it
/// too, so it does not jump back between a release and Rust's echo of the
/// target. The hold also ends when Rust's row says the write failed or
/// waits, when the row stops taking input, when Rust refuses a request, and
/// at the latest `holdLimit` after the choice: a row that never echoes the
/// level never leaves the thumb on it.
struct DisplayLevelSlider: Equatable {
    /// An accessibility step, in percent: the panel's.
    static let step = BrightnessControl.step
    /// How long a chosen level outlasts a Rust that does not echo it.
    static let holdLimit: TimeInterval = 2

    /// The percent the thumb shows instead of Rust's, from the first move
    /// until the hold ends; nil follows Rust.
    private(set) var held: UInt32?
    /// When the person last chose a level and let go of it; nil during a
    /// drag and while the thumb follows Rust.
    private(set) var chosenAt: Date?
    /// Whether the person holds the thumb.
    private(set) var dragging = false
    /// Whether the thumb moved during this drag.
    private var moved = false
    /// This drag's previews, no faster than the row's interval: the panel's
    /// throttle, whose held value the page never flushes (a preview offered
    /// too soon is dropped; the release commits).
    private var previews = PreviewThrottle(interval: 0)

    /// The level Rust shows: the one waiting or in flight, else the last
    /// verified one.
    static func percent(_ row: Muster_App_MonitorRow) -> UInt32 {
        row.hasTarget_p ? row.targetPercent : row.appliedPercent
    }

    /// Whether the slider takes input: the row has a level and nothing
    /// blocks it (locked, covered, asleep, no control). The panel's rule.
    static func adjustable(_ row: Muster_App_MonitorRow) -> Bool {
        BrightnessControl.adjustable(row)
    }

    /// The percent the thumb shows.
    func shown(_ row: Muster_App_MonitorRow) -> UInt32 {
        held ?? Self.percent(row)
    }

    /// The person took hold of the thumb.
    mutating func begin() {
        dragging = true
        moved = false
        previews.reset()
        chosenAt = nil
    }

    /// The thumb moved to `value` (0-100). Returns what to send: a preview
    /// while a CONTINUOUS row is dragged and the interval has passed, a
    /// commit when no drag is under way, else nothing.
    mutating func move(to value: Double, row: Muster_App_MonitorRow, now: Date = Date()) -> Muster_App_SetLevel? {
        guard Self.adjustable(row) else { return nil }
        let percent = Self.clamp(value)
        guard percent != shown(row) else { return nil }
        held = percent
        guard dragging else {
            chosenAt = now
            return Self.level(row, percent, commit: true)
        }
        moved = true
        guard row.apply == .continuous else { return nil }
        previews.interval = TimeInterval(row.previewIntervalMs) / 1000
        guard previews.offer(percent, at: now.timeIntervalSinceReferenceDate) != nil else { return nil }
        return Self.level(row, percent, commit: false)
    }

    /// The person let go of the thumb. Returns the commit, if the thumb
    /// moved and the row still takes input; without one the thumb follows
    /// Rust again.
    mutating func end(row: Muster_App_MonitorRow, now: Date = Date()) -> Muster_App_SetLevel? {
        guard dragging else { return nil }
        dragging = false
        previews.reset()
        guard moved, Self.adjustable(row), let percent = held else {
            release()
            return nil
        }
        chosenAt = now
        return Self.level(row, percent, commit: true)
    }

    /// An accessibility increment or decrement: 5 %, committed at once.
    mutating func step(up: Bool, row: Muster_App_MonitorRow, now: Date = Date()) -> Muster_App_SetLevel? {
        guard Self.adjustable(row), !dragging else { return nil }
        let current = Int(shown(row))
        let next = max(0, min(100, current + (up ? Self.step : -Self.step)))
        guard next != current else { return nil }
        let percent = UInt32(next)
        held = percent
        chosenAt = now
        return Self.level(row, percent, commit: true)
    }

    /// Rust sent a new row in place of `old`. The thumb follows Rust again
    /// once the row shows the chosen level, once its write turns FAILED or
    /// DEFERRED, or once it stops taking input; any other change (a late
    /// preview's answer, a stale reading's age) keeps the chosen level. A
    /// thumb the person holds never moves.
    mutating func settle(_ row: Muster_App_MonitorRow, from old: Muster_App_MonitorRow) {
        guard !dragging, let held else { return }
        let echoed = Self.percent(row) == held
        let stopped = row.write != old.write && (row.write == .failed || row.write == .deferred)
        if echoed || stopped || !Self.adjustable(row) { release() }
    }

    /// Rust refused a request: the row did not change, so the thumb
    /// follows it again unless the person holds it.
    mutating func release() {
        guard !dragging else { return }
        held = nil
        chosenAt = nil
    }

    /// The hold ends `holdLimit` after the choice, echoed or not.
    mutating func expire(now: Date) {
        guard let chosenAt, now.timeIntervalSince(chosenAt) >= Self.holdLimit else { return }
        release()
    }

    private static func clamp(_ value: Double) -> UInt32 {
        guard value.isFinite else { return 0 }
        return UInt32(min(100, max(0, value.rounded())))
    }

    /// The `SetLevel` the panel's slider sends for the same choice.
    private static func level(_ row: Muster_App_MonitorRow, _ percent: UInt32, commit: Bool) -> Muster_App_SetLevel {
        BrightnessControl.level(row, percent, commit: commit)
    }
}
#endif
