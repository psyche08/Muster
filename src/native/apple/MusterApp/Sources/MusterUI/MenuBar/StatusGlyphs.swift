// The status item's template images (archived ADR 0437 §5, menu-bar-ui §2.3): the
// mark, a mode marker and a badge, composited from the template PDFs in
// Resources/StatusGlyphs (scripts/generate-status-glyphs.py). The menu bar
// tints template images, so nothing here has a colour.
#if os(macOS)
import AppKit
import MusterCore

@MainActor
public enum StatusGlyphs {
    /// The PDFs this composites; each marker and badge has a knock-out, its
    /// shape grown by 1 pt, cleared before the shape is drawn.
    enum Part: String, CaseIterable {
        case mark = "status-mark"
        case sending = "status-mode-sending"
        case receiving = "status-mode-receiving"
        case working = "status-badge-working"
        case needsYou = "status-badge-needs-you"
        case problem = "status-badge-problem"

        var knockout: String? { self == .mark ? nil : rawValue + "-knockout" }
    }

    /// The marker for a mode: none while idle.
    static func part(_ mode: Muster_App_MenuBarMode) -> Part? {
        switch mode {
        case .sending: .sending
        case .receiving: .receiving
        case .idle, .UNRECOGNIZED: nil
        }
    }

    /// The badge for a badge state: none for NONE.
    static func part(_ badge: Muster_App_MenuBarBadge) -> Part? {
        switch badge {
        case .working: .working
        case .needsYou: .needsYou
        case .problem: .problem
        case .none, .UNRECOGNIZED: nil
        }
    }

    /// The canvas, in points.
    static let size = NSSize(width: MusterIcon.menuBar, height: MusterIcon.menuBar)
    /// The backing scales each image carries.
    static let scales = [1, 2]

    private struct Key: Hashable {
        let mode: Part?
        let badge: Part?
    }

    private static var cache: [Key: NSImage] = [:]
    private static var documents: [String: CGPDFDocument] = [:]

    /// The 18 pt template image for a mode and a badge, cached.
    public static func image(mode: Muster_App_MenuBarMode, badge: Muster_App_MenuBarBadge) -> NSImage {
        let key = Key(mode: part(mode), badge: part(badge))
        if let image = cache[key] { return image }
        let image = NSImage(size: size)
        for scale in scales {
            guard let bitmap = render(mode: mode, badge: badge, scale: scale) else { continue }
            let rep = NSBitmapImageRep(cgImage: bitmap)
            rep.size = size
            image.addRepresentation(rep)
        }
        image.isTemplate = true
        cache[key] = image
        return image
    }

    /// The composite at one backing scale: the mark, then the marker and the
    /// badge, each over its cleared knock-out. Nil only if a PDF is missing.
    static func render(mode: Muster_App_MenuBarMode, badge: Muster_App_MenuBarBadge, scale: Int) -> CGImage? {
        let pixels = Int(MusterIcon.menuBar) * scale
        guard let space = CGColorSpace(name: CGColorSpace.sRGB),
              let context = CGContext(data: nil, width: pixels, height: pixels, bitsPerComponent: 8, bytesPerRow: 0,
                                      space: space, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue),
              let mark = page(Part.mark.rawValue) else { return nil }
        context.scaleBy(x: CGFloat(scale), y: CGFloat(scale))
        context.drawPDFPage(mark)
        for overlay in [part(mode), part(badge)].compactMap({ $0 }) {
            guard let shape = page(overlay.rawValue), let knockout = overlay.knockout.flatMap(page) else { return nil }
            context.setBlendMode(.destinationOut)
            context.drawPDFPage(knockout)
            context.setBlendMode(.normal)
            context.drawPDFPage(shape)
        }
        return context.makeImage()
    }

    /// The first page of a glyph PDF in this package's resources.
    static func page(_ name: String) -> CGPDFPage? {
        if let document = documents[name] { return document.page(at: 1) }
        guard let url = Bundle.module.url(forResource: name, withExtension: "pdf"),
              let document = CGPDFDocument(url as CFURL) else { return nil }
        documents[name] = document
        return document.page(at: 1)
    }
}
#endif
