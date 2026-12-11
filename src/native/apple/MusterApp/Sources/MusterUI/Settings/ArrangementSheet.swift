#if os(macOS)
import AppKit
import MusterCore
import SwiftUI

/// The arrangement sheet over Settings › Shared Macs (ADR 0438 §5, ADR
/// 0436 §10). It draws `DeskView.draft` as app-core keeps it: the tiles at
/// their desk rects, Rust's snap guides and issues, the selected tile's
/// detail and position, the conflict and the toolbar. Every edit is a
/// typed `DeskIntent` and every button the draft's `PanelAction`; whether
/// Apply may be pressed is the view's `enabled`, never the sheet's.
struct ArrangementSheet: View {
    let draft: Muster_App_DeskDraftView
    let send: (Intent.OneOf_It) -> Void

    /// The sheet's own confirmations: an alert of the window beneath cannot
    /// show over a sheet. The draft's buttons carry none today.
    @State private var confirmation: SettingsConfirmation?
    /// The inspector field being edited; Return commits it rather than
    /// pressing Apply, and Escape ends the edit rather than pressing Cancel.
    @FocusState private var field: ArrangementField?

    static let minimumSize = CGSize(width: 640, height: 440)
    static let inspectorWidth: CGFloat = 200

    private var settings: SettingsActions {
        SettingsActions(send: send, present: { confirmation = $0 })
    }

    private var actions: ArrangementActions { ArrangementActions(settings: settings) }

    private var selectedTile: Muster_App_DeskTileView? {
        draft.selected.isEmpty ? nil : draft.tiles.first(where: { $0.key == draft.selected })
    }

    var body: some View {
        let buttons = ArrangementPresentation.buttons(draft, editingField: field != nil)
        VStack(spacing: 0) {
            ForEach(ArrangementPresentation.parts(draft), id: \.self) { part in
                switch part {
                case .header: header(buttons)
                case .conflict: conflict(buttons)
                case .canvas:
                    Divider()
                    HStack(spacing: 0) {
                        ArrangementCanvasView(draft: draft, actions: actions)
                            .frame(maxWidth: .infinity, maxHeight: .infinity)
                        Divider()
                        inspector
                            .frame(width: Self.inspectorWidth)
                            .frame(maxHeight: .infinity, alignment: .top)
                    }
                case .issues:
                    Divider()
                    issues
                case .footer:
                    Divider()
                    footer(buttons)
                }
            }
        }
        .frame(minWidth: Self.minimumSize.width, idealWidth: 760,
               minHeight: Self.minimumSize.height, idealHeight: 540)
        // Only Cancel, Escape and Rust close the sheet (ADR 0436 §10).
        .interactiveDismissDisabled()
        .settingsConfirmation($confirmation, actions: settings)
        .accessibilityIdentifier("arrangement-sheet")
    }

    // MARK: Toolbar

    private func header(_ buttons: [ArrangementButton]) -> some View {
        HStack(spacing: 8) {
            Text("Arrangement").font(.headline)
                .accessibilityAddTraits(.isHeader)
            Spacer()
            bar(.header, of: buttons)
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 10)
    }

    /// "Mac-C changed the arrangement", with Load Theirs and Apply Mine.
    private func conflict(_ buttons: [ArrangementButton]) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Image(systemName: "exclamationmark.triangle.fill")
                .foregroundStyle(SettingsTone.color(.attention))
                .accessibilityHidden(true)
            Text(draft.conflict)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityIdentifier("arrangement-conflict")
            Spacer()
            bar(.conflict, of: buttons)
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 8)
        .background(SettingsTone.color(.attention).opacity(0.12))
    }

    private func footer(_ buttons: [ArrangementButton]) -> some View {
        HStack(spacing: 8) {
            let reason = ArrangementPresentation.applyReason(draft)
            if !reason.isEmpty {
                Text(reason)
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .accessibilityIdentifier("arrangement-apply-reason")
            }
            Spacer()
            bar(.footer, of: buttons)
        }
        .padding(.horizontal, 16)
        .padding(.vertical, 10)
    }

    /// One bar's buttons: Rust's label, role and `enabled`, sent as
    /// `menu_action` on the draft's key, with Return on Apply and Escape on
    /// Cancel while no field is edited.
    private func bar(_ bar: ArrangementButton.Bar, of buttons: [ArrangementButton]) -> some View {
        ForEach(buttons.filter { $0.bar == bar }, id: \.id) { button in
            SettingsActionButton(action: button.action, row: draft.key, actions: settings)
                .keyboardShortcut(button.shortcut.keyboardShortcut)
                .accessibilityIdentifier(button.id)
        }
    }

    // MARK: Inspector

    /// The selected display: Rust's detail line, its X and Y in desk
    /// points (sent as `move_tile`, no snapping) and its adjacency sentence.
    private var inspector: some View {
        VStack(alignment: .leading, spacing: 10) {
            if selectedTile != nil && !draft.selectedDetail.isEmpty {
                Text(draft.selectedDetail)
                    .font(.callout)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("arrangement-selected-detail")
            }
            Grid(alignment: .leading, horizontalSpacing: 8, verticalSpacing: 6) {
                GridRow {
                    Text("X").accessibilityHidden(true)
                    coordinate(.x)
                }
                GridRow {
                    Text("Y").accessibilityHidden(true)
                    coordinate(.y)
                }
            }
            if let tile = selectedTile, !tile.a11YPosition.isEmpty {
                Text(tile.a11YPosition)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(12)
    }

    @ViewBuilder
    private func coordinate(_ which: ArrangementField) -> some View {
        if draft.selected.isEmpty {
            field(which, text: .constant("")).disabled(true)
        } else {
            let value = Binding<Double>(
                get: { which == .x ? draft.selectedX : draft.selectedY },
                set: { which == .x ? actions.setX($0, in: draft) : actions.setY($0, in: draft) }
            )
            Group {
                switch which {
                case .x: TextField("X", value: value, format: ArrangementField.format)
                case .y: TextField("Y", value: value, format: ArrangementField.format)
                }
            }
            .labelsHidden()
            .textFieldStyle(.roundedBorder)
            .monospacedDigit()
            .focused($field, equals: which)
            // Escape leaves the field; with Cancel's key held back while it
            // is edited, a second Escape cancels.
            .onExitCommand { field = nil }
            .accessibilityIdentifier("arrangement-\(which)")
        }
    }

    private func field(_ which: ArrangementField, text: Binding<String>) -> some View {
        Group {
            switch which {
            case .x: TextField("X", text: text)
            case .y: TextField("Y", text: text)
            }
        }
        .labelsHidden()
        .textFieldStyle(.roundedBorder)
        .accessibilityIdentifier("arrangement-\(which)")
    }

    // MARK: Issues

    /// Rust's issues, live while dragging: FAILED ones block Apply.
    private var issues: some View {
        VStack(alignment: .leading, spacing: 4) {
            ForEach(Array(draft.issues.enumerated()), id: \.offset) { _, issue in
                HStack(alignment: .firstTextBaseline, spacing: 6) {
                    Image(systemName: ArrangementPresentation.symbol(issue.tone))
                        .foregroundStyle(SettingsTone.color(issue.tone))
                        .accessibilityHidden(true)
                    Text(issue.text)
                        .fixedSize(horizontal: false, vertical: true)
                }
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(Text(ArrangementPresentation.spokenIssue(issue)))
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 16)
        .padding(.vertical, 8)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("arrangement-issues")
    }
}

/// An inspector field.
enum ArrangementField: Hashable, CustomStringConvertible {
    case x, y

    /// Desk points, as many decimals as the value has (up to two), and no
    /// grouping, so "3008" reads back as typed.
    static let format = FloatingPointFormatStyle<Double>.number
        .grouping(.never)
        .precision(.fractionLength(0...2))

    var description: String {
        switch self {
        case .x: "x"
        case .y: "y"
        }
    }
}

extension ArrangementActions {
    /// The inspector's X; an unchanged value sends nothing.
    func setX(_ x: Double, in draft: Muster_App_DeskDraftView) {
        guard x != draft.selectedX else { return }
        move(draft.selected, x: x, y: draft.selectedY)
    }

    /// The inspector's Y; an unchanged value sends nothing.
    func setY(_ y: Double, in draft: Muster_App_DeskDraftView) {
        guard y != draft.selectedY else { return }
        move(draft.selected, x: draft.selectedX, y: y)
    }
}

extension ArrangementPresentation {
    /// An issue's symbol by its tone.
    static func symbol(_ tone: Muster_App_Tone) -> String {
        switch tone {
        case .failed: "xmark.octagon.fill"
        case .attention: "exclamationmark.triangle.fill"
        case .plain, .progress, .success, .UNRECOGNIZED: "info.circle"
        }
    }

    /// What VoiceOver says for a tile: Rust's adjacency sentence ("Studio
    /// Display is right of Mac-A"), or the display's name without one.
    static func spokenLabel(_ tile: Muster_App_DeskTileView) -> String {
        tile.a11YPosition.isEmpty ? tile.title : tile.a11YPosition
    }

    /// VoiceOver's value for a tile: its Mac's name on the label tile, and
    /// whether the pointer is there, joined as the language punctuates.
    static func spokenValue(_ tile: Muster_App_DeskTileView) -> String {
        let mac = tile.labelTile ? tile.macLabel : ""
        switch (mac.isEmpty, tile.pointerHere) {
        case (false, true): return String(localized: "\(mac), pointer is here")
        case (false, false): return mac
        case (true, true): return String(localized: "Pointer is here")
        case (true, false): return ""
        }
    }

    /// What VoiceOver says for an issue: its tone first, since the symbol
    /// and colour that show it are not spoken, so an error that blocks
    /// Apply never sounds like a note.
    static func spokenIssue(_ issue: Muster_App_DraftIssue) -> String {
        switch issue.tone {
        case .failed: String(localized: "Error: \(issue.text)")
        case .attention: String(localized: "Warning: \(issue.text)")
        case .plain, .progress, .success, .UNRECOGNIZED: issue.text
        }
    }
}

extension ArrangementButton.Shortcut {
    var keyboardShortcut: KeyboardShortcut? {
        switch self {
        case .none: nil
        case .defaultAction: .defaultAction
        case .cancelAction: .cancelAction
        }
    }
}

/// Tab and Shift-Tab on the canvas.
enum ArrangementTab {
    /// AppKit reports Shift-Tab as Tab with Shift, or as the back-tab
    /// character.
    static let backTab = KeyEquivalent("\u{19}")
    static let keys: Set<KeyEquivalent> = [.tab, backTab]

    static func backward(_ key: KeyEquivalent, shift: Bool) -> Bool {
        shift || key == backTab
    }
}

extension ArrangementNudge {
    init?(_ key: KeyEquivalent) {
        switch key {
        case .leftArrow: self = .left
        case .rightArrow: self = .right
        case .upArrow: self = .up
        case .downArrow: self = .down
        default: return nil
        }
    }
}

// MARK: - Canvas

/// The canvas: every draft tile at its rect, fitted with 24 pt of padding.
/// A click selects, a drag moves (raw while it moves, Rust's snap on
/// release), Tab and Shift-Tab walk the tiles in Rust's order and the arrow
/// keys nudge the selected one. A Mac's label tile offers its places in a
/// context menu and as VoiceOver actions.
struct ArrangementCanvasView: View {
    let draft: Muster_App_DeskDraftView
    let actions: ArrangementActions

    /// The space drags are measured in. It is the canvas's, which stays put
    /// while the dragged tile moves; the tile's own space moves under the
    /// pointer and would halve every translation.
    static let space = "arrangement-canvas"

    @State private var drag: ArrangementDrag?
    /// Whether a drag gesture is under way; it falls back by itself when
    /// the system cancels the gesture without ending it.
    @GestureState private var dragging = false
    /// Whether the canvas has keyboard focus. The canvas is one stop in the
    /// window's key view loop: Tab and Shift-Tab inside it select the tiles
    /// in Rust's order (the selection is the canvas's cursor) and leave it
    /// past either end. Focus alone never selects, so the focus a window
    /// gives on opening sends nothing.
    @FocusState private var focused: Bool

    var body: some View {
        GeometryReader { geometry in
            let canvas = drag?.canvas ?? ArrangementCanvas(extent: draft.extent, size: geometry.size)
            ZStack(alignment: .topLeading) {
                Rectangle()
                    .fill(Color.secondary.opacity(0.08))
                    .contentShape(Rectangle())
                    .onTapGesture { choose("") }
                    .accessibilityHidden(true)
                ForEach(draft.tiles, id: \.key) { tile in
                    tileView(tile, canvas: canvas)
                }
                guides(canvas)
            }
            .coordinateSpace(.named(Self.space))
        }
        .clipped()
        .focusable()
        .focused($focused)
        .onKeyPress(keys: ArrangementTab.keys, phases: [.down, .repeat]) { press in
            let backward = ArrangementTab.backward(press.key, shift: press.modifiers.contains(.shift))
            guard let key = ArrangementPresentation.tabStop(from: draft.selected, in: draft, backward: backward)
            else { return .ignored }
            actions.select(key)
            return .handled
        }
        .onKeyPress(keys: [.leftArrow, .rightArrow, .upArrow, .downArrow], phases: [.down, .repeat]) { press in
            guard let direction = ArrangementNudge(press.key), !draft.selected.isEmpty else { return .ignored }
            actions.nudge(draft, direction, shift: press.modifiers.contains(.shift))
            return .handled
        }
        .onChange(of: dragging) { _, now in
            // A drag the system cancelled ends where it was, so Rust keeps
            // that position and drops its guides.
            if !now, let left = drag {
                actions.drag(left, end: true)
                drag = nil
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Arrangement")
        .accessibilityIdentifier("arrangement-canvas")
    }

    private func tileView(_ tile: Muster_App_DeskTileView, canvas: ArrangementCanvas) -> some View {
        let rect = drag.flatMap { $0.key == tile.key ? $0.rect : nil } ?? canvas.rect(tile.rect)
        let selected = tile.key == draft.selected
        let places = ArrangementPresentation.places(tile)
        return ArrangementTile(tile: tile, selected: selected,
                               issue: ArrangementPresentation.issueTone(tile.key, in: draft))
            .frame(width: max(rect.width, 1), height: max(rect.height, 1))
            .contentShape(Rectangle())
            .onTapGesture { choose(tile.key) }
            .gesture(
                DragGesture(minimumDistance: 2, coordinateSpace: .named(Self.space))
                    .updating($dragging) { _, state, _ in state = true }
                    .onChanged { value in
                        var moving = drag.flatMap { $0.key == tile.key ? $0 : nil }
                            ?? ArrangementDrag(tile: tile, canvas: canvas)
                        let first = drag?.key != tile.key
                        if moving.move(by: value.translation) || first {
                            actions.drag(moving, end: false)
                        }
                        drag = moving
                    }
                    .onEnded { value in
                        // Nothing to end if the drag already ended.
                        guard var moving = drag, moving.key == tile.key else { return }
                        moving.move(by: value.translation)
                        actions.drag(moving, end: true)
                        drag = nil
                        focused = true
                    }
            )
            .contextMenu {
                if let reason = places.first(where: { !$0.enabled && !$0.disabledReason.isEmpty })?.disabledReason {
                    Text(reason)
                    Divider()
                }
                ForEach(Array(places.enumerated()), id: \.offset) { _, option in
                    Button(option.label) { actions.place(tile, option) }
                        .disabled(!option.enabled)
                }
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(Text(ArrangementPresentation.spokenLabel(tile)))
            .accessibilityValue(Text(ArrangementPresentation.spokenValue(tile)))
            .accessibilityAddTraits(selected ? [.isButton, .isSelected] : .isButton)
            .accessibilityAction { choose(tile.key) }
            .accessibilityActions {
                ForEach(Array(places.enumerated()), id: \.offset) { _, option in
                    if option.enabled {
                        Button(option.label) { actions.place(tile, option) }
                    }
                }
            }
            .accessibilityIdentifier("arrangement-\(tile.key)")
            .position(x: rect.midX, y: rect.midY)
    }

    /// A click on a tile or the background (""), or VoiceOver's press:
    /// select it and give the canvas focus, so the keys act on it.
    private func choose(_ key: String) {
        actions.select(key)
        focused = true
    }

    /// Rust's snap guides of the drag in progress.
    private func guides(_ canvas: ArrangementCanvas) -> some View {
        Path { path in
            for guide in draft.guides {
                let line = canvas.line(guide)
                path.move(to: line.from)
                path.addLine(to: line.to)
            }
        }
        .stroke(Color.accentColor, style: StrokeStyle(lineWidth: 1, dash: [4, 3]))
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }
}

/// One display on the canvas: its Mac's identity colour (1.5 pt stroke and
/// a 14 % or 16 % fill), dashed while PAUSED, hatched while OFFLINE,
/// outlined in an issue's tone, ringed when selected; its name, its Mac's
/// name on the label tile ("This Mac" as an accent chip) and the pointer.
struct ArrangementTile: View {
    let tile: Muster_App_DeskTileView
    let selected: Bool
    let issue: Muster_App_Tone?

    @Environment(\.colorScheme) private var scheme

    var body: some View {
        let color = ArrangementPalette.identity(tile.colorSlot)
        let shape = RoundedRectangle(cornerRadius: 4, style: .continuous)
        ZStack {
            shape.fill(color.opacity(scheme == .dark ? 0.16 : 0.14))
            if tile.state == .offline {
                ArrangementHatch().stroke(color.opacity(0.45), lineWidth: 1).clipShape(shape)
            }
            shape.strokeBorder(issue.map(SettingsTone.color) ?? color,
                               style: StrokeStyle(lineWidth: issue == nil ? 1.5 : 2.5,
                                                  dash: tile.state == .paused ? [5, 3] : []))
            labels
        }
        .overlay {
            if selected {
                RoundedRectangle(cornerRadius: 6, style: .continuous)
                    .stroke(Color.accentColor, lineWidth: 2)
                    .padding(-3)
            }
        }
    }

    private var labels: some View {
        VStack(spacing: 2) {
            Text(tile.title).font(.caption).lineLimit(1)
            if tile.labelTile && !tile.macLabel.isEmpty {
                if tile.thisMac {
                    Text(tile.macLabel)
                        .font(.caption2.weight(.semibold))
                        .foregroundStyle(.white)
                        .padding(.horizontal, 5)
                        .padding(.vertical, 1)
                        .background(Capsule().fill(Color.accentColor))
                        .lineLimit(1)
                } else {
                    Text(tile.macLabel).font(.caption2).foregroundStyle(.secondary).lineLimit(1)
                }
            }
            if tile.pointerHere {
                Image(systemName: "cursorarrow").font(.caption)
            }
        }
        .minimumScaleFactor(0.5)
        .padding(4)
    }
}

/// Diagonal lines over an offline tile.
struct ArrangementHatch: Shape {
    var spacing: CGFloat = 6

    func path(in rect: CGRect) -> Path {
        var path = Path()
        var x = rect.minX - rect.height
        while x < rect.maxX {
            path.move(to: CGPoint(x: x, y: rect.maxY))
            path.addLine(to: CGPoint(x: x + rect.height, y: rect.minY))
            x += spacing
        }
        return path
    }
}

/// The six identity colours a Mac's `color_slot` picks (menu-bar-ui §7.1),
/// in light and dark. They mark whose display a tile is and never a
/// status. ADR 0437's design tokens replace this table when they land.
enum ArrangementPalette {
    static let light: [UInt32] = [0x3F4BA8, 0x0B6B6B, 0x7A3B82, 0x5A6620, 0x5B6573, 0xA03A6A]
    static let dark: [UInt32] = [0x9BA6FF, 0x5CCFCF, 0xD59BE0, 0xB9C76A, 0xAEB8C6, 0xF28FBF]

    /// A slot's colour as 0xRRGGBB; slots past the sixth wrap.
    static func rgb(_ slot: UInt32, dark: Bool) -> UInt32 {
        let table = dark ? Self.dark : light
        return table[Int(slot % UInt32(table.count))]
    }

    static func identity(_ slot: UInt32) -> Color {
        Color(nsColor: NSColor(name: nil) { appearance in
            let dark = appearance.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua
            let rgb = rgb(slot, dark: dark)
            return NSColor(srgbRed: CGFloat((rgb >> 16) & 0xFF) / 255,
                           green: CGFloat((rgb >> 8) & 0xFF) / 255,
                           blue: CGFloat(rgb & 0xFF) / 255,
                           alpha: 1)
        })
    }
}

extension View {
    /// Shows the arrangement sheet over Settings › Shared Macs while the
    /// draft is open (ADR 0438 §5). Only Rust closes it, by dropping the
    /// draft after Cancel, Escape or an accepted Apply. A window that
    /// closes takes the sheet with it and sends nothing, so the draft is
    /// kept and the sheet is back when the window is (ADR 0436 §10).
    func arrangementSheet(_ desk: Muster_App_DeskView, on page: SettingsCategory,
                          send: @escaping (Intent.OneOf_It) -> Void) -> some View {
        sheet(isPresented: ArrangementPresentation.presented(desk, on: page)) {
            ArrangementSheet(draft: desk.draft, send: send)
        }
    }
}
#endif
