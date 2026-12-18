#if os(macOS)
import MusterCore
import SwiftUI

/// What the arrangement sheet sends (archived ADR 0438 §5). Edits to the draft are
/// typed `DeskIntent`s that app-core keeps in its draft; the toolbar's
/// buttons are the draft's `PanelAction`s, sent as `menu_action` on
/// `draft.key`. Whether a button or a place may be used is Rust's
/// `enabled`; the sheet never decides it.
struct ArrangementActions {
    let settings: SettingsActions

    /// A click on a tile, or Tab and Shift-Tab on the canvas; "" clears.
    func select(_ key: String) {
        desk(.selectTile(key))
    }

    /// A drag's position, and `end` on release (archived ADR 0436 §10: `end` commits
    /// the snapped position).
    func drag(_ drag: ArrangementDrag, end: Bool) {
        desk(.dragTile(drag.intent(end: end)))
    }

    /// The inspector's X and Y, exactly as typed: no snapping.
    func move(_ key: String, x: Double, y: Double) {
        guard !key.isEmpty, x.isFinite, y.isFinite else { return }
        desk(.moveTile(Muster_App_MoveTile.with {
            $0.key = key
            $0.x = x
            $0.y = y
        }))
    }

    /// An arrow key: moves the selected tile 1 desk point, or 10 with
    /// Shift. Nothing is selected, nothing moves.
    func nudge(_ draft: Muster_App_DeskDraftView, _ direction: ArrangementNudge, shift: Bool) {
        guard !draft.selected.isEmpty else { return }
        let to = direction.moved(x: draft.selectedX, y: draft.selectedY, shift: shift)
        move(draft.selected, x: to.x, y: to.y)
    }

    /// "Right of Mac-A" on a Mac's label tile: puts that Mac on that side
    /// at once (ADR 0017). A place Rust disabled sends nothing.
    func place(_ tile: Muster_App_DeskTileView, _ option: Muster_App_DeskPlaceOption) {
        guard option.enabled else { return }
        desk(.place(Muster_V1_DeskPlace.with {
            $0.deviceID = tile.deviceID
            $0.side = option.side
            $0.of = option.of
        }))
    }

    private func desk(_ op: Muster_App_DeskIntent.OneOf_Op) {
        settings.send(.desk(Muster_App_DeskIntent.with { $0.op = op }))
    }
}

/// When the arrangement sheet shows (archived ADR 0438 §5): over Settings › Shared
/// Macs while the draft is open. Only Rust closes it, by dropping the
/// draft, so a window that closes and opens again shows it again.
enum ArrangementPresentation {
    static func shows(_ desk: Muster_App_DeskView, on page: SettingsCategory) -> Bool {
        desk.hasDraft && page == .sharedMacs
    }

    /// The sheet's `isPresented`. Cancel, Escape and an accepted Apply
    /// close it from Rust; a window that closes takes the sheet with it and
    /// sends nothing, so the draft is kept and the sheet is back with the
    /// window (archived ADR 0436 §10).
    static func presented(_ desk: Muster_App_DeskView, on page: SettingsCategory) -> Binding<Bool> {
        Binding(get: { shows(desk, on: page) }, set: { _ in })
    }

    /// The tone a tile is outlined in: the most severe issue naming it.
    /// PLAIN issues only inform and outline nothing.
    static func issueTone(_ key: String, in draft: Muster_App_DeskDraftView) -> Muster_App_Tone? {
        let tones = draft.issues.filter { $0.tileKeys.contains(key) }.map(\.tone)
        if tones.contains(.failed) { return .failed }
        if tones.contains(.attention) { return .attention }
        return nil
    }

    /// The places a label tile offers in its menu; other tiles offer none.
    static func places(_ tile: Muster_App_DeskTileView) -> [Muster_App_DeskPlaceOption] {
        tile.labelTile ? tile.places : []
    }

    /// Whether Return presses Apply and Escape presses Cancel: not while an
    /// inspector field is being edited, where Return commits the field and
    /// Escape ends the edit, so a slip in a field never drops the draft.
    static func shortcutsPress(editingField: Bool) -> Bool {
        !editingField
    }

    /// The tile Tab (or Shift-Tab, `backward`) selects from `selected`:
    /// the next (or previous) tile in Rust's order, the first (or last)
    /// with nothing selected, and nil past either end, where focus leaves
    /// the canvas.
    static func tabStop(from selected: String, in draft: Muster_App_DeskDraftView, backward: Bool) -> String? {
        let keys = draft.tiles.map(\.key)
        guard let at = keys.firstIndex(of: selected) else { return backward ? keys.last : keys.first }
        let next = backward ? at - 1 : at + 1
        return keys.indices.contains(next) ? keys[next] : nil
    }

    /// The sheet's parts, top to bottom: the conflict banner while another
    /// Mac's arrangement is newer, the issues while there are any.
    static func parts(_ draft: Muster_App_DeskDraftView) -> [ArrangementPart] {
        var parts: [ArrangementPart] = [.header]
        if !draft.conflict.isEmpty { parts.append(.conflict) }
        parts.append(.canvas)
        if !draft.issues.isEmpty { parts.append(.issues) }
        parts.append(.footer)
        return parts
    }

    /// The sheet's buttons in drawing order: Auto Arrange and Revert in the
    /// header, Load Theirs and Apply Mine in the conflict banner, Cancel
    /// (Escape) and Apply (Return) in the footer, without their keys while
    /// a field is edited. Each is the draft's own `PanelAction`, enabled as
    /// Rust says.
    static func buttons(_ draft: Muster_App_DeskDraftView, editingField: Bool) -> [ArrangementButton] {
        var buttons: [ArrangementButton] = []
        func add(_ present: Bool, _ action: Muster_App_PanelAction, _ id: String, _ bar: ArrangementButton.Bar,
                 _ shortcut: ArrangementButton.Shortcut = .none) {
            if present { buttons.append(ArrangementButton(id: id, action: action, bar: bar, shortcut: shortcut)) }
        }
        add(draft.hasAutoArrange, draft.autoArrange, "arrangement-auto-arrange", .header)
        add(draft.hasRevert, draft.revert, "arrangement-revert", .header)
        if !draft.conflict.isEmpty {
            add(draft.hasLoadTheirs, draft.loadTheirs, "arrangement-load-theirs", .conflict)
            add(draft.hasApplyMine, draft.applyMine, "arrangement-apply-mine", .conflict)
        }
        let keys = shortcutsPress(editingField: editingField)
        add(draft.hasCancel, draft.cancel, "arrangement-cancel", .footer, keys ? .cancelAction : .none)
        add(draft.hasApply, draft.apply, "arrangement-apply", .footer, keys ? .defaultAction : .none)
        return buttons
    }

    /// Why Apply is disabled, shown beside it rather than greyed; "" while
    /// it is enabled or Rust gives no reason.
    static func applyReason(_ draft: Muster_App_DeskDraftView) -> String {
        draft.hasApply && !draft.apply.enabled ? draft.apply.disabledReason : ""
    }
}

/// A part of the arrangement sheet.
enum ArrangementPart: Hashable {
    case header
    case conflict
    /// The canvas and the inspector beside it.
    case canvas
    case issues
    case footer
}

/// One of the arrangement sheet's buttons as drawn.
struct ArrangementButton: Equatable {
    enum Bar: Equatable {
        case header, conflict, footer
    }

    enum Shortcut: Equatable {
        case none
        /// Return.
        case defaultAction
        /// Escape.
        case cancelAction
    }

    /// The accessibility identifier.
    let id: String
    let action: Muster_App_PanelAction
    let bar: Bar
    let shortcut: Shortcut
}
#endif
