// Where the menu bar panel sits and how tall it is (menu-bar-ui §2.1 and
// §3.5, archived ADR 0437 §7): 360 pt wide, its top edge 4 pt under the status
// button, centred on the button within 8 pt of the screen's edges, as tall
// as its content up to min(visible height − 96, 720). Pure, so the
// placement is tested without a window.
#if os(macOS)
import CoreGraphics

public enum PanelFrame {
    public static let width: CGFloat = 360
    /// Between the status button's bottom edge and the panel's top edge.
    static let gap: CGFloat = 4
    /// The closest the panel comes to the visible frame's sides.
    static let margin: CGFloat = 8
    /// Height changes smaller than this leave the frame alone.
    static let deadBand: CGFloat = 0.5

    /// The tallest the panel grows on a screen.
    public static func maxHeight(visible: CGRect) -> CGFloat {
        max(1, min(visible.height - 96, 720))
    }

    /// The panel's frame in screen coordinates for content of
    /// `contentHeight`, under `button` (the status button's screen rect) on
    /// the screen whose visible frame is `visible`. With a `current` frame
    /// (the panel is open) the top edge stays where it is and a change under
    /// 0.5 pt returns `current` unchanged.
    public static func frame(contentHeight: CGFloat, button: CGRect, visible: CGRect, current: CGRect? = nil) -> CGRect {
        let height = max(1, min(contentHeight, maxHeight(visible: visible)))
        if let current, abs(current.height - height) < deadBand {
            return current
        }
        let top = current?.maxY ?? min(button.minY - gap, visible.maxY)
        let lowest = visible.minX + margin
        let highest = visible.maxX - margin - width
        let x = max(lowest, min(button.midX - width / 2, highest))
        return CGRect(x: x.rounded(), y: top - height, width: width, height: height)
    }
}
#endif
