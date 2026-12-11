// The token table keeps its contrast in every appearance (menu-bar-ui §7.2,
// §7.6), computed from the literal values with no rendering.
#if canImport(SwiftUI)
#if os(macOS)
import AppKit
#endif
import XCTest
import MusterCore
@testable import MusterUI

final class MusterTokensTests: XCTestCase {
    private func ratio(_ pair: MusterContrastPair, _ appearance: MusterAppearance) -> Double {
        let background = MusterTokens.value(pair.background)[appearance]
        let foreground = MusterTokens.value(pair.foreground)[appearance].over(background)
        return MusterSRGB.contrast(foreground, background)
    }

    func testContrastFormulaMatchesWCAG() {
        XCTAssertEqual(MusterSRGB.contrast(MusterSRGB(0x000000), MusterSRGB(0xFFFFFF)), 21, accuracy: 0.001)
        XCTAssertEqual(MusterSRGB.contrast(MusterSRGB(0x777777), MusterSRGB(0x777777)), 1, accuracy: 0.001)
        // menu-bar-ui §7.2: textPrimary on panel, light.
        XCTAssertEqual(ratio(MusterContrastPair(.textPrimary, on: .panel), .light), 15.78, accuracy: 0.01)
    }

    func testEveryTextPairKeepsFourAndAHalfInEveryAppearance() {
        for pair in MusterTokens.textPairs {
            for appearance in MusterAppearance.allCases {
                XCTAssertGreaterThanOrEqual(ratio(pair, appearance), 4.5,
                                            "\(pair.foreground) on \(pair.background), \(appearance)")
            }
        }
    }

    func testEveryNonTextPairKeepsThreeInEveryAppearance() {
        XCTAssertFalse(MusterTokens.nonTextPairs.isEmpty)
        for pair in MusterTokens.nonTextPairs {
            for appearance in MusterAppearance.allCases {
                XCTAssertGreaterThanOrEqual(ratio(pair, appearance), 3,
                                            "\(pair.foreground) on \(pair.background), \(appearance)")
            }
        }
    }

    func testTertiaryTextIsNeverPairedWithWash() {
        XCTAssertFalse(MusterTokens.textPairs.contains { $0.foreground == .textTertiary && $0.background == .wash })
    }

    /// Every tone's foreground is readable on the panel, a surface and its
    /// own wash.
    func testEveryToneIsReadableWhereRowsDrawIt() {
        let pairs = Set(MusterTokens.textPairs)
        for tone in Muster_App_Tone.allCases {
            let (foreground, wash) = MusterTokens.tone(tone)
            for background in [MusterColorRole.panel, .surface] + (wash.map { [$0] } ?? []) {
                XCTAssertTrue(pairs.contains(MusterContrastPair(foreground, on: background)),
                              "\(tone): \(foreground) on \(background)")
                // A row's secondary text sits on the wash too.
                XCTAssertTrue(pairs.contains(MusterContrastPair(.textSecondary, on: background)))
            }
        }
        XCTAssertNil(MusterTokens.tone(.plain).wash)
        XCTAssertEqual(MusterTokens.tone(.failed).foreground, .danger)
    }

    /// A primary button draws `onAccent` on `accent` (menu-bar-ui §7.5).
    func testPrimaryButtonPairIsReadable() {
        XCTAssertTrue(MusterTokens.textPairs.contains(MusterContrastPair(.onAccent, on: .accent)))
    }

    /// Identity colours mark a Mac, never a status: none equals a status or
    /// accent colour, and slots wrap after six.
    func testIdentityColoursAreDistinctFromStatusColours() {
        let identities = (0..<6).map { MusterTokens.identity(UInt32($0)) }
        XCTAssertEqual(Set(identities).count, 6)
        XCTAssertEqual(MusterTokens.identity(6), .identity0)
        XCTAssertEqual(MusterTokens.identity(13), .identity1)
        let status: [MusterColorRole] = [.attention, .danger, .success, .progress, .neutral, .accent]
        for appearance in MusterAppearance.allCases {
            let statusValues = Set(status.map { MusterTokens.value($0)[appearance] })
            for identity in identities {
                XCTAssertFalse(statusValues.contains(MusterTokens.value(identity)[appearance]), "\(identity)")
            }
        }
    }

    /// Text stays readable on a tile tinted with any identity colour.
    func testTextIsReadableOnEveryTileFill() {
        for appearance in MusterAppearance.allCases {
            for slot in UInt32(0)..<6 {
                let fill = MusterTokens.tileFill(slot: slot, appearance)
                for text in [MusterColorRole.textPrimary, .textSecondary] {
                    let contrast = MusterSRGB.contrast(MusterTokens.value(text)[appearance], fill)
                    XCTAssertGreaterThanOrEqual(contrast, 4.5, "\(text) on slot \(slot), \(appearance)")
                }
            }
        }
    }

    /// Increase Contrast darkens the light text roles and lightens the dark
    /// ones; roles without an IC value keep the plain one.
    func testIncreasedContrastValues() {
        let secondary = MusterTokens.value(.textSecondary)
        XCTAssertEqual(secondary.lightIncreasedContrast, MusterSRGB(0x3F3B37))
        XCTAssertEqual(secondary.darkIncreasedContrast, MusterSRGB(0xD6D1CA))
        XCTAssertEqual(MusterTokens.value(.panel).lightIncreasedContrast, MusterTokens.value(.panel).light)
        let separator = MusterTokens.value(.separator)
        XCTAssertEqual(separator.light.alpha, 0.10)
        XCTAssertEqual(separator.darkIncreasedContrast.alpha, 0.28)
        for role in [MusterColorRole.textSecondary, .textTertiary, .accent, .attention, .danger, .success, .progress, .neutral] {
            let value = MusterTokens.value(role)
            let lightPanel = MusterTokens.value(.panel).light
            let darkPanel = MusterTokens.value(.panel).dark
            XCTAssertGreaterThan(MusterSRGB.contrast(value.lightIncreasedContrast, lightPanel),
                                 MusterSRGB.contrast(value.light, lightPanel), "\(role)")
            XCTAssertGreaterThan(MusterSRGB.contrast(value.darkIncreasedContrast, darkPanel),
                                 MusterSRGB.contrast(value.dark, darkPanel), "\(role)")
        }
    }

    func testAppearanceFromTraits() {
        XCTAssertEqual(MusterAppearance(dark: false, increasedContrast: false), .light)
        XCTAssertEqual(MusterAppearance(dark: true, increasedContrast: true), .darkIncreasedContrast)
        XCTAssertTrue(MusterAppearance.darkIncreasedContrast.isDark)
        XCTAssertFalse(MusterAppearance.lightIncreasedContrast.isDark)
    }

    #if os(macOS)
    /// Each name AppKit can match maps to its appearance. The high-contrast
    /// names match only with Increase Contrast on, so only the mapping is
    /// tested for them.
    func testAppKitNamesMapToTheFourAppearances() {
        XCTAssertEqual(MusterAppearance.appKitNames.map { MusterAppearance(bestMatch: $0) },
                       [.light, .dark, .lightIncreasedContrast, .darkIncreasedContrast])
        XCTAssertEqual(MusterAppearance(bestMatch: nil), .light)
    }

    /// The dynamic colour resolves to the table's value in the light and
    /// dark AppKit appearances.
    func testDynamicColourFollowsTheAppKitAppearance() throws {
        let color = MusterTokens.nsColor(.textSecondary)
        for (name, appearance) in [(NSAppearance.Name.aqua, MusterAppearance.light), (.darkAqua, .dark)] {
            let ns = try XCTUnwrap(NSAppearance(named: name))
            XCTAssertEqual(MusterAppearance(ns), appearance)
            var resolved: NSColor?
            ns.performAsCurrentDrawingAppearance { resolved = color.usingColorSpace(.sRGB) }
            let expected = MusterTokens.value(.textSecondary)[appearance]
            let rgb = try XCTUnwrap(resolved)
            XCTAssertEqual(rgb.redComponent, expected.red, accuracy: 0.002, "\(name)")
            XCTAssertEqual(rgb.greenComponent, expected.green, accuracy: 0.002, "\(name)")
            XCTAssertEqual(rgb.blueComponent, expected.blue, accuracy: 0.002, "\(name)")
        }
    }
    #endif
}
#endif
