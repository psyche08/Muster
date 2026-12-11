// What a brightness slider sends (menu-bar-ui §4.7, ADR 0437 §7): Rust's
// `apply` decides, never the method. CONTINUOUS rows preview while dragging,
// no faster than `preview_interval_ms` and newest first, then commit on
// release; ON_RELEASE rows send only the commit. Arrow keys and VoiceOver
// step 5 % and commit each step, from the last commit until Rust shows it.
// Pure, so the timing is tested without a slider.
#if os(macOS)
import Foundation
import MusterCore

/// Previews no faster than an interval; a value offered too soon is held,
/// and a newer one replaces it.
public struct PreviewThrottle: Equatable, Sendable {
    public var interval: TimeInterval
    /// When the last preview went out.
    public private(set) var lastSent: TimeInterval?
    /// The newest value offered too soon.
    public private(set) var held: UInt32?

    public init(interval: TimeInterval) {
        self.interval = interval
    }

    /// The value to send now, or nil when it must wait (it is then held).
    public mutating func offer(_ value: UInt32, at now: TimeInterval) -> UInt32? {
        if let lastSent, now - lastSent < interval {
            held = value
            return nil
        }
        lastSent = now
        held = nil
        return value
    }

    /// When the held value may go; nil with nothing held.
    public var due: TimeInterval? {
        guard held != nil, let lastSent else { return nil }
        return lastSent + interval
    }

    /// The held value once its time came.
    public mutating func flush(at now: TimeInterval) -> UInt32? {
        guard let value = held, let due, now >= due else { return nil }
        held = nil
        lastSent = now
        return value
    }

    /// A release: the commit supersedes anything held.
    public mutating func reset() {
        lastSent = nil
        held = nil
    }
}

/// One slider's drag and what it sends.
public struct BrightnessControl: Equatable, Sendable {
    /// One arrow key or VoiceOver adjustment.
    public static let step: Int = 5

    /// The percent under the pointer while dragging; nil otherwise.
    public private(set) var dragging: UInt32?
    public private(set) var throttle = PreviewThrottle(interval: 0)
    /// The last level committed here, until Rust's row shows it. app-core
    /// only forwards a SetLevel, and musterd reports the target on a later
    /// push, so steps faster than that round trip start from this value and
    /// the thumb stays where it was released.
    public private(set) var sent: UInt32?
    /// Rust's verified level when `sent` went out.
    private var sentFrom: UInt32?

    public init() {}

    /// Whether the slider moves: a level is known and nothing blocks it.
    public static func adjustable(_ row: Muster_App_MonitorRow) -> Bool {
        row.hasLevel_p && row.block == .none
    }

    /// Where the thumb sits: under the pointer while dragging, else the
    /// level waiting or in flight, else the last verified one. A failed
    /// write returns to the verified level.
    public static func shown(_ row: Muster_App_MonitorRow, dragging: UInt32? = nil) -> UInt32 {
        if let dragging { return dragging }
        if row.hasTarget_p, row.write != .failed { return min(row.targetPercent, 100) }
        return min(row.appliedPercent, 100)
    }

    /// Where this slider's thumb sits: under the pointer while dragging,
    /// else at the last commit Rust has not shown yet, else Rust's level.
    public func shown(_ row: Muster_App_MonitorRow) -> UInt32 {
        Self.shown(row, dragging: dragging ?? sent)
    }

    /// Rust's row changed. The last commit is dropped once Rust shows it as
    /// its target or its level (within 1 %, which rounding can cost), once
    /// the write failed or a block stopped the slider, or once nothing is in
    /// flight and the level moved somewhere else.
    public mutating func observe(_ row: Muster_App_MonitorRow) {
        guard let value = sent else { return }
        func near(_ percent: UInt32) -> Bool { abs(Int(percent) - Int(value)) <= 1 }
        let shownByRust = row.hasTarget_p ? near(row.targetPercent) : (row.hasLevel_p && near(row.appliedPercent))
        let settledElsewhere = !row.hasTarget_p && row.write == .idle && row.hasLevel_p && row.appliedPercent != sentFrom
        if shownByRust || settledElsewhere || row.write == .failed || !Self.adjustable(row) {
            sent = nil
            sentFrom = nil
        }
    }

    /// The pointer moved the thumb: a preview for CONTINUOUS rows when the
    /// interval allows, nothing for ON_RELEASE rows.
    public mutating func drag(_ row: Muster_App_MonitorRow, to percent: UInt32, at now: TimeInterval) -> Muster_App_SetLevel? {
        guard Self.adjustable(row) else { return nil }
        let value = min(percent, 100)
        dragging = value
        guard row.apply == .continuous else { return nil }
        throttle.interval = TimeInterval(row.previewIntervalMs) / 1000
        return throttle.offer(value, at: now).map { Self.level(row, $0, commit: false) }
    }

    /// The held preview, once the interval passed, while still dragging.
    public mutating func flush(_ row: Muster_App_MonitorRow, at now: TimeInterval) -> Muster_App_SetLevel? {
        guard dragging != nil, row.apply == .continuous else { return nil }
        return throttle.flush(at: now).map { Self.level(row, $0, commit: false) }
    }

    /// The pointer let go: one commit of where it stopped, where the thumb
    /// then stays. A release with no drag sends nothing.
    public mutating func release(_ row: Muster_App_MonitorRow) -> Muster_App_SetLevel? {
        defer {
            dragging = nil
            throttle.reset()
        }
        guard let value = dragging, Self.adjustable(row) else { return nil }
        return commit(row, value)
    }

    /// An arrow key or a VoiceOver adjustment: 5 % up (`direction` > 0) or
    /// down from the thumb, committed at once. Nothing at either end or
    /// while blocked.
    public mutating func step(_ row: Muster_App_MonitorRow, direction: Int) -> Muster_App_SetLevel? {
        guard Self.adjustable(row), dragging == nil, direction != 0 else { return nil }
        let from = Int(shown(row))
        let to = max(0, min(100, from + (direction > 0 ? Self.step : -Self.step)))
        guard to != from else { return nil }
        return commit(row, UInt32(to))
    }

    private mutating func commit(_ row: Muster_App_MonitorRow, _ percent: UInt32) -> Muster_App_SetLevel {
        if sent == nil { sentFrom = row.hasLevel_p ? row.appliedPercent : nil }
        sent = percent
        return Self.level(row, percent, commit: true)
    }

    static func level(_ row: Muster_App_MonitorRow, _ percent: UInt32, commit: Bool) -> Muster_App_SetLevel {
        Muster_App_SetLevel.with {
            $0.key = row.key
            $0.percent = percent
            $0.commit = commit
        }
    }
}

/// What a display row shows besides its slider.
public enum MonitorRowText {
    /// "64%" in the person's locale.
    public static func percent(_ value: UInt32, locale: Locale = .current) -> String {
        (Double(value) / 100).formatted(.percent.precision(.fractionLength(0)).locale(locale))
    }

    /// The trailing text: Rust's `state_text` while a block stops the
    /// slider or no level is known, else the percent.
    public static func trailing(_ row: Muster_App_MonitorRow, shown: UInt32, locale: Locale = .current) -> String {
        if !BrightnessControl.adjustable(row) { return row.stateText }
        return percent(shown, locale: locale)
    }

    /// The line under the slider: Rust's `state_text` for a deferred or
    /// failed write; a block says it in the trailing text instead.
    public static func stateLine(_ row: Muster_App_MonitorRow) -> String? {
        guard BrightnessControl.adjustable(row), !row.stateText.isEmpty else { return nil }
        switch row.write {
        case .deferred, .failed: return row.stateText
        case .idle, .pending, .stale, .UNRECOGNIZED: return nil
        }
    }

    /// The glyph beside the percent for a deferred or failed write, drawn
    /// in the row's tone; a pending write shows a small progress view
    /// instead, and a block says it in the trailing text.
    public static func stateGlyph(_ row: Muster_App_MonitorRow) -> String? {
        guard BrightnessControl.adjustable(row) else { return nil }
        switch row.write {
        case .deferred: return "clock"
        case .failed: return "exclamationmark.triangle.fill"
        case .idle, .pending, .stale, .UNRECOGNIZED: return nil
        }
    }

    /// The small pending glyph: a write queued or in flight.
    public static func pending(_ row: Muster_App_MonitorRow) -> Bool {
        row.write == .pending && row.block == .none
    }

    /// VoiceOver's value: the percent, then Rust's state while pending,
    /// deferred, failed or blocked.
    public static func accessibilityValue(_ row: Muster_App_MonitorRow, shown: UInt32, locale: Locale = .current) -> String {
        guard BrightnessControl.adjustable(row) else { return row.stateText }
        let state: String
        switch row.write {
        case .pending, .deferred, .failed: state = row.stateText
        case .idle, .stale, .UNRECOGNIZED: state = ""
        }
        return [percent(shown, locale: locale), state].filter { !$0.isEmpty }.joined(separator: ", ")
    }
}
#endif
