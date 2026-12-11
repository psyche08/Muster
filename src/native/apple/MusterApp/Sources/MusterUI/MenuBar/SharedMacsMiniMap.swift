// The panel's 56 pt mini map of the shared Macs' displays (ADR 0437 §7,
// ADR 0436 §10, menu-bar-ui §3.1 and §11.1). Tiles come from Rust's
// DeskLayoutView in its order: filled with the Mac's identity colour,
// dashed while PAUSED (that Mac or this one is not sharing, or not shared)
// and hatched while OFFLINE; the pointer glyph sits on the label tile with
// `pointer_here`, and an arrow runs from the source to the target while
// input crosses. Each tile is an accessibility element named by Rust's
// adjacency sentence, with its context menu as actions. A click sends
// Arrange…, which opens the arrangement in Settings.
#if os(macOS)
import MusterCore
import SwiftUI

struct SharedMacsMiniMap: View {
    static let height: CGFloat = 56
    /// Space kept around the tiles inside the map.
    static let padding: CGFloat = MusterSpace.xs
    /// Space between two touching tiles, so each reads as its own display.
    static let gap: CGFloat = 1
    /// The narrowest tile that still carries its Mac's name.
    static let minLabelWidth: CGFloat = 36

    let layout: Muster_App_DeskLayoutView
    /// Sends an action with the key of the message that carries it.
    let press: (Muster_App_PanelAction, String) -> Void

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
    /// SwiftUI's does.
    static func frames(_ layout: Muster_App_DeskLayoutView, in size: CGSize) -> [CGRect] {
        let bounds = bounds(layout)
        let room = CGSize(width: max(size.width - 2 * padding, 0), height: max(size.height - 2 * padding, 0))
        guard !bounds.isNull, bounds.width > 0, bounds.height > 0 else {
            return layout.tiles.map { _ in .zero }
        }
        let scale = min(room.width / bounds.width, room.height / bounds.height)
        let origin = CGPoint(x: (size.width - bounds.width * scale) / 2,
                             y: (size.height - bounds.height * scale) / 2)
        return layout.tiles.map { tile in
            let r = rect(tile)
            return CGRect(x: origin.x + (r.minX - bounds.minX) * scale,
                          y: origin.y + (r.minY - bounds.minY) * scale,
                          width: r.width * scale, height: r.height * scale)
                .insetBy(dx: gap / 2, dy: gap / 2)
        }
    }

    /// The arrow's ends, from the source label tile's centre to the
    /// target's; nil while no input crosses or a tile is missing.
    static func arrow(_ layout: Muster_App_DeskLayoutView, frames: [CGRect]) -> (from: CGPoint, to: CGPoint)? {
        guard layout.hasArrow,
              let from = layout.tiles.firstIndex(where: { $0.key == layout.arrow.fromTile }),
              let to = layout.tiles.firstIndex(where: { $0.key == layout.arrow.toTile }),
              from != to, frames.indices.contains(from), frames.indices.contains(to) else { return nil }
        return (CGPoint(x: frames[from].midX, y: frames[from].midY), CGPoint(x: frames[to].midX, y: frames[to].midY))
    }

    /// A tile's accessibility label: Rust's adjacency sentence, or the
    /// display's name without one.
    static func tileLabel(_ tile: Muster_App_DeskTileView) -> String {
        tile.a11YPosition.isEmpty ? tile.title : tile.a11YPosition
    }

    /// A tile's accessibility value: where the pointer is.
    static func tileValue(_ tile: Muster_App_DeskTileView) -> String {
        tile.pointerHere ? String(localized: "Pointer is here") : String()
    }

    /// The map's label, then each tile's sentence, in Rust's order.
    static func accessibilityLabels(_ layout: Muster_App_DeskLayoutView) -> [String] {
        [String(localized: "Arrangement of shared Macs")] + layout.tiles.map(tileLabel)
    }

    private static func rect(_ tile: Muster_App_DeskTileView) -> CGRect {
        CGRect(x: tile.rect.x, y: tile.rect.y, width: tile.rect.width, height: tile.rect.height)
    }

    // MARK: Drawing

    var body: some View {
        GeometryReader { proxy in
            let frames = Self.frames(layout, in: proxy.size)
            ZStack(alignment: .topLeading) {
                ForEach(Array(layout.tiles.enumerated()), id: \.element.key) { index, tile in
                    tileView(tile, frame: frames[index])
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
        .frame(height: Self.height)
        .background(RoundedRectangle(cornerRadius: MusterRadius.m).fill(MusterTokens.color(.wash)))
        .contentShape(RoundedRectangle(cornerRadius: MusterRadius.m))
        .onTapGesture { arrange() }
        .help(layout.hasArrange ? (layout.arrange.enabled ? layout.arrange.label : layout.arrange.disabledReason)
            : String())
        .accessibilityElement(children: .contain)
        .accessibilityLabel(Text("Arrangement of shared Macs"))
    }

    private func tileView(_ tile: Muster_App_DeskTileView, frame: CGRect) -> some View {
        let style = Self.style(tile)
        let shape = RoundedRectangle(cornerRadius: min(MusterRadius.s, frame.height / 4))
        let identity = MusterTokens.color(style.identity)
        return ZStack(alignment: .topTrailing) {
            shape.fill(MusterTokens.color(.surface))
            shape.fill(identity.opacity(0.15))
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
                    .font(.system(size: 9, weight: .semibold))
                    .foregroundStyle(MusterTokens.color(.textPrimary))
                    .padding(MusterSpace.xxs)
            }
        }
        .frame(width: frame.width, height: frame.height)
        .offset(x: frame.minX, y: frame.minY)
        .contextMenu {
            ForEach(Array(tile.actions.enumerated()), id: \.offset) { _, action in
                Button(action.label) { press(action, tile.key) }
                    .disabled(!action.enabled)
            }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(Text(Self.tileLabel(tile)))
        .accessibilityValue(Text(Self.tileValue(tile)))
        .accessibilityActions {
            ForEach(Array(tile.actions.enumerated()), id: \.offset) { _, action in
                if action.enabled {
                    Button(action.label) { press(action, tile.key) }
                }
            }
        }
    }

    private func arrange() {
        guard layout.hasArrange else { return }
        press(layout.arrange, layout.key)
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
