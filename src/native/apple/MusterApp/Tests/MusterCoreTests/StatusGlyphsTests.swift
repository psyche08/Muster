// The status item's template images: every PDF ships in the package
// bundle, and the 12 mode × badge composites are distinct template images
// (menu-bar-ui §2.3, archived ADR 0437 §5).
#if os(macOS)
import AppKit
import XCTest
import MusterCore
@testable import MusterUI

@MainActor
final class StatusGlyphsTests: XCTestCase {
    private let modes: [Muster_App_MenuBarMode] = [.idle, .sending, .receiving]
    private let badges: [Muster_App_MenuBarBadge] = [.none, .working, .needsYou, .problem]

    /// Alpha, one byte per pixel, rows from the top.
    private func alpha(_ mode: Muster_App_MenuBarMode, _ badge: Muster_App_MenuBarBadge, scale: Int = 1,
                       file: StaticString = #filePath, line: UInt = #line) throws -> [UInt8] {
        let side = 18 * scale
        let image = try XCTUnwrap(StatusGlyphs.render(mode: mode, badge: badge, scale: scale), file: file, line: line)
        XCTAssertEqual(image.width, side, file: file, line: line)
        XCTAssertEqual(image.height, side, file: file, line: line)
        var pixels = [UInt8](repeating: 0, count: side * side)
        let context = try XCTUnwrap(CGContext(data: &pixels, width: side, height: side, bitsPerComponent: 8, bytesPerRow: side,
                                              space: CGColorSpaceCreateDeviceGray(),
                                              bitmapInfo: CGImageAlphaInfo.alphaOnly.rawValue))
        context.draw(image, in: CGRect(x: 0, y: 0, width: side, height: side))
        return pixels
    }

    func testEveryGlyphPDFShipsInThePackage() throws {
        for part in StatusGlyphs.Part.allCases {
            for name in [part.rawValue, part.knockout].compactMap({ $0 }) {
                let page = try XCTUnwrap(StatusGlyphs.page(name), name)
                XCTAssertEqual(page.getBoxRect(.mediaBox), CGRect(x: 0, y: 0, width: 18, height: 18), name)
            }
        }
    }

    func testEveryModeAndBadgeIsAnEighteenPointTemplateImage() {
        for mode in modes {
            for badge in badges {
                let image = StatusGlyphs.image(mode: mode, badge: badge)
                XCTAssertTrue(image.isTemplate)
                XCTAssertEqual(image.size, NSSize(width: 18, height: 18))
                let pixels = image.representations.map(\.pixelsWide).sorted()
                XCTAssertEqual(pixels, [18, 36], "\(mode) \(badge)")
                XCTAssertTrue(image === StatusGlyphs.image(mode: mode, badge: badge), "cached")
            }
        }
    }

    /// Ported from Flowbar's MR 3: every pair of the 12 differs in at least
    /// 6 pixels at 1×.
    func testEveryModeAndBadgeGlyphExistsAndDiffers() throws {
        var rendered: [(String, [UInt8])] = []
        for mode in modes {
            for badge in badges {
                let pixels = try alpha(mode, badge)
                XCTAssertGreaterThan(pixels.filter { $0 > 128 }.count, 40, "\(mode) \(badge) draws the mark")
                rendered.append(("\(mode) \(badge)", pixels))
            }
        }
        for i in rendered.indices {
            for j in rendered.indices where j > i {
                let differing = zip(rendered[i].1, rendered[j].1).filter { abs(Int($0) - Int($1)) > 64 }.count
                XCTAssertGreaterThanOrEqual(differing, 6, "\(rendered[i].0) vs \(rendered[j].0)")
            }
        }
    }

    /// A badge and a marker clear a 1 pt gap around themselves, so they read
    /// apart from the mark: at 2×, where the gap is two pixels wide, some
    /// pixel the mark covers is empty with them.
    func testMarkersAndBadgesKnockOutTheMarkAroundThem() throws {
        let plain = try alpha(.idle, .none, scale: 2)
        for (mode, badge) in [(Muster_App_MenuBarMode.sending, Muster_App_MenuBarBadge.none),
                              (.receiving, .none), (.idle, .working), (.idle, .needsYou), (.idle, .problem)] {
            let marked = try alpha(mode, badge, scale: 2)
            let cleared = zip(plain, marked).filter { $0 > 128 && $1 < 32 }.count
            XCTAssertGreaterThan(cleared, 0, "\(mode) \(badge)")
        }
    }

    /// A badge sits bottom right and a marker top right; the mark alone
    /// leaves the opposite corners untouched by them.
    func testMarkerTopRightAndBadgeBottomRight() throws {
        let plain = try alpha(.idle, .none)
        let sending = try alpha(.sending, .none)
        let problem = try alpha(.idle, .problem)
        func changed(_ a: [UInt8], rows: Range<Int>, columns: Range<Int>) -> Bool {
            rows.contains { row in columns.contains { a[row * 18 + $0] != plain[row * 18 + $0] } }
        }
        // Rows count from the top.
        XCTAssertTrue(changed(sending, rows: 0..<9, columns: 9..<18))
        XCTAssertFalse(changed(sending, rows: 9..<18, columns: 0..<18))
        XCTAssertTrue(changed(problem, rows: 9..<18, columns: 9..<18))
        XCTAssertFalse(changed(problem, rows: 0..<9, columns: 0..<18))
    }

    func testUnknownValuesDrawThePlainMark() {
        XCTAssertNil(StatusGlyphs.part(Muster_App_MenuBarMode.UNRECOGNIZED(9)))
        XCTAssertNil(StatusGlyphs.part(Muster_App_MenuBarBadge.UNRECOGNIZED(9)))
        XCTAssertTrue(StatusGlyphs.image(mode: .UNRECOGNIZED(9), badge: .UNRECOGNIZED(9))
                      === StatusGlyphs.image(mode: .idle, badge: .none))
    }
}
#endif
