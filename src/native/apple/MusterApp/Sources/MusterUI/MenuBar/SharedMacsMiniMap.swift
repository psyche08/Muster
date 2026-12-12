// The mini map of the shared Macs' displays: 56 pt in the panel, 160 pt on
// Settings › Shared Macs (ADR 0437 §7, ADR 0438 §5, ADR 0436 §10,
// menu-bar-ui §3.1, §6.6 and §11.1). Tiles come from Rust's
// DeskLayoutView in its order: filled with the Mac's identity colour,
// dashed while PAUSED (that Mac or this one is not sharing, or not shared)
// and hatched while OFFLINE; the pointer glyph sits on the label tile with
// `pointer_here`, and an arrow runs from the source to the target while
// input crosses. Each tile is an accessibility element named by Rust's
// adjacency sentence, with its enabled context menu actions as
// accessibility actions. A click, Return or Space on the focused map, and
// the container's default accessibility action send Arrange…, which opens
// the arrangement in Settings.
#if os(macOS)
import AppKit
import MusterCore
import SwiftUI

struct SharedMacsMiniMap: View {
    /// The panel's map.
    static let height: CGFloat = 56
    /// The map on Settings › Shared Macs.
    static let settingsHeight: CGFloat = 160
    /// Space kept around the tiles inside the map.
    static let padding: CGFloat = MusterSpace.xs
    /// Space between two touching tiles, so each reads as its own display.
    static let gap: CGFloat = 1
    /// The narrowest tile that still carries its Mac's name.
    static let minLabelWidth: CGFloat = 36

    let layout: Muster_App_DeskLayoutView
    /// The panel's focus; nil where no panel hosts the map (tests). The map
    /// is `.sharedMacs(layout.key)` while Arrange… is enabled.
    var focus: FocusState<PanelFocusID?>.Binding?
    /// The panel's press, with the key of the message that carries the
    /// action (`SharedMacsSend.press` in the panel, `SettingsActions.press`
    /// in Settings).
    let press: @MainActor (Muster_App_PanelAction, String) -> Void
    /// How tall the map is drawn.
    var height: CGFloat = SharedMacsMiniMap.height

    // MARK: Pure parts

    /// How one tile is drawn.
    struct Style: Equatable {
        var dashed: Bool
        var hatched: Bool
        var pointer: Bool
        var identity: MusterColorRole
    }

    static func style(_ tile: Muster_App_DeskTileView) -> Style {
        Style(dashed: tile.state == .paused, hatched: tile.state == .offline,
              pointer: tile.pointerHere, identity: MusterTokens.identity(tile.colorSlot))
    }

    /// The desk area to fit: Rust's extent, or the tiles' union without one.
    static func bounds(_ layout: Muster_App_DeskLayoutView) -> CGRect {
        let extent = layout.extent
        if layout.hasExtent, extent.width > 0, extent.height > 0 {
            return CGRect(x: extent.x, y: extent.y, width: extent.width, height: extent.height)
        }
        return layout.tiles.map(rect).reduce(CGRect.null) { $0.union($1) }
    }

    /// Each tile's frame in a map of `size`: desk points scaled to fit
    /// inside the padding, aspect kept, centred. Desk y grows downward, as
    /// SwiftUI's does. Touching tiles are inset by the gap when they are
    /// larger than it. Empty when nothing can be drawn: no desk area, or a
    /// map too small to scale into (NSHostingView's zero-size passes).
    static func frames(_ layout: Muster_App_DeskLayoutView, in size: CGSize) -> [CGRect] {
        let bounds = bounds(layout)
        guard !bounds.isNull, bounds.width > 0, bounds.height > 0 else { return [] }
        let room = CGSize(width: max(size.width - 2 * padding, 0), height: max(size.height - 2 * padding, 0))
        let scale = min(room.width / bounds.width, room.height / bounds.height)
        guard scale > 0, scale.isFinite else { return [] }
        let origin = CGPoint(x: (size.width - bounds.width * scale) / 2,
                             y: (size.height - bounds.height * scale) / 2)
        return layout.tiles.map { tile in
            let r = rect(tile)
            let frame = CGRect(x: origin.x + (r.minX - bounds.minX) * scale,
                               y: origin.y + (r.minY - bounds.minY) * scale,
                               width: r.width * scale, height: r.height * scale)
            return frame.width > gap && frame.height > gap ? frame.insetBy(dx: gap / 2, dy: gap / 2) : frame
        }
    }

    /// The arrow's ends, from the source label tile's centre to the
    /// target's; nil while no input crosses, a tile is missing or an end is
    /// not a finite point.
    static func arrow(_ layout: Muster_App_DeskLayoutView, frames: [CGRect]) -> (from: CGPoint, to: CGPoint)? {
        guard layout.hasArrow,
              let from = layout.tiles.firstIndex(where: { $0.key == layout.arrow.fromTile }),
              let to = layout.tiles.firstIndex(where: { $0.key == layout.arrow.toTile }),
              from != to, frames.indices.contains(from), frames.indices.contains(to) else { return nil }
        let ends = (CGPoint(x: frames[from].midX, y: frames[from].midY), CGPoint(x: frames[to].midX, y: frames[to].midY))
        guard [ends.0.x, ends.0.y, ends.1.x, ends.1.y].allSatisfy(\.isFinite) else { return nil }
        return ends
    }

    /// A tile's fill: its identity colour over `surface` at
    /// `MusterTokens.tileFillOpacity`, resolved in the appearance it is drawn
    /// in, so the fill drawn is the one the contrast tests check.
    static func tileFill(_ slot: UInt32) -> NSColor {
        NSColor(name: NSColor.Name("muster.tileFill.\(slot)")) { appearance in
            let rgb = MusterTokens.tileFill(slot: slot, MusterAppearance(appearance))
            return NSColor(srgbRed: rgb.red, green: rgb.green, blue: rgb.blue, alpha: rgb.alpha)
        }
    }

    /// A tile's context menu: Rust's actions, a disabled one shown
    /// disabled.
    static func menu(_ tile: Muster_App_DeskTileView) -> [Muster_App_PanelAction] {
        tile.actions
    }

    /// A tile's accessibility actions: only the enabled ones.
    static func accessibilityActions(_ tile: Muster_App_DeskTileView) -> [Muster_App_PanelAction] {
        tile.actions.filter(\.enabled)
    }

    /// The map opens the arrangement only while Rust offers Arrange…
    /// enabled.
    static func canArrange(_ layout: Muster_App_DeskLayoutView) -> Bool {
        layout.hasArrange && layout.arrange.enabled
    }

    /// A tile's accessibility label: Rust's adjacency sentence, or the
    /// display's name without one.
    static func tileLabel(_ tile: Muster_App_DeskTileView) -> String {
        tile.a11YPosition.isEmpty ? tile.title : tile.a11YPosition
    }

    /// A tile's accessibility value, as Rust words it: its Mac on the label
    /// tile, why it is dashed or hatched, and where the pointer is. The
    /// arrangement sheet says the same.
    static func tileValue(_ tile: Muster_App_DeskTileView) -> String {
        tile.a11YValue
    }

    /// The map's label, then each tile's sentence, in Rust's order.
    static func accessibilityLabels(_ layout: Muster_App_DeskLayoutView) -> [String] {
        [String(localized: "Arrangement of shared Macs")] + layout.tiles.map(tileLabel)
    }

    private static func rect(_ tile: Muster_App_DeskTileView) -> CGRect {
        CGRect(x: tile.rect.x, y: tile.rect.y, width: tile.rect.width, height: tile.rect.height)
    }

    // MARK: Handlers the view calls

    /// A click on the map, Return or Space on it while focused, or the
    /// container's default accessibility action: Arrange….
    @MainActor
    func activate() {
        guard Self.canArrange(layout) else { return }
        press(layout.arrange, layout.key)
    }

    /// A tile's context menu item or accessibility action, sent with the
    /// tile's own key.
    @MainActor
    func pressTile(_ action: Muster_App_PanelAction, _ tile: Muster_App_DeskTileView) {
        press(action, tile.key)
    }

    // MARK: Drawing

    var body: some View {
        GeometryReader { proxy in
            let frames = Self.frames(layout, in: proxy.size)
            ZStack(alignment: .topLeading) {
                if frames.count == layout.tiles.count {
                    ForEach(Array(layout.tiles.enumerated()), id: \.element.key) { index, tile in
                        tileView(tile, frame: frames[index])
                    }
                }
                if let arrow = Self.arrow(layout, frames: frames) {
                    SharedMacsArrow(from: arrow.from, to: arrow.to)
                        .stroke(MusterTokens.color(.progress),
                                style: StrokeStyle(lineWidth: 1.5, lineCap: .round, lineJoin: .round))
                        .allowsHitTesting(false)
                        .accessibilityHidden(true)
                }
            }
            .frame(width: proxy.size.width, height: proxy.size.height, alignment: .topLeading)
        }
        .frame(height: height)
        .background(RoundedRectangle(cornerRadius: MusterRadius.m).fill(MusterTokens.color(.wash)))
        .contentShape(RoundedRectangle(cornerRadius: MusterRadius.m))
        .onTapGesture { activate() }
        .focusable(Self.canArrange(layout))
        .panelFocus(focus, .sharedMacs(layout.key))
        .onKeyPress(keys: [.return, .space]) { _ in
            activate()
            return .handled
        }
        .help(layout.hasArrange ? (layout.arrange.enabled ? layout.arrange.label : layout.arrange.disabledReason)
            : String())
        .accessibilityElement(children: .contain)
        .accessibilityLabel(Text("Arrangement of shared Macs"))
        .accessibilityAction { activate() }
    }

    private func tileView(_ tile: Muster_App_DeskTileView, frame: CGRect) -> some View {
        let style = Self.style(tile)
        let shape = RoundedRectangle(cornerRadius: min(MusterRadius.s, frame.height / 4))
        let identity = MusterTokens.color(style.identity)
        return ZStack(alignment: .topTrailing) {
            shape.fill(Color(nsColor: Self.tileFill(tile.colorSlot)))
            if style.hatched {
                SharedMacsHatch().stroke(identity.opacity(0.5), lineWidth: 1).clipShape(shape)
            }
            shape.strokeBorder(identity, style: StrokeStyle(lineWidth: 1, dash: style.dashed ? [3, 2] : []))
            if tile.labelTile, !tile.macLabel.isEmpty, frame.width >= Self.minLabelWidth {
                Text(tile.macLabel)
                    .chatFont(.badge)
                    .lineLimit(1)
                    .foregroundStyle(MusterTokens.color(.textPrimary))
                    .padding(.horizontal, MusterSpace.xxs)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
            if style.pointer {
                Image(systemName: "cursorarrow")
                    .font(.system(size: MusterIcon.mapPointer, weight: .semibold))
                    .foregroundStyle(MusterTokens.color(.textPrimary))
                    .padding(MusterSpace.xxs)
            }
        }
        .frame(width: frame.width, height: frame.height)
        .offset(x: frame.minX, y: frame.minY)
        .contextMenu {
            ForEach(Array(Self.menu(tile).enumerated()), id: \.offset) { _, action in
                Button(action.label) { pressTile(action, tile) }
                    .disabled(!action.enabled)
            }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(Text(Self.tileLabel(tile)))
        .accessibilityValue(Text(Self.tileValue(tile)))
        .accessibilityActions {
            ForEach(Array(Self.accessibilityActions(tile).enumerated()), id: \.offset) { _, action in
                Button(action.label) { pressTile(action, tile) }
            }
        }
    }
}

/// Diagonal lines across a rectangle, for a Mac drawn from the cache.
struct SharedMacsHatch: Shape {
    var spacing: CGFloat = 4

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

/// A line from the source to the target with an open head at the target.
struct SharedMacsArrow: Shape {
    var from: CGPoint
    var to: CGPoint
    var head: CGFloat = 5

    func path(in rect: CGRect) -> Path {
        var path = Path()
        path.move(to: from)
        path.addLine(to: to)
        let angle = atan2(to.y - from.y, to.x - from.x)
        for turn in [CGFloat.pi * 5 / 6, -CGFloat.pi * 5 / 6] {
            path.move(to: to)
            path.addLine(to: CGPoint(x: to.x + head * cos(angle + turn), y: to.y + head * sin(angle + turn)))
        }
        return path
    }
}
#endif
