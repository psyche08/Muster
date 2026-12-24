#if os(macOS)
import CoreGraphics
import MusterCore

/// How the arrangement sheet maps desk points onto its canvas (ADR 0017
/// §5). Scaling is presentation: Rust sends every rect in desk points and
/// the extent they fill, and the canvas fits that extent with 24 pt of
/// padding, centred. `scale` is what `DragTile.canvas_scale` carries, so
/// Rust's 8-point snap radius is 8 points on this canvas.
struct ArrangementCanvas: Equatable {
    /// The padding around the extent, in canvas points.
    static let padding: CGFloat = 24

    /// Canvas points per desk point; always a positive finite number.
    let scale: Double
    /// The canvas point desk point (0, 0) lands on.
    let origin: CGPoint

    init(extent: Muster_V1_DeskRect, size: CGSize, padding: CGFloat = Self.padding) {
        let room = CGSize(width: max(size.width - 2 * padding, 1), height: max(size.height - 2 * padding, 1))
        let fits = extent.width.isFinite && extent.height.isFinite && extent.width > 0 && extent.height > 0
        let scale = fits ? min(Double(room.width) / extent.width, Double(room.height) / extent.height) : 1
        self.scale = scale.isFinite && scale > 0 ? scale : 1
        let x = extent.x.isFinite ? extent.x : 0
        let y = extent.y.isFinite ? extent.y : 0
        let width = fits ? extent.width : 0
        let height = fits ? extent.height : 0
        origin = CGPoint(x: (Double(size.width) - width * self.scale) / 2 - x * self.scale,
                         y: (Double(size.height) - height * self.scale) / 2 - y * self.scale)
    }

    /// A desk point on the canvas.
    func point(x: Double, y: Double) -> CGPoint {
        CGPoint(x: Double(origin.x) + x * scale, y: Double(origin.y) + y * scale)
    }

    /// A desk rect on the canvas.
    func rect(_ rect: Muster_V1_DeskRect) -> CGRect {
        CGRect(origin: point(x: rect.x, y: rect.y), size: CGSize(width: rect.width * scale, height: rect.height * scale))
    }

    /// A canvas point in desk points.
    func desk(_ point: CGPoint) -> (x: Double, y: Double) {
        ((Double(point.x) - Double(origin.x)) / scale, (Double(point.y) - Double(origin.y)) / scale)
    }

    /// A snap guide's two ends on the canvas.
    func line(_ guide: Muster_App_SnapGuide) -> (from: CGPoint, to: CGPoint) {
        guide.vertical
            ? (point(x: guide.at, y: guide.from), point(x: guide.at, y: guide.to))
            : (point(x: guide.from, y: guide.at), point(x: guide.to, y: guide.at))
    }
}

/// A tile being dragged (archived ADR 0438 §5). The canvas is held as it was when
/// the drag began, so the extent Rust recomputes under the drag never
/// rescales the canvas beneath the pointer, and the tile is drawn at the
/// raw position while Rust answers with the snapped one and its guides.
struct ArrangementDrag: Equatable {
    let key: String
    /// The tile's rect when the drag began, in desk points.
    let start: Muster_V1_DeskRect
    /// The canvas the drag is measured on.
    let canvas: ArrangementCanvas
    /// The raw position of the tile's top-left corner, in desk points.
    private(set) var x: Double
    private(set) var y: Double

    init(tile: Muster_App_DeskTileView, canvas: ArrangementCanvas) {
        key = tile.key
        start = tile.rect
        self.canvas = canvas
        x = tile.rect.x
        y = tile.rect.y
    }

    /// Follows the pointer: the start plus the translation in desk points.
    /// Returns whether the position changed, so an unchanged one is not
    /// sent again.
    @discardableResult
    mutating func move(by translation: CGSize) -> Bool {
        let next = (x: start.x + Double(translation.width) / canvas.scale,
                    y: start.y + Double(translation.height) / canvas.scale)
        guard next.x != x || next.y != y else { return false }
        (x, y) = next
        return true
    }

    /// Where the dragged tile is drawn now.
    var rect: CGRect {
        canvas.rect(Muster_V1_DeskRect.with {
            $0.x = x
            $0.y = y
            $0.width = start.width
            $0.height = start.height
        })
    }

    /// The drag as Rust receives it; `end` on release.
    func intent(end: Bool) -> Muster_App_DragTile {
        Muster_App_DragTile.with {
            $0.key = key
            $0.x = x
            $0.y = y
            $0.end = end
            $0.canvasScale = canvas.scale
        }
    }
}

/// An arrow key on the canvas.
enum ArrangementNudge: CaseIterable {
    case left, right, up, down

    /// The step in desk points: 1, or 10 with Shift (archived ADR 0438 §5).
    static func step(shift: Bool) -> Double { shift ? 10 : 1 }

    /// The selected tile's position after one press.
    func moved(x: Double, y: Double, shift: Bool) -> (x: Double, y: Double) {
        let step = Self.step(shift: shift)
        switch self {
        case .left: return (x - step, y)
        case .right: return (x + step, y)
        case .up: return (x, y - step)
        case .down: return (x, y + step)
        }
    }
}
#endif
